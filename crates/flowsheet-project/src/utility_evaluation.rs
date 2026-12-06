//! Bind shared utility properties to current flowsheet energy results.

use flowsheet_core::{Flowsheet, PortMedium, PortRef, StreamId, UnitKind};
use property_packages::utility::infer_utility_rates;
use property_packages::utility_air::AirCoolingCondensate;
use thermo_types::{CalculationError as Error, CaloricReference, DataMetadata, ModelMetadata};

use crate::{EnergyStreamResult, Fingerprints, UtilityProfile};

pub use property_packages::utility::{
    UtilityMassBasis, UtilityPhase, UtilityRates, UtilityStateResult,
};

#[derive(Debug, Clone, PartialEq)]
pub struct UtilityEvaluation {
    pub supply: UtilityStateResult,
    pub return_state: UtilityStateResult,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    pub mass_basis: UtilityMassBasis,
    pub condensate: Option<AirCoolingCondensate>,
    heat_to_process_j_kg: Option<f64>,
}

pub fn evaluate_utility(profile: &UtilityProfile) -> Result<UtilityEvaluation, Error> {
    profile
        .validate()
        .map_err(|error| Error::OutsideValidityDomain(error.to_string()))?;
    let result = property_packages::utility::evaluate_utility(&profile.spec())?;
    let heat_to_process_j_kg = result.heat_to_process_j_kg();
    Ok(UtilityEvaluation {
        supply: result.supply,
        return_state: result.return_state,
        model: result.model,
        data: result.data,
        caloric_reference: result.caloric_reference,
        mass_basis: result.mass_basis,
        condensate: result.condensate,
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
        infer_utility_rates(
            self.heat_to_process_j_kg,
            self.condensate,
            sign * duty.duty_w,
        )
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
