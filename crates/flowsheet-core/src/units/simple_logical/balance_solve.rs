//! A bounded, scalar total molar flow closure around converged network trials.

use std::ops::ControlFlow;

use crate::{
    Calculation, Flowsheet, Sign, SolveError, SolveProgress, SpecIssue, SpecProblem, Unit,
    UnitCalculation, UnitSpec, check_optional,
};

use super::{AuditDirection, AuditReference, AuditSource, BalanceSpec, SetTarget};

/// A single feed molar-flow variable and one signed total molar-flow equation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BalanceSolveSpec {
    /// The unset feed molar-flow specification owned by this Balance.
    pub adjustable: Option<SetTarget>,
    /// Signed material-stream crossings. Each stream may occur only once.
    pub references: Vec<AuditReference>,
    /// Inclusive nonnegative lower bound, in mol/s.
    pub lower_bound_mol_s: Option<f64>,
    /// Inclusive upper bound, in mol/s.
    pub upper_bound_mol_s: Option<f64>,
    /// Strictly positive absolute residual tolerance, in mol/s.
    pub tolerance_mol_s: Option<f64>,
}

impl BalanceSolveSpec {
    /// Returns the solve specification of a Balance in total molar flow mode.
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match BalanceSpec::of(spec)? {
            BalanceSpec::SolveTotalMolarFlow(solve) => Some(solve),
            _ => None,
        }
    }

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        for (field, missing) in [
            ("adjustable feed molar flow", self.adjustable.is_none()),
            (
                "inlet material reference",
                !self.has_crossing(AuditDirection::In),
            ),
            (
                "outlet material reference",
                !self.has_crossing(AuditDirection::Out),
            ),
        ] {
            if missing {
                issues.push(SpecIssue {
                    field,
                    problem: SpecProblem::Missing,
                });
            }
        }
        check_optional(
            &mut issues,
            "lower flow bound",
            self.lower_bound_mol_s,
            Sign::NonNegative,
        );
        check_optional(
            &mut issues,
            "upper flow bound",
            self.upper_bound_mol_s,
            Sign::Positive,
        );
        check_optional(
            &mut issues,
            "absolute flow tolerance",
            self.tolerance_mol_s,
            Sign::Positive,
        );
        if let (Some(lower), Some(upper)) = (self.lower_bound_mol_s, self.upper_bound_mol_s)
            && lower.is_finite()
            && upper.is_finite()
            && lower >= upper
        {
            issues.push(SpecIssue {
                field: "upper flow bound (must exceed lower flow bound)",
                problem: SpecProblem::OutOfRange,
            });
        }
        issues
    }

    fn has_crossing(&self, direction: AuditDirection) -> bool {
        self.references.iter().any(|reference| {
            reference.direction == direction && matches!(reference.source, AuditSource::Material(_))
        })
    }
}

/// Accepted Balance trial for the signed total molar-flow equation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BalanceSolveResult {
    /// Effective feed input in mol/s.
    pub input_mol_s: f64,
    /// Final outlet minus inlet total molar flow in mol/s.
    pub residual_mol_s: f64,
    /// Total number of converged network trials including the rank probe.
    pub evaluations: usize,
}

#[derive(Clone, Copy)]
struct Sample {
    input: f64,
    residual: f64,
    scale: f64,
}

impl Sample {
    // Secant magnitude, with input normalized by the specified bound span
    // and residual normalized by the magnitude of the envelope flows.
    fn has_rank(self, other: Self, span: f64) -> bool {
        let dx = (self.input - other.input).abs() / span;
        let scale = self.scale.max(other.scale).max(f64::MIN_POSITIVE);
        let response = (self.residual / scale - other.residual / scale).abs();
        dx > 0.0 && response > (1e-7 * dx).max(128.0 * f64::EPSILON)
    }
}

const MAX_BRACKET_TRIALS: usize = 66;

impl Flowsheet {
    pub(crate) fn solve_balance(
        &self,
        unit: &Unit,
        mut progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
        mut solve: impl FnMut(
            &Flowsheet,
            &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
        ) -> Result<Calculation, SolveError>,
    ) -> Result<Calculation, SolveError> {
        let diagnostics = self.recycle_diagnostics();
        if !diagnostics.is_empty() {
            return Err(SolveError::preflight(diagnostics));
        }
        let spec = BalanceSolveSpec::of(&unit.spec).expect("Balance solve unit");
        let adjustable = spec.adjustable.expect("checked Balance input");
        let lower = spec.lower_bound_mol_s.expect("checked lower bound");
        let upper = spec.upper_bound_mol_s.expect("checked upper bound");
        let tolerance = spec.tolerance_mol_s.expect("checked tolerance");
        let span = upper - lower;
        let mut trial = self.clone();
        trial.remove_unit(unit.id);
        let target = self.unit(adjustable.unit).expect("checked Balance target");
        let mut target_spec = target.spec.clone();
        let total = self.units().count();
        let fail = |message| SolveError {
            unit: Some(unit.id),
            message: format!("{}: {message}", unit.name),
            diagnostics: Vec::new(),
            recycle: None,
            cancelled: false,
        };
        let mut evaluations = 0;
        let mut sample = |input| {
            if progress(SolveProgress {
                iteration: 0,
                completed: 0,
                total,
                unit: unit.id,
            })
            .is_break()
            {
                return Err(SolveError::cancelled());
            }
            evaluations += 1;
            *adjustable
                .field
                .slot(&mut target_spec)
                .expect("checked Balance field") = Some(input);
            trial
                .try_set_spec(target.id, target_spec.clone())
                .expect("scalar-only change");
            let label = format!("trial {evaluations}, feed flow = {input:.12e} mol/s");
            let report = solve(&trial, &mut progress).map_err(|error| {
                if error.cancelled {
                    error
                } else {
                    SolveError {
                        diagnostics: error.diagnostics,
                        recycle: error.recycle,
                        ..fail(format!("{label}: {}", error.message))
                    }
                }
            })?;
            if progress(SolveProgress {
                iteration: report.recycle.as_ref().map_or(0, |r| r.iterations),
                completed: total,
                total,
                unit: unit.id,
            })
            .is_break()
            {
                return Err(SolveError::cancelled());
            }
            let mut inflow = 0.0;
            let mut outflow = 0.0;
            for reference in &spec.references {
                let AuditSource::Material(id) = reference.source else {
                    unreachable!("checked material reference");
                };
                let stream = report
                    .streams
                    .get(&id)
                    .ok_or_else(|| fail(format!("{label}: material stream {id} is unavailable")))?;
                if stream.has_flowing_particles() {
                    return Err(fail(format!(
                        "{label}: unsupported particle input in material stream {id}"
                    )));
                }
                let flow = stream.molar_flow_mol_s;
                match reference.direction {
                    AuditDirection::In => inflow += flow,
                    AuditDirection::Out => outflow += flow,
                }
            }
            let scale = inflow.max(outflow);
            let residual = outflow - inflow;
            if !scale.is_finite() || !residual.is_finite() {
                return Err(fail(format!(
                    "{label}: nonfinite total molar flow or residual"
                )));
            }
            Ok((
                Sample {
                    input,
                    residual,
                    scale,
                },
                report,
            ))
        };

        let (mut lo, lower_report) = sample(lower)?;
        let (mut hi, upper_report) = sample(upper)?;
        if !lo.has_rank(hi, span) {
            return Err(fail(format!(
                "rank deficient total molar flow equation across bounds: residuals {:.12e} and {:.12e} mol/s",
                lo.residual, hi.residual
            )));
        }
        let satisfied = |point: Sample| point.residual.abs() <= tolerance;
        let (root, mut report) = if satisfied(lo) {
            (lo, lower_report)
        } else if satisfied(hi) {
            (hi, upper_report)
        } else {
            drop((lower_report, upper_report));
            if lo.residual.is_sign_negative() == hi.residual.is_sign_negative() {
                return Err(fail(format!(
                    "infeasible bracket: endpoint residuals {:.12e} and {:.12e} mol/s do not bracket zero",
                    lo.residual, hi.residual
                )));
            }
            let mut accepted = None;
            for _ in 2..MAX_BRACKET_TRIALS {
                let input = lo.input.midpoint(hi.input);
                if input <= lo.input || input >= hi.input {
                    break;
                }
                let (point, report) = sample(input)?;
                if satisfied(point) {
                    accepted = Some((point, report));
                    break;
                }
                if point.residual.is_sign_negative() == lo.residual.is_sign_negative() {
                    lo = point;
                } else {
                    hi = point;
                }
            }
            accepted.ok_or_else(|| fail(format!(
                "did not close to {tolerance:.12e} mol/s within the available input precision and \
                 {MAX_BRACKET_TRIALS}-trial limit: remaining residuals {:.12e} and {:.12e} mol/s",
                lo.residual, hi.residual
            )))?
        };

        // A globally responsive bracket can still contain a locally flat
        // solution. Probe inside the original bounds, toward the farther end.
        let probe_input = if root.input - lower < upper - root.input {
            root.input + 1e-3 * span
        } else {
            root.input - 1e-3 * span
        };
        if probe_input == root.input {
            return Err(fail(
                "insufficient input precision to check rank at the solution".into(),
            ));
        }
        let (probe, _) = sample(probe_input)?;
        if !root.has_rank(probe, span) {
            return Err(fail(
                "rank deficient total molar flow equation near the solution".into(),
            ));
        }
        // Publish the accepted trial's effective input, never the rank probe.
        *adjustable
            .field
            .slot(&mut target_spec)
            .expect("checked Balance field") = Some(root.input);
        let mut effective_target = target.clone();
        effective_target.spec = target_spec;
        report.finish_outer(
            unit.id,
            &effective_target,
            UnitCalculation {
                balance_solve: Some(BalanceSolveResult {
                    input_mol_s: root.input,
                    residual_mol_s: root.residual,
                    evaluations,
                }),
                ..UnitCalculation::default()
            },
        );
        Ok(report)
    }
}
