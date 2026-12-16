//! Bounded reactive MEA equilibrium on an apparent component basis.

use std::sync::{Arc, OnceLock};

use thermo_data::enrtl::mixed::{EnrtlSpeciesRole, reduced_mea_water_pdh};
use thermo_data::reactive_mea::LOADED_VOLUME_FIT_MAX_K;
use thermo_models::RootSelection;
use thermo_solvers::speciation::{MeaCaptureScreen, REDUCED_MEA_SPECIES_IDS};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError as Error, CaloricReference, DataMetadata,
    Diagnostic, DiagnosticSeverity, InputError, MOLAR_GAS_CONSTANT as R, ModelMetadata, Phase,
    Pressure, Temperature, ValidityStatus, performance::Work,
};

use crate::{
    Convergence, CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage,
    LiquidSpeciationDescriptor, LiquidSpeciesDescriptor, PhaseProperties, TransportProperties,
};

mod liquid;
mod ph;
mod vapor;

use vapor::IdealVapor;

/// One reactive eNRTL liquid and one ideal vapor. Liquid states require
/// 20–40 wt% unloaded MEA and 0–0.60 mol CO₂/mol MEA. Nitrogen and oxygen
/// partition entirely to the vapor. The liquid's minimum temperature is 303.15 K.
#[derive(Debug)]
pub struct ReactiveMeaPackage {
    identity: Arc<()>,
    components: Vec<String>,
    // Positions of water, MEA, carbon dioxide, nitrogen and oxygen.
    indices: [usize; 5],
    temperature: [f64; 2],
    screen: MeaCaptureScreen,
    vapor: IdealVapor,
}

impl ReactiveMeaPackage {
    pub const LABEL: &str = "Reactive-MEA";
    pub const COMPONENTS: [&str; 5] = [
        "water",
        "monoethanolamine",
        "carbon-dioxide",
        "nitrogen",
        "oxygen",
    ];
    /// True liquid species in the order returned by equilibrium results.
    pub const LIQUID_SPECIES_IDS: [&str; 6] = REDUCED_MEA_SPECIES_IDS;
    pub const TEMPERATURE_RANGE_K: [f64; 2] = [283.15, 403.15];
    pub const LIQUID_TEMPERATURE_RANGE_K: [f64; 2] = MeaCaptureScreen::LIQUID_TEMPERATURE_RANGE_K;
    pub const PRESSURE_RANGE_PA: [f64; 2] = MeaCaptureScreen::LIQUID_PRESSURE_RANGE_PA;
    pub const UNLOADED_MEA_WT_PERCENT: [f64; 2] = [
        100.0 * MeaCaptureScreen::UNLOADED_MEA_MASS_FRACTION[0],
        100.0 * MeaCaptureScreen::UNLOADED_MEA_MASS_FRACTION[1],
    ];
    pub const LIQUID_CO2_LOADING: [f64; 2] = MeaCaptureScreen::LIQUID_CO2_LOADING;
    pub const ROSTER_REQUIREMENT: &str = "Aqueous MEA capture requires exactly water, monoethanolamine, carbon dioxide, nitrogen and oxygen.";
    pub const REFERENCE: &str = "reactive-mea-ideal-gas-298k-1bar";

    pub(crate) fn speciation_descriptor() -> &'static LiquidSpeciationDescriptor {
        static DESCRIPTOR: OnceLock<LiquidSpeciationDescriptor> = OnceLock::new();
        DESCRIPTOR.get_or_init(|| {
            let data = reduced_mea_water_pdh();
            let water_id = &data.species[data.water_index].id;
            let EnrtlSpeciesRole::Solvent(Some(water)) = data.species[data.water_index].role else {
                unreachable!("the reduced MEA dataset defines water as the reference solvent");
            };
            let species = Self::LIQUID_SPECIES_IDS
                .into_iter()
                .map(|id| {
                    let record = data
                        .species
                        .iter()
                        .find(|species| species.id.as_str() == id)
                        .expect("the reduced MEA dataset defines every true species");
                    let charge = match record.role {
                        EnrtlSpeciesRole::Ion(charge) => charge,
                        EnrtlSpeciesRole::Solvent(_) | EnrtlSpeciesRole::HenrySolute => 0,
                    };
                    LiquidSpeciesDescriptor { id, charge }
                })
                .collect::<Vec<_>>();
            let solvent = species
                .iter()
                .find(|species| species.id == water_id.as_str())
                .expect("the reduced MEA species include the reference solvent");
            LiquidSpeciationDescriptor {
                molality_solvent: Some((solvent.id, water.molar_mass_kg_per_mol)),
                molality_unit: "mol/kg liquid water",
                species,
                ph_unavailable_reason: Some("The reduced chemistry omits hydrogen ions."),
            }
        })
    }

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
        if temperature[0] >= temperature[1] || !temperature.iter().all(|t| (lo..=hi).contains(t)) {
            return Err(Error::OutsideValidityDomain(format!(
                "Reactive MEA requires ordered temperature bounds within {lo}–{hi} K"
            )));
        }
        let indices = Self::COMPONENTS.map(|id| {
            components
                .iter()
                .position(|c| c == id)
                .expect("validated Reactive MEA component IDs")
        });
        Ok(Self {
            identity: Arc::new(()),
            components,
            indices,
            temperature,
            screen: MeaCaptureScreen::new()?,
            vapor: IdealVapor::new()?,
        })
    }

    pub fn model_metadata() -> ModelMetadata {
        ModelMetadata {
            identifier: "reactive-mea-enrtl-ig".into(),
            implementation_version: "1".into(),
            formulation: "Six-species mixed eNRTL liquid with an apparent-mole Gibbs pressure term and a separate ideal vapor. Nitrogen and oxygen are insoluble.".into(),
        }
    }

    pub fn data_metadata() -> DataMetadata {
        DataMetadata {
            identifier: "reactive-mea-reduced-screen".into(),
            version: "1".into(),
            source: "DWSIM Plus guide six-species reduction, embedded pure water, Wanderley et al. MEA vapor pressure and Carroll et al. CO₂ Henry standard. Han et al. (je2010038) and Amundsen et al. (je900188m) ThermoML volume fit. Embedded ideal-gas correlations and Reid MEA heat capacity. See data/source-extracts/reduced-mea-capture-screen-v1.md and reactive-mea-volume-v1.md.".into(),
        }
    }

    pub fn caloric_reference() -> CaloricReference {
        CaloricReference {
            identifier: Self::REFERENCE.into(),
            definition: "Each pure ideal gas has h = s = 0 at 298.15 K and 100000 Pa. Vapor includes ideal entropy of mixing and pressure. Liquid includes reactive Gibbs and caloric departures on the apparent mole basis. Units are J/mol and J/(mol K).".into(),
        }
    }

    fn in_package_order(&self, canonical: [f64; 5]) -> Vec<f64> {
        let mut ordered = vec![0.0; 5];
        for (index, value) in self.indices.into_iter().zip(canonical) {
            ordered[index] = value;
        }
        ordered
    }

    fn composition(&self, fractions: &[f64]) -> Result<[f64; 5], Error> {
        if fractions.len() != 5 {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("Reactive MEA composition").into());
        }
        if fractions.iter().any(|&x| x < 0.0) {
            return Err(InputError::Negative("Reactive MEA composition").into());
        }
        let total: f64 = fractions.iter().sum();
        if (total - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        Ok(self.indices.map(|i| fractions[i] / total))
    }

    fn conditions(&self, t: f64, p: f64) -> Result<(Temperature, Pressure), Error> {
        let [lo, hi] = self.temperature;
        let [p_lo, p_hi] = Self::PRESSURE_RANGE_PA;
        let (temperature, pressure) = (Temperature::new(t)?, Pressure::new(p)?);
        if !(lo..=hi).contains(&t) || !(p_lo..=p_hi).contains(&p) {
            return Err(Error::OutsideValidityDomain(format!(
                "Reactive MEA requires {lo}–{hi} K and {p_lo}–{p_hi} Pa"
            )));
        }
        Ok((temperature, pressure))
    }

    fn tp_at(&self, z: [f64; 5], t: Temperature, p: Pressure) -> Result<EquilibriumState, Error> {
        let (phases, iterations, fugacity_residual) = self.flash_phases(z, t, p)?;
        let mole_fractions = self.in_package_order(z);
        let component_residual = mole_fractions
            .iter()
            .enumerate()
            .map(|(i, &overall)| {
                let reconstructed: f64 = phases
                    .iter()
                    .map(|a| a.phase_fraction * a.composition[i])
                    .sum();
                (reconstructed - overall).abs()
            })
            .fold(0.0, f64::max);
        let mut diagnostics = vec![Diagnostic {
            code: "REACTIVE-MEA-EXPERIMENTAL".into(),
            severity: DiagnosticSeverity::Warning,
            message: "Experimental phase equilibrium and calorics using reduced MEA chemistry, ideal vapor, and insoluble nitrogen and oxygen.".into(),
        }];
        if phases
            .iter()
            .any(|a| a.phase == Phase::Liquid && a.state.validity == ValidityStatus::Extrapolated)
        {
            let message = if t.value() > LOADED_VOLUME_FIT_MAX_K {
                "The reduced reaction constants and the loaded liquid volume increment extend above their source fit temperatures."
            } else {
                "The reduced reaction constants extend above their source fit temperatures."
            };
            diagnostics.push(Diagnostic {
                code: "REACTIVE-MEA-SOURCE-TEMPERATURE-EXTENSION".into(),
                severity: DiagnosticSeverity::Warning,
                message: message.into(),
            });
        }
        Ok(EquilibriumState {
            temperature_k: t.value(),
            pressure_pa: p.value(),
            mole_fractions,
            phases,
            iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: fugacity_residual,
                max_component_balance_residual: Some(component_residual),
                scaled_energy_residual: None,
                scaled_entropy_residual: None,
            },
            diagnostics,
        })
    }

    fn flash_phases(
        &self,
        z: [f64; 5],
        t: Temperature,
        p: Pressure,
    ) -> Result<(Vec<EquilibriumPhase>, usize, f64), Error> {
        let all_vapor = || Ok((vec![self.vapor_phase(z, t, p)?], 0, 0.0));
        let below_water_saturation =
            z[0] * p.value() <= self.screen.water_saturation_pressure(t)? * (1.0 + 1e-10);
        if z[1] == 0.0 {
            return if below_water_saturation {
                all_vapor()
            } else {
                Err(unsupported("amine-free water condensation"))
            };
        }
        let can_test_dew = z[0] > 0.0 && below_water_saturation;
        // Test the dew limit first for likely vapor outlets, including the
        // treated gas with its equilibrium trace of MEA.
        let test_dew_first = can_test_dew && z[1] < 1e-3;
        if test_dew_first && self.screen.bounded_vapor_stable(z, t, p)? {
            return all_vapor();
        }
        let (stage, volume, iterations) = match self.screen.bounded_tp_stage(z, t, p) {
            Ok(split) => split,
            Err(error @ (Error::OutsideValidityDomain(_) | Error::NonConvergence(_))) => {
                return if can_test_dew
                    && !test_dew_first
                    && self.screen.bounded_vapor_stable(z, t, p)?
                {
                    all_vapor()
                } else {
                    Err(error)
                };
            }
            Err(error) => return Err(error),
        };
        let [water, mea, carbon] = stage.liquid_moles;
        let mut phases = vec![self.liquid_phase(
            [water, mea, carbon, 0.0, 0.0],
            t,
            p,
            Some((&stage.liquid, volume)),
        )?];
        if stage.vapor_moles.iter().any(|&n| n > 0.0) {
            phases.push(self.vapor_phase(stage.vapor_moles, t, p)?);
        }
        Ok((phases, iterations, stage.max_ln_fugacity_residual))
    }

    fn phase_properties(
        &self,
        x: [f64; 5],
        t: Temperature,
        p: Pressure,
        model: ModelMetadata,
        departures: Departures,
    ) -> Result<PhaseProperties, Error> {
        let ideal = self.vapor.at(x, t, p)?;
        let molar_volume = departures.volume;
        let enthalpy = ideal.enthalpy + departures.enthalpy;
        let entropy = ideal.entropy + (departures.enthalpy - departures.gibbs) / t.value();
        let cp = ideal.heat_capacity + departures.cp;
        if ![molar_volume, enthalpy, entropy, cp]
            .into_iter()
            .all(f64::is_finite)
            || cp <= 0.0
            || molar_volume <= 0.0
        {
            return Err(Error::NumericalFailure(
                "Reactive MEA phase volume or calorics".into(),
            ));
        }
        Ok(PhaseProperties {
            temperature_k: t.value(),
            pressure_pa: p.value(),
            compressibility: p.value() * molar_volume / (R * t.value()),
            molar_volume,
            mass_density: self.vapor.molar_mass(x) / molar_volume,
            ln_fugacity_coefficients: self.in_package_order(departures.ln_phi),
            residual_enthalpy: departures.enthalpy,
            enthalpy,
            entropy,
            cp,
            cv: None,
            speed_of_sound: None,
            dynamic_viscosity: None,
            thermal_conductivity: None,
            transport: None,
            model,
            data: Self::data_metadata(),
            caloric_reference: Self::caloric_reference(),
            validity: ValidityStatus::WithinDeclaredDomain,
            inferred_regression_interval: false,
        })
    }
}

#[derive(Default)]
struct Departures {
    enthalpy: f64,
    gibbs: f64,
    cp: f64,
    volume: f64,
    ln_phi: [f64; 5],
}

impl FlowsheetPackage for ReactiveMeaPackage {
    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.components.iter().map(String::as_str).collect()
    }

    fn component_molar_masses_kg_mol(&self) -> Result<Vec<f64>, Error> {
        Ok(self.in_package_order(self.vapor.masses))
    }

    fn temperature_interval(&self) -> [f64; 2] {
        self.temperature
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), Error> {
        self.composition(fractions).map(|_| ())
    }

    fn tp(&self, fractions: &[f64], t: f64, p: f64) -> Result<EquilibriumState, Error> {
        Work::TpRequest.record();
        let (t, p) = self.conditions(t, p)?;
        self.tp_at(self.composition(fractions)?, t, p)
    }

    fn ph(&self, fractions: &[f64], p: f64, h: f64) -> Result<EquilibriumState, Error> {
        self.ph_from(fractions, p, h, f64::NAN)
    }

    fn ph_from(
        &self,
        fractions: &[f64],
        p: f64,
        h: f64,
        hint: f64,
    ) -> Result<EquilibriumState, Error> {
        Work::PhRequest.record();
        self.ph_at(self.composition(fractions)?, p, h, hint)
    }

    fn homogeneous(
        &self,
        fractions: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, Error> {
        let (t, p) = self.conditions(t, p)?;
        let x = self.composition(fractions)?;
        match root {
            RootSelection::SmallestVolume => Ok(self.liquid_phase(x, t, p, None)?.state),
            RootSelection::LargestVolume => Ok(self.vapor_phase(x, t, p)?.state),
            RootSelection::MinimumGibbs => {
                Err(unsupported("minimum-Gibbs homogeneous root selection"))
            }
        }
    }

    fn ln_fugacity_coefficients(
        &self,
        fractions: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, Error> {
        Ok(self
            .homogeneous(fractions, t, p, root)?
            .ln_fugacity_coefficients)
    }

    fn k_values(&self, _: &[f64], _: &[f64], _: f64, _: f64) -> Result<Vec<f64>, Error> {
        Err(unsupported(
            "a finite K-value vector including insoluble nitrogen and oxygen",
        ))
    }

    fn cubic(&self) -> Result<&CubicPackage, Error> {
        Err(unsupported("cubic EOS operations"))
    }

    fn transport(&self, _: &EquilibriumPhase) -> Result<TransportProperties, Error> {
        Err(unsupported("phase transport"))
    }
}

fn unsupported(operation: &str) -> Error {
    Error::UnsupportedCapability(format!(
        "{} does not provide {operation}",
        ReactiveMeaPackage::LABEL
    ))
}
