//! Connectable calcium-loop stages on the integrated model's screening basis.

use super::calcium_looping::{
    CalciumLoopingSpec, FORMATION, HEAT_CAPACITY, REFERENCE_K, carbonation_limit, check_release,
    flue_gas, gas_indices, gas_outlet, ideal_sensible, reaction_heats, sulfation,
};
use super::{CalcContext, UnitOutput};
use crate::{
    DryConstituentSpec, MaterialStream, ParticlePopulationSpec, SolidPropertyInput, SpecIssue,
    SpecProblem,
    engine::{ParticleGeneration, ParticleReaction, empty},
};

const SPECIES: [&str; 3] = ["calcium_oxide", "calcium_carbonate", "calcium_sulfate"];
const MOLAR_MASS: [f64; 3] = [0.056077, 0.1000869, 0.1361406];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarbonatorSpec {
    pub temperature_k: f64,
    pub oxide_utilization: f64,
    pub sulfate_removal: f64,
    pub nitrogen_carryover: f64,
}

impl Default for CarbonatorSpec {
    fn default() -> Self {
        let baseline = CalciumLoopingSpec::default();
        Self {
            temperature_k: baseline.carbonator_temperature_k,
            oxide_utilization: baseline.oxide_utilization,
            sulfate_removal: baseline.sulfate_removal,
            nitrogen_carryover: baseline.nitrogen_carryover,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalcinerSpec {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub calcination: f64,
}

impl Default for CalcinerSpec {
    fn default() -> Self {
        let baseline = CalciumLoopingSpec::default();
        Self {
            temperature_k: baseline.calciner_temperature_k,
            pressure_pa: 112_000.0,
            calcination: baseline.calcination,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalciumStageResult {
    pub carbonation_mol_s: f64,
    pub sulfation_mol_s: f64,
    pub regeneration_mol_s: f64,
    pub vessel_duty_w: f64,
    pub gas_conditioning_duty_w: f64,
}

/// Constant-property CaO, calcite and anhydrite basis shared with the integrated case.
pub fn calcium_sorbent(temperature_k: f64, flows: [f64; 3]) -> ParticlePopulationSpec {
    let mut population = ParticlePopulationSpec::bulk("Calcium sorbent".into());
    population.temperature_k = temperature_k;
    population.dry_constituents = (0..SPECIES.len())
        .map(|i| DryConstituentSpec {
            component: SPECIES[i].into(),
            class_mass_kg_s: vec![flows[i] * MOLAR_MASS[i]],
            properties: Some(SolidPropertyInput {
                source: "Calcium looping screening data (see calcium-looping.md)".into(),
                temperature_range_k: [REFERENCE_K, 1273.15],
                cp_j_kg_k: HEAT_CAPACITY[i] / MOLAR_MASS[i],
                density_kg_m3: None,
                formation_enthalpy_j_kg: Some(FORMATION[i] / MOLAR_MASS[i]),
            }),
        })
        .collect();
    population
}

fn solid_inlet(stream: &MaterialStream) -> Result<(Option<&str>, [f64; 3]), String> {
    let mut active = stream.particles.iter().filter(|p| p.has_flow());
    let Some(population) = active.next() else {
        return Ok((None, [0.0; 3]));
    };
    let spec = &population.specification;
    if active.next().is_some()
        || !spec.mesh_edges_m.is_empty()
        || population.retained_mass_flow_kg_s() > 0.0
    {
        return Err("Calcium stages require one dry bulk sorbent population per inlet".into());
    }
    let mut flows = [0.0; 3];
    for solid in &spec.dry_constituents {
        let mass = solid.class_mass_kg_s[0];
        if mass == 0.0 {
            continue;
        }
        let i = SPECIES
            .iter()
            .position(|&id| id == solid.component)
            .ok_or_else(|| {
                format!(
                    "Unsupported calcium sorbent constituent '{}'",
                    solid.component
                )
            })?;
        flows[i] = mass / MOLAR_MASS[i];
    }
    Ok((Some(&spec.name), flows))
}

fn solid_outlet(
    ctx: &CalcContext<'_>,
    name: Option<&str>,
    temperature_k: f64,
    flows: [f64; 3],
) -> Result<MaterialStream, String> {
    let mut outlet = empty();
    if let Some(name) = name {
        let mut spec = calcium_sorbent(temperature_k, flows);
        spec.name = name.into();
        outlet
            .particles
            .push(spec.solve(ctx.package(), None).map_err(|e| e.to_string())?);
    }
    Ok(outlet)
}

fn generation(name: Option<&str>, flows: [f64; 3]) -> Option<ParticleGeneration> {
    name.map(|name| ParticleGeneration {
        name: name.into(),
        dry_kg_s: (0..SPECIES.len())
            .map(|i| (SPECIES[i].into(), flows[i] * MOLAR_MASS[i]))
            .collect(),
    })
}

fn issues(fields: &[(&'static str, bool)]) -> Vec<SpecIssue> {
    fields
        .iter()
        .filter_map(|&(field, valid)| {
            (!valid).then_some(SpecIssue {
                field,
                problem: SpecProblem::OutOfRange,
            })
        })
        .collect()
}

impl CarbonatorSpec {
    pub(super) fn issues(self) -> Vec<SpecIssue> {
        issues(&[
            (
                "carbonator temperature",
                (773.15..=1023.15).contains(&self.temperature_k),
            ),
            (
                "available CaO utilization",
                (0.0..=1.0).contains(&self.oxide_utilization),
            ),
            (
                "target SO₂ removal",
                (0.0..=1.0).contains(&self.sulfate_removal),
            ),
            (
                "feed N₂ carried into calciner",
                (0.0..1.0).contains(&self.nitrogen_carryover),
            ),
        ])
    }

    pub(super) fn calculate(
        self,
        gas: &MaterialStream,
        recycle: &MaterialStream,
        makeup: &MaterialStream,
        ctx: &CalcContext<'_>,
    ) -> Result<UnitOutput, String> {
        if gas.has_flowing_particles()
            || recycle.molar_flow_mol_s > 0.0
            || makeup.molar_flow_mol_s > 0.0
        {
            return Err("Carbonator requires separate flue gas, dry solids return and dry CaO makeup inlets".into());
        }
        let (return_name, returned) = solid_inlet(recycle)?;
        let (makeup_name, fresh) = solid_inlet(makeup)?;
        if fresh[1] > 0.0 || fresh[2] > 0.0 {
            return Err("Carbonator makeup must be pure dry CaO".into());
        }
        if let (Some(a), Some(b)) = (return_name, makeup_name)
            && a != b
        {
            return Err(
                "Carbonator return and makeup must use the same bulk population name".into(),
            );
        }
        let name = return_name.or(makeup_name);
        let components = ctx
            .package()
            .formation_components()
            .map_err(|e| e.to_string())?;
        let [co2, so2, o2, n2] = gas_indices(components)?;
        let (mut stack, pressure) = if gas.molar_flow_mol_s > 0.0 {
            flue_gas(gas, components)?
        } else {
            (vec![0.0; components.len()], 0.0)
        };
        let available_oxide = returned[0] + fresh[0];
        // On the integrated screening basis, stable sulfate production is
        // bounded by fresh calcium, as well as by active oxide and oxygen.
        let sulfur = sulfation(
            self.sulfate_removal,
            stack[so2],
            stack[o2],
            available_oxide.min(fresh[0]),
        );
        let nitrogen = if name.is_some() {
            self.nitrogen_carryover * stack[n2]
        } else {
            0.0
        };
        let carbon = if pressure > 0.0 {
            (self.oxide_utilization * (available_oxide - sulfur)).min(carbonation_limit(
                stack[co2],
                gas.molar_flow_mol_s - 1.5 * sulfur - nitrogen,
                self.temperature_k,
                pressure,
            ))
        } else {
            0.0
        };
        let mut gas_generation = vec![0.0; components.len()];
        gas_generation[co2] = -carbon;
        gas_generation[so2] = -sulfur;
        gas_generation[o2] = -0.5 * sulfur;
        for (flow, change) in stack.iter_mut().zip(&gas_generation) {
            *flow += change;
        }
        stack[n2] -= nitrogen;
        let mut crossover = vec![0.0; components.len()];
        crossover[n2] = nitrogen;
        let hot_stack = ideal_sensible(components, &stack, self.temperature_k)?;
        let hot_crossover = ideal_sensible(components, &crossover, self.temperature_k)?;
        let stack = gas_outlet(ctx, &stack, pressure)?;
        let crossover = gas_outlet(ctx, &crossover, pressure)?;
        let solids = solid_outlet(
            ctx,
            name,
            self.temperature_k,
            [
                (available_oxide - sulfur) - carbon,
                returned[1] + carbon,
                returned[2] + sulfur,
            ],
        )?;
        let [carbonate_heat, sulfate_heat] = reaction_heats(components, co2, so2, o2);
        let heat = carbon * carbonate_heat + sulfur * sulfate_heat;
        let vessel = hot_stack + hot_crossover + solids.enthalpy_flow_w()
            - gas.enthalpy_flow_w()
            - recycle.enthalpy_flow_w()
            - makeup.enthalpy_flow_w()
            + heat;
        let conditioning =
            stack.enthalpy_flow_w() + crossover.enthalpy_flow_w() - hot_stack - hot_crossover;
        let mut rich = crossover;
        rich.particles = solids.particles;
        let mut output = UnitOutput::new(vec![stack, rich], vessel + conditioning, vec![]);
        output.energy = vec![Some(-vessel), Some(-conditioning)];
        output.calcium_stage = Some(CalciumStageResult {
            carbonation_mol_s: carbon,
            sulfation_mol_s: sulfur,
            regeneration_mol_s: 0.0,
            vessel_duty_w: vessel,
            gas_conditioning_duty_w: conditioning,
        });
        output.particle_reaction = Some(ParticleReaction {
            gas_generation_mol_s: gas_generation,
            dry_generation: generation(name, [-(carbon + sulfur), carbon, sulfur]),
            standard_reaction_enthalpy_w: heat,
        });
        Ok(output)
    }
}

impl CalcinerSpec {
    pub(super) fn issues(self) -> Vec<SpecIssue> {
        issues(&[
            (
                "calciner temperature",
                (1023.15..=1273.15).contains(&self.temperature_k),
            ),
            (
                "calciner pressure",
                (80_000.0..=200_000.0).contains(&self.pressure_pa),
            ),
            (
                "carbonate calcination",
                (0.0..=1.0).contains(&self.calcination),
            ),
        ])
    }

    pub(super) fn calculate(
        self,
        rich: &MaterialStream,
        ctx: &CalcContext<'_>,
    ) -> Result<UnitOutput, String> {
        let (name, [oxide, carbonate, sulfate]) = solid_inlet(rich)?;
        let components = ctx
            .package()
            .formation_components()
            .map_err(|e| e.to_string())?;
        let [co2, so2, o2, n2] = gas_indices(components)?;
        let mut gas = rich.component_flows_mol_s(components.len());
        if rich.molar_flow_mol_s > 0.0 {
            let state = rich
                .state
                .as_ref()
                .ok_or("Calciner inlet carrier state is missing")?;
            if gas.iter().enumerate().any(|(i, n)| i != n2 && *n > 0.0)
                || !state.vapor_fraction().is_some_and(|v| v >= 1.0 - 1e-8)
                || (state.pressure_pa - self.pressure_pa).abs() > 1e-8 * self.pressure_pa
            {
                return Err(
                    "Calciner carrier must be vapor nitrogen at the specified calciner pressure"
                        .into(),
                );
            }
        }
        let carbon = self.calcination * carbonate;
        check_release(carbon, gas[n2], self.temperature_k, self.pressure_pa)?;
        let carrier_h = rich
            .state
            .as_ref()
            .map_or(0.0, |s| s.enthalpy() * rich.molar_flow_mol_s);
        // The crossover crosses the material port at 500 K. For a common
        // hot-vessel duty basis, reheat it to the sorbent inlet temperature.
        let hot_crossover = if let Some(sorbent) = rich.particles.iter().find(|p| p.has_flow()) {
            ideal_sensible(components, &gas, sorbent.specification.temperature_k)?
        } else {
            carrier_h
        };
        gas[co2] = carbon;
        let hot_release = ideal_sensible(components, &gas, self.temperature_k)?;
        let released = gas_outlet(ctx, &gas, self.pressure_pa)?;
        let solids = solid_outlet(
            ctx,
            name,
            self.temperature_k,
            [oxide + carbon, carbonate - carbon, sulfate],
        )?;
        let [carbonate_heat, _] = reaction_heats(components, co2, so2, o2);
        let heat = -carbon * carbonate_heat;
        let vessel = hot_release - hot_crossover + solids.enthalpy_flow_w()
            - (rich.enthalpy_flow_w() - carrier_h)
            + heat;
        let conditioning = released.enthalpy_flow_w() - hot_release + hot_crossover - carrier_h;
        let mut output = UnitOutput::new(vec![released, solids], vessel + conditioning, vec![]);
        output.energy = vec![Some(vessel), Some(-conditioning)];
        output.calcium_stage = Some(CalciumStageResult {
            carbonation_mol_s: 0.0,
            sulfation_mol_s: 0.0,
            regeneration_mol_s: carbon,
            vessel_duty_w: vessel,
            gas_conditioning_duty_w: conditioning,
        });
        let mut gas_generation = vec![0.0; components.len()];
        gas_generation[co2] = carbon;
        output.particle_reaction = Some(ParticleReaction {
            gas_generation_mol_s: gas_generation,
            dry_generation: generation(name, [carbon, -carbon, 0.0]),
            standard_reaction_enthalpy_w: heat,
        });
        Ok(output)
    }
}
