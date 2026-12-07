//! Heat-transport group: air cooler (#179), fired heater (#180),
//! multi-stream exchanger (#181), pipe segment (#183), relief valve (#184).
//!
//! Owned by the heat-transport work package (`docs/a17-architecture.md`).

use super::{CalcContext, GroupSpec, UnitInputs, UnitOutput, kind_info, numbered};
use crate::engine::UnitCalculationError;
use crate::unit::{
    CalculationStatus, KindInfo, PaletteCategory, PortSpec, SpecIssue, ThermalSpec, UnitKind,
};

mod air_cooler;
mod air_cooler_fan;
mod fired_heater;
mod heat_exchanger_sizing;
mod multi_stream_exchanger;
mod pipe_segment;
mod relief_valve;

pub use air_cooler::{AirCoolerAirSide, AirCoolerOperatingPoint, AirCoolerSpec, AirCoolerThermal};
pub use air_cooler_fan::AirCoolerFanRating;
pub use fired_heater::{
    FiredHeaterSizingEstimate, FiredHeaterSizingSpec, FiredHeaterSpec, FuelHeatingValueBasis,
};
pub use heat_exchanger_sizing::{
    HeatExchangerSizingBasis, HeatExchangerSizingEstimate, HeatExchangerSizingIssue,
    size_heat_exchanger,
};
pub use multi_stream_exchanger::{
    ExchangerPassDirection, ExchangerPassSpec, ExchangerPassThermal, ExchangerZonePinch,
    MAX_PASSES, MultiStreamExchangerSizing, MultiStreamExchangerSizingBasis,
    MultiStreamExchangerSizingError, MultiStreamExchangerSpec, MultiStreamExchangerZoneSizing,
};
pub use pipe_segment::{PipeFlowModel, PipeSegmentSpec};
pub use relief_valve::{ReliefValveEstimate, ReliefValveSpec};

const SINGLE: [PortSpec; 2] = [PortSpec::inlet("in"), PortSpec::outlet("out")];

/// Metadata of a heat-transport kind.
pub(crate) fn info(kind: UnitKind) -> KindInfo {
    use PaletteCategory::{HeatTransfer as H, PressureChange as P};
    const FAN: [PortSpec; 1] = [PortSpec::energy_inlet("fan power")];
    const DUTY: [PortSpec; 1] = [PortSpec::energy_inlet("duty")];
    const HEAT: [PortSpec; 1] = [PortSpec::energy_inlet("heat")];
    match kind {
        UnitKind::AirCooler => kind_info("Air cooler", "AC", H, &SINGLE, &FAN, 179),
        UnitKind::FiredHeater => kind_info("Fired heater", "H", H, &SINGLE, &DUTY, 180),
        // Passes are variable ports (see `MultiStreamExchangerSpec`).
        UnitKind::MultiStreamExchanger => {
            kind_info("Multi-stream exchanger", "LNG", H, &[], &[], 181)
        }
        UnitKind::PipeSegment => kind_info("Pipe segment", "PIPE", P, &SINGLE, &HEAT, 183),
        UnitKind::ReliefValve => kind_info("Relief valve", "PSV", P, &SINGLE, &[], 184),
        _ => unreachable!("{kind:?} is not a heat-transport kind"),
    }
}

/// Calculation status of a heat-transport kind.
pub(crate) fn status(_kind: UnitKind) -> CalculationStatus {
    CalculationStatus::Calculated
}

/// Specifications of the heat-transport kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum HeatTransportSpec {
    /// Air cooler (#179).
    AirCooler(AirCoolerSpec),
    /// Fired heater (#180).
    FiredHeater(FiredHeaterSpec),
    /// Multi-stream exchanger (#181).
    MultiStreamExchanger(MultiStreamExchangerSpec),
    /// Pipe segment (#183).
    PipeSegment(PipeSegmentSpec),
    /// Relief valve (#184).
    ReliefValve(ReliefValveSpec),
}

/// Default specification of a heat-transport kind.
pub(crate) fn default_spec(kind: UnitKind) -> HeatTransportSpec {
    match kind {
        UnitKind::AirCooler => HeatTransportSpec::AirCooler(Default::default()),
        UnitKind::FiredHeater => HeatTransportSpec::FiredHeater(Default::default()),
        UnitKind::MultiStreamExchanger => {
            HeatTransportSpec::MultiStreamExchanger(Default::default())
        }
        UnitKind::PipeSegment => HeatTransportSpec::PipeSegment(Default::default()),
        UnitKind::ReliefValve => HeatTransportSpec::ReliefValve(Default::default()),
        _ => unreachable!("{kind:?} has no HeatTransportSpec"),
    }
}

impl GroupSpec for HeatTransportSpec {
    fn kind(&self) -> UnitKind {
        match self {
            HeatTransportSpec::AirCooler(_) => UnitKind::AirCooler,
            HeatTransportSpec::FiredHeater(_) => UnitKind::FiredHeater,
            HeatTransportSpec::MultiStreamExchanger(_) => UnitKind::MultiStreamExchanger,
            HeatTransportSpec::PipeSegment(_) => UnitKind::PipeSegment,
            HeatTransportSpec::ReliefValve(_) => UnitKind::ReliefValve,
        }
    }

    fn issues(&self) -> Vec<SpecIssue> {
        match self {
            HeatTransportSpec::AirCooler(s) => s.issues(),
            HeatTransportSpec::FiredHeater(s) => s.issues(),
            HeatTransportSpec::MultiStreamExchanger(s) => s.issues(),
            HeatTransportSpec::PipeSegment(s) => s.issues(),
            HeatTransportSpec::ReliefValve(s) => s.issues(),
        }
    }

    fn variable_ports(&self) -> Vec<PortSpec> {
        match self {
            HeatTransportSpec::MultiStreamExchanger(s) => {
                let count = s.passes.len().min(usize::from(MAX_PASSES)) as u16;
                numbered(PortSpec::inlet("in"), count)
                    .zip(numbered(PortSpec::outlet("out"), count))
                    .flat_map(|(a, b)| [a, b])
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn consumes_energy(&self, port: &PortSpec) -> bool {
        matches!(self, Self::FiredHeater(s) if s.thermal == ThermalSpec::EnergyStream)
            && port.same_port(&PortSpec::energy_inlet("duty"))
    }
}

/// Calculates a heat-transport unit.
pub(crate) fn calculate(
    spec: &HeatTransportSpec,
    inputs: &UnitInputs,
    ctx: &CalcContext,
) -> Result<UnitOutput, UnitCalculationError> {
    match spec {
        HeatTransportSpec::AirCooler(s) => air_cooler::calculate(s, &inputs.material[0], ctx),
        HeatTransportSpec::FiredHeater(s) => {
            fired_heater::calculate(s, &inputs.material[0], inputs.energy, ctx)
        }
        HeatTransportSpec::MultiStreamExchanger(s) => {
            multi_stream_exchanger::calculate(s, inputs.material, ctx)
        }
        HeatTransportSpec::PipeSegment(s) => {
            pipe_segment::calculate(s, &inputs.material[0], inputs.energy, ctx)
        }
        HeatTransportSpec::ReliefValve(s) => {
            return relief_valve::calculate(*s, &inputs.material[0], ctx);
        }
    }
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SpecProblem, UnitGroup};

    #[test]
    fn heat_transport_kinds_follow_the_scaffolding_contract() {
        super::super::testing::check_drawn_only_contract(UnitGroup::HeatTransport);
    }

    #[test]
    fn exchanger_passes_are_numbered_port_pairs() {
        let spec =
            HeatTransportSpec::MultiStreamExchanger(MultiStreamExchangerSpec::with_pass_count(2));
        let labels: Vec<_> = spec.variable_ports().iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["in 1", "out 1", "in 2", "out 2"]);
        let one =
            HeatTransportSpec::MultiStreamExchanger(MultiStreamExchangerSpec::with_pass_count(1));
        assert!(
            one.issues()
                .iter()
                .any(|i| i.problem == SpecProblem::CountOutOfRange)
        );
    }
}
