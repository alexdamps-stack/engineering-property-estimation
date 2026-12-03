//! Utility property post-processing independent of the process package and solve.

use flowsheet_core::{Flowsheet, PortMedium, PortRef, StreamId, UnitKind, UtilityService};
use property_packages::utility_air::{
    AirCoolingCondensate, DryAirPackage, HumidAirPackage, HumidAirProperties, MoistureSpec,
};
use property_packages::water_utility::{
    SaturationInput, WaterPhase, WaterStateSpec, WaterUtilityPackage,
};
use property_packages::{AqueousGlycol, GlycolKind};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, InputError, MassFlow, ModelMetadata,
    Pressure, SpecificEnthalpy, Temperature, ValidityStatus,
};

use crate::{EnergyStreamResult, Fingerprints, UtilityProfile, UtilityState};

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
pub fn evaluate_utility(profile: &UtilityProfile) -> Result<UtilityEvaluation, Error> {
    use UtilityService::*;

    profile
        .validate()
        .map_err(|error| Error::OutsideValidityDomain(error.to_string()))?;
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
            let state = |state: &property_packages::GlycolState| {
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

fn dry_air(profile: &UtilityProfile) -> Result<UtilityEvaluation, Error> {
    let (temperature, pressure) = specified_tp(profile.supply)?;
    let supply = DryAirPackage.tp(temperature, pressure)?;
    let (temperature, pressure) = specified_tp(profile.return_state)?;
    let return_state = DryAirPackage.tp(temperature, pressure)?;
    let state = |state: property_packages::utility_air::DryAirProperties| -> Result<UtilityStateResult, Error> {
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

fn humid_air(profile: &UtilityProfile) -> Result<UtilityEvaluation, Error> {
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
    /// Infers rates for a stream evaluated with its effective profile and a
    /// current energy result. Positive stream duty is heat into the process
    /// at an inlet boundary and heat out of it at an outlet boundary.
    pub fn infer_mass_rate(
        &self,
        flowsheet: &Flowsheet,
        stream: StreamId,
        duty: &EnergyStreamResult,
        fingerprints: &Fingerprints,
    ) -> Result<UtilityRates, Error> {
        let sign = heat_into_process_sign(flowsheet, stream)?;
        if fingerprints.stream(flowsheet, stream) != Some(duty.fingerprint) {
            return Err(Error::UnsupportedCapability(
                "solve the current energy duty before inferring utility mass rate".into(),
            ));
        }
        let q = sign * duty.duty_w;
        if !q.is_finite() {
            return Err(InputError::NonFinite("energy-stream duty").into());
        }
        let delta_h = self.heat_to_process_j_kg.ok_or_else(|| Error::UnsupportedCapability(
            "humid-air states with different humidity ratios require a water balance. Select the equilibrium cooling return for a supported drain path".into(),
        ))?;
        if delta_h == 0.0 {
            return Err(Error::OutsideValidityDomain(if q == 0.0 {
                "zero duty and equal supply and return enthalpy leave the utility rate indeterminate".into()
            } else {
                "equal supply and return enthalpy cannot carry the solved duty".into()
            }));
        }
        if q != 0.0 && q.is_sign_negative() != delta_h.is_sign_negative() {
            return Err(Error::OutsideValidityDomain(
                "solved heat duty direction is incompatible with the supply and return enthalpy change".into(),
            ));
        }
        let mass_rate = if q == 0.0 { 0.0 } else { q / delta_h };
        if q != 0.0 && mass_rate == 0.0 {
            return Err(InputError::NumericalRange.into());
        }
        let utility = MassFlow::new(mass_rate)?;
        let condensate = self
            .condensate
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
}

fn heat_into_process_sign(flowsheet: &Flowsheet, stream: StreamId) -> Result<f64, Error> {
    let unsupported = || {
        Error::UnsupportedCapability(
            "utility mass rate requires one energy source or sink connected to a process heat port"
                .into(),
        )
    };
    let stream = flowsheet.stream(stream).ok_or_else(unsupported)?;
    let kind = |port: PortRef| flowsheet.unit(port.unit).map(|unit| unit.kind);
    // Energy ports currently share a medium with shaft power. Only known
    // thermal ports may be used for a utility heat balance.
    let is_heat_port = |port| {
        flowsheet.port_spec(port).is_some_and(|spec| {
            spec.medium == PortMedium::Energy
                && matches!(
                    spec.name,
                    "Q" | "heat"
                        | "duty"
                        | "condenser duty"
                        | "reboiler duty"
                        | "intercooler duty"
                        | "pump-around duty"
                        | "stripper reboiler duty"
                )
        })
    };
    match (kind(stream.from), kind(stream.to)) {
        (Some(UnitKind::EnergySource), Some(UnitKind::EnergySink)) => Err(unsupported()),
        (Some(UnitKind::EnergySource), _) if is_heat_port(stream.to) => Ok(1.0),
        (_, Some(UnitKind::EnergySink)) if is_heat_port(stream.from) => Ok(-1.0),
        _ => Err(unsupported()),
    }
}
