//! Project records of the simple/logical group (#172–#175, #178,
//! #212–#218); owned by the simple/logical work package. Add fields with
//! `#[serde(default)]` behind format version 4.

use std::collections::BTreeMap;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AdjustSpec, AuditDirection, AuditReference, AuditSource, BalanceSolveSpec, BalanceSpec,
    CalculatorSpec, CellAddress, ComponentSplitterSpec, CustomThermal, CustomUnitSpec,
    CutterDestination, EquationModelSpec, MAX_SELECTOR_INLETS, MAX_VIRTUAL_STREAM_PORTS,
    MaterialCellProperty, ModuleAssemblySpec, MultiplierSpec, SelectorSpec, SetQuantity, SetSource,
    SetSpec, SetStreamProperty, SetTarget, SetTargetField, SpreadsheetCell, SpreadsheetSpec,
    StreamCutterSpec, TankSizingSpec, TankSpec, UserUnitSpec, VirtualStreamSpec,
};
use flowsheet_core::{SeparatorThermal, StreamId, UnitId};
use serde::{Deserialize, Serialize};

use super::{ThermalRecord, check_identifier as check_link_id, count_in};

fn default_inlets() -> u16 {
    SelectorSpec::default().inlets
}

fn adiabatic() -> ThermalRecord {
    ThermalRecord::Adiabatic
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CutterDestinationRecord {
    Project,
    Alternate,
    Package(crate::PackageId),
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct CellAddressRecord(#[serde(with = "cell_address")] CellAddress);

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
    StreamCutter {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<CutterDestinationRecord>,
    },
    Tank {
        #[serde(default = "adiabatic")]
        thermal: ThermalRecord,
        #[serde(default)]
        pressure_drop_pa: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sizing: Option<TankSizingSpec>,
    },
    Adjust {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        measurement: Option<SetSourceRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        adjustable: Option<SetTargetRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lower_bound: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upper_bound: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        setpoint: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance: Option<f64>,
    },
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
    UserUnit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<Box<UserUnitModeRecord>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum UserUnitModeRecord {
    Custom {
        cells: BTreeMap<String, CellRecord>,
        outlet_pressure: Option<CellAddressRecord>,
        thermal: CustomThermalRecord,
    },
    Calculator {
        cells: BTreeMap<String, CellRecord>,
        outputs: BTreeMap<String, SetTargetRecord>,
    },
    EquationModel {
        source: String,
    },
    ModuleAssembly {
        model: Box<ModuleAssemblySpec>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CustomThermalRecord {
    Adiabatic,
    OutletTemperature(Option<CellAddressRecord>),
    Duty(Option<CellAddressRecord>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum BalanceModeRecord {
    Audit {
        references: Vec<AuditReferenceRecord>,
    },
    SolveTotalMolarFlow {
        references: Vec<AuditReferenceRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        adjustable: Option<SetTargetRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lower_bound_mol_s: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upper_bound_mol_s: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance_mol_s: Option<f64>,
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
            Self::Set { source, target }
            | Self::Adjust {
                measurement: source,
                adjustable: target,
                ..
            } => {
                let kind = if matches!(self, Self::Set { .. }) {
                    "Set"
                } else {
                    "Adjust"
                };
                match source {
                    Some(SetSourceRecord::MaterialStream { stream, .. }) => {
                        check_link_id(*stream, &format!("{kind} source stream"))?;
                    }
                    Some(SetSourceRecord::UnitDuty { unit }) => {
                        check_link_id(*unit, &format!("{kind} source unit"))?;
                    }
                    Some(SetSourceRecord::SpreadsheetCell { sheet, .. }) => {
                        check_link_id(*sheet, &format!("{kind} source spreadsheet"))?;
                    }
                    None => {}
                }
                if let Some(target) = target {
                    check_link_id(target.unit, &format!("{kind} target unit"))?;
                }
            }
            Self::Spreadsheet { cells } => check_cells(cells)?,
            Self::UserUnit { mode: Some(mode) } => match mode.as_ref() {
                UserUnitModeRecord::Custom { cells, .. } => {
                    check_cells(cells)?;
                    if cells.values().any(|cell| {
                        !matches!(
                            cell,
                            CellRecord::Number { .. }
                                | CellRecord::Formula { .. }
                                | CellRecord::Material { stream: None, .. }
                        )
                    }) {
                        return Err("Custom Unit can only bind local inlet properties".into());
                    }
                }
                UserUnitModeRecord::Calculator { cells, outputs } => {
                    check_cells(cells)?;
                    for target in outputs.values() {
                        check_link_id(target.unit, "Calculator target unit")?;
                    }
                }
                UserUnitModeRecord::EquationModel { source } => {
                    if source.len() > EquationModelSpec::MAX_SOURCE_BYTES {
                        return Err(format!(
                            "Equation model text exceeds {} bytes",
                            EquationModelSpec::MAX_SOURCE_BYTES
                        ));
                    }
                }
                UserUnitModeRecord::ModuleAssembly { model } => model.check_storage()?,
            },
            Self::Balance {
                mode:
                    Some(BalanceModeRecord::SolveTotalMolarFlow {
                        adjustable,
                        references,
                        ..
                    }),
            } => {
                if let Some(target) = adjustable {
                    check_link_id(target.unit, "Balance input unit")?;
                }
                for reference in references {
                    match reference.source {
                        AuditSourceRecord::Material(id) | AuditSourceRecord::Energy(id) => {
                            check_link_id(id, "Balance equation stream")?;
                        }
                        AuditSourceRecord::UnitTerms(id) => {
                            check_link_id(id, "Balance equation unit")?;
                        }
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
            Self::Adjust {
                lower_bound,
                upper_bound,
                setpoint,
                tolerance,
                ..
            } => [*lower_bound, *upper_bound, *setpoint, *tolerance]
                .into_iter()
                .flatten()
                .collect(),
            Self::Balance {
                mode:
                    Some(BalanceModeRecord::SolveTotalMolarFlow {
                        lower_bound_mol_s,
                        upper_bound_mol_s,
                        tolerance_mol_s,
                        ..
                    }),
            } => [*lower_bound_mol_s, *upper_bound_mol_s, *tolerance_mol_s]
                .into_iter()
                .flatten()
                .collect(),
            Self::Tank {
                thermal,
                pressure_drop_pa,
                sizing,
            } => {
                let set_value = match *thermal {
                    ThermalRecord::OutletTemperatureK(t) | ThermalRecord::DutyW(t) => t,
                    _ => None,
                };
                std::iter::once(*pressure_drop_pa)
                    .chain(set_value)
                    .chain(sizing.iter().flat_map(TankSizingSpec::numbers))
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

fn check_cells(cells: &BTreeMap<String, CellRecord>) -> Result<(), String> {
    for (address, cell) in cells {
        let check = match cell {
            CellRecord::Number { value } if !value.is_finite() => {
                Err("expected a finite number".into())
            }
            CellRecord::Material {
                stream: Some(id), ..
            }
            | CellRecord::Energy { stream: Some(id) } => check_link_id(*id, "stream ID"),
            CellRecord::Specification { input: Some(input) } => {
                check_link_id(input.unit, "input unit ID")
            }
            _ => Ok(()),
        };
        check.map_err(|e| format!("spreadsheet cell {address}: {e}"))?;
    }
    Ok(())
}

fn write_cells(sheet: &SpreadsheetSpec) -> BTreeMap<String, CellRecord> {
    sheet
        .cells
        .iter()
        .map(|(address, cell)| (address.to_string(), cell.into()))
        .collect()
}

fn read_cell_map<R, T: From<R>>(
    records: BTreeMap<String, R>,
    label: &str,
) -> Result<BTreeMap<CellAddress, T>, String> {
    let mut cells = BTreeMap::new();
    for (address, value) in records {
        let address = address
            .parse::<CellAddress>()
            .map_err(|e| format!("{label} '{address}': {e}"))?;
        if cells.insert(address, value.into()).is_some() {
            return Err(format!("{label} {address} appears twice"));
        }
    }
    Ok(cells)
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
            S::StreamCutter(s) => Self::StreamCutter {
                destination: s.destination.map(|destination| match destination {
                    CutterDestination::Project => CutterDestinationRecord::Project,
                    CutterDestination::Alternate => CutterDestinationRecord::Alternate,
                    CutterDestination::Package(id) => CutterDestinationRecord::Package(id),
                }),
            },
            S::Tank(s) => Self::Tank {
                thermal: match s.thermal {
                    SeparatorThermal::Adiabatic => ThermalRecord::Adiabatic,
                    SeparatorThermal::OutletTemperature(t) => ThermalRecord::OutletTemperatureK(t),
                    SeparatorThermal::Duty(q) => ThermalRecord::DutyW(q),
                },
                pressure_drop_pa: s.pressure_drop_pa,
                sizing: s.sizing,
            },
            S::Adjust(s) => Self::Adjust {
                measurement: s.measurement.map(Into::into),
                adjustable: s.adjustable.map(Into::into),
                lower_bound: s.lower_bound,
                upper_bound: s.upper_bound,
                setpoint: s.setpoint,
                tolerance: s.tolerance,
            },
            S::Set(s) => Self::Set {
                source: s.source.map(Into::into),
                target: s.target.map(Into::into),
            },
            S::Spreadsheet(s) => Self::Spreadsheet {
                cells: write_cells(s),
            },
            S::Balance(spec) => Self::Balance {
                mode: match spec {
                    BalanceSpec::Audit { references } => Some(BalanceModeRecord::Audit {
                        references: references.iter().map(Into::into).collect(),
                    }),
                    BalanceSpec::SolveTotalMolarFlow(s) => {
                        Some(BalanceModeRecord::SolveTotalMolarFlow {
                            references: s.references.iter().map(Into::into).collect(),
                            adjustable: s.adjustable.map(Into::into),
                            lower_bound_mol_s: s.lower_bound_mol_s,
                            upper_bound_mol_s: s.upper_bound_mol_s,
                            tolerance_mol_s: s.tolerance_mol_s,
                        })
                    }
                    BalanceSpec::Legacy => None,
                },
            },
            S::RecycleBlock(_) => Self::RecycleBlock {},
            S::ControlBlock(_) => Self::ControlBlock {},
            S::UserUnit(s) => Self::UserUnit {
                mode: match s {
                    UserUnitSpec::Unconfigured => None,
                    UserUnitSpec::Custom(spec) => Some(Box::new(UserUnitModeRecord::Custom {
                        cells: write_cells(&spec.sheet),
                        outlet_pressure: spec.outlet_pressure.map(CellAddressRecord),
                        thermal: match spec.thermal {
                            CustomThermal::Adiabatic => CustomThermalRecord::Adiabatic,
                            CustomThermal::OutletTemperature(cell) => {
                                CustomThermalRecord::OutletTemperature(cell.map(CellAddressRecord))
                            }
                            CustomThermal::Duty(cell) => {
                                CustomThermalRecord::Duty(cell.map(CellAddressRecord))
                            }
                        },
                    })),
                    UserUnitSpec::Calculator(spec) => {
                        Some(Box::new(UserUnitModeRecord::Calculator {
                            cells: write_cells(&spec.sheet),
                            outputs: spec
                                .outputs
                                .iter()
                                .map(|(address, &target)| (address.to_string(), target.into()))
                                .collect(),
                        }))
                    }
                    UserUnitSpec::EquationModel(spec) => {
                        Some(Box::new(UserUnitModeRecord::EquationModel {
                            source: spec.source.clone(),
                        }))
                    }
                    UserUnitSpec::ModuleAssembly(model) => {
                        Some(Box::new(UserUnitModeRecord::ModuleAssembly {
                            model: Box::new(model.clone()),
                        }))
                    }
                },
            },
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
            R::StreamCutter { destination } => Self::StreamCutter(StreamCutterSpec {
                destination: destination.map(|destination| match destination {
                    CutterDestinationRecord::Project => CutterDestination::Project,
                    CutterDestinationRecord::Alternate => CutterDestination::Alternate,
                    CutterDestinationRecord::Package(id) => CutterDestination::Package(id),
                }),
            }),
            R::Tank {
                thermal,
                pressure_drop_pa,
                sizing,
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
                sizing,
            }),
            R::Adjust {
                measurement,
                adjustable,
                lower_bound,
                upper_bound,
                setpoint,
                tolerance,
            } => Self::Adjust(AdjustSpec {
                measurement: measurement.map(Into::into),
                adjustable: adjustable.map(Into::into),
                lower_bound,
                upper_bound,
                setpoint,
                tolerance,
            }),
            R::Set { source, target } => Self::Set(SetSpec {
                source: source.map(Into::into),
                target: target.map(Into::into),
            }),
            R::Spreadsheet { cells } => Self::Spreadsheet(SpreadsheetSpec {
                cells: read_cell_map(cells, "spreadsheet cell")?,
            }),
            R::Balance { mode } => Self::Balance(match mode {
                Some(BalanceModeRecord::Audit { references }) => BalanceSpec::Audit {
                    references: references.into_iter().map(Into::into).collect(),
                },
                Some(BalanceModeRecord::SolveTotalMolarFlow {
                    references,
                    adjustable,
                    lower_bound_mol_s,
                    upper_bound_mol_s,
                    tolerance_mol_s,
                }) => BalanceSpec::SolveTotalMolarFlow(BalanceSolveSpec {
                    references: references.into_iter().map(Into::into).collect(),
                    adjustable: adjustable.map(Into::into),
                    lower_bound_mol_s,
                    upper_bound_mol_s,
                    tolerance_mol_s,
                }),
                None => BalanceSpec::Legacy,
            }),
            R::RecycleBlock {} => Self::RecycleBlock(Default::default()),
            R::ControlBlock {} => Self::ControlBlock(Default::default()),
            R::UserUnit { mode } => Self::UserUnit(match mode.map(|mode| *mode) {
                None => UserUnitSpec::Unconfigured,
                Some(UserUnitModeRecord::Custom {
                    cells,
                    outlet_pressure,
                    thermal,
                }) => UserUnitSpec::Custom(CustomUnitSpec {
                    sheet: SpreadsheetSpec {
                        cells: read_cell_map(cells, "Custom Unit cell")?,
                    },
                    outlet_pressure: outlet_pressure.map(|cell| cell.0),
                    thermal: match thermal {
                        CustomThermalRecord::Adiabatic => CustomThermal::Adiabatic,
                        CustomThermalRecord::OutletTemperature(cell) => {
                            CustomThermal::OutletTemperature(cell.map(|cell| cell.0))
                        }
                        CustomThermalRecord::Duty(cell) => {
                            CustomThermal::Duty(cell.map(|cell| cell.0))
                        }
                    },
                }),
                Some(UserUnitModeRecord::Calculator { cells, outputs }) => {
                    UserUnitSpec::Calculator(CalculatorSpec {
                        sheet: SpreadsheetSpec {
                            cells: read_cell_map(cells, "Calculator cell")?,
                        },
                        outputs: read_cell_map(outputs, "Calculator output")?,
                    })
                }
                Some(UserUnitModeRecord::EquationModel { source }) => {
                    UserUnitSpec::EquationModel(EquationModelSpec { source })
                }
                Some(UserUnitModeRecord::ModuleAssembly { model }) => {
                    UserUnitSpec::ModuleAssembly(*model)
                }
            }),
        })
    }
}
