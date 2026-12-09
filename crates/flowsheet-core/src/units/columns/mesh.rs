//! Shared thermodynamic validation and Newton iteration for equilibrium cascades.

use property_packages::EquilibriumPhase;
use property_packages::{Convergence, EquilibriumState, PhaseRole};
use thermo_models::{PhaseCompositionDerivatives, RootSelection};
use thermo_types::{CalculationError, Phase};

use super::stages::{ColumnEnds, Condenser, Stage, StageCascade, StageProperties};
use crate::MaterialStream;
use crate::numerics::{DenseFactor, NewtonReuse};
use crate::units::CalcContext;

pub(super) const TEMPERATURE_SCALE: f64 = 100.0;
const ENTHALPY_SCALE: f64 = 10_000.0;
const MIN_VAPOR_LIQUID_VOLUME_RATIO: f64 = 1.05;
const MAX_ITERATIONS: usize = 40;
const RESIDUAL_TOLERANCE: f64 = 2e-11;
/// Largest feed-scaled residual from which a first phase of [`solve`] that
/// stopped short of its tolerance still hands its iterate to the
/// component-scaled phase.
/// It only selects a starting point; it is not a convergence criterion.
const FINISH_START: f64 = 1e-6;

/// Scaling of the stage component balances in [`residuals`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BalanceScale {
    /// In minus out divided by the total feed: the trace rows are negligible
    /// in the merit function, which drives the major components first.
    Feed,
    /// [`component_balance`]: each component relative to its own stage flow
    /// (capped at the feed), the convergence criterion of the column.
    Component,
}

/// Scaled component balance of one stage from the component flow entering
/// (`entering`, feeds included) and leaving (`leaving`, draws included) the
/// stage, mol/s, and the total column feed `flow`:
/// `ln(entering/leaving)·(1 + leaving/flow)`.
///
/// Near closure the row is `(in − out)/s` with `s = out·F/(out + F)`, a
/// smooth minimum of the component's own stage flow and the total feed. A
/// component reaching the column only in traces (#276) has balance terms many
/// orders of magnitude below the total feed: divided by the feed, its rows
/// were below the tolerance whatever its profile, and so small that the
/// Jacobian was singular or the Newton step lost the trace distribution.
/// Scaled by its own flow the row is a relative balance, and in logarithmic
/// form it is nearly linear in the logarithmic composition unknowns however
/// far the trace profile is from closure. Because `s` never exceeds the feed,
/// a converged row also satisfies the former feed-scaled criterion: the
/// tolerance is only tightened.
fn component_balance(entering: f64, leaving: f64, flow: f64) -> f64 {
    let difference = entering - leaving;
    let log_ratio = if difference.abs() <= 0.5 * leaving && leaving > 0.0 {
        // Preserve the small imbalance even when both flows have large
        // logarithms in magnitude.
        (difference / leaving).ln_1p()
    } else {
        entering.ln() - leaving.ln()
    };
    log_ratio * (1.0 + leaving / flow)
}

/// Stage temperatures stay inside the package interval and the interval of the
/// package's bubble/dew solver.
pub(super) fn temperature_range(ctx: &CalcContext<'_>) -> Result<[f64; 2], String> {
    let [vle_lo, vle_hi] = ctx
        .package()
        .saturation_temperature_interval()
        .map_err(|e| e.to_string())?;
    let [lo, hi] = ctx.package().temperature_interval();
    let lo = lo.max(vle_lo);
    let hi = hi.min(vle_hi);
    if lo >= hi {
        Err("package temperature interval does not overlap the column VLE interval".into())
    } else {
        Ok([lo, hi])
    }
}

pub(super) fn active_components(z: &[f64]) -> Result<Vec<usize>, String> {
    let mut active: Vec<_> = (0..z.len()).filter(|&i| z[i] > 0.0).collect();
    if active.len() < 2 {
        return Err("column requires at least two components in the feed".into());
    }
    // Total-flow closure supplies the reference component's balance. Make
    // that component abundant so cancellation cannot hide a trace imbalance.
    let reference = active
        .iter()
        .enumerate()
        .max_by(|&(_, &a), &(_, &b)| z[a].total_cmp(&z[b]))
        .map(|(position, _)| position)
        .expect("checked active components");
    let reference = active.remove(reference);
    active.push(reference);
    Ok(active)
}

pub(super) fn log_ratios(phase: &[f64], active: &[usize]) -> Vec<f64> {
    let (&reference, others) = active.split_last().expect("checked active components");
    others
        .iter()
        .map(|&i| phase[i].ln() - phase[reference].ln())
        .collect()
}

/// Normalized active fractions use log ratios to the last active component.
/// Components absent from the feeds stay exactly zero.
pub(super) fn fractions(log_ratios: &[f64], active: &[usize], count: usize) -> Vec<f64> {
    let max = log_ratios.iter().copied().fold(0.0, f64::max);
    let weights: Vec<_> = log_ratios
        .iter()
        .copied()
        .chain([0.0])
        .map(|x| (x - max).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    let mut result = vec![0.0; count];
    for (&index, weight) in active.iter().zip(weights) {
        result[index] = weight / total;
    }
    result
}

/// Per-stage thermodynamic blocks for a Jacobian at the accepted state.
pub(super) type CompositionBlocks =
    Vec<Option<(PhaseCompositionDerivatives, PhaseCompositionDerivatives)>>;

/// Exact equilibrium blocks, with enthalpy slopes for assembling the coupled
/// energy and specification rows.
pub(super) struct CompositionJacobian<D> {
    pub(super) properties: D,
    pub(super) equilibrium: Vec<EquilibriumBlock>,
}

pub(super) struct EquilibriumBlock {
    first_row: usize,
    phase_columns: [usize; 2],
    values: [Vec<Vec<f64>>; 2],
}

impl EquilibriumBlock {
    fn insert(&self, jacobian: &mut [Vec<f64>]) {
        for (&first, block) in self.phase_columns.iter().zip(&self.values) {
            for (row, values) in jacobian[self.first_row..].iter_mut().zip(block) {
                row[first..first + values.len()].copy_from_slice(values);
            }
        }
    }
}

/// Assemble the two analytic composition blocks of each equilibrium equation.
/// The caller supplies the first liquid and vapor log-ratio columns per
/// stage, including the composition inherited by a total condenser.
pub(super) fn equilibrium_blocks(
    cascade: &StageCascade,
    derivatives: &CompositionBlocks,
    active: &[usize],
    ends: ColumnEnds,
    first_row: usize,
    phase_columns: impl IntoIterator<Item = [usize; 2]>,
) -> Vec<EquilibriumBlock> {
    let m = active.len() - 1;
    let mut row = first_row;
    let mut out = Vec::new();
    for (j, ((stage, derivatives), phase_columns)) in cascade
        .stages
        .iter()
        .zip(derivatives)
        .zip(phase_columns)
        .enumerate()
    {
        if let Some((liquid, vapor)) = derivatives {
            let block = |fractions: &[f64], phi: &[Vec<f64>], sign| {
                active
                    .iter()
                    .map(|&i| {
                        active[..m]
                            .iter()
                            .map(|&k| {
                                // ∂x/∂log(x_k/x_ref) = x_k(e_k - x).
                                sign * (f64::from(i == k) + fractions[k] * (phi[i][k] - 1.0))
                            })
                            .collect()
                    })
                    .collect()
            };
            out.push(EquilibriumBlock {
                first_row: row,
                phase_columns,
                values: [
                    block(&stage.x, &liquid.ln_fugacity, -1.0),
                    block(&stage.y, &vapor.ln_fugacity, 1.0),
                ],
            });
        }
        row += active.len();
        if j != 0 || ends.condenser != Some(Condenser::Total) {
            row += m;
        }
        if !is_duty_stage(j, cascade.len(), ends) {
            row += 1;
        }
    }
    out
}

fn is_duty_stage(j: usize, stage_count: usize, ends: ColumnEnds) -> bool {
    (j == 0 && ends.condenser.is_some()) || (j + 1 == stage_count && ends.reboiler)
}

pub(super) fn composition_blocks(
    ctx: &CalcContext<'_>,
    cascade: &StageCascade,
) -> CompositionBlocks {
    let package = ctx.package();
    cascade
        .stages
        .iter()
        .map(|stage| {
            let derivatives = |x, root| {
                package
                    .phase_composition_derivatives(x, stage.temperature_k, stage.pressure_pa, root)
                    .ok()
            };
            let liquid = derivatives(&stage.x, RootSelection::SmallestVolume)?;
            let vapor = derivatives(&stage.y, RootSelection::LargestVolume)?;
            Some((liquid, vapor))
        })
        .collect()
}

/// Stage properties from an evaluation of the same cascade and column ends,
/// optionally with fixed-T,p composition blocks for Jacobian assembly.
pub(super) struct PropertyBaseline<'a> {
    pub(super) cascade: &'a StageCascade,
    pub(super) properties: &'a [StageProperties],
    pub(super) composition: Option<&'a CompositionBlocks>,
}

fn linearized_properties(
    stage: &Stage,
    previous: &Stage,
    base: &StageProperties,
    liquid: &PhaseCompositionDerivatives,
    vapor: &PhaseCompositionDerivatives,
) -> StageProperties {
    let correction = |row: &[f64], from: &[f64], to: &[f64]| {
        row.iter()
            .zip(from.iter().zip(to))
            .map(|(d, (a, b))| d * (b - a))
            .sum::<f64>()
    };
    StageProperties {
        // The corresponding equilibrium rows are filled analytically.
        k: base.k.clone(),
        liquid_enthalpy_j_mol: base.liquid_enthalpy_j_mol
            + correction(&liquid.enthalpy, &previous.x, &stage.x),
        vapor_enthalpy_j_mol: base.vapor_enthalpy_j_mol
            + correction(&vapor.enthalpy, &previous.y, &stage.y),
    }
}

pub(super) fn properties(
    ctx: &CalcContext<'_>,
    cascade: &StageCascade,
    ends: ColumnEnds,
    [lo, hi]: [f64; 2],
    baseline: Option<PropertyBaseline<'_>>,
) -> Result<Vec<StageProperties>, String> {
    cascade.validate(ctx.component_count())?;
    cascade
        .stages
        .iter()
        .enumerate()
        .map(|(j, stage)| {
            let t = stage.temperature_k;
            let p = stage.pressure_pa;
            let total_condenser = j == 0 && ends.condenser == Some(Condenser::Total);
            if !(lo..=hi).contains(&t) {
                return Err(format!(
                    "stage {} temperature is outside {lo}..={hi} K",
                    j + 1
                ));
            }
            if stage.liquid_mol_s <= 0.0 || (!total_condenser && stage.vapor_mol_s <= 0.0) {
                return Err(format!(
                    "stage {} has no internal liquid or vapor flow",
                    j + 1
                ));
            }
            // A total condenser inherits x from the tray below. A flow
            // variable can change flows alone.
            if let Some(base) = &baseline {
                let previous = &base.cascade.stages[j];
                if t == previous.temperature_k && p == previous.pressure_pa {
                    if stage.x == previous.x && stage.y == previous.y {
                        return Ok(base.properties[j].clone());
                    }
                    // This is a Jacobian probe only. All accepted points and
                    // line-search trials use full properties and phase checks.
                    if let Some(blocks) = base.composition
                        && let Some((liquid, vapor)) = &blocks[j]
                    {
                        return Ok(linearized_properties(
                            stage,
                            previous,
                            &base.properties[j],
                            liquid,
                            vapor,
                        ));
                    }
                }
            }
            let liquid = ctx.homogeneous(&stage.x, t, p, RootSelection::SmallestVolume)?;
            let vapor = ctx.homogeneous(&stage.y, t, p, RootSelection::LargestVolume)?;
            if vapor.molar_volume <= MIN_VAPOR_LIQUID_VOLUME_RATIO * liquid.molar_volume {
                return Err(format!(
                    "stage {} lacks distinct liquid and vapor roots",
                    j + 1
                ));
            }
            Ok(StageProperties {
                k: liquid
                    .ln_fugacity_coefficients
                    .iter()
                    .zip(&vapor.ln_fugacity_coefficients)
                    .map(|(l, v)| (l - v).exp())
                    .collect(),
                liquid_enthalpy_j_mol: liquid.enthalpy,
                vapor_enthalpy_j_mol: vapor.enthalpy,
            })
        })
        .collect()
}

/// Stage MESH residuals: log equilibrium ratios, component balances scaled
/// as `scale` selects, and internal energy balances divided by the feed.
pub(super) fn residuals(
    cascade: &StageCascade,
    properties: &[StageProperties],
    ends: ColumnEnds,
    active: &[usize],
    flow: f64,
    scale: BalanceScale,
) -> Result<Vec<f64>, String> {
    let balances = cascade.residuals(properties)?;
    let mut out = Vec::new();
    for (j, ((stage, property), balance)) in cascade
        .stages
        .iter()
        .zip(properties)
        .zip(balances)
        .enumerate()
    {
        let total_condenser = j == 0 && ends.condenser == Some(Condenser::Total);
        let end_duty = is_duty_stage(j, cascade.len(), ends);
        out.extend(
            active
                .iter()
                .map(|&i| stage.y[i].ln() - stage.x[i].ln() - property.k[i].ln()),
        );
        // The total condenser inherits the incoming vapor's composition.
        if !total_condenser {
            let above = j.checked_sub(1).map(|k| &cascade.stages[k]);
            let below = cascade.stages.get(j + 1);
            out.extend(active[..active.len() - 1].iter().map(|&i| {
                if scale == BalanceScale::Feed {
                    return balance.component_mol_s[i] / flow;
                }
                // The terms of `StageCascade::residuals`, summed separately
                // so that a trace flow keeps its relative precision.
                let fed: f64 = cascade
                    .feeds
                    .iter()
                    .filter(|f| f.stage == j + 1)
                    .map(|f| f.molar_flow_mol_s * f.z[i])
                    .sum();
                let entering = above.map_or(0.0, |a| a.liquid_mol_s * a.x[i])
                    + below.map_or(0.0, |b| b.vapor_mol_s * b.y[i])
                    + fed;
                let leaving =
                    stage.liquid_out_mol_s() * stage.x[i] + stage.vapor_out_mol_s() * stage.y[i];
                component_balance(entering, leaving, flow)
            }));
        }
        if !end_duty {
            out.push(balance.energy_w / flow / ENTHALPY_SCALE);
        }
    }
    if out.iter().any(|value| !value.is_finite()) {
        return Err("column has a nonfinite MESH residual".into());
    }
    Ok(out)
}

fn tie_line_midpoint(stage: &Stage) -> Vec<f64> {
    stage
        .x
        .iter()
        .zip(&stage.y)
        .map(|(x, y)| 0.5 * (x + y))
        .collect()
}

/// Warning published when the package cannot test stage liquids for a
/// second liquid phase.
pub(super) const LIQUID_LIQUID_UNCHECKED: &str = "stage liquids were not tested for a second liquid phase: the selected property package does not support three-phase (VLLE/LLE) flash";

/// Stage-level liquid–liquid check of a converged cascade.
///
/// The MESH equations carry one liquid per stage, so a converged stage liquid
/// can be unstable against a split into two liquids. The midpoint of every
/// solved tie line is flashed with the package's three-phase (VLLE/LLE)
/// operation; any second liquid fails the column explicitly. A package without
/// the operation (the `FlowsheetPackage::vlle_tp` default
/// `UnsupportedCapability`) skips the check and returns the warning to
/// publish; every other VLLE failure, including a fourth phase, fails the
/// column.
pub(super) fn check_liquid_liquid(
    ctx: &CalcContext<'_>,
    cascade: &StageCascade,
) -> Result<Vec<String>, String> {
    for (j, stage) in cascade.stages.iter().enumerate() {
        let midpoint = tie_line_midpoint(stage);
        let flashed = match ctx
            .package()
            .vlle_tp(&midpoint, stage.temperature_k, stage.pressure_pa)
        {
            Ok(flashed) => flashed,
            // The package lacks the operation altogether. Other unsupported
            // results (a fourth phase) are failures of the check below.
            Err(CalculationError::UnsupportedCapability(message))
                if message.contains("not supported by the selected property package") =>
            {
                return Ok(vec![LIQUID_LIQUID_UNCHECKED.into()]);
            }
            Err(e) => return Err(format!("stage {} liquid–liquid check: {e}", j + 1)),
        };
        if flashed
            .roles
            .iter()
            .any(|role| matches!(role, PhaseRole::LightLiquid | PhaseRole::HeavyLiquid))
        {
            return Err(format!(
                "stage {} liquid splits into two liquids; use the three-phase column",
                j + 1
            ));
        }
    }
    Ok(Vec::new())
}

pub(super) fn verify_phases(ctx: &CalcContext<'_>, cascade: &StageCascade) -> Result<(), String> {
    for (j, stage) in cascade.stages.iter().enumerate() {
        // The midpoint of each tie line must independently flash to both
        // solved phases. Forced phase roots alone do not certify VLE.
        let midpoint = tie_line_midpoint(stage);
        let flashed = ctx
            .tp(&midpoint, stage.temperature_k, stage.pressure_pa)
            .map_err(|e| format!("stage {} phase check: {e}", j + 1))?;
        let matches = |phase: &EquilibriumPhase, expected: &[f64]| {
            (phase.phase_fraction - 0.5).abs() <= 2e-5
                && phase
                    .composition
                    .iter()
                    .zip(expected)
                    .all(|(actual, given)| (actual - given).abs() <= 2e-6)
        };
        if !matches!(flashed.phases.as_slice(), [v, l]
            if v.phase == Phase::Vapor && l.phase == Phase::Liquid
                && matches(v, &stage.y) && matches(l, &stage.x))
        {
            return Err(format!(
                "stage {} did not reproduce a stable vapor–liquid split",
                j + 1
            ));
        }
    }
    Ok(())
}

pub(super) fn product(
    ctx: &CalcContext<'_>,
    stage: &Stage,
    flow: f64,
    phase: Phase,
) -> Result<MaterialStream, String> {
    let (composition, root) = match phase {
        Phase::Liquid => (&stage.x, RootSelection::SmallestVolume),
        Phase::Vapor => (&stage.y, RootSelection::LargestVolume),
        _ => unreachable!("column product must be liquid or vapor"),
    };
    let state = ctx.homogeneous(composition, stage.temperature_k, stage.pressure_pa, root)?;
    Ok(MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: flow,
        state: Some(EquilibriumState {
            temperature_k: stage.temperature_k,
            pressure_pa: stage.pressure_pa,
            mole_fractions: composition.clone(),
            phases: vec![EquilibriumPhase {
                phase,
                phase_fraction: 1.0,
                composition: composition.clone(),
                state,
            }],
            iterations: 0,
            convergence: Convergence {
                max_ln_fugacity_residual: 0.0,
                max_component_balance_residual: None,
                scaled_energy_residual: None,
                scaled_entropy_residual: None,
            },
            diagnostics: Vec::new(),
        }),
    })
}

fn norm(values: &[f64]) -> f64 {
    values.iter().map(|x| x.abs()).fold(0.0, f64::max)
}

/// Finite-difference Jacobian of `residual` at `variables`, where it is `r`.
/// Forward differences, or central differences when `central`; a side whose
/// evaluation fails is replaced by the other one.
fn jacobian(
    variables: &[f64],
    r: &[f64],
    residual: &impl Fn(&[f64]) -> Result<Vec<f64>, String>,
    central: bool,
) -> Result<Vec<Vec<f64>>, String> {
    thermo_types::performance::Work::ColumnJacobianBuild.record();
    let n = variables.len();
    let mut jacobian = vec![vec![0.0; n]; n];
    let mut trial = variables.to_vec();
    let mut evaluate = |k: usize, value: f64| {
        trial[k] = value;
        let shifted = residual(&trial);
        trial[k] = variables[k];
        shifted.map(|shifted| (value, shifted))
    };
    for (k, &value) in variables.iter().enumerate() {
        let h = 1e-6 * value.abs().max(1.0);
        let upper = evaluate(k, value + h);
        let lower = if central || upper.is_err() {
            Some(evaluate(k, value - h))
        } else {
            None
        };
        let base = || (value, r.to_vec());
        let ((high, r_high), (low, r_low)) = match (upper, lower) {
            (Ok(upper), Some(Ok(lower))) => (upper, lower),
            (Ok(upper), _) => (upper, base()),
            (Err(_), Some(Ok(lower))) => (base(), lower),
            (Err(e), None) | (Err(_), Some(Err(e))) => {
                return Err(format!("column Jacobian: {e}"));
            }
        };
        let delta = high - low;
        for (row, (new, old)) in jacobian.iter_mut().zip(r_high.iter().zip(&r_low)) {
            row[k] = (new - old) / delta;
        }
    }
    Ok(jacobian)
}

/// Equilibrating rows in the refined solve makes the pivot floor relative
/// to each equation rather than to the largest entry in the matrix.
struct MeshFactor {
    lu: DenseFactor,
    scales: Vec<f64>,
}

impl MeshFactor {
    fn new(mut jacobian: Vec<Vec<f64>>, equilibrate: bool) -> Option<Self> {
        let mut scales = Vec::new();
        if equilibrate {
            for row in &mut jacobian {
                let scale = row.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
                if !(scale.is_finite() && scale > 0.0) {
                    return None;
                }
                row.iter_mut().for_each(|v| *v /= scale);
                scales.push(scale);
            }
        }
        let lu = DenseFactor::new(jacobian)?;
        Some(Self { lu, scales })
    }

    fn step(&self, residual: &[f64]) -> Option<Vec<f64>> {
        let mut rhs: Vec<f64> = residual.iter().map(|r| -r).collect();
        for (r, scale) in rhs.iter_mut().zip(&self.scales) {
            *r /= scale;
        }
        self.lu.solve(rhs)
    }
}

type Evaluation<E> = (E, Vec<f64>);
pub(super) type ProbeBaseline<'a, E, D> = Option<(&'a E, Option<&'a D>)>;
type Accepted<E> = (Vec<f64>, Evaluation<E>);

/// Backtracking line search along the Newton step.
fn line_search<E>(
    variables: &[f64],
    step: &[f64],
    error: f64,
    trials: i32,
    evaluate: impl Fn(&[f64]) -> Result<Evaluation<E>, String>,
) -> Option<Accepted<E>> {
    (0..trials).find_map(|backtrack| {
        let scale = 0.5_f64.powi(backtrack);
        let trial: Vec<f64> = variables
            .iter()
            .zip(step)
            .map(|(value, delta)| value + scale * delta)
            .collect();
        evaluate(&trial)
            .ok()
            .filter(|(_, rt)| norm(rt) < error)
            .map(|next| (trial, next))
    })
}

/// A Newton iteration that stopped short of the tolerance.
struct Stopped {
    message: String,
    /// The last accepted iterate, its max-norm residual and iteration count.
    variables: Vec<f64>,
    error: f64,
    iterations: usize,
}

/// Damped Newton iteration from `variables`, where the residual is `r`, to
/// [`RESIDUAL_TOLERANCE`] in the max norm. Rebuilds use forward differences.
/// On a singular matrix or a step that cannot reduce the residual, retry
/// with central differences and equilibrated rows before stopping (#276).
/// `label` names the residual in messages.
fn newton<E, D>(
    mut variables: Vec<f64>,
    mut evaluation: Evaluation<E>,
    evaluate: &impl Fn(&[f64], ProbeBaseline<'_, E, D>) -> Result<Evaluation<E>, String>,
    composition: &impl Fn(&E) -> Option<CompositionJacobian<D>>,
    label: &str,
) -> Result<(Vec<f64>, usize), Box<Stopped>> {
    let stop = |message: String, variables: Vec<f64>, error: f64, iterations: usize| {
        Box::new(Stopped {
            message,
            variables,
            error,
            iterations,
        })
    };
    let mut reuse = NewtonReuse::new();
    for iteration in 0..=MAX_ITERATIONS {
        let (baseline, r) = &evaluation;
        let error = norm(r);
        if error <= RESIDUAL_TOLERANCE {
            return Ok((variables, iteration));
        }
        if iteration == MAX_ITERATIONS {
            break;
        }
        thermo_types::performance::Work::ColumnNewtonIteration.record();
        let probe = |values: &[f64], blocks: Option<&D>| {
            let cached = evaluate(values, Some((baseline, blocks))).map(|(_, r)| r);
            #[cfg(debug_assertions)]
            if blocks.is_none() {
                // Check the cache with the same perturbation and balance scale.
                // The absorber, column specification and petroleum side-section
                // reference tests exercise this path.
                let fresh = thermo_types::performance::without_work(|| {
                    evaluate(values, None).map(|(_, r)| r)
                });
                match (&cached, &fresh) {
                    (Ok(cached), Ok(fresh)) => {
                        assert_eq!(cached.len(), fresh.len(), "MESH probe row count ({label})");
                        for (row, (cached, fresh)) in cached.iter().zip(fresh).enumerate() {
                            assert_eq!(
                                cached.to_bits(),
                                fresh.to_bits(),
                                "cached MESH probe differs at row {row} ({label}, iteration {iteration}): {cached:?} vs {fresh:?}"
                            );
                        }
                    }
                    _ => assert_eq!(
                        cached.as_ref().err(),
                        fresh.as_ref().err(),
                        "cached MESH probe error differs ({label}, iteration {iteration})"
                    ),
                }
            }
            cached
        };
        let search = |factor: &MeshFactor, limit, trials| {
            let step = factor.step(r)?;
            line_search(&variables, &step, limit, trials, |values| {
                evaluate(values, None)
            })
        };
        let next = reuse.try_step(
            |factor| search(factor, 0.5 * error, 1),
            || {
                let mut failure = String::new();
                let blocks = composition(baseline);
                let analytic = blocks.as_ref().map(|blocks| (Some(blocks), false));
                for (blocks, refined) in analytic.into_iter().chain([(None, false), (None, true)]) {
                    let probe = |values: &[f64]| probe(values, blocks.map(|data| &data.properties));
                    let mut jacobian = match jacobian(&variables, r, &probe, refined) {
                        Ok(jacobian) => jacobian,
                        Err(_) if blocks.is_some() => continue,
                        Err(error) => return Err(error),
                    };
                    if let Some(blocks) = blocks {
                        for block in &blocks.equilibrium {
                            block.insert(&mut jacobian);
                        }
                    }
                    let Some(factor) = MeshFactor::new(jacobian, refined) else {
                        failure = "column MESH Jacobian is singular".into();
                        continue;
                    };
                    let Some(step) = factor.step(r) else {
                        failure = "column MESH Jacobian is singular".into();
                        continue;
                    };
                    if let Some(next) = line_search(&variables, &step, error, 24, |values| {
                        evaluate(values, None)
                    }) {
                        return Ok((factor, next));
                    }
                    failure = format!("column MESH line search stalled ({label} {error:.3e})");
                }
                Err(failure)
            },
        );
        let (trial, next) = match next {
            Ok(next) => next,
            Err(e) => return Err(stop(e, variables, error, iteration)),
        };
        reuse.update(error, norm(&next.1));
        variables = trial;
        evaluation = next;
    }
    let error = norm(&evaluation.1);
    Err(stop(
        format!(
            "column MESH did not converge in {MAX_ITERATIONS} iterations ({label} {error:.3e})"
        ),
        variables,
        error,
        MAX_ITERATIONS,
    ))
}

/// Newton solve of the MESH residuals in two phases (#276).
/// The accepted evaluation supplies thermodynamic properties to every
/// finite-difference probe at that iterate.
///
/// The first phase solves with [`BalanceScale::Feed`] component balances,
/// where trace components are negligible in the merit function and the
/// major components converge first. The second phase continues from its
/// solution with [`BalanceScale::Component`] balances until every component,
/// trace components included, closes its own balance; this is the
/// convergence criterion of the column. A first phase that stops short of its
/// tolerance (a stalled line search, a singular Jacobian) at a residual below
/// [`FINISH_START`] hands its iterate to the second phase, since the
/// feed-scaled merit cannot resolve trace rows there. The iteration count is
/// the total of both phases.
pub(super) fn solve<E, D>(
    variables: Vec<f64>,
    evaluate: impl Fn(&[f64], ProbeBaseline<'_, E, D>) -> Result<E, String>,
    composition: impl Fn(&E) -> Option<CompositionJacobian<D>>,
    residual: impl Fn(&E, BalanceScale) -> Result<Vec<f64>, String>,
) -> Result<(Vec<f64>, usize), String> {
    let at_scale = |values: &[f64], baseline: ProbeBaseline<'_, E, D>, scale| {
        let state = evaluate(values, baseline)?;
        let r = residual(&state, scale)?;
        Ok((state, r))
    };
    let feed = |values: &[f64], baseline: ProbeBaseline<'_, E, D>| {
        at_scale(values, baseline, BalanceScale::Feed)
    };
    let initial = feed(&variables, None).map_err(|e| format!("column initialization: {e}"))?;
    let (start, first) = match newton(variables, initial, &feed, &composition, "scaled residual") {
        Ok(solved) => solved,
        Err(stopped) if stopped.error <= FINISH_START => (stopped.variables, stopped.iterations),
        Err(stopped) => return Err(stopped.message),
    };
    let component = |values: &[f64], baseline: ProbeBaseline<'_, E, D>| {
        at_scale(values, baseline, BalanceScale::Component)
    };
    let initial = component(&start, None)?;
    newton(
        start,
        initial,
        &component,
        &composition,
        "component-scaled residual",
    )
    .map(|(solved, second)| (solved, first + second))
    .map_err(|stopped| stopped.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn rejected_composition_step_retries_the_unmodified_probes() {
        let fd_probes = Cell::new(0);
        let analytic_probes = Cell::new(0);
        let (solution, _) = solve(
            vec![0.0],
            |values, baseline: ProbeBaseline<'_, f64, ()>| {
                Ok(match baseline {
                    Some((base, Some(()))) => {
                        analytic_probes.set(analytic_probes.get() + 1);
                        2.0 * base - values[0]
                    }
                    Some((_, None)) => {
                        fd_probes.set(fd_probes.get() + 1);
                        values[0]
                    }
                    None => values[0],
                })
            },
            |_| {
                Some(CompositionJacobian {
                    properties: (),
                    equilibrium: Vec::new(),
                })
            },
            |value, _| Ok(vec![value - 1.0]),
        )
        .unwrap();
        assert!(analytic_probes.get() > 0);
        assert!(fd_probes.get() > 0);
        assert!((solution[0] - 1.0).abs() <= RESIDUAL_TOLERANCE);
    }
}
