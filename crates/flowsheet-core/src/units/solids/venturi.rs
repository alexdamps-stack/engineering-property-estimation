use super::{
    CalcContext, DryCollectionResult, SpecifiedDryCollectorSpec, UnitOutput,
    dry_collection::{dry_mass, gas_volume},
    separation::separate,
    slurry::{carrier, flowing_state},
};
use crate::{MaterialStream, ParticlePopulationSpec, Sign, SpecIssue, check_optional};
use thermo_types::Phase;

const MIST_POPULATION: &str = "Venturi liquor mist";

/// Specified particulate and droplet collection at an operating point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VenturiScrubberSpec {
    /// Net dry particulate grade recovery to slurry, after droplet separation,
    /// and the measured or prescribed gas pressure drop across the unit.
    pub collection: SpecifiedDryCollectorSpec,
    pub droplet_recovery: Option<f64>,
    /// Fraction of water in the scrubbing liquid added to the gas as vapor.
    pub water_evaporation_fraction: Option<f64>,
    pub outlet_temperature_k: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct WetCollectionResult {
    pub gas: DryCollectionResult,
    pub water_evaporated_kg_s: f64,
    pub liquor_mist_kg_s: f64,
    pub slurry_liquor_kg_s: f64,
}

impl VenturiScrubberSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = self.collection.issues();
        for (field, value, sign) in [
            ("droplet recovery", self.droplet_recovery, Sign::Fraction),
            (
                "water evaporation fraction",
                self.water_evaporation_fraction,
                Sign::Fraction,
            ),
            (
                "outlet temperature",
                self.outlet_temperature_k,
                Sign::Positive,
            ),
        ] {
            check_optional(&mut issues, field, value, sign);
        }
        issues
    }

    pub(super) fn calculate(
        &self,
        dusty_gas: &MaterialStream,
        wash: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        if dusty_gas
            .particles
            .iter()
            .any(|p| p.retained_mass_flow_kg_s() > 0.0)
            || wash.has_flowing_particles()
        {
            return Err(
                "Venturi requires gas with dry particles and a separate particle-free liquid feed"
                    .into(),
            );
        }
        let gas_in = flowing_state(dusty_gas, Phase::Vapor)
            .map_err(|e| format!("Venturi gas inlet: {e}"))?
            .ok_or("Venturi requires flowing gas")?;
        let liquid_in = flowing_state(wash, Phase::Liquid)
            .map_err(|e| format!("Venturi liquid inlet: {e}"))?
            .ok_or("Venturi requires flowing scrubbing liquid")?;
        let pressure_drop_pa = self
            .collection
            .pressure_drop_pa
            .ok_or("missing gas pressure drop")?;
        let pressure = gas_in.pressure_pa - pressure_drop_pa;
        if !pressure.is_finite() || pressure <= 0.0 {
            return Err(
                "Venturi pressure drop must leave positive absolute gas outlet pressure".into(),
            );
        }
        if liquid_in.pressure_pa < pressure {
            return Err(
                "Scrubbing liquid pressure must be at least the Venturi outlet pressure".into(),
            );
        }
        let temperature = self
            .outlet_temperature_k
            .ok_or("missing outlet temperature")?;
        let evaporation = self
            .water_evaporation_fraction
            .ok_or("missing water evaporation fraction")?;
        let recovery = self.droplet_recovery.ok_or("missing droplet recovery")?;
        let package = ctx.package();
        let components = package.formation_components().map_err(|e| e.to_string())?;
        let water = components
            .iter()
            .position(|c| c.id() == "water")
            .ok_or("Venturi requires water in the fluid package")?;
        let mut gas_moles = dusty_gas.component_flows_mol_s(components.len());
        let mut liquid_moles = wash.component_flows_mol_s(components.len());
        if liquid_moles[water] <= 0.0 {
            return Err("Venturi scrubbing liquid must contain water".into());
        }
        let evaporated = liquid_moles[water] * evaporation;
        gas_moles[water] += evaporated;
        liquid_moles[water] -= evaporated;
        let mist_moles: Vec<_> = liquid_moles.iter().map(|n| n * (1.0 - recovery)).collect();
        for (liquid, mist) in liquid_moles.iter_mut().zip(&mist_moles) {
            *liquid -= mist;
        }
        let gas =
            carrier(package, &gas_moles, temperature, pressure, Phase::Vapor).map_err(|e| {
                format!("Venturi gas outlet at the specified water transfer and temperature: {e}")
            })?;
        let slurry = carrier(package, &liquid_moles, temperature, pressure, Phase::Liquid)
            .map_err(|e| {
                format!(
                    "Venturi slurry liquor at the specified water transfer and temperature: {e}"
                )
            })?;
        let grades = self.collection.capture_curves(dusty_gas, "Venturi")?;
        let mut result = separate(dusty_gas, |p, c, bin| grades[p][c][bin], false);
        if slurry.molar_flow_mol_s == 0.0 && dry_mass(&result.outlets[1]) > 0.0 {
            return Err("Particulate capture requires recovered slurry liquor".into());
        }
        let mut outlets = [gas, slurry];
        for (outlet, separated) in outlets.iter_mut().zip(&result.outlets) {
            for particle in separated.particles.iter().filter(|p| p.has_flow()) {
                let mut spec = particle.specification.clone();
                spec.temperature_k = temperature;
                outlet.particles.push(
                    spec.solve(package, Some(pressure))
                        .map_err(|e| e.to_string())?,
                );
            }
        }
        let mut mist = ParticlePopulationSpec::bulk(MIST_POPULATION.into());
        mist.temperature_k = temperature;
        for (component, moles) in components.iter().zip(mist_moles).filter(|(_, n)| *n > 0.0) {
            mist.retained_liquid_kg_s.insert(
                component.id().to_owned(),
                moles * component.molar_mass().value(),
            );
        }
        let liquor_mist_kg_s: f64 = mist.retained_liquid_kg_s.values().sum();
        if liquor_mist_kg_s > 0.0 {
            if dusty_gas
                .particles
                .iter()
                .any(|p| p.specification.name == MIST_POPULATION)
            {
                return Err(format!(
                    "Venturi reserves the particle population name '{MIST_POPULATION}' for outlet mist"
                ));
            }
            outlets[0].particles.push(
                mist.solve(package, Some(pressure))
                    .map_err(|e| e.to_string())?,
            );
        }
        let outlet_fines_kg_s = dry_mass(&outlets[0]);
        let inlet_dust_kg_m3 =
            dry_mass(dusty_gas) / gas_volume(gas_in, dusty_gas.molar_flow_mol_s)?;
        let state = outlets[0]
            .state
            .as_ref()
            .ok_or("Venturi gas outlet must flow")?;
        let outlet_fines_kg_m3 =
            outlet_fines_kg_s / gas_volume(state, outlets[0].molar_flow_mol_s)?;
        if !inlet_dust_kg_m3.is_finite() || !outlet_fines_kg_m3.is_finite() {
            return Err("Venturi dust concentration is nonfinite".into());
        }
        let report = result
            .solids_separation
            .as_mut()
            .expect("separation result");
        report.wet_collection = Some(WetCollectionResult {
            gas: DryCollectionResult {
                pressure_drop_pa,
                inlet_velocity_m_s: None,
                inlet_dust_kg_m3,
                outlet_fines_kg_s,
                outlet_fines_kg_m3,
                capture_by_bin: grades,
            },
            water_evaporated_kg_s: evaporated * components[water].molar_mass().value(),
            liquor_mist_kg_s,
            slurry_liquor_kg_s: components
                .iter()
                .zip(liquid_moles)
                .map(|(c, n)| n * c.molar_mass().value())
                .sum(),
        });
        result.duty_w = outlets
            .iter()
            .map(MaterialStream::enthalpy_flow_w)
            .sum::<f64>()
            - dusty_gas.enthalpy_flow_w()
            - wash.enthalpy_flow_w();
        result.outlets = Vec::from(outlets);
        result.warnings.push("Venturi uses operating-point specifications for net particulate grade, droplet recovery, water evaporation, outlet temperature and pressure loss. The reported duty closes the energy balance.".into());
        Ok(result)
    }
}
