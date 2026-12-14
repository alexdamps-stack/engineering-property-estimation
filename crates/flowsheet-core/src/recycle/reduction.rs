//! Material-only predictions. The first empty-tear pass supplies the constant
//! term and the temperature/pressure checkpoints for a full verification pass.
use super::*;
use crate::reaction::Chemistry;
use crate::units::SimpleLogicalSpec;
use crate::{MixerPressure, ReactionExtent, ResolvedReactions};
use thermo_types::Phase;

type Tears = BTreeMap<StreamId, MaterialStream>;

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
    Heat(StreamId),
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
            || self.regions.alternate.is_some()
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
                        outlet_pressure: MixerPressure::LowestInlet,
                    } => Transfer::Mix(inlet, input(1)?),
                    UnitSpec::HeatExchange {
                        thermal: ThermalSpec::OutletTemperature(Some(_)),
                        pressure_drop_pa: 0.0,
                    } => Transfer::Heat(inlet),
                    UnitSpec::Splitter {
                        fraction_to_first: Some(f),
                    } => Transfer::Scale(inlet, vec![split(*f, edge.from.port)?; self.components]),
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
                        Transfer::Convert(inlet, changes)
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
        progress: &mut impl FnMut(SolveProgress) -> ControlFlow<()>,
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
            plan.reduced_flash(tolerance, &mut check)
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

impl Plan<'_> {
    fn initial(&self) -> Vec<f64> {
        self.ids
            .iter()
            .flat_map(|id| self.first.streams[id].component_flows_mol_s(self.count))
            .collect()
    }

    // For linear operations propagate only the change from the first pass.
    // At a knockout replace the linear step with the package's actual TP split.
    fn change(&self, input: &[f64], vapor_out: &mut Option<MaterialStream>) -> Option<Vec<f64>> {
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
                Transfer::Heat(id) => read(id).clone(),
                Transfer::Scale(id, fractions) => {
                    if let Some(stream) = vapor_out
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
                    *vapor_out = Some(stream);
                    let original = self.first.streams[out].component_flows_mol_s(self.count);
                    vapor.iter().zip(original).map(|(y, old)| y - old).collect()
                }
            };
            changes.insert(*out, rates);
        }
        Some(
            self.ids
                .iter()
                .flat_map(|id| changes[id].iter().copied())
                .collect(),
        )
    }

    fn linear(&self) -> Option<Vec<f64>> {
        let b = self.initial();
        if self.ids.len() == 1 {
            // Mixers add only fixed external flows along a single unbranched path.
            if self
                .steps
                .iter()
                .filter(|(_, op)| matches!(op, Transfer::Mix(..)))
                .count()
                == 1
                && !self
                    .steps
                    .iter()
                    .any(|(_, op)| matches!(op, Transfer::Convert(..)))
            {
                let gain = self.change(&vec![1.0; self.count], &mut None)?;
                return b
                    .iter()
                    .zip(gain)
                    .map(|(base, a)| (a < 1.0 - 1e-10).then(|| base / (1.0 - a)))
                    .collect();
            }
        }
        let mut system = vec![vec![0.0; b.len()]; b.len()];
        for col in 0..b.len() {
            let mut basis = vec![0.0; b.len()];
            basis[col] = 1.0;
            let change = self.change(&basis, &mut None)?;
            for (row, value) in change.into_iter().enumerate() {
                system[row][col] = basis[row] - value;
            }
        }
        crate::numerics::solve_dense(system, b)
    }

    fn reduced_flash(
        &self,
        tol: f64,
        check: &mut impl FnMut() -> Result<(), SolveError>,
    ) -> Result<Option<Tears>, SolveError> {
        let base = self.initial();
        let mut rates = base.clone();
        let mut previous = f64::INFINITY;
        for _ in 0..64 {
            check()?;
            let mut vapor = None;
            let Some(delta) = self.change(&rates, &mut vapor) else {
                return Ok(None);
            };
            let next: Vec<_> = base.iter().zip(delta).map(|(b, d)| b + d).collect();
            if next.iter().any(|&r| !r.is_finite() || r < 0.0) {
                return Ok(None);
            }
            let norm = next
                .iter()
                .zip(&rates)
                .map(|(&x, &y)| (x - y).abs() / x.max(1.0))
                .fold(0.0, f64::max);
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
            previous = norm;
            rates = next;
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
