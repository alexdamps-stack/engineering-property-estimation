//! Ordinary-water properties for utilities on the native IF97 caloric reference.

use thermo_models::if97::{If97Properties, If97Region, If97Saturation, If97Water};
use thermo_solvers::if97::{If97PhState, if97_ph};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, InputError, MassFlow, ModelMetadata,
    Pressure, SpecificEnthalpy, Temperature, ValidityStatus,
};

pub use thermo_models::if97::{
    IF97_PRESSURE_RANGE_PA, IF97_TEMPERATURE_RANGE_K, IF97_TP_SATURATION_BAND_K,
};

#[derive(Debug, Clone, Copy)]
pub enum WaterStateSpec {
    Tp(Temperature),
    Ph(SpecificEnthalpy),
    Saturated(SaturationInput),
}

#[derive(Debug, Clone, Copy)]
pub enum SaturationInput {
    SaturatedLiquid,
    SaturatedVapor,
    /// Vapor mass divided by total mass, in 0..=1.
    Quality(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterPhase {
    Liquid,
    WetSteam,
    Vapor,
}

#[derive(Debug, Clone, Copy)]
pub struct WaterPhConvergence {
    pub iterations: usize,
    /// Calculated minus specified mass-specific enthalpy in J/kg.
    pub enthalpy_residual_j_kg: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct WaterUtilityState {
    temperature: Temperature,
    pressure: Pressure,
    phase: WaterPhase,
    quality: Option<f64>,
    specific_volume_m3_kg: f64,
    enthalpy: SpecificEnthalpy,
    cp_j_kg_k: Option<f64>,
    ph_convergence: Option<WaterPhConvergence>,
}

impl WaterUtilityState {
    pub fn temperature(self) -> Temperature {
        self.temperature
    }

    pub fn pressure(self) -> Pressure {
        self.pressure
    }

    pub fn phase(self) -> WaterPhase {
        self.phase
    }

    /// Saturated vapor mass fraction, including 0 and 1 at the endpoints.
    pub fn quality(self) -> Option<f64> {
        self.quality
    }

    pub fn enthalpy(self) -> SpecificEnthalpy {
        self.enthalpy
    }

    pub fn density_kg_m3(self) -> f64 {
        self.specific_volume_m3_kg.recip()
    }

    /// Isobaric heat capacity of a single phase, including saturated endpoints.
    /// Undefined for the equilibrium wet state, where isobaric heating changes quality.
    pub fn cp_j_kg_k(self) -> Option<f64> {
        self.cp_j_kg_k
    }

    pub fn ph_convergence(self) -> Option<WaterPhConvergence> {
        self.ph_convergence
    }

    pub fn validity(self) -> ValidityStatus {
        ValidityStatus::WithinDeclaredDomain
    }

    fn single_phase(region: If97Region, state: If97Properties) -> Result<Self, Error> {
        Ok(Self {
            temperature: state.temperature,
            pressure: state.pressure,
            phase: match region {
                If97Region::Liquid => WaterPhase::Liquid,
                If97Region::Vapor => WaterPhase::Vapor,
            },
            quality: None,
            specific_volume_m3_kg: state.specific_volume_m3_kg,
            enthalpy: SpecificEnthalpy::new(state.enthalpy_j_kg)?,
            cp_j_kg_k: Some(state.cp_j_kg_k),
            ph_convergence: None,
        })
    }

    fn saturated(states: If97Saturation, quality: f64) -> Result<Self, Error> {
        let mut state = if quality == 0.0 {
            Self::single_phase(If97Region::Liquid, states.liquid)?
        } else if quality == 1.0 {
            Self::single_phase(If97Region::Vapor, states.vapor)?
        } else {
            let h = states.liquid.enthalpy_j_kg
                + quality * (states.vapor.enthalpy_j_kg - states.liquid.enthalpy_j_kg);
            Self {
                temperature: states.liquid.temperature,
                pressure: states.liquid.pressure,
                phase: WaterPhase::WetSteam,
                quality: None,
                specific_volume_m3_kg: (1.0 - quality) * states.liquid.specific_volume_m3_kg
                    + quality * states.vapor.specific_volume_m3_kg,
                enthalpy: SpecificEnthalpy::new(h)?,
                cp_j_kg_k: None,
                ph_convergence: None,
            }
        };
        state.quality = Some(quality);
        Ok(state)
    }
}

/// Pure water and steam with typed SI inputs. A site may assign any supported
/// absolute pressure to each steam header.
#[derive(Debug, Clone, Copy)]
pub struct WaterUtilityPackage(If97Water);

impl WaterUtilityPackage {
    pub fn new() -> Result<Self, Error> {
        Ok(Self(If97Water::new()?))
    }

    pub fn model_metadata(self) -> ModelMetadata {
        self.0.model_metadata()
    }

    pub fn data_metadata(self) -> DataMetadata {
        self.0.data_metadata()
    }

    pub fn caloric_reference(self) -> CaloricReference {
        self.0.caloric_reference()
    }

    pub fn saturation_temperature(self, pressure: Pressure) -> Result<Temperature, Error> {
        Ok(self.0.isobar(pressure)?.saturation_temperature())
    }

    pub fn saturation_pressure(self, temperature: Temperature) -> Result<Pressure, Error> {
        self.0.saturation_pressure(temperature)
    }

    pub fn evaluate(
        self,
        pressure: Pressure,
        spec: WaterStateSpec,
    ) -> Result<WaterUtilityState, Error> {
        let isobar = self.0.isobar(pressure)?;
        match spec {
            WaterStateSpec::Tp(temperature) => {
                let (region, properties) = isobar.tp(temperature)?;
                WaterUtilityState::single_phase(region, properties)
            }
            WaterStateSpec::Saturated(input) => {
                let quality = match input {
                    SaturationInput::SaturatedLiquid => 0.0,
                    SaturationInput::SaturatedVapor => 1.0,
                    SaturationInput::Quality(quality) => quality,
                };
                if !quality.is_finite() {
                    return Err(InputError::NonFinite("steam vapor mass quality").into());
                }
                if !(0.0..=1.0).contains(&quality) {
                    return Err(Error::OutsideValidityDomain(
                        "IAPWS-IF97 steam vapor mass quality must be between 0 and 1 inclusive"
                            .into(),
                    ));
                }
                WaterUtilityState::saturated(isobar.saturation()?, quality)
            }
            WaterStateSpec::Ph(enthalpy) => {
                let result = if97_ph(isobar, enthalpy)?;
                let mut state = match result.state {
                    If97PhState::SinglePhase(region, properties) => {
                        WaterUtilityState::single_phase(region, properties)?
                    }
                    If97PhState::Saturated(saturation, quality) => {
                        WaterUtilityState::saturated(saturation, quality)?
                    }
                };
                state.ph_convergence = Some(WaterPhConvergence {
                    iterations: result.iterations,
                    enthalpy_residual_j_kg: state.enthalpy.value() - enthalpy.value(),
                });
                Ok(state)
            }
        }
    }

    /// Apply the liquid-only constraint for plain cooling water or condensate.
    pub fn liquid_water(
        self,
        pressure: Pressure,
        spec: WaterStateSpec,
    ) -> Result<WaterUtilityState, Error> {
        let state = self.evaluate(pressure, spec)?;
        if state.phase() != WaterPhase::Liquid {
            return Err(Error::OutsideValidityDomain(
                "IAPWS-IF97 cooling water or condensate requires liquid water. Specify a subcooled state or the saturated-liquid endpoint".into(),
            ));
        }
        Ok(state)
    }

    /// Apply the vapor-containing constraint for a steam supply.
    pub fn steam_supply(
        self,
        pressure: Pressure,
        spec: WaterStateSpec,
    ) -> Result<WaterUtilityState, Error> {
        let state = self.evaluate(pressure, spec)?;
        if state.phase() == WaterPhase::Liquid {
            return Err(Error::OutsideValidityDomain(
                "IAPWS-IF97 steam supply requires wet, saturated vapor, or superheated steam"
                    .into(),
            ));
        }
        Ok(state)
    }

    /// Signed W into the process for one utility mass flow with explicit supply
    /// and return states. Heating is positive and cooling is negative.
    pub fn duty_to_process_w(
        self,
        supply: WaterUtilityState,
        return_state: WaterUtilityState,
        flow: MassFlow,
    ) -> Result<f64, Error> {
        let duty = flow.value() * (supply.enthalpy().value() - return_state.enthalpy().value());
        if !duty.is_finite() {
            return Err(Error::NumericalFailure(
                "IAPWS-IF97 utility duty overflow".into(),
            ));
        }
        Ok(duty)
    }
}
