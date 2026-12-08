use property_packages::{EquilibriumState, FlowsheetPackage};
use thermo_models::kcl_water::{CrystalSizeClass, allocate_seed_growth};
use thermo_types::{Phase, ValidityStatus};

use super::{CalcContext, UnitOutput};
use crate::{
    DryConstituentSpec, MaterialStream, ParticlePopulationSpec, Sign, SpecIssue, SpecProblem,
    check_optional, engine::empty,
};

const KCL: &str = "potassium_chloride";
const TEMPERATURE_K: f64 = 298.15;
const PRESSURE_PA: f64 = 100_000.0;
const SATURATION_TOLERANCE: f64 = 1e-12;

/// Isothermal precipitation from already-cooled aqueous KCl.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CrystallizerSpec {
    pub outlet_temperature_k: Option<f64>,
    /// Deposit the equilibrium yield on the sized seed classes at fixed count.
    pub grow_sized_seeds: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct CrystallizationResult {
    pub mother_liquor_kcl_mass_fraction: Option<f64>,
    pub new_crystals_kg_s: f64,
    pub dry_seed_feed_kg_s: f64,
    pub seed_diameter_growth_m: Option<f64>,
}

impl CrystallizerSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_optional(
            &mut issues,
            "outlet temperature",
            self.outlet_temperature_k,
            Sign::Positive,
        );
        if issues.is_empty()
            && self
                .outlet_temperature_k
                .is_some_and(|t| (t - TEMPERATURE_K).abs() > 1e-9)
        {
            issues.push(SpecIssue {
                field: "outlet temperature",
                problem: SpecProblem::OutOfRange,
            });
        }
        issues
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        let package = ctx.package();
        let saturation = package
            .kcl_saturation_mass_fraction(TEMPERATURE_K, PRESSURE_PA)
            .map_err(|e| e.to_string())?;
        let [water, kcl] = binary_component_indices(package)?;
        let mut slurry = empty();
        let mut seed_inventory = Vec::new();
        let mut seed_mass = 0.0;
        for population in inlet.particles.iter().filter(|p| p.has_flow()) {
            let seed = &population.specification;
            if !crate::particles::is_dry_brine_seed(seed)
                || (seed.temperature_k - TEMPERATURE_K).abs() > 1e-9
            {
                return Err(
                    "Crystallizer seeds must be dry KCl with embedded properties at 298.15 K"
                        .into(),
                );
            }
            seed_mass += population.dry_mass_flow_kg_s();
            seed_inventory.push(seed.clone());
        }

        let mut yield_kg_s = 0.0;
        let mut mother_liquor_kcl_mass_fraction = None;
        if inlet.molar_flow_mol_s > 0.0 {
            let state = inlet
                .state
                .as_ref()
                .ok_or("flowing crystallizer feed has no state")?;
            require_brine_liquid(state)?;
            if (state.temperature_k - TEMPERATURE_K).abs() > 1e-9
                || (state.pressure_pa - PRESSURE_PA).abs() > 1e-6
            {
                return Err(
                    "Crystallizer requires already-cooled brine at 298.15 K and 100000 Pa".into(),
                );
            }
            let flows = inlet.component_flows_mol_s(2);
            let masses = package
                .component_molar_masses_kg_mol()
                .map_err(|e| e.to_string())?;
            if masses.len() != 2 || masses.iter().any(|m| !m.is_finite() || *m <= 0.0) {
                return Err(
                    "Crystallizer needs valid apparent molar masses for water and KCl".into(),
                );
            }
            let water_kg_s = flows[water] * masses[water];
            let dissolved_kg_s = flows[kcl] * masses[kcl];
            if water_kg_s <= 0.0 || dissolved_kg_s <= 0.0 {
                return Err("Crystallizer needs flowing water and dissolved KCl".into());
            }
            let capacity_kg_s = water_kg_s * (saturation / (1.0 - saturation));
            let excess_kg_s = dissolved_kg_s - capacity_kg_s;
            if excess_kg_s < -SATURATION_TOLERANCE * capacity_kg_s && seed_mass > 0.0 {
                return Err(
                    "Undersaturated brine with dry KCl requires a dissolution model".into(),
                );
            }
            yield_kg_s = if excess_kg_s > SATURATION_TOLERANCE * capacity_kg_s {
                excess_kg_s
            } else {
                0.0
            };
            let residual_kg_s = dissolved_kg_s - yield_kg_s;
            mother_liquor_kcl_mass_fraction = Some(residual_kg_s / (water_kg_s + residual_kg_s));
            let mut outlet_flows = flows;
            outlet_flows[kcl] = residual_kg_s / masses[kcl];
            let n: f64 = outlet_flows.iter().sum();
            let fractions: Vec<_> = outlet_flows.iter().map(|f| f / n).collect();
            let liquid = package
                .tp(&fractions, TEMPERATURE_K, PRESSURE_PA)
                .map_err(|e| e.to_string())?;
            require_brine_liquid(&liquid)?;
            slurry.molar_flow_mol_s = n;
            slurry.state = Some(liquid);
        }
        let seed_diameter_growth_m = if yield_kg_s > 0.0 && self.grow_sized_seeds {
            Some(grow_seeds(&mut seed_inventory, yield_kg_s)?)
        } else {
            if yield_kg_s > 0.0 {
                let base_name = "Precipitated KCl";
                let mut name = base_name.to_owned();
                let mut suffix = 2;
                while seed_inventory.iter().any(|seed| seed.name == name) {
                    name = format!("{base_name} {suffix}");
                    suffix += 1;
                }
                let mut bulk = ParticlePopulationSpec::bulk(name);
                bulk.dry_constituents.push(DryConstituentSpec {
                    component: KCL.into(),
                    class_mass_kg_s: vec![yield_kg_s],
                    properties: None,
                });
                seed_inventory.push(bulk);
            }
            None
        };
        slurry.particles = seed_inventory
            .iter()
            .map(|p| p.solve(package, None).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let duty = slurry.enthalpy_flow_w() - inlet.enthalpy_flow_w();
        let mut output = UnitOutput::new(vec![empty(), slurry], duty, vec![]);
        output.crystallization = Some(CrystallizationResult {
            mother_liquor_kcl_mass_fraction,
            new_crystals_kg_s: yield_kg_s,
            dry_seed_feed_kg_s: seed_mass,
            seed_diameter_growth_m,
        });
        Ok(output)
    }
}

fn binary_component_indices(package: &dyn FlowsheetPackage) -> Result<[usize; 2], String> {
    match package.component_ids().as_slice() {
        ["water", KCL] => Ok([0, 1]),
        [KCL, "water"] => Ok([1, 0]),
        _ => Err(
            "Crystallizer requires exactly water and potassium_chloride in the KCl brine package"
                .into(),
        ),
    }
}

fn require_brine_liquid(state: &EquilibriumState) -> Result<(), String> {
    let mut phases = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    if phases.next().is_none_or(|p| {
        p.phase != Phase::Liquid
            || p.state.validity == ValidityStatus::Extrapolated
            || p.state.caloric_reference.identifier != property_packages::KclBrinePackage::REFERENCE
    }) || phases.next().is_some()
    {
        return Err(
            "Crystallizer requires one liquid phase on the KCl brine caloric reference".into(),
        );
    }
    Ok(())
}

fn grow_seeds(seeds: &mut [ParticlePopulationSpec], yield_kg_s: f64) -> Result<f64, String> {
    if seeds.is_empty() {
        return Err("Crystal growth requires flowing sized dry KCl seeds".into());
    }
    let mut classes = Vec::new();
    for seed in seeds.iter() {
        if seed.mesh_edges_m.len() < 2 {
            return Err(
                "Seed growth requires a diameter mesh on every flowing dry KCl population".into(),
            );
        }
        classes.extend(
            seed.mesh_edges_m
                .windows(2)
                .zip(&seed.dry_constituents[0].class_mass_kg_s)
                .map(|(edges, &mass_kg_s)| CrystalSizeClass {
                    diameter_m: edges[0] + (edges[1] - edges[0]) / 2.0,
                    mass_kg_s,
                }),
        );
    }
    let grown = allocate_seed_growth(&classes, yield_kg_s).map_err(|e| e.to_string())?;
    let delta = grown
        .iter()
        .zip(classes.iter())
        .find(|(_, before)| before.mass_kg_s > 0.0)
        .map(|(after, before)| after.diameter_m - before.diameter_m)
        .ok_or("Crystal growth requires flowing sized dry KCl seeds")?;
    let mut products = grown.into_iter();
    for seed in seeds {
        for mass in &mut seed.dry_constituents[0].class_mass_kg_s {
            *mass = products
                .next()
                .expect("growth supplies one product per seed class")
                .mass_kg_s;
        }
        for edge in &mut seed.mesh_edges_m {
            *edge += delta;
        }
        if !seed.is_valid() {
            return Err("Grown KCl mesh or class mass is outside the numerical range".into());
        }
    }
    Ok(delta)
}
