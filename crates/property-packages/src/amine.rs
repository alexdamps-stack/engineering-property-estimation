//! Experimental package for a bounded aqueous MEA pressure-only estimate.

use std::sync::Arc;

use thermo_data::aqueous::solvent::mea_chemistry;
use thermo_models::mea_pressure_screen::{self, MeaPressureEstimate, estimate_co2_pressure};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError, DataMetadata, InputError, ModelMetadata,
};

use crate::{
    CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage, TransportProperties,
};

/// CO₂ partial-pressure screening result with the derived apparent basis.
#[derive(Debug, Clone, PartialEq)]
pub struct EquilibriumCo2PartialPressure {
    pub estimate: MeaPressureEstimate,
    pub unloaded_mea_mass_fraction: f64,
    pub co2_loading_mol_per_mol: f64,
    pub model: ModelMetadata,
    pub data: DataMetadata,
}

/// Ternary water/MEA/CO₂ package with no flash or caloric capabilities.
#[derive(Debug)]
pub struct AminePackage {
    identity: Arc<()>,
    components: Vec<String>,
    // Positions of water, MEA and CO₂ in project order.
    indices: [usize; 3],
    solvent_molar_masses_kg_per_mol: [f64; 2],
}

impl AminePackage {
    pub const LABEL: &str = "Amine Package — Experimental";
    pub const COMPONENTS: [&str; 3] = ["water", "monoethanolamine", "carbon-dioxide"];
    pub const TEMPERATURE_RANGE_K: [f64; 2] = mea_pressure_screen::TEMPERATURE_RANGE_K;
    pub const LOADING_RANGE: [f64; 2] = mea_pressure_screen::LOADING_RANGE;
    pub const SCREENING_FACTOR: f64 = mea_pressure_screen::SCREENING_FACTOR;
    pub const NOMINAL_MEA_MASS_FRACTION: f64 = 0.30;
    /// Numerical composition allowance for a nominal 30 wt% unloaded solvent.
    pub const MEA_MASS_FRACTION_TOLERANCE: f64 = 1e-6;
    /// Only roundoff in the derived endpoint ratio is allowed.
    pub const LOADING_ROUNDOFF_TOLERANCE: f64 = 1e-12;
    pub const ROSTER_REQUIREMENT: &str =
        "Amine Package — Experimental requires exactly water, monoethanolamine and carbon-dioxide.";
    pub const SOLVE_LIMITATION: &str = "Amine Package — Experimental provides CO₂ partial-pressure screening only. Flowsheet solve requires TP and PH, which are unavailable.";

    pub fn new(components: Vec<String>) -> Result<Self, CalculationError> {
        if components.len() != Self::COMPONENTS.len() {
            return Err(roster_error());
        }
        let [Some(water), Some(amine), Some(carbon)] =
            Self::COMPONENTS.map(|id| components.iter().position(|candidate| candidate == id))
        else {
            return Err(roster_error());
        };
        Ok(Self {
            identity: Arc::new(()),
            components,
            indices: [water, amine, carbon],
            solvent_molar_masses_kg_per_mol: mea_chemistry()?.solvent_molar_masses_kg_per_mol(),
        })
    }

    pub fn model_metadata() -> ModelMetadata {
        ModelMetadata {
            identifier: "amine-mea-co2-pressure-screen".into(),
            implementation_version: "1".into(),
            formulation: "Experimental log partial-pressure interpolation in apparent loading and reciprocal temperature on the nominal 30 wt% unloaded MEA basis".into(),
        }
    }

    pub fn data_metadata() -> DataMetadata {
        DataMetadata {
            identifier: "ccsi-hysys-mea-pressure-screen".into(),
            version: "1".into(),
            source: "CCSI Aspen Plus V10 Table 1 and AspenTech HYSYS Figure 4; see docs/mea-pressure-estimate.md. Solvent molar masses from data/source-extracts/aqueous-mea-v1.json.".into(),
        }
    }

    fn solvent_basis(&self, fractions: &[f64]) -> Result<(f64, f64), CalculationError> {
        if fractions.len() != Self::COMPONENTS.len() {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("apparent mole fraction").into());
        }
        if fractions.iter().any(|&x| x < 0.0) {
            return Err(InputError::Negative("apparent mole fraction").into());
        }
        if (fractions.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        let [water, amine, carbon] = self.indices.map(|i| fractions[i]);
        if water == 0.0 || amine == 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "Both water and monoethanolamine must be present in the apparent liquid.".into(),
            ));
        }
        let [mw_water, mw_amine] = self.solvent_molar_masses_kg_per_mol;
        let amine_mass = amine * mw_amine;
        let unloaded_mass_fraction = amine_mass / (water * mw_water + amine_mass);
        if (unloaded_mass_fraction - Self::NOMINAL_MEA_MASS_FRACTION).abs()
            > Self::MEA_MASS_FRACTION_TOLERANCE
            || !unloaded_mass_fraction.is_finite()
        {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "Unloaded MEA must be 30 wt% on a CO₂-free water/MEA basis (±0.0001 wt%). Entered: {:.6} wt%.",
                100.0 * unloaded_mass_fraction,
            )));
        }
        let loading = carbon / amine;
        let [lo, hi] = Self::LOADING_RANGE;
        let tolerance = Self::LOADING_ROUNDOFF_TOLERANCE;
        if !(lo - tolerance..=hi + tolerance).contains(&loading) {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "Apparent loading must be {lo:.2}–{hi:.2} mol CO₂/mol MEA. Entered: {loading:.6} mol/mol."
            )));
        }
        Ok((unloaded_mass_fraction, loading))
    }
}

fn roster_error() -> CalculationError {
    CalculationError::OutsideValidityDomain(AminePackage::ROSTER_REQUIREMENT.into())
}

fn unsupported(operation: &str) -> CalculationError {
    CalculationError::UnsupportedCapability(format!(
        "{} does not provide {operation}; only CO₂ partial-pressure screening is available.",
        AminePackage::LABEL,
    ))
}

impl FlowsheetPackage for AminePackage {
    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.components.iter().map(String::as_str).collect()
    }

    fn temperature_interval(&self) -> [f64; 2] {
        Self::TEMPERATURE_RANGE_K
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.solvent_basis(fractions).map(|_| ())
    }

    fn require_flowsheet_equilibrium(&self) -> Result<(), CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            Self::SOLVE_LIMITATION.into(),
        ))
    }

    fn supports_equilibrium_co2_partial_pressure(&self) -> bool {
        true
    }

    fn equilibrium_co2_partial_pressure(
        &self,
        fractions: &[f64],
        temperature_k: f64,
    ) -> Result<EquilibriumCo2PartialPressure, CalculationError> {
        let (unloaded_mea_mass_fraction, co2_loading_mol_per_mol) =
            self.solvent_basis(fractions)?;
        let [lo, hi] = Self::LOADING_RANGE;
        Ok(EquilibriumCo2PartialPressure {
            estimate: estimate_co2_pressure(temperature_k, co2_loading_mol_per_mol.clamp(lo, hi))?,
            unloaded_mea_mass_fraction,
            co2_loading_mol_per_mol,
            model: Self::model_metadata(),
            data: Self::data_metadata(),
        })
    }

    fn tp(&self, _: &[f64], _: f64, _: f64) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        Err(unsupported("TP flash"))
    }

    fn ph(&self, _: &[f64], _: f64, _: f64) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        Err(unsupported("PH flash"))
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Err(unsupported("cubic EOS operations"))
    }

    fn transport(&self, _: &EquilibriumPhase) -> Result<TransportProperties, CalculationError> {
        Err(unsupported("phase transport"))
    }
}
