//! Temperature-dependent reaction data for the bounded reactive CO₂–water model.

use std::{collections::BTreeMap, f64::consts::LN_10, sync::OnceLock};

use serde::Deserialize;
use thermo_types::{
    CalculationError, ComponentId, DataMetadata, MOLAR_GAS_CONSTANT, Pressure, Temperature,
};

use super::{AqueousSystem, assemble_reactive_aqueous_system, missing};

const SCHEMA: &str = "aqueous-reactive-co2-water-1";
const EXTRACT: &str =
    include_str!("../../../../data/source-extracts/aqueous-reactive-co2-water-v1.json");

/// Inclusive numerical temperature range for the salt-free model.
pub const TEMPERATURE_RANGE_K: [f64; 2] = [288.0, 313.0];
/// Exact pressure for the bounded model, in Pa.
pub const PRESSURE_PA: f64 = 101_325.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactionData {
    schema: String,
    version: String,
    source: String,
    source_url: String,
    source_rights_url: String,
    source_notice: String,
    analytic_log10_k_coefficients: BTreeMap<String, [f64; 6]>,
}

impl ReactionData {
    fn embedded() -> Result<&'static Self, CalculationError> {
        static DATA: OnceLock<Result<ReactionData, CalculationError>> = OnceLock::new();
        DATA.get_or_init(|| Self::load(EXTRACT))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn load(text: &str) -> Result<Self, CalculationError> {
        let data: Self =
            serde_json::from_str(text).map_err(|error| missing(format!("{SCHEMA}: {error}")))?;
        if data.schema != SCHEMA
            || [
                &data.version,
                &data.source,
                &data.source_url,
                &data.source_rights_url,
                &data.source_notice,
            ]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(missing("reactive CO2-water schema or provenance"));
        }
        if data
            .analytic_log10_k_coefficients
            .values()
            .flatten()
            .any(|value| !value.is_finite())
        {
            return Err(missing("nonfinite reactive CO2-water coefficients"));
        }
        Ok(data)
    }

    fn coefficients(&self, reaction_id: &str) -> Result<[f64; 6], CalculationError> {
        self.analytic_log10_k_coefficients
            .get(reaction_id)
            .copied()
            .ok_or_else(|| {
                missing(format!(
                    "analytical reactive CO2-water coefficients for {reaction_id}"
                ))
            })
    }
}

/// Assemble the salt-free liquid feed with analytical equilibrium constants at
/// the requested temperature. The result is valid only at this exact T and p.
/// The shared aqueous catalog supplies the species, mappings and 1 mol/kg
/// apparent CO₂ limit on the feed-water basis.
pub fn assemble_co2_water_at(
    temperature: Temperature,
    pressure: Pressure,
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<AqueousSystem, CalculationError> {
    let t = bounded_temperature(temperature)?;
    if pressure.value() != PRESSURE_PA {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "reactive CO2-water requires {PRESSURE_PA} Pa"
        )));
    }
    let mut system = assemble_reactive_aqueous_system(&[
        (ComponentId::new("water")?, water_mol),
        (ComponentId::new("carbon-dioxide")?, carbon_dioxide_mol),
    ])?;
    system.domain.temperature_k = t;
    system.domain.pressure_pa = PRESSURE_PA;
    system
        .domain
        .validate(temperature, pressure, system.apparent_solute_molality)?;

    let data = ReactionData::embedded()?;
    for reaction in &mut system.reactions {
        let [a1, a2, a3, a4, a5, a6] = data.coefficients(&reaction.id)?;
        reaction.log10_k = a1 + a2 * t + a3 / t + a4 * t.log10() + a5 / t.powi(2) + a6 * t.powi(2);
    }
    system.metadata = DataMetadata {
        identifier: "aqueous-reactive-co2-water+aqueous-speciation".into(),
        version: format!("{}+{}", data.version, system.metadata.version),
        source: format!(
            "{} ({}). Species and apparent-feed mappings from aqueous-speciation-v1.",
            data.source, data.source_url
        ),
    };
    Ok(system)
}

/// Standard reaction enthalpy in J/mol of reaction as written in the aqueous
/// catalog, from the van 't Hoff derivative of the same analytical constant.
pub fn reaction_enthalpy_j_per_mol(
    reaction_id: &str,
    temperature: Temperature,
) -> Result<f64, CalculationError> {
    let t = bounded_temperature(temperature)?;
    let [_, a2, a3, a4, a5, a6] = ReactionData::embedded()?.coefficients(reaction_id)?;
    let d_log10_k_dt = a2 - a3 / t.powi(2) + a4 / (t * LN_10) - 2.0 * a5 / t.powi(3) + 2.0 * a6 * t;
    Ok(MOLAR_GAS_CONSTANT * t.powi(2) * LN_10 * d_log10_k_dt)
}

fn bounded_temperature(temperature: Temperature) -> Result<f64, CalculationError> {
    let [min, max] = TEMPERATURE_RANGE_K;
    let t = temperature.value();
    if !(min..=max).contains(&t) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "reactive CO2-water requires a temperature in {min}..={max} K"
        )));
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assemble(t: f64, carbon_dioxide_mol: f64) -> AqueousSystem {
        assemble_co2_water_at(
            Temperature::new(t).unwrap(),
            Pressure::new(PRESSURE_PA).unwrap(),
            1.0,
            carbon_dioxide_mol,
        )
        .unwrap()
    }

    #[test]
    fn analytical_constants_use_source_values_without_reanchoring() {
        let system = assemble(298.15, 0.001);
        let legacy = assemble_reactive_aqueous_system(system.apparent_feed()).unwrap();

        assert_eq!(system.species(), legacy.species());
        assert_eq!(system.seed_moles(), legacy.seed_moles());
        assert_ne!(system.metadata(), legacy.metadata());
        // Independent decimal evaluation of the pinned analytical coefficients.
        let expected = [
            ("bicarbonate-association", 10.328_854_378_506_377),
            ("carbon-dioxide-association", 16.680_718_528_669_83),
            ("water-dissociation", -13.999_530_722_624_347),
        ];
        assert_eq!(system.reactions().len(), expected.len());
        for ((thermal, fixed), (id, log10_k)) in system
            .reactions()
            .iter()
            .zip(legacy.reactions())
            .zip(expected)
        {
            assert_eq!(thermal.id, id);
            assert_eq!(thermal.stoichiometry, fixed.stoichiometry);
            assert!((thermal.log10_k - log10_k).abs() < 5e-13);
            assert!((thermal.log10_k - fixed.log10_k).abs() > 1e-4);
        }
    }

    #[test]
    fn reaction_enthalpy_matches_temperature_derivative_of_assembled_log_k() {
        let step = 0.001;
        for t in [288.5_f64, 298.15, 312.5] {
            let lower = assemble(t - step, 0.001);
            let upper = assemble(t + step, 0.001);
            for (lo, hi) in lower.reactions().iter().zip(upper.reactions()) {
                let expected = MOLAR_GAS_CONSTANT * t.powi(2) * LN_10 * (hi.log10_k - lo.log10_k)
                    / (2.0 * step);
                let actual =
                    reaction_enthalpy_j_per_mol(&lo.id, Temperature::new(t).unwrap()).unwrap();
                assert!((actual - expected).abs() < 0.001, "{}", lo.id);
            }
        }
    }

    #[test]
    fn thermal_domain_is_inclusive_and_each_assembly_has_an_exact_state() {
        let [min, max] = TEMPERATURE_RANGE_K;
        let pressure = Pressure::new(PRESSURE_PA).unwrap();
        let wrong_pressure = Pressure::new(PRESSURE_PA.next_up()).unwrap();
        for t in [min, max] {
            let temperature = Temperature::new(t).unwrap();
            let other_temperature = Temperature::new(t.next_up()).unwrap();
            let system = assemble(t, 0.0);
            assert_eq!(system.reactions().len(), 1);
            assert_eq!(system.reactions()[0].id, "water-dissociation");
            let domain = system.domain();
            assert!(domain.validate(temperature, pressure, 0.0).is_ok());
            assert!(domain.validate(other_temperature, pressure, 0.0).is_err());
            assert!(matches!(
                assemble_co2_water_at(temperature, wrong_pressure, 1.0, 0.0),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
            assert!(matches!(
                assemble_co2_water_at(temperature, pressure, 1.0, 0.02),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
            assert!(reaction_enthalpy_j_per_mol("water-dissociation", temperature).is_ok());
            assert!(matches!(
                reaction_enthalpy_j_per_mol("unknown", temperature),
                Err(CalculationError::MissingParameter(_))
            ));
        }
        for t in [min.next_down(), max.next_up()] {
            let temperature = Temperature::new(t).unwrap();
            assert!(matches!(
                assemble_co2_water_at(temperature, pressure, 1.0, 0.0),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
            assert!(matches!(
                reaction_enthalpy_j_per_mol("water-dissociation", temperature),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
        }
    }
}
