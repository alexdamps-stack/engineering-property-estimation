//! Component-resolved, homogeneous aqueous KCl streams near ambient conditions.

use std::sync::Arc;

use thermo_data::kcl_water::{
    KCL_BRINE_DATA_VERSION, KCL_BRINE_MOLALITY_RANGE, KCL_BRINE_PRESSURE_RANGE_PA,
    KCL_BRINE_TEMPERATURE_RANGE_K, KCL_COMPONENT_ID, KCL_MOLAR_MASS_KG_MOL,
    KCL_WATER_CALORIC_SOURCE, KCL_WATER_SATURATION_SOURCE, WATER_MOLAR_MASS_KG_MOL,
};
use thermo_models::kcl_water::{
    BrineIsobar, BrineLiquid, saturation_mass_fraction, validate_brine_conditions,
    validate_brine_molality,
};
use thermo_solvers::kcl_water::brine_ph;
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError as Error, CaloricReference, DataMetadata,
    Diagnostic, DiagnosticSeverity, InputError, MOLAR_GAS_CONSTANT, ModelMetadata, Phase,
    ValidityStatus,
};

use crate::{
    Convergence, CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage,
    PhaseProperties, TransportProperties,
};

/// A specified aqueous liquid branch. Above equilibrium solubility, it describes
/// the prepared, metastable feed to a crystallizer.
#[derive(Debug)]
pub struct KclBrinePackage {
    identity: Arc<()>,
    components: Vec<String>,
    water_index: usize,
    temperature: [f64; 2],
}

impl KclBrinePackage {
    pub const LABEL: &str = "KCl-Brine";
    pub const COMPONENTS: [&str; 2] = ["water", KCL_COMPONENT_ID];
    pub const ROSTER_REQUIREMENT: &str = "KCl-Brine requires exactly water and potassium_chloride.";
    pub const TEMPERATURE_RANGE_K: [f64; 2] = KCL_BRINE_TEMPERATURE_RANGE_K;
    pub const PRESSURE_RANGE_PA: [f64; 2] = KCL_BRINE_PRESSURE_RANGE_PA;
    pub const MOLALITY_RANGE: [f64; 2] = KCL_BRINE_MOLALITY_RANGE;
    pub const REFERENCE: &str = "kcl-brine-water-liquid-kcl-crystal-298k";

    pub fn accepts_roster(components: &[String]) -> bool {
        components.len() == Self::COMPONENTS.len()
            && Self::COMPONENTS
                .iter()
                .all(|id| components.iter().any(|c| c == id))
    }

    pub fn new(components: Vec<String>, temperature: [f64; 2]) -> Result<Self, Error> {
        if !Self::accepts_roster(&components) {
            return Err(Error::MissingParameter(Self::ROSTER_REQUIREMENT.into()));
        }
        let [lo, hi] = Self::TEMPERATURE_RANGE_K;
        if !temperature.into_iter().all(|t| (lo..=hi).contains(&t))
            || temperature[0] >= temperature[1]
        {
            return Err(Error::OutsideValidityDomain(format!(
                "KCl-Brine requires ordered temperature bounds within {lo}–{hi} K"
            )));
        }
        Ok(Self {
            water_index: usize::from(components[1] == "water"),
            identity: Arc::new(()),
            components,
            temperature,
        })
    }

    pub fn model_metadata() -> ModelMetadata {
        ModelMetadata {
            identifier: Self::LABEL.into(),
            implementation_version: "binary-liquid-v1".into(),
            formulation: "Homogeneous binary liquid with integral KCl solution enthalpy and integrated solution heat capacity".into(),
        }
    }

    pub fn data_metadata() -> DataMetadata {
        DataMetadata {
            identifier: "KCl/water solubility, calorimetry and density".into(),
            version: KCL_BRINE_DATA_VERSION.into(),
            source: format!(
                "{KCL_WATER_SATURATION_SOURCE}; {KCL_WATER_CALORIC_SOURCE}; Archer (1999), Eq. 23 and Table 4; Laliberté (2009), density; IAPWS-IF97 water volume"
            ),
        }
    }

    pub fn caloric_reference() -> CaloricReference {
        CaloricReference {
            identifier: Self::REFERENCE.into(),
            definition: "Pure liquid water and crystalline KCl each have zero enthalpy at 298.15 K and 1 bar. Solution enthalpy includes integral dissolution enthalpy, in J per apparent mixture mole. Entropy is the fixed-composition thermal increment from 298.15 K, in J/(mol K).".into(),
        }
    }

    fn molality(&self, fractions: &[f64]) -> Result<f64, Error> {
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
        validate_brine_molality(
            fractions[1 - self.water_index]
                / (fractions[self.water_index] * WATER_MOLAR_MASS_KG_MOL),
        )
    }

    fn validate_temperature(&self, temperature_k: f64) -> Result<(), Error> {
        let [lo, hi] = self.temperature;
        if !(lo..=hi).contains(&temperature_k) {
            return Err(Error::OutsideValidityDomain(format!(
                "KCl-Brine temperature {temperature_k} K is outside the configured interval {lo}–{hi} K"
            )));
        }
        Ok(())
    }

    fn state(
        fractions: &[f64],
        pressure_pa: f64,
        liquid: BrineLiquid,
        iterations: usize,
        scaled_energy_residual: Option<f64>,
    ) -> EquilibriumState {
        let temperature_k = liquid.temperature_k;
        let molar_volume = liquid.molar_mass_kg_mol / liquid.density_kg_m3;
        let mut diagnostics = vec![Diagnostic {
            code: "KCL-BRINE-LIQUID-BRANCH".into(),
            severity: DiagnosticSeverity::Information,
            message: "Homogeneous liquid at the entered composition. Density is an engineering estimate. Entropy reports the fixed-composition thermal increment. Phase equilibrium and fugacities are unavailable.".into(),
        }];
        if liquid.supersaturated {
            diagnostics.push(Diagnostic {
                code: "KCL-BRINE-SUPERSATURATED".into(),
                severity: DiagnosticSeverity::Warning,
                message: "The entered dissolved KCl exceeds equilibrium solubility. This is a metastable liquid feed. Crystal formation requires a crystallizer.".into(),
            });
        }
        if liquid.density_extrapolated {
            diagnostics.push(Diagnostic {
                code: "KCL-BRINE-DENSITY-EXTRAPOLATED".into(),
                severity: DiagnosticSeverity::Warning,
                message: "KCl exceeds the density fit limit of 26.428 mass %. Density uses a short extension of that correlation.".into(),
            });
        }
        EquilibriumState {
            temperature_k,
            pressure_pa,
            mole_fractions: fractions.to_vec(),
            phases: vec![EquilibriumPhase {
                speciation: None,
                phase: Phase::Liquid,
                phase_fraction: 1.0,
                composition: fractions.to_vec(),
                state: PhaseProperties {
                    temperature_k,
                    pressure_pa,
                    compressibility: pressure_pa * molar_volume
                        / (MOLAR_GAS_CONSTANT * temperature_k),
                    molar_volume,
                    mass_density: liquid.density_kg_m3,
                    ln_fugacity_coefficients: Vec::new(),
                    residual_enthalpy: 0.0,
                    enthalpy: liquid.enthalpy_j_mol,
                    entropy: liquid.sensible_entropy_j_mol_k,
                    cp: liquid.cp_j_mol_k,
                    cv: None,
                    speed_of_sound: None,
                    dynamic_viscosity: None,
                    thermal_conductivity: None,
                    transport: None,
                    model: Self::model_metadata(),
                    data: Self::data_metadata(),
                    caloric_reference: Self::caloric_reference(),
                    validity: if liquid.supersaturated {
                        ValidityStatus::Unassessed
                    } else {
                        ValidityStatus::WithinDeclaredDomain
                    },
                    inferred_regression_interval: false,
                },
            }],
            iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: 0.0,
                max_component_balance_residual: Some(0.0),
                scaled_energy_residual,
                scaled_entropy_residual: None,
            },
            diagnostics,
        }
    }
}

impl FlowsheetPackage for KclBrinePackage {
    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.components.iter().map(String::as_str).collect()
    }

    fn component_molar_masses_kg_mol(&self) -> Result<Vec<f64>, Error> {
        let mut masses = vec![KCL_MOLAR_MASS_KG_MOL; 2];
        masses[self.water_index] = WATER_MOLAR_MASS_KG_MOL;
        Ok(masses)
    }

    fn temperature_interval(&self) -> [f64; 2] {
        self.temperature
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), Error> {
        self.molality(fractions).map(|_| ())
    }

    fn kcl_saturation_mass_fraction(
        &self,
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<f64, Error> {
        self.validate_temperature(temperature_k)?;
        validate_brine_conditions(temperature_k, pressure_pa)?;
        saturation_mass_fraction(temperature_k)
    }

    fn tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EquilibriumState, Error> {
        thermo_types::performance::Work::TpRequest.record();
        self.validate_temperature(temperature_k)?;
        let liquid = BrineIsobar::new(self.molality(fractions)?, pressure_pa)?.at(temperature_k)?;
        Ok(Self::state(fractions, pressure_pa, liquid, 0, None))
    }

    fn ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<EquilibriumState, Error> {
        thermo_types::performance::Work::PhRequest.record();
        let isobar = BrineIsobar::new(self.molality(fractions)?, pressure_pa)?;
        let (liquid, iterations) = brine_ph(isobar, self.temperature, enthalpy)?;
        let residual = (liquid.enthalpy_j_mol - enthalpy) / enthalpy.abs().max(1.0);
        Ok(Self::state(
            fractions,
            pressure_pa,
            liquid,
            iterations,
            Some(residual),
        ))
    }

    fn cubic(&self) -> Result<&CubicPackage, Error> {
        Err(Error::UnsupportedCapability(
            "KCl-Brine has no cubic equation of state".into(),
        ))
    }

    fn transport(&self, _phase: &EquilibriumPhase) -> Result<TransportProperties, Error> {
        Err(Error::UnsupportedCapability(
            "KCl-Brine liquid transport".into(),
        ))
    }
}
