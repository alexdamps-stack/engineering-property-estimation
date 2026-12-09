//! Bounded scalar design specifications. Each sample is a complete process solve.

use std::ops::ControlFlow;

use crate::{
    Calculation, Flowsheet, Sign, SolveError, SolveProgress, SpecIssue, SpecProblem, Unit,
    UnitCalculation, UnitSpec, check_optional,
};

use super::{SetSource, SetTarget, SimpleLogicalSpec};

/// One adjustable specification and one measured target, which can have
/// different physical dimensions. Values use the linked quantities' SI units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdjustSpec {
    /// Calculated property to compare with the setpoint.
    pub measurement: Option<SetSource>,
    /// Unset unit input controlled by Adjust.
    pub adjustable: Option<SetTarget>,
    /// Inclusive lower bound on the adjustable input.
    pub lower_bound: Option<f64>,
    /// Inclusive upper bound on the adjustable input.
    pub upper_bound: Option<f64>,
    /// Desired measured value.
    pub setpoint: Option<f64>,
    /// Strictly positive absolute tolerance in the measured quantity's units.
    pub tolerance: Option<f64>,
}

impl AdjustSpec {
    /// Returns the Adjust specification of a unit, when applicable.
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match spec {
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Adjust(spec)) => Some(spec),
            _ => None,
        }
    }

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        for (field, missing) in [
            ("measurement link", self.measurement.is_none()),
            ("adjustable input link", self.adjustable.is_none()),
        ] {
            if missing {
                issues.push(SpecIssue {
                    field,
                    problem: SpecProblem::Missing,
                });
            }
        }
        check_optional(&mut issues, "lower bound", self.lower_bound, Sign::Any);
        check_optional(&mut issues, "upper bound", self.upper_bound, Sign::Any);
        check_optional(&mut issues, "setpoint", self.setpoint, Sign::Any);
        check_optional(
            &mut issues,
            "absolute tolerance",
            self.tolerance,
            Sign::Positive,
        );
        if let (Some(lower), Some(upper)) = (self.lower_bound, self.upper_bound)
            && lower.is_finite()
            && upper.is_finite()
            && lower >= upper
        {
            issues.push(SpecIssue {
                field: "upper bound (must exceed lower bound)",
                problem: SpecProblem::OutOfRange,
            });
        }
        issues
    }
}

/// Successful Adjust solution, in SI units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustResult {
    /// Final value of the adjustable input.
    pub input: f64,
    /// Final measured value.
    pub measured: f64,
    /// Measurement minus setpoint.
    pub residual: f64,
    /// Total number of full flowsheet trials, including endpoint trials.
    pub evaluations: usize,
}

const MAX_EVALUATIONS: usize = 66;

impl Flowsheet {
    pub(crate) fn solve_adjust(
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
        let spec = AdjustSpec::of(&unit.spec).expect("Adjust unit");
        let measurement = spec.measurement.expect("checked Adjust measurement");
        let adjustable = spec.adjustable.expect("checked Adjust input");
        let lower = spec.lower_bound.expect("checked Adjust lower bound");
        let upper = spec.upper_bound.expect("checked Adjust upper bound");
        let setpoint = spec.setpoint.expect("checked Adjust setpoint");
        let tolerance = spec.tolerance.expect("checked Adjust tolerance");
        let mut trial = self.clone();
        trial.remove_unit(unit.id);
        let target = self
            .unit(adjustable.unit)
            .expect("checked Adjust target unit");
        let total = self.units().count();
        let fail = |message| SolveError {
            unit: Some(unit.id),
            message: format!("{}: {message}", unit.name),
            diagnostics: Vec::new(),
            recycle: None,
            cancelled: false,
        };
        let mut sample = |input, evaluations| {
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
            let mut trial_spec = target.spec.clone();
            *adjustable
                .field
                .slot(&mut trial_spec)
                .expect("checked Adjust field") = Some(input);
            trial
                .try_set_spec(target.id, trial_spec)
                .expect("scalar-only change");
            let label = format!(
                "trial {evaluations}, {} = {input:.12e} SI",
                adjustable.field.label()
            );
            let mut report = solve(&trial, &mut progress).map_err(|error| {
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
            let measured = measurement
                .read(&report)
                .map_err(|error| fail(format!("{label}: {error}")))?;
            if !measured.is_finite() {
                return Err(fail(format!("{label}: measurement is nonfinite")));
            }
            let residual = measured - setpoint;
            let accepted = (residual.abs() <= tolerance).then(|| {
                report.finish_outer(
                    unit.id,
                    trial.unit(target.id).expect("trial target"),
                    UnitCalculation {
                        adjust: Some(AdjustResult {
                            input,
                            measured,
                            residual,
                            evaluations,
                        }),
                        ..UnitCalculation::default()
                    },
                );
                report
            });
            Ok((measured, accepted))
        };

        let (at_lower, result) = sample(lower, 1)?;
        if let Some(report) = result {
            return Ok(report);
        }
        let (at_upper, result) = sample(upper, 2)?;
        if let Some(report) = result {
            return Ok(report);
        }
        let below_at_lower = at_lower < setpoint;
        if below_at_lower == (at_upper < setpoint) {
            return Err(fail(format!(
                "infeasible bracket [{lower:.12e}, {upper:.12e}] SI: endpoint measurements \
                 {at_lower:.12e} and {at_upper:.12e} do not bracket setpoint {setpoint:.12e} SI"
            )));
        }
        let (mut lo, mut hi) = ((lower, at_lower), (upper, at_upper));
        let stalled = |lo: (f64, f64), hi: (f64, f64), reason: &str| {
            fail(format!(
                "did not reach setpoint {setpoint:.12e} SI within tolerance {tolerance:.12e} SI \
                 ({reason}); final input bracket [{:.17e}, {:.17e}] SI measured [{:.17e}, {:.17e}] SI",
                lo.0, hi.0, lo.1, hi.1
            ))
        };
        for evaluation in 3..=MAX_EVALUATIONS {
            let middle = lo.0.midpoint(hi.0);
            if middle <= lo.0 || middle >= hi.0 {
                return Err(stalled(lo, hi, "input precision exhausted"));
            }
            let (measured, result) = sample(middle, evaluation)?;
            if let Some(report) = result {
                return Ok(report);
            }
            if (measured < setpoint) == below_at_lower {
                lo = (middle, measured);
            } else {
                hi = (middle, measured);
            }
        }
        Err(stalled(lo, hi, &format!("{MAX_EVALUATIONS}-trial limit")))
    }
}
