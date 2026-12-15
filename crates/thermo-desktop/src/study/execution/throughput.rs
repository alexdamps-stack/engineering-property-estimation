//! Independent throughput sweeps. Only scalar study observations are reused.
//! A scaled row never becomes a project result or a continuation seed.
use super::*;
use flowsheet_core::{
    EnergySourceDuty, ExchangerSpec, ReactionExtent, RecycleOptions,
    units::simple_logical::SimpleLogicalSpec,
};
use std::sync::OnceLock;

#[cfg(test)]
mod tests;

// A single positive multiplier commutes with every admitted operation,
// including closed loops. Every external material source must participate.
pub(super) fn candidate(m: &Manifest) -> bool {
    m.mode.is_independent()
        && matches!(m.baseline, Baseline::Flowsheet { .. })
        && m.rows.len() > 1
        && m.inputs
            .iter()
            .all(|b| matches!(b.key, Input::Unit(_, Field::MolarFlow)))
        && m.outputs.iter().all(|b| degree(&b.key).is_some())
}

fn degree(output: &Output) -> Option<u8> {
    match output {
        Output::StreamFlow(_) | Output::Duty(_) | Output::ReactionExtent(..) => Some(1),
        Output::StreamTemperature(_) | Output::StreamPressure(_) | Output::StreamFraction(..) => {
            Some(0)
        }
        // A solver residual describes an actual iteration history.
        _ => None,
    }
}

fn homogeneous(spec: &UnitSpec) -> bool {
    match spec {
        UnitSpec::Feed { .. }
        | UnitSpec::Product
        | UnitSpec::Mixer { .. }
        | UnitSpec::Splitter { .. }
        | UnitSpec::EnergySink
        | UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        }
        | UnitSpec::Valve { .. }
        | UnitSpec::Pressurize { .. }
        | UnitSpec::Expand { sizing: None, .. }
        | UnitSpec::SimpleLogical(
            SimpleLogicalSpec::ComponentSplitter(_) | SimpleLogicalSpec::RecycleBlock(_),
        )
        | UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(_),
            ..
        }
        | UnitSpec::Separator {
            thermal: SeparatorThermal::Adiabatic | SeparatorThermal::OutletTemperature(_),
            sizing: None,
            ..
        } => true,
        UnitSpec::HeatExchanger {
            thermal,
            sizing: None,
            ..
        } => !matches!(thermal, ExchangerSpec::Duty(_)),
        UnitSpec::ConversionReactor {
            thermal: SeparatorThermal::Adiabatic | SeparatorThermal::OutletTemperature(_),
            extents,
            sizing: None,
            ..
        } => {
            !extents.is_empty()
                && extents
                    .values()
                    .all(|e| matches!(e, ReactionExtent::Conversion { .. }))
        }
        _ => false,
    }
}

pub(super) fn baseline(m: &Manifest, p: &Project) -> Option<Vec<f64>> {
    if !candidate(m) || !p.control_valve_sizing.is_empty() || p.inventory_control.is_some() {
        return None;
    }
    let mut feeds = 0;
    for u in p.flowsheet.units() {
        if !homogeneous(&u.spec) {
            return None;
        }
        if matches!(u.spec, UnitSpec::Feed { .. }) {
            feeds += 1;
        }
    }
    if feeds != m.inputs.len() {
        return None;
    }
    // Manifest validation excludes duplicate bindings. Read blanks from the
    // pinned project itself, before the anchor row changes its feed values.
    m.inputs
        .iter()
        .map(|b| input_value(&p.flowsheet, b.key))
        .collect()
}

#[derive(Serialize, Deserialize)]
pub(super) struct Range {
    baseline: Vec<f64>,
    min: f64,
    max: f64,
}

// With a denominator max(scale, 1), a relative residual after scaling
// by k can grow by at most max(1,k). Keep roundoff headroom at the limit.
pub(super) fn qualify(project: &Project, result: &ResultSet, baseline: Vec<f64>) -> Option<Range> {
    let mut range = Range {
        baseline,
        min: f64::MIN_POSITIVE,
        max: f64::MAX,
    };
    let mut residual_limit = f64::MAX;
    let mut bound = |residual: f64, tolerance: f64| -> Option<()> {
        if !residual.is_finite() || residual.abs() >= tolerance {
            return None;
        }
        residual_limit = residual_limit.min(tolerance / (residual.abs() + 64.0 * f64::EPSILON));
        Some(())
    };
    if let Some(r) = &result.recycle {
        bound(r.max_scaled_residual, RecycleOptions::default().tolerance)?;
    }
    let mut magnitude = |x: f64| -> Option<()> {
        if x == 0.0 {
            return Some(());
        }
        if !x.is_normal() {
            return None;
        }
        range.min = range.min.max(f64::MIN_POSITIVE / x.abs());
        range.max = range.max.min(f64::MAX / x.abs());
        Some(())
    };
    for edge in project.flowsheet.material_streams() {
        let s = result.streams.get(&edge.id)?;
        magnitude(s.molar_flow_mol_s)?;
        magnitude(s.mass_flow_kg_s)?;
        magnitude(s.enthalpy_flow_w.unwrap_or_default())?;
    }
    for u in project.flowsheet.units() {
        let r = result.units.get(&u.id)?;
        if let Some(error) = r.max_scaled_component_residual
            && (!error.is_finite() || error.abs() >= 1e-8)
        {
            return None;
        }
        if let Some(error) = r.scaled_energy_residual {
            bound(error, 1e-9)?;
        }
        magnitude(r.duty_w)?;
        if let Some(q) = r.transferred_duty_w {
            magnitude(q)?;
        }
        if let Some(reaction) = &r.reaction {
            for &n in reaction
                .extents_mol_s
                .iter()
                .chain(&reaction.generation_mol_s)
            {
                magnitude(n)?;
            }
            magnitude(reaction.standard_reaction_enthalpy_w)?;
        }
    }
    range.max = range.max.min(residual_limit);
    Some(range)
}

struct Anchor {
    point: Point,
    range: Range,
}

impl Anchor {
    fn scaled(&self, manifest: &Manifest, index: usize, start: Instant) -> Option<Point> {
        let source = &self.point;
        let row = manifest.rows.get(index)?;
        if self.range.baseline.len() != row.len() || !source.matches_plan(manifest, 0) {
            return None;
        }
        let applied: Vec<_> = row
            .iter()
            .zip(&self.range.baseline)
            .map(|(value, default)| value.unwrap_or(*default))
            .collect();
        let k = applied.first()? / source.applied.first()?;
        if !k.is_normal() || k < self.range.min || k > self.range.max {
            return None;
        }
        for (&before, &after) in source.applied.iter().zip(&applied) {
            if !before.is_normal()
                || !after.is_normal()
                || before <= 0.0
                || after <= 0.0
                || (after / before - k).abs() > 4.0 * f64::EPSILON * k
            {
                return None;
            }
        }
        let outputs = manifest
            .outputs
            .iter()
            .zip(&source.outputs)
            .map(|(binding, value)| {
                let x = (*value)?;
                let y = if degree(&binding.key)? == 1 { x * k } else { x };
                (y.is_finite() && (x == 0.0 || y.is_normal())).then_some(Some(y))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut detail = format!("Analytical throughput scaling from point 1 (×{k}).");
        let warnings = &source.attempts.last()?.detail;
        if !warnings.is_empty() {
            detail.push('\n');
            detail.push_str(warnings);
        }
        Some(point(Status::Solved, detail, applied, outputs, start))
    }
}

pub(super) fn run(
    dir: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
    notify: &dyn Fn(Event),
    worker: &(impl Fn(usize, usize) -> Result<Evaluation, String> + Sync + std::panic::RefUnwindSafe),
) -> Result<RunSummary, String> {
    let plan = IndependentPlan::read(dir)?.ok_or("The independent study plan pin is missing.")?;
    let anchor = OnceLock::<Anchor>::new();
    schedule(dir, manifest, cancel, notify, &|index, attempt| {
        let start = Instant::now();
        if index > 0
            && let Some(base) = anchor.get()
            && let Some(mut scaled) = base.scaled(manifest, index, start)
        {
            plan.verify(dir, manifest, plan.manifest)?;
            scaled.attempts[0].elapsed_ms =
                start.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
            return Ok(scaled);
        }
        let evaluation = worker(index, attempt)?;
        if index == 0
            && evaluation.point.status() == Status::Solved
            && let Some(range) = evaluation.throughput
        {
            let _ = anchor.set(Anchor {
                point: evaluation.point.clone(),
                range,
            });
        }
        Ok(evaluation.point)
    })
}
