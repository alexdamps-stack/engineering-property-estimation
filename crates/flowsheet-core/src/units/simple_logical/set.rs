//! Typed scalar links and shared input ownership for Set and Adjust.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Calculation, Diagnostic, DiagnosticKind, Flowsheet, PressureSpec, SeparatorThermal, SpecIssue,
    SpecProblem, StreamId, ThermalSpec, Unit, UnitId, UnitKind, UnitSpec,
};

use super::{AdjustSpec, BalanceSolveSpec, CalculatorSpec, CellAddress, SimpleLogicalSpec, SpreadsheetCell, SpreadsheetSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetQuantity {
    Temperature,
    Pressure,
    MolarFlow,
    Fraction,
    Power,
    MassFlow,
    MolarEnthalpy,
}

impl SetQuantity {
    pub const WRITABLE: [Self; 5] = [
        Self::Temperature,
        Self::Pressure,
        Self::MolarFlow,
        Self::Fraction,
        Self::Power,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature (K)",
            Self::Pressure => "Absolute pressure (Pa)",
            Self::MolarFlow => "Molar flow (mol/s)",
            Self::Fraction => "Fraction (0–1)",
            Self::Power => "Duty (W)",
            Self::MassFlow => "Mass flow (kg/s)",
            Self::MolarEnthalpy => "Molar enthalpy (J/mol)",
        }
    }
}

/// A scalar read from a calculated material stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetStreamProperty {
    /// Absolute temperature in K.
    Temperature,
    /// Absolute pressure in Pa.
    Pressure,
    /// Total molar flow in mol/s, including zero flow.
    MolarFlow,
    /// Molar vapor fraction, from zero to one.
    VaporFraction,
}

impl SetStreamProperty {
    /// Supported stream properties in display order.
    pub const ALL: [Self; 4] = [
        Self::Temperature,
        Self::Pressure,
        Self::MolarFlow,
        Self::VaporFraction,
    ];

    /// Name used in the link editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature",
            Self::Pressure => "Absolute pressure",
            Self::MolarFlow => "Molar flow",
            Self::VaporFraction => "Vapor fraction",
        }
    }

    fn quantity(self) -> SetQuantity {
        match self {
            Self::Temperature => SetQuantity::Temperature,
            Self::Pressure => SetQuantity::Pressure,
            Self::MolarFlow => SetQuantity::MolarFlow,
            Self::VaporFraction => SetQuantity::Fraction,
        }
    }
}

/// Typed reference to a calculated value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetSource {
    /// A property of the stream at its producing outlet.
    MaterialStream {
        stream: StreamId,
        property: SetStreamProperty,
    },
    /// Heater, cooler or separator duty in W, positive into the source unit.
    UnitDuty(UnitId),
    /// A cell result expressed in the declared SI quantity.
    SpreadsheetCell {
        sheet: UnitId,
        cell: CellAddress,
        quantity: Option<SetQuantity>,
    },
}

impl SetSource {
    /// The process producer of a stream or duty source. Spreadsheet sources
    /// can depend on multiple producers through their cell references.
    pub fn producer(self, flowsheet: &Flowsheet) -> Option<UnitId> {
        match self {
            Self::MaterialStream { stream, .. } => (flowsheet.stream_medium(stream)
                == Some(crate::PortMedium::Material))
            .then(|| flowsheet.stream(stream).expect("material stream").from.unit),
            Self::UnitDuty(id) => flowsheet.unit(id).and_then(|unit| {
                matches!(
                    unit.kind,
                    UnitKind::Heater | UnitKind::Cooler | UnitKind::Separator
                )
                .then_some(id)
            }),
            Self::SpreadsheetCell { .. } => None,
        }
    }

    /// Whether the source and target use the same physical quantity.
    pub fn is_compatible(self, field: SetTargetField) -> bool {
        let quantity = match self {
            Self::MaterialStream { property, .. } => property.quantity(),
            Self::UnitDuty(_) => SetQuantity::Power,
            Self::SpreadsheetCell { quantity, .. } => return quantity == Some(field.quantity()),
        };
        quantity == field.quantity()
    }

    fn dependencies(self, fs: &Flowsheet) -> Result<BTreeSet<UnitId>, String> {
        let Self::SpreadsheetCell {
            sheet,
            cell,
            quantity,
        } = self
        else {
            return self
                .producer(fs)
                .map(|id| BTreeSet::from([id]))
                .ok_or_else(|| "source is missing or unsupported".into());
        };
        let unit = fs
            .unit(sheet)
            .ok_or_else(|| format!("source spreadsheet {sheet} is missing"))?;
        let spec = SpreadsheetSpec::for_report(&unit.spec)
            .ok_or_else(|| format!("{} does not contain calculation cells", unit.name))?;
        let address = format!("{} {cell}", unit.name);
        let input = spec
            .cells
            .get(&cell)
            .ok_or_else(|| format!("{address} is empty"))?;
        if matches!(input, SpreadsheetCell::Text(_)) {
            return Err(format!("{address} contains text"));
        }
        let quantity = quantity.ok_or_else(|| format!("choose the SI quantity of {address}"))?;
        if let Some(bound) = input.quantity()
            && bound != quantity
        {
            return Err(format!(
                "{address} uses {}, but the link declares {}",
                bound.label(),
                quantity.label()
            ));
        }
        Ok(spec
            .dependencies(cell)
            .into_iter()
            .filter_map(|cell| spec.cells.get(&cell)?.producer(fs))
            .collect())
    }

    pub(crate) fn read(self, report: &Calculation) -> Result<f64, String> {
        match self {
            Self::SpreadsheetCell { sheet, cell, .. } => {
                let unit = report.topology().unit(sheet).expect("checked spreadsheet");
                let spec = SpreadsheetSpec::for_report(&unit.spec).expect("checked cell source");
                spec.evaluate_cell(cell, report)
                    .map_err(|e| format!("{} {cell}: {e}", unit.name))
            }
            Self::UnitDuty(unit) => report
                .units
                .get(&unit)
                .map(|result| result.duty_w)
                .ok_or_else(|| format!("source duty for {unit} is unavailable")),
            Self::MaterialStream { stream, property } => {
                let result = report
                    .streams
                    .get(&stream)
                    .ok_or_else(|| format!("source stream {stream} is unavailable"))?;
                if property == SetStreamProperty::MolarFlow {
                    return Ok(result.molar_flow_mol_s);
                }
                let state = result
                    .state
                    .as_ref()
                    .ok_or_else(|| format!("source stream {stream} has no thermodynamic state"))?;
                match property {
                    SetStreamProperty::Temperature => Ok(state.temperature_k),
                    SetStreamProperty::Pressure => Ok(state.pressure_pa),
                    SetStreamProperty::VaporFraction => state.vapor_fraction().ok_or_else(|| {
                        format!("vapor fraction is unavailable for source stream {stream}")
                    }),
                    SetStreamProperty::MolarFlow => unreachable!("flow handled without a state"),
                }
            }
        }
    }
}

/// Writable scalar in an existing unit specification mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SetTargetField {
    /// Feed temperature.
    Temperature,
    /// Feed absolute pressure.
    Pressure,
    /// Feed molar flow.
    MolarFlow,
    /// Heater, cooler or separator outlet temperature.
    OutletTemperature,
    /// Valve outlet absolute pressure.
    OutletPressure,
    /// Heater, cooler or separator duty, positive into the unit.
    Duty,
    /// Splitter fraction sent to the first outlet.
    SplitFraction,
}

impl SetTargetField {
    /// Fields offered by the link editor.
    pub const ALL: [Self; 7] = [
        Self::Temperature,
        Self::Pressure,
        Self::MolarFlow,
        Self::OutletTemperature,
        Self::OutletPressure,
        Self::Duty,
        Self::SplitFraction,
    ];

    /// Name shared with the unit specification checks.
    pub fn label(self) -> &'static str {
        match self {
            Self::Temperature => "temperature",
            Self::Pressure => "pressure",
            Self::MolarFlow => "molar flow",
            Self::OutletTemperature => "outlet temperature",
            Self::OutletPressure => "outlet pressure",
            Self::Duty => "duty",
            Self::SplitFraction => "split fraction",
        }
    }

    pub fn quantity(self) -> SetQuantity {
        match self {
            Self::Temperature | Self::OutletTemperature => SetQuantity::Temperature,
            Self::Pressure | Self::OutletPressure => SetQuantity::Pressure,
            Self::MolarFlow => SetQuantity::MolarFlow,
            Self::Duty => SetQuantity::Power,
            Self::SplitFraction => SetQuantity::Fraction,
        }
    }

    /// The field is available in this mode. Its value must be unset to link it.
    pub fn input(self, spec: &UnitSpec) -> Option<Option<f64>> {
        if !matches!(
            spec,
            UnitSpec::Feed { .. }
                | UnitSpec::HeatExchange { .. }
                | UnitSpec::Separator { .. }
                | UnitSpec::Valve { .. }
                | UnitSpec::Splitter { .. }
        ) {
            return None;
        }
        self.slot(&mut spec.clone()).map(|value| *value)
    }

    pub(crate) fn slot(self, spec: &mut UnitSpec) -> Option<&mut Option<f64>> {
        match (self, spec) {
            (Self::Temperature, UnitSpec::Feed { temperature_k, .. }) => Some(temperature_k),
            (Self::Pressure, UnitSpec::Feed { pressure_pa, .. }) => Some(pressure_pa),
            (
                Self::MolarFlow,
                UnitSpec::Feed {
                    molar_flow_mol_s, ..
                },
            ) => Some(molar_flow_mol_s),
            (
                Self::OutletTemperature,
                UnitSpec::HeatExchange {
                    thermal: ThermalSpec::OutletTemperature(value),
                    ..
                }
                | UnitSpec::Separator {
                    thermal: SeparatorThermal::OutletTemperature(value),
                    ..
                },
            ) => Some(value),
            (
                Self::Duty,
                UnitSpec::HeatExchange {
                    thermal: ThermalSpec::Duty(value),
                    ..
                }
                | UnitSpec::Separator {
                    thermal: SeparatorThermal::Duty(value),
                    ..
                },
            ) => Some(value),
            (
                Self::OutletPressure,
                UnitSpec::Valve {
                    pressure: PressureSpec::OutletPressure(value),
                },
            ) => Some(value),
            (Self::SplitFraction, UnitSpec::Splitter { fraction_to_first }) => {
                Some(fraction_to_first)
            }
            _ => None,
        }
    }
}

/// A unit input filled by a logical writer during calculation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SetTarget {
    /// Unit that owns the specification.
    pub unit: UnitId,
    /// Field in that specification.
    pub field: SetTargetField,
}

/// Direct equality between a calculated source and a writable unit input.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetSpec {
    /// Source to read, or unset while editing.
    pub source: Option<SetSource>,
    /// Target to write, or unset while editing.
    pub target: Option<SetTarget>,
}

impl SetSpec {
    /// Returns the Set specification of a unit, when applicable.
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match spec {
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(spec)) => Some(spec),
            _ => None,
        }
    }

    /// Specification writes declared by logical units. Outer solves have no direct
    /// source because they supply their input through repeated solves.
    pub fn writes(unit: &Unit) -> impl Iterator<Item = (Option<SetSource>, SetTarget)> + '_ {
        let set =
            Self::of(&unit.spec).and_then(|spec| spec.target.map(|target| (spec.source, target)));
        let outer = AdjustSpec::of(&unit.spec)
            .and_then(|spec| spec.adjustable)
            .or_else(|| BalanceSolveSpec::of(&unit.spec).and_then(|spec| spec.adjustable))
            .map(|target| (None, target));
        let calculator = CalculatorSpec::of(&unit.spec)
            .into_iter()
            .flat_map(|spec| &spec.outputs)
            .map(move |(&cell, &target)| {
                let source = SetSource::SpreadsheetCell {
                    sheet: unit.id,
                    cell,
                    quantity: Some(target.field.quantity()),
                };
                (Some(source), target)
            });
        set.into_iter().chain(calculator).chain(outer)
    }

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        [
            ("source link", self.source.is_none()),
            ("target link", self.target.is_none()),
        ]
        .into_iter()
        .filter(|&(_, missing)| missing)
        .map(|(field, _)| SpecIssue {
            field,
            problem: SpecProblem::Missing,
        })
        .collect()
    }
}

impl SetTarget {
    /// Returns the input referenced by a logical writer.
    pub fn written_by(spec: &UnitSpec) -> Option<Self> {
        SetSpec::of(spec)
            .and_then(|s| s.target)
            .or_else(|| AdjustSpec::of(spec).and_then(|s| s.adjustable))
            .or_else(|| BalanceSolveSpec::of(spec).and_then(|s| s.adjustable))
    }
}

/// Validated links and the diagnostics for any rejected link.
#[derive(Default)]
pub(crate) struct LinkPlan {
    pub(crate) edges: Vec<(UnitId, UnitId)>,
    pub(crate) writers: BTreeMap<SetTarget, UnitId>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) invalid_units: BTreeSet<UnitId>,
}

impl LinkPlan {
    fn invalid_outer(&mut self, unit: &crate::Unit, message: String) {
        self.invalid_units.insert(unit.id);
        self.diagnostics.push(Diagnostic {
            kind: if unit.kind == UnitKind::Adjust {
                DiagnosticKind::InvalidAdjustLink(unit.id)
            } else {
                DiagnosticKind::InvalidBalanceSolve(unit.id)
            },
            message: format!("{}: {message}.", unit.name),
        });
    }

    pub(crate) fn supplies(&self, unit: UnitId, issue: &SpecIssue) -> bool {
        issue.problem == SpecProblem::Missing
            && SetTargetField::ALL.into_iter().any(|field| {
                field.label() == issue.field
                    && self.writers.contains_key(&SetTarget { unit, field })
            })
    }
}

impl Flowsheet {
    pub(crate) fn link_plan(&self) -> LinkPlan {
        let mut plan = SetPlan::default();
        for unit in self.link_units() {
            for (source, target) in SetSpec::writes(unit) {
                let Some(source) = source else { continue };
                let validate = || {
                    let producers = source.dependencies(self)?;
                    self.link_target(target, Some(source), &plan)?;
                    Ok(producers)
                };
                match validate() {
                    Ok(producers) => {
                        plan.edges
                            .extend(producers.into_iter().map(|producer| (producer, unit.id)));
                        plan.edges.push((unit.id, target.unit));
                        plan.writers.insert(target, unit.id);
                    }
                    Err(message) => {
                        plan.invalid_units.insert(unit.id);
                        plan.diagnostics.push(Diagnostic {
                            kind: DiagnosticKind::InvalidSetLink(unit.id),
                            message: format!("{}: {message}.", unit.name),
                        });
                    }
                }
            }
        }
        let mut outer = self.outer_units();
        if let Some(unit) = outer.next() {
            if let Some(second) = outer.next() {
                let blocks = [unit, second].into_iter().chain(outer).collect::<Vec<_>>();
                let message = if blocks.iter().all(|u| u.kind == UnitKind::Adjust) {
                    "only one Adjust per flowsheet is supported"
                } else {
                    "only one outer solve per flowsheet is supported (Balance solve or Adjust)"
                };
                for block in blocks {
                    plan.invalid_outer(block, message.into());
                }
            } else {
                let target = if let Some(spec) = BalanceSolveSpec::of(&unit.spec) {
                    spec.adjustable
                        .map(|target| self.balance_target(target, &plan))
                } else {
                    self.adjust_target(unit, &plan)
                };
                if let Some(target) = target {
                    match target {
                        Ok(target) => {
                            plan.writers.insert(target, unit.id);
                        }
                        Err(message) => plan.invalid_outer(unit, message),
                    }
                }
            }
        }
        plan
    }

    fn balance_target(&self, target: SetTarget, plan: &LinkPlan) -> Result<SetTarget, String> {
        if target.field != SetTargetField::MolarFlow
            || self
                .unit(target.unit)
                .is_some_and(|u| u.kind != UnitKind::Feed)
        {
            return Err(
                "total molar flow solve supports only an unset feed molar-flow input".into(),
            );
        }
        self.link_target(target, None, plan)?;
        Ok(target)
    }

    fn adjust_target(
        &self,
        unit: &crate::Unit,
        plan: &LinkPlan,
    ) -> Option<Result<SetTarget, String>> {
        let spec = AdjustSpec::of(&unit.spec)?;
        let source = spec.measurement?;
        let target = spec.adjustable?;
        Some((|| {
            source
                .producer(self)
                .ok_or("measurement is missing or unsupported")?;
            let to = self.link_target(target, None, plan)?;
            let mut bounded = to.clone();
            let field = target.field.label();
            for (label, bound) in [
                ("lower bound", spec.lower_bound),
                ("upper bound", spec.upper_bound),
            ] {
                if let Some(bound) = bound.filter(|v| v.is_finite()) {
                    *target
                        .field
                        .slot(&mut bounded.spec)
                        .expect("checked Adjust field") = Some(bound);
                    if let Some(issue) = bounded
                        .issues()
                        .into_iter()
                        .find(|issue| issue.field == field)
                    {
                        return Err(format!(
                            "{label} for {field} on {} {}",
                            to.name, issue.problem
                        ));
                    }
                }
            }
            Ok(target)
        })())
    }

    fn link_target(
        &self,
        target: SetTarget,
        compatible_with: Option<SetSource>,
        plan: &LinkPlan,
    ) -> Result<&crate::Unit, String> {
        let to = self.unit(target.unit).ok_or("target unit is missing")?;
        let field = target.field.label();
        match target.field.input(&to.spec) {
            None => {
                return Err(
                    "target field is unavailable in the selected specification mode".into(),
                );
            }
            Some(Some(_)) => {
                return Err(format!(
                    "clear the fixed {field} on {} before linking it",
                    to.name
                ));
            }
            Some(None) => {}
        }
        if compatible_with.is_some_and(|source| !source.is_compatible(target.field)) {
            return Err(format!(
                "source quantity is incompatible with {field} on {}",
                to.name
            ));
        }
        if let Some(writer) = plan.writers.get(&target) {
            let writer = self.unit(*writer).expect("writer");
            return Err(format!(
                "{field} on {} already has a {} writer ({})",
                to.name, if writer.kind == UnitKind::UserUnit { "Calculator" } else { writer.kind.label() }, writer.name
            ));
        }
        Ok(to)
    }

    // Find a strongly connected component containing a specification writer.
    // Material-only recycles remain the responsibility of the tear-stream solver.
    pub(crate) fn set_cycle(&self, plan: &LinkPlan) -> Option<Vec<UnitId>> {
        if plan.edges.is_empty() {
            return None;
        }
        let mut forward = BTreeMap::<UnitId, Vec<UnitId>>::new();
        let mut reverse = BTreeMap::<UnitId, Vec<UnitId>>::new();
        for (from, to) in self
            .streams()
            .map(|s| (s.from.unit, s.to.unit))
            .chain(plan.edges.iter().copied())
        {
            forward.entry(from).or_default().push(to);
            reverse.entry(to).or_default().push(from);
        }
        let mut finished = Vec::new();
        let mut seen = BTreeSet::new();
        for unit in self.units() {
            let mut stack = vec![(unit.id, false)];
            while let Some((id, expanded)) = stack.pop() {
                if expanded {
                    finished.push(id);
                } else if seen.insert(id) {
                    stack.push((id, true));
                    stack.extend(
                        forward
                            .get(&id)
                            .into_iter()
                            .flatten()
                            .map(|&next| (next, false)),
                    );
                }
            }
        }
        seen.clear();
        for start in finished.into_iter().rev() {
            let mut component = Vec::new();
            let mut stack = vec![start];
            while let Some(id) = stack.pop() {
                if seen.insert(id) {
                    component.push(id);
                    stack.extend(reverse.get(&id).into_iter().flatten().copied());
                }
            }
            if component.len() > 1
                && component.iter().any(|&id| {
                    SetSpec::writes(self.unit(id).expect("unit"))
                        .next()
                        .is_some()
                })
            {
                return Some(component);
            }
        }
        None
    }
}
