//! Project records of the heat-transport group (#179–#181, #183, #184);
//! owned by the heat-transport work package. Add fields with
//! `#[serde(default)]` behind format version 4.

use flowsheet_core::ThermalSpec;
use flowsheet_core::units::HeatTransportSpec;
use flowsheet_core::units::heat_transport::{
    AirCoolerSpec, AirCoolerThermal, ExchangerPassDirection, ExchangerPassSpec,
    ExchangerPassThermal, FiredHeaterSpec, MAX_PASSES, MultiStreamExchangerSpec, PipeFlowModel,
    PipeSegmentSpec,
};
use serde::{Deserialize, Serialize};

use super::{ThermalRecord, count_in};

fn default_passes() -> u16 {
    MultiStreamExchangerSpec::default().passes.len() as u16
}

fn is_false(value: &bool) -> bool {
    !value
}

fn unset_temperature() -> ThermalRecord {
    ThermalRecord::OutletTemperatureK(None)
}

fn unset_air_temperature() -> AirCoolerThermalRecord {
    AirCoolerThermalRecord::OutletTemperatureK(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AirCoolerThermalRecord {
    OutletTemperatureK(Option<f64>),
    DutyW(Option<f64>),
    ColdEndApproachK(Option<f64>),
    HotEndApproachK(Option<f64>),
    UaWPerK(Option<f64>),
}

/// The absent discriminator in a legacy v4 record means incompressible liquid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PipeFlowModelRecord {
    #[default]
    IncompressibleLiquid,
    LowMachGas,
    HomogeneousVaporLiquid,
}

impl PipeFlowModelRecord {
    fn is_liquid(&self) -> bool {
        *self == Self::IncompressibleLiquid
    }
}

/// Heat-transport specification, tagged by unit kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum HeatTransportRecord {
    AirCooler {
        #[serde(default = "unset_air_temperature")]
        thermal: AirCoolerThermalRecord,
        #[serde(default)]
        pressure_drop_pa: f64,
        #[serde(default)]
        ambient_temperature_k: Option<f64>,
        #[serde(default)]
        air_mass_flow_kg_s: Option<f64>,
        #[serde(default)]
        fan_power_w: f64,
    },
    FiredHeater {
        #[serde(default = "unset_temperature")]
        thermal: ThermalRecord,
        #[serde(default)]
        pressure_drop_pa: f64,
    },
    MultiStreamExchanger {
        #[serde(default = "default_passes")]
        passes: u16,
        #[serde(default)]
        pass_specs: Option<Vec<ExchangerPassRecord>>,
        #[serde(default)]
        minimum_approach_k: f64,
        #[serde(default, skip_serializing_if = "is_false")]
        check_internal_zones: bool,
    },
    PipeSegment {
        #[serde(default, skip_serializing_if = "PipeFlowModelRecord::is_liquid")]
        flow_model: PipeFlowModelRecord,
        #[serde(default)]
        length_m: Option<f64>,
        #[serde(default)]
        inside_diameter_m: Option<f64>,
        #[serde(default)]
        darcy_friction_factor: Option<f64>,
        #[serde(default)]
        elevation_change_m: f64,
        #[serde(default)]
        reference_density_kg_m3: Option<f64>,
    },
    ReliefValve {},
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangerPassRecord {
    direction: ExchangerDirectionRecord,
    thermal: ExchangerPassThermalRecord,
    #[serde(default)]
    pressure_drop_pa: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExchangerDirectionRecord {
    Hot,
    Cold,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum ExchangerPassThermalRecord {
    OutletTemperatureK(Option<f64>),
    DutyW(Option<f64>),
    TerminalApproach {
        reference_pass: u16,
        approach_k: Option<f64>,
    },
    Balance,
}

impl From<&ExchangerPassSpec> for ExchangerPassRecord {
    fn from(pass: &ExchangerPassSpec) -> Self {
        Self {
            direction: match pass.direction {
                ExchangerPassDirection::Hot => ExchangerDirectionRecord::Hot,
                ExchangerPassDirection::Cold => ExchangerDirectionRecord::Cold,
            },
            thermal: match pass.thermal {
                ExchangerPassThermal::OutletTemperature(t) => {
                    ExchangerPassThermalRecord::OutletTemperatureK(t)
                }
                ExchangerPassThermal::Duty(q) => ExchangerPassThermalRecord::DutyW(q),
                ExchangerPassThermal::TerminalApproach {
                    reference_pass,
                    approach_k,
                } => ExchangerPassThermalRecord::TerminalApproach {
                    reference_pass,
                    approach_k,
                },
                ExchangerPassThermal::Balance => ExchangerPassThermalRecord::Balance,
            },
            pressure_drop_pa: pass.pressure_drop_pa,
        }
    }
}

impl From<ExchangerPassRecord> for ExchangerPassSpec {
    fn from(pass: ExchangerPassRecord) -> Self {
        Self {
            direction: match pass.direction {
                ExchangerDirectionRecord::Hot => ExchangerPassDirection::Hot,
                ExchangerDirectionRecord::Cold => ExchangerPassDirection::Cold,
            },
            thermal: match pass.thermal {
                ExchangerPassThermalRecord::OutletTemperatureK(t) => {
                    ExchangerPassThermal::OutletTemperature(t)
                }
                ExchangerPassThermalRecord::DutyW(q) => ExchangerPassThermal::Duty(q),
                ExchangerPassThermalRecord::TerminalApproach {
                    reference_pass,
                    approach_k,
                } => ExchangerPassThermal::TerminalApproach {
                    reference_pass,
                    approach_k,
                },
                ExchangerPassThermalRecord::Balance => ExchangerPassThermal::Balance,
            },
            pressure_drop_pa: pass.pressure_drop_pa,
        }
    }
}

impl HeatTransportRecord {
    /// Every floating-point number set in the record.
    pub(crate) fn numbers(&self) -> Vec<f64> {
        let thermal_value = |thermal: &ThermalRecord| match thermal {
            ThermalRecord::OutletTemperatureK(t) | ThermalRecord::DutyW(t) => *t,
            ThermalRecord::Adiabatic | ThermalRecord::EnergyStream => None,
        };
        match self {
            Self::AirCooler {
                thermal,
                pressure_drop_pa,
                ambient_temperature_k,
                air_mass_flow_kg_s,
                fan_power_w,
            } => [
                match *thermal {
                    AirCoolerThermalRecord::OutletTemperatureK(v)
                    | AirCoolerThermalRecord::DutyW(v)
                    | AirCoolerThermalRecord::ColdEndApproachK(v)
                    | AirCoolerThermalRecord::HotEndApproachK(v)
                    | AirCoolerThermalRecord::UaWPerK(v) => v,
                },
                Some(*pressure_drop_pa),
                *ambient_temperature_k,
                *air_mass_flow_kg_s,
                Some(*fan_power_w),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Self::FiredHeater {
                thermal,
                pressure_drop_pa,
            } => [Some(*pressure_drop_pa), thermal_value(thermal)]
                .into_iter()
                .flatten()
                .collect(),
            Self::MultiStreamExchanger {
                pass_specs,
                minimum_approach_k,
                ..
            } => std::iter::once(*minimum_approach_k)
                .chain(pass_specs.iter().flatten().flat_map(|pass| {
                    let value = match pass.thermal {
                        ExchangerPassThermalRecord::OutletTemperatureK(t)
                        | ExchangerPassThermalRecord::DutyW(t) => t,
                        ExchangerPassThermalRecord::TerminalApproach { approach_k, .. } => {
                            approach_k
                        }
                        ExchangerPassThermalRecord::Balance => None,
                    };
                    [Some(pass.pressure_drop_pa), value].into_iter().flatten()
                }))
                .collect(),
            Self::PipeSegment {
                length_m,
                inside_diameter_m,
                darcy_friction_factor,
                elevation_change_m,
                reference_density_kg_m3,
                ..
            } => [
                *length_m,
                *inside_diameter_m,
                *darcy_friction_factor,
                Some(*elevation_change_m),
                *reference_density_kg_m3,
            ]
            .into_iter()
            .flatten()
            .collect(),
            _ => Vec::new(),
        }
    }
}

impl From<&HeatTransportSpec> for HeatTransportRecord {
    fn from(s: &HeatTransportSpec) -> Self {
        match s {
            HeatTransportSpec::AirCooler(s) => Self::AirCooler {
                thermal: match s.thermal {
                    AirCoolerThermal::OutletTemperature(t) => {
                        AirCoolerThermalRecord::OutletTemperatureK(t)
                    }
                    AirCoolerThermal::Duty(q) => AirCoolerThermalRecord::DutyW(q),
                    AirCoolerThermal::ColdEndApproach(dt) => {
                        AirCoolerThermalRecord::ColdEndApproachK(dt)
                    }
                    AirCoolerThermal::HotEndApproach(dt) => {
                        AirCoolerThermalRecord::HotEndApproachK(dt)
                    }
                    AirCoolerThermal::Ua(ua) => AirCoolerThermalRecord::UaWPerK(ua),
                },
                pressure_drop_pa: s.pressure_drop_pa,
                ambient_temperature_k: s.ambient_temperature_k,
                air_mass_flow_kg_s: s.air_mass_flow_kg_s,
                fan_power_w: s.fan_power_w,
            },
            HeatTransportSpec::FiredHeater(s) => Self::FiredHeater {
                thermal: match s.thermal {
                    ThermalSpec::OutletTemperature(t) => ThermalRecord::OutletTemperatureK(t),
                    ThermalSpec::Duty(q) => ThermalRecord::DutyW(q),
                    ThermalSpec::EnergyStream => ThermalRecord::EnergyStream,
                },
                pressure_drop_pa: s.pressure_drop_pa,
            },
            HeatTransportSpec::MultiStreamExchanger(x) => Self::MultiStreamExchanger {
                passes: u16::try_from(x.passes.len()).unwrap_or(u16::MAX),
                pass_specs: Some(x.passes.iter().map(Into::into).collect()),
                minimum_approach_k: x.minimum_approach_k,
                check_internal_zones: x.check_internal_zones,
            },
            HeatTransportSpec::PipeSegment(s) => {
                let (flow_model, reference_density_kg_m3) = match s.flow_model {
                    PipeFlowModel::IncompressibleLiquid {
                        reference_density_kg_m3,
                    } => (
                        PipeFlowModelRecord::IncompressibleLiquid,
                        reference_density_kg_m3,
                    ),
                    PipeFlowModel::LowMachGas => (PipeFlowModelRecord::LowMachGas, None),
                    PipeFlowModel::HomogeneousVaporLiquid => {
                        (PipeFlowModelRecord::HomogeneousVaporLiquid, None)
                    }
                };
                Self::PipeSegment {
                    flow_model,
                    length_m: s.length_m,
                    inside_diameter_m: s.inside_diameter_m,
                    darcy_friction_factor: s.darcy_friction_factor,
                    elevation_change_m: s.elevation_change_m,
                    reference_density_kg_m3,
                }
            }
            HeatTransportSpec::ReliefValve(_) => Self::ReliefValve {},
        }
    }
}

impl TryFrom<HeatTransportRecord> for HeatTransportSpec {
    type Error = String;

    fn try_from(r: HeatTransportRecord) -> Result<Self, String> {
        Ok(match r {
            HeatTransportRecord::AirCooler {
                thermal,
                pressure_drop_pa,
                ambient_temperature_k,
                air_mass_flow_kg_s,
                fan_power_w,
            } => Self::AirCooler(AirCoolerSpec {
                thermal: match thermal {
                    AirCoolerThermalRecord::OutletTemperatureK(t) => {
                        AirCoolerThermal::OutletTemperature(t)
                    }
                    AirCoolerThermalRecord::DutyW(q) => AirCoolerThermal::Duty(q),
                    AirCoolerThermalRecord::ColdEndApproachK(dt) => {
                        AirCoolerThermal::ColdEndApproach(dt)
                    }
                    AirCoolerThermalRecord::HotEndApproachK(dt) => {
                        AirCoolerThermal::HotEndApproach(dt)
                    }
                    AirCoolerThermalRecord::UaWPerK(ua) => AirCoolerThermal::Ua(ua),
                },
                pressure_drop_pa,
                ambient_temperature_k,
                air_mass_flow_kg_s,
                fan_power_w,
            }),
            HeatTransportRecord::FiredHeater {
                thermal,
                pressure_drop_pa,
            } => Self::FiredHeater(FiredHeaterSpec {
                thermal: match thermal {
                    ThermalRecord::OutletTemperatureK(t) => ThermalSpec::OutletTemperature(t),
                    ThermalRecord::DutyW(q) => ThermalSpec::Duty(q),
                    ThermalRecord::EnergyStream => ThermalSpec::EnergyStream,
                    ThermalRecord::Adiabatic => {
                        return Err("unexpected adiabatic specification for a fired heater".into());
                    }
                },
                pressure_drop_pa,
            }),
            HeatTransportRecord::MultiStreamExchanger {
                passes,
                pass_specs,
                minimum_approach_k,
                check_internal_zones,
            } => {
                let count = count_in(passes, "passes", 2..=MAX_PASSES)?;
                let passes = match pass_specs {
                    Some(specs) => {
                        if specs.len() != usize::from(count) {
                            return Err(
                                "multi-stream exchanger pass specs do not match the pass count"
                                    .into(),
                            );
                        }
                        specs.into_iter().map(Into::into).collect()
                    }
                    None => MultiStreamExchangerSpec::with_pass_count(count).passes,
                };
                Self::MultiStreamExchanger(MultiStreamExchangerSpec {
                    passes,
                    minimum_approach_k,
                    check_internal_zones,
                })
            }
            HeatTransportRecord::PipeSegment {
                flow_model,
                length_m,
                inside_diameter_m,
                darcy_friction_factor,
                elevation_change_m,
                reference_density_kg_m3,
            } => Self::PipeSegment(PipeSegmentSpec {
                flow_model: match flow_model {
                    PipeFlowModelRecord::IncompressibleLiquid => {
                        PipeFlowModel::IncompressibleLiquid {
                            reference_density_kg_m3,
                        }
                    }
                    PipeFlowModelRecord::LowMachGas if reference_density_kg_m3.is_none() => {
                        PipeFlowModel::LowMachGas
                    }
                    PipeFlowModelRecord::LowMachGas => {
                        return Err("gas pipe cannot specify a liquid reference density".into());
                    }
                    PipeFlowModelRecord::HomogeneousVaporLiquid
                        if reference_density_kg_m3.is_none() =>
                    {
                        PipeFlowModel::HomogeneousVaporLiquid
                    }
                    PipeFlowModelRecord::HomogeneousVaporLiquid => {
                        return Err(
                            "vapor–liquid pipe cannot specify a liquid reference density".into(),
                        );
                    }
                },
                length_m,
                inside_diameter_m,
                darcy_friction_factor,
                elevation_change_m,
            }),
            HeatTransportRecord::ReliefValve {} => Self::ReliefValve(Default::default()),
        })
    }
}
