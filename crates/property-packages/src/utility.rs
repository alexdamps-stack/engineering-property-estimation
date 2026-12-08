//! Shared property calculations for thermal utility supply and return states.

use crate::utility_air::{
    AirCoolingCondensate, DryAirPackage, HumidAirPackage, HumidAirProperties, MoistureSpec,
};
use crate::water_utility::{SaturationInput, WaterPhase, WaterStateSpec, WaterUtilityPackage};
use crate::{AqueousGlycol, GlycolKind};
use serde::{Deserialize, Serialize};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, InputError, MassFlow, ModelMetadata,
    Pressure, SpecificEnthalpy, Temperature, ValidityStatus,
};

// IAPWS R7-97(2012), sections 3 and 8.2. The critical point has no distinct phases.
const SATURATION_PRESSURE_PA: std::ops::Range<f64> = 611.213..22_064_000.0;

/// Intended utility service for a duty-only energy stream.
///
/// These labels do not change the calculation or select a process package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilityService {
    /// Site-defined low-pressure steam.
    SteamLp,
    /// Site-defined medium-pressure steam.
    SteamMp,
    /// Site-defined high-pressure steam.
    SteamHp,
    /// Pure liquid water for a utility circuit.
    Water,
    /// Aqueous ethylene glycol coolant.
    EthyleneGlycol,
    /// Aqueous propylene glycol coolant.
    PropyleneGlycol,
    /// Standard dry air.
    DryAir,
    /// Humid air.
    HumidAir,
}

impl UtilityService {
    /// Supported planning labels, in display order.
    pub const ALL: [Self; 8] = [
        Self::SteamLp,
        Self::SteamMp,
        Self::SteamHp,
        Self::Water,
        Self::EthyleneGlycol,
        Self::PropyleneGlycol,
        Self::DryAir,
        Self::HumidAir,
    ];

    /// Stable identifier in project files.
    pub const fn key(self) -> &'static str {
        match self {
            Self::SteamLp => "steam_lp",
            Self::SteamMp => "steam_mp",
            Self::SteamHp => "steam_hp",
            Self::Water => "water",
            Self::EthyleneGlycol => "ethylene_glycol_water",
            Self::PropyleneGlycol => "propylene_glycol_water",
            Self::DryAir => "dry_air",
            Self::HumidAir => "humid_air",
        }
    }

    /// The service for a stored identifier.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.key() == key)
    }

    /// Display name used by the desktop and reports.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SteamLp => "LP steam",
            Self::SteamMp => "MP steam",
            Self::SteamHp => "HP steam",
            Self::Water => "Water / condensate",
            Self::EthyleneGlycol => "Cooling water with ethylene glycol",
            Self::PropyleneGlycol => "Cooling water with propylene glycol",
            Self::DryAir => "Dry air",
            Self::HumidAir => "Humid air",
        }
    }
}

/// A specified state in K and absolute Pa. Saturation choices specify pressure
/// and, for wet steam, vapor mass fraction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "condition", rename_all = "snake_case", deny_unknown_fields)]
pub enum UtilityState {
    /// Liquid water/condensate, aqueous glycol, or standard dry air, as selected by the service.
    TemperaturePressure {
        temperature_k: f64,
        pressure_pa: f64,
    },
    SaturatedSteam {
        pressure_pa: f64,
    },
    WetSteam {
        pressure_pa: f64,
        quality_mass_fraction: f64,
    },
    SuperheatedSteam {
        temperature_k: f64,
        pressure_pa: f64,
    },
    SaturatedCondensate {
        pressure_pa: f64,
    },
    HumidAir {
        temperature_k: f64,
        pressure_pa: f64,
        humidity_ratio_kg_kg_dry_air: f64,
    },
    /// Return from cooling at the supply pressure, with equilibrium drainage.
    HumidAirCoolingReturn {
        temperature_k: f64,
    },
}

impl UtilityState {
    fn validate(self, service: UtilityService, is_supply: bool) -> Result<(), &'static str> {
        use UtilityService::{
            DryAir, EthyleneGlycol, PropyleneGlycol, SteamHp, SteamLp, SteamMp, Water,
        };
        use UtilityState::*;

        match (service, self) {
            (SteamLp | SteamMp | SteamHp, SaturatedSteam { pressure_pa }) => {
                saturation_pressure(pressure_pa)
            }
            (SteamLp | SteamMp | SteamHp, SaturatedCondensate { pressure_pa }) if !is_supply => {
                saturation_pressure(pressure_pa)
            }
            (Water, SaturatedCondensate { pressure_pa }) => saturation_pressure(pressure_pa),
            (
                SteamLp | SteamMp | SteamHp,
                WetSteam {
                    pressure_pa,
                    quality_mass_fraction,
                },
            ) => {
                saturation_pressure(pressure_pa)?;
                open_fraction(quality_mass_fraction)
                    .then_some(())
                    .ok_or("wet steam quality must be greater than 0 and less than 1")
            }
            (
                SteamLp | SteamMp | SteamHp,
                SuperheatedSteam {
                    temperature_k,
                    pressure_pa,
                },
            )
            | (
                Water | EthyleneGlycol | PropyleneGlycol | DryAir,
                TemperaturePressure {
                    temperature_k,
                    pressure_pa,
                },
            ) => validate_tp(temperature_k, pressure_pa),
            (
                SteamLp | SteamMp | SteamHp,
                TemperaturePressure {
                    temperature_k,
                    pressure_pa,
                },
            ) if !is_supply => validate_tp(temperature_k, pressure_pa),
            (
                UtilityService::HumidAir,
                UtilityState::HumidAir {
                    temperature_k,
                    pressure_pa,
                    humidity_ratio_kg_kg_dry_air,
                },
            ) => {
                validate_tp(temperature_k, pressure_pa)?;
                (humidity_ratio_kg_kg_dry_air.is_finite() && humidity_ratio_kg_kg_dry_air >= 0.0)
                    .then_some(())
                    .ok_or("humidity ratio must be finite and at least 0 kg water/kg dry air")
            }
            (UtilityService::HumidAir, HumidAirCoolingReturn { temperature_k }) if !is_supply => {
                validate_temperature(temperature_k)
            }
            _ => Err("state condition is incompatible with the utility service"),
        }
    }
}

/// Model required for evaluating a service. Steam pressure tiers share IF97.
pub fn required_utility_package(service: UtilityService) -> &'static str {
    match service {
        UtilityService::SteamLp
        | UtilityService::SteamMp
        | UtilityService::SteamHp
        | UtilityService::Water => "IAPWS-IF97 water and steam",
        UtilityService::EthyleneGlycol => "Aqueous ethylene glycol liquid correlations",
        UtilityService::PropyleneGlycol => "Aqueous propylene glycol liquid correlations",
        UtilityService::DryAir => "Lemmon standard dry-air equation of state",
        UtilityService::HumidAir => "ASHRAE RP-1485 humid-air psychrometrics",
    }
}

fn validate_tp(temperature_k: f64, pressure_pa: f64) -> Result<(), &'static str> {
    validate_temperature(temperature_k)?;
    if !pressure_pa.is_finite() || pressure_pa <= 0.0 {
        return Err("absolute pressure must be finite and greater than 0 Pa");
    }
    Ok(())
}

fn validate_temperature(temperature_k: f64) -> Result<(), &'static str> {
    (temperature_k.is_finite() && temperature_k > 0.0)
        .then_some(())
        .ok_or("temperature must be finite and greater than 0 K")
}

/// Validate the absolute pressure for a water or steam saturation state.
pub fn saturation_pressure(pressure_pa: f64) -> Result<(), &'static str> {
    SATURATION_PRESSURE_PA
        .contains(&pressure_pa)
        .then_some(())
        .ok_or("saturation pressure must be at least 611.213 Pa and below 22.064 MPa absolute")
}

fn open_fraction(value: f64) -> bool {
    value > 0.0 && value < 1.0
}

/// A shared supply and return specification. Applications attach it to their own graphs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilitySpec {
    #[serde(with = "service_key")]
    pub service: UtilityService,
    pub supply: UtilityState,
    #[serde(rename = "return")]
    pub return_state: UtilityState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glycol_mass_fraction: Option<f64>,
}

impl UtilitySpec {
    /// Checks the numeric representation separately so applications can save drafts.
    pub fn has_finite_inputs(&self) -> bool {
        self.glycol_mass_fraction.is_none_or(f64::is_finite)
            && [self.supply, self.return_state].into_iter().all(|state| {
                use UtilityState::*;
                match state {
                    TemperaturePressure {
                        temperature_k,
                        pressure_pa,
                    }
                    | SuperheatedSteam {
                        temperature_k,
                        pressure_pa,
                    } => temperature_k.is_finite() && pressure_pa.is_finite(),
                    SaturatedSteam { pressure_pa } | SaturatedCondensate { pressure_pa } => {
                        pressure_pa.is_finite()
                    }
                    WetSteam {
                        pressure_pa,
                        quality_mass_fraction,
                    } => pressure_pa.is_finite() && quality_mass_fraction.is_finite(),
                    HumidAir {
                        temperature_k,
                        pressure_pa,
                        humidity_ratio_kg_kg_dry_air,
                    } => {
                        temperature_k.is_finite()
                            && pressure_pa.is_finite()
                            && humidity_ratio_kg_kg_dry_air.is_finite()
                    }
                    HumidAirCoolingReturn { temperature_k } => temperature_k.is_finite(),
                }
            })
    }

    pub fn validate(&self) -> Result<(), String> {
        match self.service {
            UtilityService::EthyleneGlycol | UtilityService::PropyleneGlycol => {
                if !self.glycol_mass_fraction.is_some_and(open_fraction) {
                    return Err(String::from(
                        "glycol mass fraction must be greater than 0 and less than 1",
                    ));
                }
            }
            _ if self.glycol_mass_fraction.is_some() => {
                return Err(String::from(
                    "glycol concentration requires an aqueous glycol service",
                ));
            }
            _ => {}
        }
        self.supply
            .validate(self.service, true)
            .map_err(|error| format!("supply {error}"))?;
        self.return_state
            .validate(self.service, false)
            .map_err(|error| format!("return {error}"))
    }
}

mod service_key {
    use super::*;

    pub(super) fn serialize<S: serde::Serializer>(
        service: &UtilityService,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(service.key())
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<UtilityService, D::Error> {
        let key = String::deserialize(deserializer)?;
        UtilityService::from_key(&key)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown utility service '{key}'")))
    }
}

/// Phase of a qualified utility state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilityPhase {
    Liquid,
    WetSteam,
    Vapor,
}

/// A state on its evaluation's mass basis. Density is total fluid mass per m³.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UtilityStateResult {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub enthalpy: SpecificEnthalpy,
    pub phase: UtilityPhase,
    pub quality_mass_fraction: Option<f64>,
    pub density_kg_m3: f64,
    pub cp_j_kg_k: Option<f64>,
    pub humidity_ratio_kg_kg_dry_air: Option<f64>,
}

/// Denominator for specific enthalpy and the corresponding inferred mass rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilityMassBasis {
    TotalFluid,
    DryAir,
}

/// Computed on demand for the resolved profile. Both endpoints share a
/// formulation and caloric reference, and humidity may vary between them.
#[derive(Debug, Clone, PartialEq)]
pub struct UtilityEvaluation {
    pub supply: UtilityStateResult,
    pub return_state: UtilityStateResult,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    pub mass_basis: UtilityMassBasis,
    pub condensate: Option<AirCoolingCondensate>,
    /// Heat released to the process per kg on the documented basis. None
    /// for endpoints with a moisture change and no defined drain balance.
    heat_to_process_j_kg: Option<f64>,
}

/// Inferred utility rate on the evaluation's mass basis and a separate water drain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UtilityRates {
    pub utility: MassFlow,
    pub condensate: Option<MassFlow>,
}

/// Evaluates both endpoints using the profile's pinned utility backend.
pub fn evaluate_utility(profile: &UtilitySpec) -> Result<UtilityEvaluation, Error> {
    use UtilityService::*;

    profile.validate().map_err(Error::OutsideValidityDomain)?;
    let evaluation = match profile.service {
        SteamLp | SteamMp | SteamHp | Water => {
            let package = WaterUtilityPackage::new()?;
            let supply = water_state(package, profile.supply)?;
            let return_state = water_state(package, profile.return_state)?;
            UtilityEvaluation {
                supply,
                return_state,
                model: package.model_metadata(),
                data: package.data_metadata(),
                caloric_reference: package.caloric_reference(),
                mass_basis: UtilityMassBasis::TotalFluid,
                condensate: None,
                heat_to_process_j_kg: Some(supply.enthalpy.value() - return_state.enthalpy.value()),
            }
        }
        EthyleneGlycol | PropyleneGlycol => {
            let kind = if profile.service == EthyleneGlycol {
                GlycolKind::EthyleneGlycol
            } else {
                GlycolKind::PropyleneGlycol
            };
            let fraction = profile
                .glycol_mass_fraction
                .ok_or_else(|| Error::MissingParameter("glycol mass fraction".into()))?;
            let package = AqueousGlycol::new(kind, fraction)?;
            let (temperature, pressure) = specified_tp(profile.supply)?;
            let supply = package.state_tp(temperature, pressure)?;
            let (temperature, pressure) = specified_tp(profile.return_state)?;
            let return_state = package.state_tp(temperature, pressure)?;
            let state = |state: &crate::GlycolState| {
                if state.validity != ValidityStatus::WithinDeclaredDomain {
                    return Err(Error::OutsideValidityDomain(
                        "glycol state is outside its qualified domain".into(),
                    ));
                }
                Ok(UtilityStateResult {
                    temperature: state.temperature,
                    pressure: state.pressure,
                    enthalpy: SpecificEnthalpy::new(state.enthalpy_j_per_kg)?,
                    phase: UtilityPhase::Liquid,
                    quality_mass_fraction: None,
                    density_kg_m3: state.density_kg_per_m3,
                    cp_j_kg_k: Some(state.cp_j_per_kg_k),
                    humidity_ratio_kg_kg_dry_air: None,
                })
            };
            UtilityEvaluation {
                supply: state(&supply)?,
                return_state: state(&return_state)?,
                model: supply.model,
                data: supply.data,
                caloric_reference: supply.caloric_reference,
                mass_basis: UtilityMassBasis::TotalFluid,
                condensate: None,
                heat_to_process_j_kg: Some(
                    supply.enthalpy_j_per_kg - return_state.enthalpy_j_per_kg,
                ),
            }
        }
        DryAir => dry_air(profile)?,
        HumidAir => humid_air(profile)?,
    };
    for (name, state) in [
        ("supply", evaluation.supply),
        ("return", evaluation.return_state),
    ] {
        if !state.density_kg_m3.is_finite()
            || state.density_kg_m3 <= 0.0
            || state
                .cp_j_kg_k
                .is_some_and(|cp| !cp.is_finite() || cp <= 0.0)
            || state
                .humidity_ratio_kg_kg_dry_air
                .is_some_and(|w| !w.is_finite() || w < 0.0)
        {
            return Err(Error::NumericalFailure(format!(
                "invalid utility {name} state properties"
            )));
        }
    }
    if evaluation
        .heat_to_process_j_kg
        .is_some_and(|heat| !heat.is_finite())
    {
        return Err(Error::NumericalFailure(
            "utility heat per mass is nonfinite".into(),
        ));
    }
    if evaluation.condensate.is_some_and(|drain| {
        !drain.mass_kg_per_kg_dry_air.is_finite()
            || drain.mass_kg_per_kg_dry_air <= 0.0
            || !drain.enthalpy_j_per_kg_water.is_finite()
    }) {
        return Err(Error::NumericalFailure(
            "invalid humid-air condensate properties".into(),
        ));
    }
    Ok(evaluation)
}

fn specified_tp(state: UtilityState) -> Result<(Temperature, Pressure), Error> {
    let UtilityState::TemperaturePressure {
        temperature_k,
        pressure_pa,
    } = state
    else {
        return Err(Error::UnsupportedCapability(
            "utility service requires a temperature and pressure state".into(),
        ));
    };
    Ok((
        Temperature::new(temperature_k)?,
        Pressure::new(pressure_pa)?,
    ))
}

fn water_state(
    package: WaterUtilityPackage,
    input: UtilityState,
) -> Result<UtilityStateResult, Error> {
    use UtilityState::*;

    let saturated = |pressure_pa, saturation| {
        package.evaluate(
            Pressure::new(pressure_pa)?,
            WaterStateSpec::Saturated(saturation),
        )
    };
    let state = match input {
        TemperaturePressure {
            temperature_k,
            pressure_pa,
        } => package.liquid_water(
            Pressure::new(pressure_pa)?,
            WaterStateSpec::Tp(Temperature::new(temperature_k)?),
        )?,
        SuperheatedSteam {
            temperature_k,
            pressure_pa,
        } => package.steam_supply(
            Pressure::new(pressure_pa)?,
            WaterStateSpec::Tp(Temperature::new(temperature_k)?),
        )?,
        SaturatedSteam { pressure_pa } => saturated(pressure_pa, SaturationInput::SaturatedVapor)?,
        WetSteam {
            pressure_pa,
            quality_mass_fraction,
        } => saturated(pressure_pa, SaturationInput::Quality(quality_mass_fraction))?,
        SaturatedCondensate { pressure_pa } => {
            saturated(pressure_pa, SaturationInput::SaturatedLiquid)?
        }
        HumidAir { .. } | HumidAirCoolingReturn { .. } => {
            return Err(Error::UnsupportedCapability(
                "IF97 requires an ordinary water state".into(),
            ));
        }
    };
    Ok(UtilityStateResult {
        temperature: state.temperature(),
        pressure: state.pressure(),
        enthalpy: state.enthalpy(),
        phase: match state.phase() {
            WaterPhase::Liquid => UtilityPhase::Liquid,
            WaterPhase::WetSteam => UtilityPhase::WetSteam,
            WaterPhase::Vapor => UtilityPhase::Vapor,
        },
        quality_mass_fraction: state.quality(),
        density_kg_m3: state.density_kg_m3(),
        cp_j_kg_k: state.cp_j_kg_k(),
        humidity_ratio_kg_kg_dry_air: None,
    })
}

fn dry_air(profile: &UtilitySpec) -> Result<UtilityEvaluation, Error> {
    let (temperature, pressure) = specified_tp(profile.supply)?;
    let supply = DryAirPackage.tp(temperature, pressure)?;
    let (temperature, pressure) = specified_tp(profile.return_state)?;
    let return_state = DryAirPackage.tp(temperature, pressure)?;
    let state = |state: crate::utility_air::DryAirProperties| -> Result<UtilityStateResult, Error> {
        Ok(UtilityStateResult {
            temperature: state.temperature,
            pressure: state.pressure,
            enthalpy: SpecificEnthalpy::new(state.enthalpy_j_per_kg)?,
            phase: UtilityPhase::Vapor,
            quality_mass_fraction: None,
            density_kg_m3: state.density_kg_per_m3,
            cp_j_kg_k: Some(state.cp_j_per_kg_k),
            humidity_ratio_kg_kg_dry_air: None,
        })
    };
    Ok(UtilityEvaluation {
        supply: state(supply.properties)?,
        return_state: state(return_state.properties)?,
        model: supply.provenance.model,
        data: supply.provenance.data,
        caloric_reference: supply.provenance.caloric_reference,
        mass_basis: UtilityMassBasis::DryAir,
        condensate: None,
        heat_to_process_j_kg: Some(
            supply.properties.enthalpy_j_per_kg - return_state.properties.enthalpy_j_per_kg,
        ),
    })
}

fn humid_tp(state: UtilityState) -> Result<(Temperature, Pressure, f64), Error> {
    let UtilityState::HumidAir {
        temperature_k,
        pressure_pa,
        humidity_ratio_kg_kg_dry_air,
    } = state
    else {
        return Err(Error::UnsupportedCapability(
            "a prescribed humid-air state requires temperature, pressure and humidity ratio".into(),
        ));
    };
    Ok((
        Temperature::new(temperature_k)?,
        Pressure::new(pressure_pa)?,
        humidity_ratio_kg_kg_dry_air,
    ))
}

fn humid_air(profile: &UtilitySpec) -> Result<UtilityEvaluation, Error> {
    let (temperature, pressure, humidity) = humid_tp(profile.supply)?;
    let moisture = MoistureSpec::HumidityRatio(humidity);
    let (supply, return_state, condensate, heat_to_process_j_kg) = match profile.return_state {
        UtilityState::HumidAirCoolingReturn { temperature_k } => {
            let cooling = HumidAirPackage.cool_at_constant_pressure(
                temperature,
                pressure,
                moisture,
                Temperature::new(temperature_k)?,
            )?;
            (
                cooling.inlet,
                cooling.outlet,
                cooling.condensate,
                Some(cooling.heat_removed_j_per_kg_dry_air),
            )
        }
        state => {
            let supply = HumidAirPackage.state(temperature, pressure, moisture)?;
            let (temperature, pressure, return_humidity) = humid_tp(state)?;
            let return_state = HumidAirPackage.state(
                temperature,
                pressure,
                MoistureSpec::HumidityRatio(return_humidity),
            )?;
            let heat = (humidity == return_humidity).then_some(
                supply.properties.enthalpy_j_per_kg_dry_air
                    - return_state.properties.enthalpy_j_per_kg_dry_air,
            );
            (supply, return_state, None, heat)
        }
    };
    let state = |gas: HumidAirProperties| -> Result<UtilityStateResult, Error> {
        Ok(UtilityStateResult {
            temperature: gas.dry_bulb,
            pressure: gas.pressure,
            enthalpy: SpecificEnthalpy::new(gas.enthalpy_j_per_kg_dry_air)?,
            phase: UtilityPhase::Vapor,
            quality_mass_fraction: None,
            density_kg_m3: gas.humid_air_density_kg_per_m3,
            cp_j_kg_k: None,
            humidity_ratio_kg_kg_dry_air: Some(gas.humidity_ratio_kg_per_kg_dry_air),
        })
    };
    Ok(UtilityEvaluation {
        supply: state(supply.properties)?,
        return_state: state(return_state.properties)?,
        model: supply.provenance.model,
        data: supply.provenance.data,
        caloric_reference: supply.provenance.caloric_reference,
        mass_basis: UtilityMassBasis::DryAir,
        condensate,
        heat_to_process_j_kg,
    })
}

impl UtilityEvaluation {
    /// Signed heat supplied to the process per unit mass of the utility.
    pub fn heat_to_process_j_kg(&self) -> Option<f64> {
        self.heat_to_process_j_kg
    }

    /// Infers the utility and condensate mass rates from signed heat into the process.
    pub fn infer_mass_rate(&self, q: f64) -> Result<UtilityRates, Error> {
        infer_utility_rates(self.heat_to_process_j_kg, self.condensate, q)
    }
}

/// Infers rates on a qualified utility reference basis for a signed process duty.
pub fn infer_utility_rates(
    heat_to_process_j_kg: Option<f64>,
    condensate: Option<AirCoolingCondensate>,
    q: f64,
) -> Result<UtilityRates, Error> {
    if !q.is_finite() {
        return Err(InputError::NonFinite("energy-stream duty").into());
    }
    let delta_h = heat_to_process_j_kg.ok_or_else(|| Error::UnsupportedCapability(
            "humid-air states with different humidity ratios require a water balance. Select the equilibrium cooling return for a supported drain path".into(),
        ))?;
    if delta_h == 0.0 {
        return Err(Error::OutsideValidityDomain(if q == 0.0 {
            "zero duty and equal supply and return enthalpy leave the utility rate indeterminate"
                .into()
        } else {
            "equal supply and return enthalpy cannot carry the solved duty".into()
        }));
    }
    if q != 0.0 && q.is_sign_negative() != delta_h.is_sign_negative() {
        return Err(Error::OutsideValidityDomain(
            "solved heat duty direction is incompatible with the supply and return enthalpy change"
                .into(),
        ));
    }
    let mass_rate = if q == 0.0 { 0.0 } else { q / delta_h };
    if q != 0.0 && mass_rate == 0.0 {
        return Err(InputError::NumericalRange.into());
    }
    let utility = MassFlow::new(mass_rate)?;
    let condensate = condensate
        .map(|drain| {
            let rate = utility.value() * drain.mass_kg_per_kg_dry_air;
            if utility.value() > 0.0 && rate == 0.0 {
                return Err(InputError::NumericalRange);
            }
            MassFlow::new(rate)
        })
        .transpose()?;
    Ok(UtilityRates {
        utility,
        condensate,
    })
}
