//! Project records of the simple/logical group (#172–#175, #178,
//! #212–#218); owned by the simple/logical work package. Add fields with
//! `#[serde(default)]` behind format version 4.

use std::collections::BTreeMap;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AuditDirection, AuditReference, AuditSource, BalanceSpec, CellAddress, ComponentSplitterSpec,
    MAX_SELECTOR_INLETS, MAX_VIRTUAL_STREAM_PORTS, MaterialCellProperty, MultiplierSpec,
    SelectorSpec, SetQuantity, SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField,
    SpreadsheetCell, SpreadsheetSpec, TankSpec, VirtualStreamSpec,
};
use flowsheet_core::{MAX_IDENTIFIER, SeparatorThermal, StreamId, UnitId};
use serde::{Deserialize, Serialize};

use super::{ThermalRecord, count_in};

fn default_inlets() -> u16 {
    SelectorSpec::default().inlets
}

fn adiabatic() -> ThermalRecord {
    ThermalRecord::Adiabatic
}

fn check_link_id(value: u64, field: &str) -> Result<(), String> {
    if (1..=MAX_IDENTIFIER).contains(&value) {
        Ok(())
    } else {
        Err(format!("{field} {value} is outside 1..={MAX_IDENTIFIER}"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "SetStreamProperty", rename_all = "snake_case")]
enum SetStreamPropertyRecord {
    Temperature,
    Pressure,
    MolarFlow,
    VaporFraction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "SetTargetField", rename_all = "snake_case")]
enum SetTargetFieldRecord {
    Temperature,
    Pressure,
    MolarFlow,
    OutletTemperature,
    OutletPressure,
    Duty,
    SplitFraction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "SetQuantity", rename_all = "snake_case")]
enum SetQuantityName {
    Temperature,
    Pressure,
    MolarFlow,
    Fraction,
    Power,
    MassFlow,
    MolarEnthalpy,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SetQuantityRecord(#[serde(with = "SetQuantityName")] SetQuantity);

mod cell_address {
    use super::CellAddress;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(cell: &CellAddress, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(cell)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<CellAddress, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SetSourceRecord {
    MaterialStream {
        stream: u64,
        #[serde(with = "SetStreamPropertyRecord")]
        property: SetStreamProperty,
    },
    UnitDuty {
        unit: u64,
    },
    SpreadsheetCell {
        sheet: u64,
        #[serde(with = "cell_address")]
        cell: CellAddress,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantity: Option<SetQuantityRecord>,
    },
}

impl From<SetSource> for SetSourceRecord {
    fn from(source: SetSource) -> Self {
        match source {
            SetSource::MaterialStream { stream, property } => Self::MaterialStream {
                stream: stream.0,
                property,
            },
            SetSource::UnitDuty(unit) => Self::UnitDuty { unit: unit.0 },
            SetSource::SpreadsheetCell {
                sheet,
                cell,
                quantity,
            } => Self::SpreadsheetCell {
                sheet: sheet.0,
                cell,
                quantity: quantity.map(SetQuantityRecord),
            },
        }
    }
}

impl From<SetSourceRecord> for SetSource {
    fn from(source: SetSourceRecord) -> Self {
        match source {
            SetSourceRecord::MaterialStream { stream, property } => Self::MaterialStream {
                stream: StreamId(stream),
                property,
            },
            SetSourceRecord::UnitDuty { unit } => Self::UnitDuty(UnitId(unit)),
            SetSourceRecord::SpreadsheetCell {
                sheet,
                cell,
                quantity,
            } => Self::SpreadsheetCell {
                sheet: UnitId(sheet),
                cell,
                quantity: quantity.map(|value| value.0),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetTargetRecord {
    unit: u64,
    #[serde(with = "SetTargetFieldRecord")]
    field: SetTargetField,
}

impl From<SetTarget> for SetTargetRecord {
    fn from(target: SetTarget) -> Self {
        Self {
            unit: target.unit.0,
            field: target.field,
        }
    }
}

impl From<SetTargetRecord> for SetTarget {
    fn from(target: SetTargetRecord) -> Self {
        Self {
            unit: UnitId(target.unit),
            field: target.field,
        }
    }
}

/// Simple/logical specification, tagged by unit kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SimpleLogicalRecord {
    ComponentSplitter {
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        overhead_recovery: BTreeMap<String, f64>,
    },
    Multiplier {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        factor: Option<f64>,
    },
    Selector {
        #[serde(default = "default_inlets")]
        inlets: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected_inlet: Option<u16>,
    },
    VirtualStream {
        inlets: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected_inlet: Option<u16>,
        outlet_factors: Vec<f64>,
    },
    StreamCutter {},
    Tank {
        #[serde(default = "adiabatic")]
        thermal: ThermalRecord,
        #[serde(default)]
        pressure_drop_pa: f64,
    },
    Adjust {},
    Set {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<SetSourceRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<SetTargetRecord>,
    },
    Spreadsheet {
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        cells: BTreeMap<String, CellRecord>,
    },
    Balance {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<BalanceModeRecord>,
    },
    RecycleBlock {},
    ControlBlock {},
    UserUnit {},
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum BalanceModeRecord {
    Audit {
        references: Vec<AuditReferenceRecord>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuditReferenceRecord {
    source: AuditSourceRecord,
    direction: AuditDirectionRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuditSourceRecord {
    Material(u64),
    Energy(u64),
    UnitTerms(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuditDirectionRecord {
    In,
    Out,
}

impl From<&AuditReference> for AuditReferenceRecord {
    fn from(reference: &AuditReference) -> Self {
        Self {
            source: match reference.source {
                AuditSource::Material(id) => AuditSourceRecord::Material(id.0),
                AuditSource::Energy(id) => AuditSourceRecord::Energy(id.0),
                AuditSource::UnitTerms(id) => AuditSourceRecord::UnitTerms(id.0),
            },
            direction: match reference.direction {
                AuditDirection::In => AuditDirectionRecord::In,
                AuditDirection::Out => AuditDirectionRecord::Out,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CellRecord {
    Formula {
        expression: String,
    },
    Number {
        value: f64,
    },
    Text {
        text: String,
    },
    Specification {
        input: Option<SetTargetRecord>,
    },
    Material {
        stream: Option<u64>,
        property: MaterialPropertyRecord,
    },
    Energy {
        stream: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MaterialPropertyRecord {
    MolarFlowMolS,
    MassFlowKgS,
    TemperatureK,
    PressurePa,
    MolarEnthalpyJMol,
}

impl From<&SpreadsheetCell> for CellRecord {
    fn from(cell: &SpreadsheetCell) -> Self {
        use MaterialCellProperty as P;
        match cell {
            SpreadsheetCell::Formula(expression) => Self::Formula {
                expression: expression.clone(),
            },
            SpreadsheetCell::Number(value) => Self::Number { value: *value },
            SpreadsheetCell::Text(text) => Self::Text { text: text.clone() },
            SpreadsheetCell::Specification(input) => Self::Specification {
                input: input.map(Into::into),
            },
            SpreadsheetCell::Material { stream, property } => Self::Material {
                stream: stream.map(|id| id.0),
                property: match property {
                    P::MolarFlow => MaterialPropertyRecord::MolarFlowMolS,
                    P::MassFlow => MaterialPropertyRecord::MassFlowKgS,
                    P::Temperature => MaterialPropertyRecord::TemperatureK,
                    P::Pressure => MaterialPropertyRecord::PressurePa,
                    P::MolarEnthalpy => MaterialPropertyRecord::MolarEnthalpyJMol,
                },
            },
            SpreadsheetCell::Energy { stream } => Self::Energy {
                stream: stream.map(|id| id.0),
            },
        }
    }
}

impl From<AuditReferenceRecord> for AuditReference {
    fn from(record: AuditReferenceRecord) -> Self {
        Self {
            source: match record.source {
                AuditSourceRecord::Material(id) => AuditSource::Material(StreamId(id)),
                AuditSourceRecord::Energy(id) => AuditSource::Energy(StreamId(id)),
                AuditSourceRecord::UnitTerms(id) => AuditSource::UnitTerms(UnitId(id)),
            },
            direction: match record.direction {
                AuditDirectionRecord::In => AuditDirection::In,
                AuditDirectionRecord::Out => AuditDirection::Out,
            },
        }
    }
}

impl From<CellRecord> for SpreadsheetCell {
    fn from(cell: CellRecord) -> Self {
        use MaterialPropertyRecord as P;
        match cell {
            CellRecord::Formula { expression } => Self::Formula(expression),
            CellRecord::Number { value } => Self::Number(value),
            CellRecord::Text { text } => Self::Text(text),
            CellRecord::Specification { input } => Self::Specification(input.map(Into::into)),
            CellRecord::Material { stream, property } => Self::Material {
                stream: stream.map(StreamId),
                property: match property {
                    P::MolarFlowMolS => MaterialCellProperty::MolarFlow,
                    P::MassFlowKgS => MaterialCellProperty::MassFlow,
                    P::TemperatureK => MaterialCellProperty::Temperature,
                    P::PressurePa => MaterialCellProperty::Pressure,
                    P::MolarEnthalpyJMol => MaterialCellProperty::MolarEnthalpy,
                },
            },
            CellRecord::Energy { stream } => Self::Energy {
                stream: stream.map(StreamId),
            },
        }
    }
}

impl SimpleLogicalRecord {
    /// Checks the persisted structure independently of whether references resolve.
    pub(crate) fn check_structure(&self) -> Result<(), String> {
        match self {
            Self::Set { source, target } => {
                match source {
                    Some(SetSourceRecord::MaterialStream { stream, .. }) => {
                        check_link_id(*stream, "Set source stream")?;
                    }
                    Some(SetSourceRecord::UnitDuty { unit }) => {
                        check_link_id(*unit, "Set source unit")?;
                    }
                    Some(SetSourceRecord::SpreadsheetCell { sheet, .. }) => {
                        check_link_id(*sheet, "Set source spreadsheet")?;
                    }
                    None => {}
                }
                if let Some(target) = target {
                    check_link_id(target.unit, "Set target unit")?;
                }
            }
            Self::Spreadsheet { cells } => {
                for (address, cell) in cells {
                    if let CellRecord::Number { value } = cell
                        && !value.is_finite()
                    {
                        return Err(format!(
                            "spreadsheet cell {address}: expected a finite number"
                        ));
                    }
                    if let CellRecord::Material {
                        stream: Some(id), ..
                    }
                    | CellRecord::Energy { stream: Some(id) } = cell
                    {
                        check_link_id(*id, "stream ID")
                            .map_err(|e| format!("spreadsheet cell {address}: {e}"))?;
                    }
                    if let CellRecord::Specification { input: Some(input) } = cell {
                        check_link_id(input.unit, "input unit ID")
                            .map_err(|e| format!("spreadsheet cell {address}: {e}"))?;
                    }
                }
            }
            Self::Selector { inlets, .. } => {
                count_in(*inlets, "inlets", 2..=MAX_SELECTOR_INLETS)?;
            }
            Self::VirtualStream {
                inlets,
                outlet_factors,
                ..
            } => {
                count_in(*inlets, "inlets", 1..=MAX_VIRTUAL_STREAM_PORTS)?;
                if !(1..=usize::from(MAX_VIRTUAL_STREAM_PORTS)).contains(&outlet_factors.len()) {
                    return Err(format!(
                        "outlets must be between 1 and {MAX_VIRTUAL_STREAM_PORTS}"
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Every number set in the record (counts are integers and always finite).
    pub(crate) fn numbers(&self) -> Vec<f64> {
        match self {
            Self::ComponentSplitter { overhead_recovery } => {
                overhead_recovery.values().copied().collect()
            }
            Self::Multiplier { factor } => factor.iter().copied().collect(),
            Self::VirtualStream { outlet_factors, .. } => outlet_factors.clone(),
            Self::Tank {
                thermal,
                pressure_drop_pa,
            } => {
                let set_value = match *thermal {
                    ThermalRecord::OutletTemperatureK(t) | ThermalRecord::DutyW(t) => t,
                    _ => None,
                };
                std::iter::once(*pressure_drop_pa)
                    .chain(set_value)
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

impl From<&SimpleLogicalSpec> for SimpleLogicalRecord {
    fn from(s: &SimpleLogicalSpec) -> Self {
        use SimpleLogicalSpec as S;
        match s {
            S::ComponentSplitter(s) => Self::ComponentSplitter {
                overhead_recovery: s.overhead_recovery.clone(),
            },
            S::Multiplier(s) => Self::Multiplier { factor: s.factor },
            S::Selector(s) => Self::Selector {
                inlets: s.inlets,
                selected_inlet: s.selected_inlet,
            },
            S::VirtualStream(s) => Self::VirtualStream {
                inlets: s.inlets,
                selected_inlet: s.selected_inlet,
                outlet_factors: s.outlet_factors.clone(),
            },
            S::StreamCutter(_) => Self::StreamCutter {},
            S::Tank(s) => Self::Tank {
                thermal: match s.thermal {
                    SeparatorThermal::Adiabatic => ThermalRecord::Adiabatic,
                    SeparatorThermal::OutletTemperature(t) => ThermalRecord::OutletTemperatureK(t),
                    SeparatorThermal::Duty(q) => ThermalRecord::DutyW(q),
                },
                pressure_drop_pa: s.pressure_drop_pa,
            },
            S::Adjust(_) => Self::Adjust {},
            S::Set(s) => Self::Set {
                source: s.source.map(Into::into),
                target: s.target.map(Into::into),
            },
            S::Spreadsheet(s) => Self::Spreadsheet {
                cells: s
                    .cells
                    .iter()
                    .map(|(address, cell)| (address.to_string(), cell.into()))
                    .collect(),
            },
            S::Balance(spec) => Self::Balance {
                mode: match spec {
                    BalanceSpec::Audit { references } => Some(BalanceModeRecord::Audit {
                        references: references.iter().map(Into::into).collect(),
                    }),
                    BalanceSpec::Legacy => None,
                },
            },
            S::RecycleBlock(_) => Self::RecycleBlock {},
            S::ControlBlock(_) => Self::ControlBlock {},
            S::UserUnit(_) => Self::UserUnit {},
        }
    }
}

impl TryFrom<SimpleLogicalRecord> for SimpleLogicalSpec {
    type Error = String;

    fn try_from(r: SimpleLogicalRecord) -> Result<Self, String> {
        use SimpleLogicalRecord as R;
        r.check_structure()?;
        Ok(match r {
            R::ComponentSplitter { overhead_recovery } => {
                Self::ComponentSplitter(ComponentSplitterSpec { overhead_recovery })
            }
            R::Multiplier { factor } => Self::Multiplier(MultiplierSpec { factor }),
            R::Selector {
                inlets,
                selected_inlet,
            } => Self::Selector(SelectorSpec {
                inlets,
                selected_inlet,
            }),
            R::VirtualStream {
                inlets,
                selected_inlet,
                outlet_factors,
            } => Self::VirtualStream(VirtualStreamSpec {
                inlets,
                selected_inlet,
                outlet_factors,
            }),
            R::StreamCutter {} => Self::StreamCutter(Default::default()),
            R::Tank {
                thermal,
                pressure_drop_pa,
            } => Self::Tank(TankSpec {
                thermal: match thermal {
                    ThermalRecord::Adiabatic => SeparatorThermal::Adiabatic,
                    ThermalRecord::OutletTemperatureK(t) => SeparatorThermal::OutletTemperature(t),
                    ThermalRecord::DutyW(q) => SeparatorThermal::Duty(q),
                    ThermalRecord::EnergyStream => {
                        return Err(
                            "tank thermal mode cannot take its duty from an energy stream".into(),
                        );
                    }
                },
                pressure_drop_pa,
            }),
            R::Adjust {} => Self::Adjust(Default::default()),
            R::Set { source, target } => Self::Set(SetSpec {
                source: source.map(Into::into),
                target: target.map(Into::into),
            }),
            R::Spreadsheet { cells } => {
                let mut spec = SpreadsheetSpec::default();
                for (address, cell) in cells {
                    let address = address
                        .parse::<CellAddress>()
                        .map_err(|e| format!("spreadsheet cell '{address}': {e}"))?;
                    if spec.cells.insert(address, cell.into()).is_some() {
                        return Err(format!("spreadsheet cell {address} appears twice"));
                    }
                }
                Self::Spreadsheet(spec)
            }
            R::Balance { mode } => Self::Balance(match mode {
                Some(BalanceModeRecord::Audit { references }) => BalanceSpec::Audit {
                    references: references.into_iter().map(Into::into).collect(),
                },
                None => BalanceSpec::Legacy,
            }),
            R::RecycleBlock {} => Self::RecycleBlock(Default::default()),
            R::ControlBlock {} => Self::ControlBlock(Default::default()),
            R::UserUnit {} => Self::UserUnit(Default::default()),
        })
    }
}
