//! Material-only predictions. The first empty-tear pass supplies the constant
//! term and the temperature/pressure checkpoints for a full verification pass.
use super::*;
use crate::reaction::Chemistry;
use crate::units::SimpleLogicalSpec;
use crate::{MixerPressure, ReactionExtent, ResolvedReactions};
use thermo_types::Phase;

mod simultaneous;

type Tears = BTreeMap<StreamId, MaterialStream>;

enum Destination {
    SeparatorInlet,
    Tear,
}

fn split(fraction: f64, port: usize) -> Option<f64> {
    match port {
        1 => Some(fraction),
        2 => Some(1.0 - fraction),
        _ => None,
    }
}

fn composition(rates: &[f64]) -> Option<(f64, Vec<f64>)> {
    let flow: f64 = rates.iter().sum();
    if !flow.is_finite() || flow <= 0.0 || rates.iter().any(|&r| r < 0.0) {
        return None;
    }
    Some((flow, rates.iter().map(|r| r / flow).collect()))
}

// Each operation transports a perturbation in component flow. A fixed
// conversion can have negative cross derivatives, even at a physical state.
enum Transfer {
    Mix(StreamId, StreamId),
    Scale(StreamId, Vec<f64>),
    Convert(StreamId, Vec<(usize, Vec<f64>)>),
    Pass(StreamId),
    Vapor(StreamId, f64, f64),
}

struct Plan<'a> {
    package: &'a dyn FlowsheetPackage,
    ids: &'a BTreeSet<StreamId>,
    first: &'a Calculation,
    steps: Vec<(StreamId, Transfer)>,
    count: usize,
    selective: bool,
}

pub(super) struct RecycleRun<'a> {
    pub(super) flowsheet: &'a Flowsheet,
    pub(super) regions: &'a PackageRegions<'a>,
    pub(super) order: &'a [UnitId],
    pub(super) components: usize,
    pub(super) total: usize,
}

impl RecycleRun<'_> {
    fn plan<'a>(
        &'a self,
        ids: &'a BTreeSet<StreamId>,
        invariant: &BTreeSet<UnitId>,
        first: &'a Calculation,
    ) -> Option<Plan<'a>> {
        let fs = self.flowsheet;
        if ids.len().checked_mul(self.components)? > 96
            || self.components == 0
            || !self.regions.library.is_empty()
            || !fs.link_plan().edges.is_empty()
            || fs.outer_units().next().is_some()
            || first.streams.values().any(|s| !s.particles.is_empty())
        {
            return None;
        }
        let package = self.regions.project;
        let mut needed = ids.clone();
        let mut steps = Vec::new();
        let mut knockout = false;
        // Walk only ancestors of tear producers, ignoring unrelated products.
        let mut outputs = BTreeMap::<UnitId, Vec<&Stream>>::new();
        for edge in fs.material_streams() {
            outputs.entry(edge.from.unit).or_default().push(edge);
        }
        for &unit in self.order.iter().rev() {
            if invariant.contains(&unit) {
                continue;
            }
            for edge in outputs.get(&unit).into_iter().flatten() {
                if !needed.contains(&edge.id) {
                    continue;
                }
                let mut input = |port| {
                    let id = fs.stream_at(PortRef::new(unit, port))?.id;
                    needed.insert(id);
                    Some(id)
                };
                let inlet = input(0)?;
                let spec = &fs.unit(unit)?.spec;
                let op = match spec {
                    UnitSpec::Mixer {
                        outlet_pressure:
                            MixerPressure::LowestInlet | MixerPressure::Specified(Some(_)),
                    } => Transfer::Mix(inlet, input(1)?),
                    UnitSpec::HeatExchange {
                        thermal: ThermalSpec::OutletTemperature(Some(_)),
                        pressure_drop_pa: 0.0,
                    } => Transfer::Pass(inlet),
                    UnitSpec::Splitter {
                        fraction_to_first: Some(f),
                    } => Transfer::Scale(inlet, vec![split(*f, edge.from.port)?; self.components]),
                    UnitSpec::SimpleLogical(SimpleLogicalSpec::RecycleBlock(_)) => {
                        Transfer::Pass(inlet)
                    }
                    UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(spec)) => {
                        let fractions = package
                            .component_ids()
                            .iter()
                            .map(|&id| split(*spec.overhead_recovery.get(id)?, edge.from.port))
                            .collect::<Option<Vec<_>>>()?;
                        Transfer::Scale(inlet, fractions)
                    }
                    UnitSpec::ConversionReactor {
                        pressure_drop_pa: 0.0,
                        thermal: SeparatorThermal::OutletTemperature(Some(_)),
                        ..
                    } => {
                        let chemistry = Chemistry::of(package).ok()?;
                        let ResolvedReactions::Conversion(reactions) =
                            fs.reactions().resolve(spec).ok()?
                        else {
                            return None;
                        };
                        let mut changes = Vec::new();
                        for (index, reaction) in reactions.iter().enumerate() {
                            // Fixed extents contribute only to the constant term,
                            // already evaluated by the first empty-tear pass.
                            if matches!(reaction.extent, ReactionExtent::MolarExtent(Some(_))) {
                                continue;
                            }
                            let ReactionExtent::Conversion {
                                key: Some(key),
                                fraction: Some(x),
                            } = &reaction.extent
                            else {
                                return None;
                            };
                            let key = chemistry.index(key).ok()?;
                            let mut nu = chemistry
                                .stoichiometry(index + 1, &reaction.coefficients)
                                .ok()?;
                            if nu[key] >= 0.0 {
                                return None;
                            }
                            let factor = x / -nu[key];
                            for value in &mut nu {
                                *value *= factor;
                            }
                            changes.push((key, nu));
                        }
                        if changes.is_empty() {
                            Transfer::Pass(inlet)
                        } else {
                            Transfer::Convert(inlet, changes)
                        }
                    }
                    UnitSpec::Separator {
                        thermal: SeparatorThermal::Adiabatic,
                        pressure_drop_pa: 0.0,
                        ..
                    } if ids.len() == 1 && edge.from.port == 1 && !knockout => {
                        let upstream = fs.unit(fs.stream(inlet)?.from.unit)?;
                        if !matches!(
                            upstream.spec,
                            UnitSpec::HeatExchange {
                                thermal: ThermalSpec::OutletTemperature(Some(_)),
                                pressure_drop_pa: 0.0
                            }
                        ) {
                            return None;
                        }
                        let state = first.streams.get(&inlet)?.state.as_ref()?;
                        if !two_phase(state) {
                            return None;
                        }
                        knockout = true;
                        Transfer::Vapor(inlet, state.temperature_k, state.pressure_pa)
                    }
                    _ => return None,
                };
                steps.push((edge.id, op));
            }
        }
        steps.reverse();
        // A selective split changes the vapor composition and needs its own
        // phase reconstruction. Only allow a contiguous chain of splitters.
        let mut selective = false;
        if knockout {
            let mut last = None;
            for (out, operation) in &steps {
                if let Some(id) = last {
                    let Transfer::Scale(source, fractions) = operation else {
                        return None;
                    };
                    selective |= fractions.iter().any(|f| *f != fractions[0]);
                    if *source != id {
                        return None;
                    }
                }
                if last.is_some() || matches!(operation, Transfer::Vapor(..)) {
                    last = Some(*out);
                }
            }
            if last.as_ref() != ids.first() {
                return None;
            }
        }
        Some(Plan {
            package,
            ids,
            first,
            steps,
            count: self.components,
            selective,
        })
    }

    pub(super) fn reduced_seed(
        &self,
        ids: &BTreeSet<StreamId>,
        invariant: &BTreeSet<UnitId>,
        first: &Calculation,
        tolerance: f64,
        progress: &mut (impl FnMut(SolveProgress) -> ControlFlow<()> + ?Sized),
        separator_attempt: &mut Option<crate::SeparatorPrediction>,
    ) -> Result<Option<Tears>, SolveError> {
        let Some(plan) = self.plan(ids, invariant, first) else {
            return Ok(None);
        };
        let Some(edge) = ids.first().and_then(|id| self.flowsheet.stream(*id)) else {
            return Ok(None);
        };
        let mut check = || {
            if progress(SolveProgress {
                iteration: 2,
                completed: 0,
                total: self.total,
                unit: edge.to.unit,
            })
            .is_break()
            {
                return Err(SolveError::cancelled());
            }
            Ok(())
        };
        check()?;
        if plan
            .steps
            .iter()
            .any(|(_, op)| matches!(op, Transfer::Vapor(..)))
        {
            plan.reduced_flash(tolerance, &mut check, separator_attempt)
        } else {
            Ok(plan.linear().and_then(|rates| plan.reconstruct(&rates)))
        }
    }
}

fn two_phase(state: &property_packages::EquilibriumState) -> bool {
    state.phases.len() == 2
        && [Phase::Vapor, Phase::Liquid].iter().all(|label| {
            state
                .phases
                .iter()
                .any(|p| p.phase == *label && p.phase_fraction > 1e-8)
        })
}

// Depth-one Anderson mixing on component flow residuals. After two ordinary
// maps x -> y -> z, minimize ||(z-y) + beta * ((z-y)-(y-x))|| in scaled
// coordinates. Mix the images, not the residuals, to get the trial flow.
fn extrapolate(x: &[f64], y: &[f64], z: &[f64]) -> Option<Vec<f64>> {
    let mut dot = 0.0;
    let mut square = 0.0;
    for ((&a, &b), &c) in x.iter().zip(y).zip(z) {
        let scale = c.max(1.0);
        let r = (c - b) / scale;
        let diff = r - (b - a) / scale;
        dot += r * diff;
        square += diff * diff;
    }
    let beta = -dot / square;
    // Reject singular history and limit extrapolation for nearly parallel steps.
    if !(-0.5..=4.0).contains(&beta) || beta.abs() < 1e-4 {
        return None;
    }
    y.iter()
        .zip(z)
        .map(|(&b, &c)| {
            let trial = c + beta * (c - b);
            (trial.is_finite() && trial >= 0.0).then_some(trial)
        })
        .collect()
}

impl Plan<'_> {
    fn initial(&self) -> Vec<f64> {
        self.ids
            .iter()
            .flat_map(|id| self.first.streams[id].component_flows_mol_s(self.count))
            .collect()
    }

    fn feed_delta(&self, input: &[f64]) -> Option<Vec<f64>> {
        Some(self.propagate(input, Destination::SeparatorInlet)?.0)
    }

    // For linear operations propagate only the change from the first pass.
    // At a knockout either stop at its inlet or use the package's TP split.
    fn propagate(
        &self,
        input: &[f64],
        destination: Destination,
    ) -> Option<(Vec<f64>, Option<MaterialStream>)> {
        let mut vapor_out: Option<MaterialStream> = None;
        let initial: BTreeMap<_, _> = self
            .ids
            .iter()
            .copied()
            .zip(input.chunks_exact(self.count).map(<[f64]>::to_vec))
            .collect();
        let mut changes = BTreeMap::<StreamId, Vec<f64>>::new();
        let zero = vec![0.0; self.count];
        for (out, operation) in &self.steps {
            let read = |id| initial.get(id).or_else(|| changes.get(id)).unwrap_or(&zero);
            let rates = match operation {
                Transfer::Mix(a, b) => read(a).iter().zip(read(b)).map(|(a, b)| a + b).collect(),
                Transfer::Pass(id) => read(id).clone(),
                Transfer::Scale(id, fractions) => {
                    if let Some(stream) = &mut vapor_out
                        && !self.selective
                    {
                        stream.molar_flow_mol_s *= fractions[0];
                    }
                    read(id).iter().zip(fractions).map(|(r, f)| r * f).collect()
                }
                Transfer::Convert(id, reactions) => {
                    let mut rates = read(id).clone();
                    for (key, nu) in reactions {
                        let amount = rates[*key];
                        for (r, coefficient) in rates.iter_mut().zip(nu) {
                            *r += coefficient * amount;
                        }
                    }
                    rates
                }
                Transfer::Vapor(id, t, p) => {
                    if matches!(destination, Destination::SeparatorInlet) {
                        return Some((read(id).clone(), None));
                    }
                    let mut rates = self.first.streams[id].component_flows_mol_s(self.count);
                    for (rate, delta) in rates.iter_mut().zip(read(id)) {
                        *rate += delta;
                    }
                    let (flow, z) = composition(&rates)?;
                    let flash = self.package.tp(&z, *t, *p).ok()?;
                    if !two_phase(&flash) {
                        return None;
                    }
                    // Keep the saturated vapor root exactly as the full separator
                    // does. Reflashing the vapor alone can change the phase count.
                    let index = flash.phases.iter().position(|p| p.phase == Phase::Vapor)?;
                    let stream = crate::engine::phase_outlet(flow, &flash, index);
                    let vapor = stream.component_flows_mol_s(self.count);
                    vapor_out = Some(stream);
                    let original = self.first.streams[out].component_flows_mol_s(self.count);
                    vapor.iter().zip(original).map(|(y, old)| y - old).collect()
                }
            };
            changes.insert(*out, rates);
        }
        if matches!(destination, Destination::SeparatorInlet) {
            return None;
        }
        Some((
            self.ids
                .iter()
                .flat_map(|id| changes[id].iter().copied())
                .collect(),
            vapor_out,
        ))
    }

    fn linear(&self) -> Option<Vec<f64>> {
        let b = self.initial();
        // With no conversion coupling the components, all off-component
        // derivatives vanish. One perturbation per tear recovers every
        // component's column at once, even through splits and recombination.
        if !self
            .steps
            .iter()
            .any(|(_, op)| matches!(op, Transfer::Convert(..)))
        {
            let tears = self.ids.len();
            if tears == 1 {
                let (gain, _) = self.propagate(&vec![1.0; self.count], Destination::Tear)?;
                return b
                    .iter()
                    .zip(gain)
                    .map(|(base, a)| (a < 1.0 - 1e-10).then(|| base / (1.0 - a)))
                    .collect();
            }
            let mut systems = vec![vec![vec![0.0; tears]; tears]; self.count];
            let mut basis = vec![0.0; b.len()];
            for start in (0..b.len()).step_by(self.count) {
                let column = start / self.count;
                let block = start..start + self.count;
                basis[block.clone()].fill(1.0);
                let (change, _) = self.propagate(&basis, Destination::Tear)?;
                for (i, value) in change.into_iter().enumerate() {
                    systems[i % self.count][i / self.count][column] = basis[i] - value;
                }
                basis[block].fill(0.0);
            }
            let mut rates = vec![0.0; b.len()];
            for (i, system) in systems.into_iter().enumerate() {
                let rhs = b.iter().skip(i).step_by(self.count).copied().collect();
                for (row, value) in crate::numerics::solve_dense(system, rhs)?
                    .into_iter()
                    .enumerate()
                {
                    rates[row * self.count + i] = value;
                }
            }
            return Some(rates);
        }
        self.factor(b.len())?.solve(b)
    }

    fn factor(&self, n: usize) -> Option<crate::numerics::DenseFactor> {
        let mut system = vec![vec![0.0; n]; n];
        for col in 0..n {
            let mut basis = vec![0.0; n];
            basis[col] = 1.0;
            let (change, _) = self.propagate(&basis, Destination::Tear)?;
            for (row, value) in change.into_iter().enumerate() {
                system[row][col] = basis[row] - value;
            }
        }
        crate::numerics::DenseFactor::new(system)
    }

    // Warm-start the nonlinear solve by holding each component's first
    // observed vapor recovery fixed. A missing component gets zero gain.
    // Restore the real equilibrium operation before evaluating any trial.
    fn frozen_split_factor(&mut self) -> Option<crate::numerics::DenseFactor> {
        let index = self
            .steps
            .iter()
            .position(|(_, op)| matches!(op, Transfer::Vapor(..)))?;
        let (out, Transfer::Vapor(inlet, ..)) = self.steps[index] else {
            return None;
        };
        let feed = self.first.streams[&inlet].component_flows_mol_s(self.count);
        let vapor = self.first.streams[&out].component_flows_mol_s(self.count);
        let recovery = vapor
            .into_iter()
            .zip(feed)
            .map(|(v, f)| {
                if f > 0.0 {
                    (v / f).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect();
        let split = std::mem::replace(&mut self.steps[index].1, Transfer::Scale(inlet, recovery));
        let factor = self.factor(self.count);
        self.steps[index].1 = split;
        factor
    }

    fn reduced_flash(
        mut self,
        tol: f64,
        check: &mut impl FnMut() -> Result<(), SolveError>,
        separator_attempt: &mut Option<crate::SeparatorPrediction>,
    ) -> Result<Option<Tears>, SolveError> {
        let base = self.initial();
        let mut factor = self.frozen_split_factor();
        let physical = |v: &[f64]| v.iter().all(|r| r.is_finite() && *r >= 0.0);
        let mut rates = factor
            .as_ref()
            .and_then(|f| f.solve(base.clone()))
            .filter(|v| physical(v))
            .unwrap_or_else(|| base.clone());
        if let Some(seed) = self.simultaneous(&rates, tol, check, separator_attempt)? {
            return Ok(Some(seed));
        }
        let mut previous = f64::INFINITY;
        let mut history: Option<Vec<f64>> = None;
        let mut backup = (rates != base).then(|| base.clone());
        for _ in 0..64 {
            check()?;
            let mapped = self
                .propagate(&rates, Destination::Tear)
                .map(|(delta, vapor)| {
                    let next = base
                        .iter()
                        .zip(delta)
                        .map(|(b, d)| b + d)
                        .collect::<Vec<_>>();
                    (next, vapor)
                });
            let Some((next, vapor)) = mapped.filter(|(v, _)| physical(v)) else {
                if let Some(plain) = backup.take() {
                    factor = None;
                    rates = plain;
                    continue;
                }
                return Ok(None);
            };
            let norm = next
                .iter()
                .zip(&rates)
                .map(|(&x, &y)| (x - y).abs() / x.max(1.0))
                .fold(0.0, f64::max);
            if let Some(plain) = backup.take() {
                if norm >= previous {
                    factor = None;
                    rates = plain;
                    continue;
                }
                // Retire a weak chord model even after a successful trial.
                if norm > 0.5 * previous {
                    factor = None;
                }
                // A jump is not a substitution step. Its contraction ratio
                // cannot predict the next ordinary residual.
                previous = f64::INFINITY;
            }
            // Estimate the residual after one more map application. Restrict
            // early exit to contracting steps and verify at full precision.
            let threshold = if previous.is_finite() && norm < previous {
                tol * (0.1 / (norm / previous).max(0.1))
            } else {
                tol.min(1e-12)
            };
            if norm <= threshold {
                if self.selective {
                    check()?;
                    return Ok(self.reconstruct(&next));
                }
                return Ok(
                    vapor.map(|stream| BTreeMap::from([(*self.ids.first().unwrap(), stream)]))
                );
            }
            // Chord iteration with the frozen component recoveries as an
            // approximate Jacobian. Reuse its LU for (I - A) dx = F(x) - x.
            // Only the true equilibrium residual above can accept the step.
            if let Some(lu) = factor.as_ref() {
                let residual = next.iter().zip(&rates).map(|(f, x)| f - x).collect();
                if let Some(mut candidate) = lu.solve(residual) {
                    for (step, x) in candidate.iter_mut().zip(&rates) {
                        *step += x;
                    }
                    if physical(&candidate) {
                        previous = norm;
                        backup = Some(next);
                        rates = candidate;
                        continue;
                    }
                }
                factor = None;
            }
            let trial = history.take().and_then(|x| extrapolate(&x, &rates, &next));
            previous = norm;
            if let Some(candidate) = trial {
                backup = Some(next);
                rates = candidate;
            } else {
                history = Some(rates);
                rates = next;
            }
        }
        Ok(None)
    }

    fn reconstruct(&self, rates: &[f64]) -> Option<Tears> {
        let mut tears = Tears::new();
        for (&id, components) in self.ids.iter().zip(rates.chunks_exact(self.count)) {
            let old = self.first.streams.get(&id)?.state.as_ref()?;
            let (flow, z) = composition(components)?;
            let state = self
                .package
                .tp(&z, old.temperature_k, old.pressure_pa)
                .ok()?;
            if state.phases.len() != old.phases.len()
                || !state
                    .phases
                    .iter()
                    .zip(&old.phases)
                    .all(|(a, b)| a.phase == b.phase)
            {
                return None;
            }
            tears.insert(
                id,
                MaterialStream {
                    molar_flow_mol_s: flow,
                    state: Some(state),
                    particles: Vec::new(),
                },
            );
        }
        Some(tears)
    }
}

#[cfg(test)]
mod tests {
    use super::extrapolate;

    #[test]
    fn one_mode_extrapolates_to_the_fixed_point_across_flow_scales() {
        // F(x) = x/2 + [100, 0.125]. Both components share the same mode.
        let result = extrapolate(&[0., 0.], &[100., 0.125], &[150., 0.1875]).unwrap();
        assert_eq!(result, [200., 0.25]);
    }

    #[test]
    fn unusable_or_unphysical_extrapolation_is_discarded() {
        assert!(extrapolate(&[1.], &[2.], &[3.]).is_none());
        assert!(extrapolate(&[1.], &[2.], &[2.99]).is_none());
        assert!(extrapolate(&[1.], &[0.4], &[0.1]).is_none());
        assert!(extrapolate(&[1.], &[2.], &[f64::NAN]).is_none());
    }
}
