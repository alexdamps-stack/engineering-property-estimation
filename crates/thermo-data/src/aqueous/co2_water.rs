//! Thermodynamic inputs for the bounded dilute CO₂–water TP model.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use thermo_types::{
    CalculationError, ComponentId, DataMetadata, MOLAR_GAS_CONSTANT, Pressure, Temperature,
};

use super::{AqueousDomain, AqueousSystem, assemble_reactive_aqueous_system};

const EXTRACT: &str = include_str!("../../../../data/source-extracts/reactive-co2-water-v1.json");
const IF97_EXTRACT: &str = include_str!("../../../../data/source-extracts/co2-water-if97-v1.json");

pub const CO2_WATER_COMPONENT_IDS: [&str; 2] = ["water", "carbon-dioxide"];

/// IF97 liquid Gibbs equation and the matching ideal-vapor reference.
#[derive(Debug, Deserialize)]
pub struct Co2WaterIf97Parameters {
    schema: String,
    version: String,
    source: String,
    pub specific_gas_constant_j_kg_k: f64,
    pub region1: Vec<(i32, i32, f64)>,
    pub region2_ideal: [(i32, f64); 9],
}

impl Co2WaterIf97Parameters {
    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: "co2-water-if97".into(),
            version: self.version.clone(),
            source: self.source.clone(),
        }
    }
}

pub fn co2_water_if97_parameters() -> Result<&'static Co2WaterIf97Parameters, CalculationError> {
    static PARAMETERS: OnceLock<Result<Co2WaterIf97Parameters, CalculationError>> = OnceLock::new();
    PARAMETERS
        .get_or_init(|| {
            let data: Co2WaterIf97Parameters = serde_json::from_str(IF97_EXTRACT)
                .map_err(|error| super::missing(format!("CO2-water IF97 dataset: {error}")))?;
            if data.schema != "co2-water-if97-1"
                || data.version != "1.0.0"
                || data.region1.len() != 34
                || data.specific_gas_constant_j_kg_k != 461.526
            {
                return Err(super::missing(
                    "CO2-water IF97 schema, version or parameters",
                ));
            }
            Ok(data)
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[derive(Debug, Deserialize)]
pub struct Co2WaterParameters {
    schema: String,
    version: String,
    source: String,
    pub temperature_range_k: [f64; 2],
    pub pressure_range_pa: [f64; 2],
    max_apparent_co2_mol_per_kg_water: f64,
    pub water_critical_temperature_k: f64,
    pub water_critical_pressure_pa: f64,
    pub water_vapor_pressure_terms: [[f64; 2]; 6],
    pub co2_henry_terms: [f64; 3],
    reaction_enthalpies_kcal_per_mol: BTreeMap<String, f64>,
}

pub fn co2_water_parameters() -> Result<&'static Co2WaterParameters, CalculationError> {
    static PARAMETERS: OnceLock<Result<Co2WaterParameters, CalculationError>> = OnceLock::new();
    PARAMETERS
        .get_or_init(|| {
            let data: Co2WaterParameters = serde_json::from_str(EXTRACT)
                .map_err(|error| super::missing(format!("reactive CO2-water dataset: {error}")))?;
            if data.schema != "reactive-co2-water-1" || data.version != "1.0.0" {
                return Err(super::missing("reactive CO2-water schema or version"));
            }
            Ok(data)
        })
        .as_ref()
        .map_err(Clone::clone)
}

impl Co2WaterParameters {
    pub fn max_co2_moles_per_mol_water(&self) -> Result<f64, CalculationError> {
        Ok(self.max_apparent_co2_mol_per_kg_water
            * super::catalog()?.extract.water_molar_mass_kg_per_mol)
    }

    pub fn validate_state(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<(), CalculationError> {
        let [t_min, t_max] = self.temperature_range_k;
        let [p_min, p_max] = self.pressure_range_pa;
        if !(t_min..=t_max).contains(&temperature.value())
            || !(p_min..=p_max).contains(&pressure.value())
        {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "reactive CO2-water TP requires {t_min}–{t_max} K and {p_min}–{p_max} Pa"
            )));
        }
        Ok(())
    }

    /// State-specific carbonate constants on the catalog's molality standard.
    /// Pressure dependence of the condensed standard states is neglected.
    pub fn assemble_liquid(
        &self,
        apparent_moles: [f64; 2],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<AqueousSystem, CalculationError> {
        self.validate_state(temperature, pressure)?;
        let [water, co2] = CO2_WATER_COMPONENT_IDS;
        let mut system = assemble_reactive_aqueous_system(&[
            (ComponentId::new(water)?, apparent_moles[0]),
            (ComponentId::new(co2)?, apparent_moles[1]),
        ])?;
        let inverse_temperature_shift =
            system.domain.temperature_k.recip() - temperature.value().recip();
        for reaction in &mut system.reactions {
            let delta_h = self
                .reaction_enthalpies_kcal_per_mol
                .get(&reaction.id)
                .ok_or_else(|| {
                    super::missing(format!(
                        "reactive CO2-water reaction enthalpy: {}",
                        reaction.id
                    ))
                })?;
            reaction.log10_k += delta_h * 4184.0 * inverse_temperature_shift
                / (MOLAR_GAS_CONSTANT * std::f64::consts::LN_10);
        }
        system.domain = AqueousDomain {
            temperature_k: temperature.value(),
            pressure_pa: pressure.value(),
            max_apparent_solute_mol_per_kg_water: self.max_apparent_co2_mol_per_kg_water,
        };
        system
            .domain
            .validate(temperature, pressure, system.apparent_solute_molality)?;
        system.metadata = DataMetadata {
            identifier: "reactive-co2-water+aqueous-speciation".into(),
            version: format!("{}+{}", self.version, system.metadata.version),
            source: format!("{} {}", self.source, system.metadata.source),
        };
        Ok(system)
    }
}
