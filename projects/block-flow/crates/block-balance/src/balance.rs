use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use engineering_units::{
    DecimalSeparator, Quantity as Measure, STANDARD_ATMOSPHERE_PA, UnitOverride,
};
use property_packages::utility::UtilityRates;
use serde::Serialize;

use crate::properties::CalculationInputs;
use crate::{
    Direction, Document, EnergyKind, EnergySpec, Flow, FlowMedium, FlowSpec, Id, MassSpec,
    ProjectUnits, PropertyResults, Role,
};

const RELATIVE_CLOSURE_TOLERANCE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    Mass,
    Energy,
}

impl Quantity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mass => "Mass",
            Self::Energy => "Energy",
        }
    }

    pub fn measure(self) -> Measure {
        match self {
            Self::Mass => Measure::MassFlow,
            Self::Energy => Measure::Duty,
        }
    }

    pub fn unit(self) -> &'static str {
        UnitOverride::ProcessMetric.symbol(self.measure())
    }

    pub fn to_display(self, value: f64) -> f64 {
        UnitOverride::ProcessMetric.to_display(self.measure(), value, STANDARD_ATMOSPHERE_PA)
    }

    pub fn from_display(self, value: f64) -> f64 {
        UnitOverride::ProcessMetric.to_si(self.measure(), value, STANDARD_ATMOSPHERE_PA)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rate {
    Value(f64),
    Missing,
    Pending,
    Unresolved,
    Invalid(&'static str),
    NotApplicable,
}

impl Rate {
    pub fn value(self) -> Option<f64> {
        match self {
            Self::Value(value) => Some(value),
            _ => None,
        }
    }

    pub fn status(self) -> &'static str {
        match self {
            Self::Value(_) => "Known",
            Self::Missing => "Missing input",
            Self::Pending => "Calculating property state",
            Self::Unresolved => "Needs other rates",
            Self::Invalid(message) => message,
            Self::NotApplicable => "—",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Empty,
    Incomplete,
    Unbalanced,
    Closed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "No flows",
            Self::Incomplete => "Incomplete",
            Self::Unbalanced => "Unbalanced",
            Self::Closed => "Closed",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Balance {
    pub inlet: Option<f64>,
    pub outlet: Option<f64>,
    pub residual: Option<f64>,
    pub status: Status,
}

/// External transfers on each side of the plant boundary, in watts.
#[derive(Debug)]
pub struct EnergyBoundaryRates {
    pub kind: Option<EnergyKind>,
    pub inlet: Option<f64>,
    pub outlet: Option<f64>,
}

#[derive(Debug)]
pub struct Evaluation {
    mass: QuantityResult,
    energy: QuantityResult,
    properties: PropertyResults,
    linked_utilities: BTreeMap<Id, LinkedUtilityDuty>,
}

#[derive(Serialize)]
pub(crate) struct CalculationProvenance<'a> {
    #[serde(flatten)]
    inputs: CalculationInputs<'a>,
    model: &'a str,
    model_version: &'a str,
    data: &'a str,
    data_version: &'a str,
    caloric_reference: &'a str,
}

/// Rates on the direction of the energy link. The declared rate is retained for comparison.
#[derive(Debug, Clone, Copy)]
pub struct LinkedUtilityDuty {
    pub declared: Rate,
    pub material_rate: Option<f64>,
    /// Declared minus material rate, present when the difference exceeds closure tolerance.
    pub mismatch: Option<f64>,
}

impl LinkedUtilityDuty {
    pub(crate) fn comparison(self, units: &ProjectUnits, decimal: DecimalSeparator) -> String {
        if let Some(difference) = self.mismatch {
            let difference = units.format_residual(Quantity::Energy, difference, decimal);
            format!("Declared duty differs from material enthalpy change by {difference}")
        } else if self.declared.value().is_some() && self.material_rate.is_some() {
            "Declared duty matches material enthalpy change".into()
        } else {
            format!(
                "Duty comparison incomplete · Declared duty {} · Material enthalpy change {}",
                self.declared.status(),
                if self.material_rate.is_some() {
                    "Known"
                } else {
                    "Incomplete"
                }
            )
        }
    }
}

#[derive(Debug)]
struct QuantityResult {
    rates: BTreeMap<Id, Rate>,
    blocks: BTreeMap<Id, Balance>,
    stages: BTreeMap<Id, Balance>,
    boundary: Balance,
    energy_boundary_rates: Vec<EnergyBoundaryRates>,
    missing_ports: BTreeMap<Id, Vec<(Direction, String)>>,
}

#[derive(Debug, Default)]
struct Ports {
    inlet: Vec<usize>,
    outlet: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Rule {
    Value(f64),
    Share(f64),
    MaterialShare(f64),
    Remainder,
    Missing,
    Pending,
    Invalid(&'static str),
    NotApplicable,
}

impl Document {
    pub fn evaluate(&self) -> Evaluation {
        let results = self.property_request().calculate();
        self.evaluate_with_properties(Some(&results))
    }

    /// Builds both balances from the current inputs and an optional completed
    /// property calculation. Results from older inputs are discarded.
    pub fn evaluate_with_properties(&self, results: Option<&PropertyResults>) -> Evaluation {
        let request = self.property_request();
        let properties = results
            .filter(|results| results.is_current(&request))
            .cloned()
            .unwrap_or_default();
        let mut ports: BTreeMap<_, _> = self
            .blocks
            .iter()
            .map(|block| (block.id, Ports::default()))
            .collect();
        for (index, flow) in self.flows.iter().enumerate() {
            ports.entry(flow.from).or_default().outlet.push(index);
            ports.entry(flow.to).or_default().inlet.push(index);
        }
        let source: BTreeMap<_, _> = self
            .blocks
            .iter()
            .map(|block| (block.id, block.role))
            .collect();
        let associations = if self.energy_enabled {
            utility_associations(self, &source)
        } else {
            BTreeMap::new()
        };
        let mass = resolve(
            self,
            Quantity::Mass,
            &ports,
            &source,
            None,
            &properties,
            &associations,
        );
        let energy = resolve(
            self,
            Quantity::Energy,
            &ports,
            &source,
            Some(&mass),
            &properties,
            &associations,
        );
        let linked_utilities = self
            .flows
            .iter()
            .filter_map(|flow| {
                let Ok((supply, return_flow)) = associations.get(&flow.id)? else {
                    return None;
                };
                let declared = match rule(self, flow, Quantity::Energy, Some(&mass), &properties) {
                    Rule::Value(value) => checked_rate(value, Quantity::Energy),
                    Rule::Missing => Rate::Missing,
                    Rule::Pending => Rate::Pending,
                    Rule::Invalid(message) => Rate::Invalid(message),
                    _ => Rate::Invalid("Enter a fixed or utility-derived duty to compare"),
                };
                let sign = if source[&flow.from] == Role::Source {
                    1.0
                } else {
                    -1.0
                };
                let material_rate = energy.rates[supply]
                    .value()
                    .zip(energy.rates[return_flow].value())
                    .map(|(supply, returned)| sign * (supply - returned))
                    .filter(|value| value.is_finite());
                let mismatch =
                    declared
                        .value()
                        .zip(material_rate)
                        .and_then(|(declared, material)| {
                            let difference = declared - material;
                            let tolerance = closure_tolerance(
                                Quantity::Energy,
                                declared.abs() * RELATIVE_CLOSURE_TOLERANCE,
                                material.abs() * RELATIVE_CLOSURE_TOLERANCE,
                            );
                            (difference.abs() > tolerance).then_some(difference)
                        });
                Some((
                    flow.id,
                    LinkedUtilityDuty {
                        declared,
                        material_rate,
                        mismatch,
                    },
                ))
            })
            .collect();
        Evaluation {
            mass,
            energy,
            properties,
            linked_utilities,
        }
    }
}

impl Evaluation {
    pub fn linked_utility_duty(&self, id: Id) -> Option<&LinkedUtilityDuty> {
        self.linked_utilities.get(&id)
    }

    pub fn utility_accounting(&self, flow: &Flow) -> Option<String> {
        self.utility_accounting_with(flow, &ProjectUnits::default(), DecimalSeparator::default())
    }

    pub fn utility_accounting_with(
        &self,
        flow: &Flow,
        units: &ProjectUnits,
        decimal: DecimalSeparator,
    ) -> Option<String> {
        flow.duty_kind()?;
        let rate = self.rate(Quantity::Energy, flow.id);
        if let Some(detail) = self.linked_utility_duty(flow.id) {
            Some(format!(
                "Linked to material supply and return · {}",
                detail.comparison(units, decimal)
            ))
        } else if rate == Rate::NotApplicable {
            None
        } else if flow.utility_material_pair.is_some() {
            Some(format!("Invalid material association · {}", rate.status()))
        } else {
            Some("Standalone duty".into())
        }
    }

    pub fn properties(&self) -> &PropertyResults {
        &self.properties
    }

    pub(crate) fn utility_calculation<'a>(
        &'a self,
        flow: &Flow,
    ) -> Option<(&'static str, &'a str)> {
        flow.utility.as_ref()?;
        Some(match self.properties.utility(flow.id) {
            Some(Ok(_)) => ("Current", ""),
            Some(Err(error)) => ("Failed", error.as_str()),
            None => ("Pending", ""),
        })
    }

    pub(crate) fn calculation_provenance<'a>(
        &'a self,
        flow: &Flow,
    ) -> Option<CalculationProvenance<'a>> {
        if let Some(entry) = &flow.utility
            && let Some(Ok(utility)) = self.properties.utility(flow.id)
        {
            return Some(CalculationProvenance {
                inputs: self
                    .properties
                    .utility_inputs(flow.id, entry.mass_rate_kg_s)?,
                model: &utility.model.identifier,
                model_version: &utility.model.implementation_version,
                data: &utility.data.identifier,
                data_version: &utility.data.version,
                caloric_reference: &utility.caloric_reference.identifier,
            });
        }
        let state = self.properties.state(flow.id)?.as_ref().ok()?;
        let metadata = self.properties.package.as_ref()?;
        Some(CalculationProvenance {
            inputs: self
                .properties
                .process_inputs(flow.id, self.rate(Quantity::Mass, flow.id).value())?,
            model: &metadata.model,
            model_version: &metadata.model_version,
            data: &metadata.data,
            data_version: &metadata.data_version,
            caloric_reference: &state.caloric_reference,
        })
    }

    pub fn infer_utility_rate(
        &self,
        document: &Document,
        flow: &Flow,
    ) -> Option<Result<UtilityRates, String>> {
        if !flow.energy_kind.allows_thermal_utility() {
            return None;
        }
        let result = self.properties.utility(flow.id)?;
        let value = self
            .linked_utility_duty(flow.id)
            .map_or_else(
                || self.rate(Quantity::Energy, flow.id),
                |detail| detail.declared,
            )
            .value()?;
        Some(result.as_ref().map_err(Clone::clone).and_then(|utility| {
            let sign = utility_sign(document, flow)
                .ok_or("Assign a utility to a boundary energy flow.")?;
            utility
                .infer_mass_rate(sign * value)
                .map_err(|error| error.to_string())
        }))
    }

    fn result(&self, quantity: Quantity) -> &QuantityResult {
        match quantity {
            Quantity::Mass => &self.mass,
            Quantity::Energy => &self.energy,
        }
    }

    pub fn rate(&self, quantity: Quantity, id: Id) -> Rate {
        self.result(quantity)
            .rates
            .get(&id)
            .copied()
            .unwrap_or(Rate::NotApplicable)
    }

    pub fn rate_diagnostic(&self, quantity: Quantity, id: Id) -> String {
        let rate = if quantity == Quantity::Energy {
            self.linked_utility_duty(id)
                .map_or_else(|| self.rate(quantity, id), |duty| duty.declared)
        } else {
            self.rate(quantity, id)
        };
        if quantity == Quantity::Energy && matches!(rate, Rate::Invalid(_)) {
            if let Some(Err(error)) = self.properties.state(id) {
                return error.clone();
            }
            if let Some(Err(error)) = self.properties.utility(id) {
                return error.clone();
            }
            if rate == Rate::Invalid("Property package could not be prepared")
                && let Some(error) = &self.properties.setup_error
            {
                return error.clone();
            }
        }
        rate.status().into()
    }

    pub(crate) fn sankey_blocker(
        &self,
        document: &Document,
        quantity: Quantity,
    ) -> Option<&'static str> {
        if quantity == Quantity::Energy && !document.energy_enabled {
            return Some("Turn on Track energy in Block Flow.");
        }
        let result = self.result(quantity);
        let mut known = false;
        let mut nonzero = false;
        let mut missing = false;
        let mut unresolved = false;
        let mut pending = false;
        for &rate in result.rates.values() {
            match rate {
                Rate::Value(value) => {
                    known = true;
                    nonzero |= value != 0.0;
                }
                Rate::Missing => missing = true,
                Rate::Unresolved => unresolved = true,
                Rate::Pending => pending = true,
                Rate::Invalid(_) => return Some("Correct the invalid rates listed in Balances."),
                Rate::NotApplicable => {}
            }
        }
        if pending {
            Some("Property rates are pending. See Balances for affected flows.")
        } else if missing || !result.missing_ports.is_empty() {
            Some("Enter missing rates or connect the required ports in Block Flow.")
        } else if unresolved || self.status(quantity) == Status::Incomplete {
            Some("Set the input rates needed by the calculated flows in Balances.")
        } else if self.status(quantity) == Status::Unbalanced {
            if result
                .stages
                .values()
                .any(|balance| balance.status == Status::Unbalanced)
            {
                Some("Resolve the unbalanced stages in Balances.")
            } else {
                Some("Resolve the unbalanced blocks or plant boundary in Balances.")
            }
        } else if !nonzero && known {
            Some("All rates are zero. Enter a nonzero rate in Block Flow.")
        } else if !nonzero {
            Some("Add flows and set their rates in Block Flow.")
        } else {
            None
        }
    }

    pub fn block(&self, quantity: Quantity, id: Id) -> Option<Balance> {
        self.result(quantity).blocks.get(&id).copied()
    }

    pub fn stage(&self, quantity: Quantity, id: Id) -> Option<Balance> {
        self.result(quantity).stages.get(&id).copied()
    }

    pub fn missing_ports(&self, quantity: Quantity, id: Id) -> &[(Direction, String)] {
        self.result(quantity)
            .missing_ports
            .get(&id)
            .map_or(&[], Vec::as_slice)
    }

    pub fn boundary(&self, quantity: Quantity) -> Balance {
        self.result(quantity).boundary
    }

    pub fn energy_boundary_rates(&self) -> &[EnergyBoundaryRates] {
        &self.energy.energy_boundary_rates
    }

    pub fn status(&self, quantity: Quantity) -> Status {
        let result = self.result(quantity);
        let statuses = std::iter::once(result.boundary.status)
            .chain(result.blocks.values().map(|balance| balance.status))
            .chain(result.stages.values().map(|balance| balance.status));
        let mut status = Status::Empty;
        for next in statuses {
            match (status, next) {
                (_, Status::Incomplete) => return Status::Incomplete,
                (_, Status::Unbalanced) => status = Status::Unbalanced,
                (Status::Empty, Status::Closed) => status = Status::Closed,
                _ => {}
            }
        }
        status
    }

    /// Machine-readable CSV with decimal dots and a comma delimiter.
    pub fn csv(&self, document: &Document) -> String {
        self.csv_with_decimal(document, DecimalSeparator::default())
    }

    pub fn csv_with_decimal(&self, document: &Document, decimal: DecimalSeparator) -> String {
        let units = &document.display_units;
        let separator = decimal.csv_separator().to_string();
        let names: BTreeMap<_, _> = document
            .blocks
            .iter()
            .map(|block| (block.id, block.name.as_str()))
            .collect();
        let mut csv = String::new();
        let duty_unit = units.rate_symbol(Quantity::Energy).to_ascii_lowercase();
        csv_row(
            &mut csv,
            &separator,
            [
                "type",
                "id",
                "name",
                "from",
                "to",
                "quantity",
                "unit",
                "value",
                "inflow",
                "outflow",
                "residual",
                "status",
                "origin",
                "energy_reference",
                "model",
                "model_version",
                "data",
                "data_version",
                "energy_type",
                "utility_accounting",
                "utility_supply_flow_id",
                "utility_return_flow_id",
                &format!("declared_duty_{duty_unit}"),
                &format!("material_duty_{duty_unit}"),
                &format!("duty_mismatch_{duty_unit}"),
                "calculation_provenance_json",
                "utility_calculation_status",
                "utility_calculation_diagnostic",
            ],
        );
        for quantity in [Quantity::Mass, Quantity::Energy] {
            let unit = units.rate_symbol(quantity);
            let number = |value| units.csv_value(quantity, value, decimal);
            let label = quantity.label();
            let reference = if quantity == Quantity::Energy {
                &document.energy_reference
            } else {
                ""
            };
            let mut duty_notes = BTreeMap::<Id, Vec<String>>::new();
            for flow in &document.flows {
                let rate = self.rate(quantity, flow.id);
                let linked = (quantity == Quantity::Energy)
                    .then(|| self.linked_utility_duty(flow.id))
                    .flatten();
                if rate == Rate::NotApplicable && linked.is_none() {
                    continue;
                }
                let from = names.get(&flow.from).copied().unwrap_or_default();
                let to = names.get(&flow.to).copied().unwrap_or_default();
                let value = rate.value().map(number).unwrap_or_default();
                let property_backed = quantity == Quantity::Energy
                    && matches!(
                        flow.spec,
                        FlowSpec::Material {
                            energy: Some(EnergySpec::FromState),
                            ..
                        }
                    );
                let metadata = self.properties.package.as_ref().filter(|_| property_backed);
                let utility = (quantity == Quantity::Energy)
                    .then(|| self.properties.utility(flow.id))
                    .flatten();
                let state_reference = if property_backed {
                    self.properties
                        .state(flow.id)
                        .and_then(|state| state.as_ref().ok())
                        .map_or(reference, |state| &state.caloric_reference)
                } else if flow.spec.has_manual_material_energy() && quantity == Quantity::Energy {
                    flow.confirmed_energy_reference.as_deref().unwrap_or("")
                } else {
                    reference
                };
                let (reference, model, model_version, data, data_version) =
                    if let Some(Ok(utility)) = utility {
                        (
                            utility.caloric_reference.identifier.as_str(),
                            utility.model.identifier.as_str(),
                            utility.model.implementation_version.as_str(),
                            utility.data.identifier.as_str(),
                            utility.data.version.as_str(),
                        )
                    } else if let Some(metadata) = metadata {
                        (
                            state_reference,
                            metadata.model.as_str(),
                            metadata.model_version.as_str(),
                            metadata.data.as_str(),
                            metadata.data_version.as_str(),
                        )
                    } else {
                        (state_reference, "", "", "", "")
                    };
                let details = if property_backed && rate.value().is_none() {
                    self.properties
                        .state(flow.id)
                        .and_then(|state| state.as_ref().err())
                        .or(self.properties.setup_error.as_ref())
                        .map_or_else(|| rate.status(), String::as_str)
                } else {
                    linked.map_or(rate, |detail| detail.declared).status()
                };
                let (utility_status, utility_diagnostic) = if quantity == Quantity::Energy {
                    self.utility_calculation(flow).unwrap_or_default()
                } else {
                    ("", "")
                };
                let energy_type = if quantity == Quantity::Energy {
                    flow.energy_label()
                } else {
                    ""
                };
                let accounting = if quantity == Quantity::Energy {
                    self.utility_accounting_with(flow, units, decimal)
                } else {
                    None
                };
                if let Some(accounting) = &accounting {
                    for block in [flow.from, flow.to] {
                        duty_notes
                            .entry(block)
                            .or_default()
                            .push(format!("{}: {accounting}", flow.name));
                    }
                }
                let pair = flow
                    .utility_material_pair
                    .filter(|_| quantity == Quantity::Energy);
                let [supply, return_flow] = pair
                    .map_or([None; 2], |pair| [pair.supply, pair.return_flow])
                    .map(|id| id.map(|id| id.to_string()).unwrap_or_default());
                let [declared, material, mismatch] = linked
                    .map_or([None; 3], |detail| {
                        [
                            detail.declared.value(),
                            detail.material_rate,
                            detail.mismatch,
                        ]
                    })
                    .map(|rate| rate.map(number).unwrap_or_default());
                let provenance = (quantity == Quantity::Energy)
                    .then(|| self.calculation_provenance(flow))
                    .flatten()
                    .map(|record| serde_json::to_string(&record).expect("serializable provenance"))
                    .map(|json| csv_text(&json))
                    .unwrap_or_default();
                csv_row(
                    &mut csv,
                    &separator,
                    [
                        "flow",
                        &flow.id.to_string(),
                        &csv_text(&flow.name),
                        &csv_text(from),
                        &csv_text(to),
                        label,
                        unit,
                        &value,
                        "",
                        "",
                        "",
                        &csv_text(details),
                        origin(flow, quantity),
                        &csv_text(reference),
                        &csv_text(model),
                        &csv_text(model_version),
                        &csv_text(data),
                        &csv_text(data_version),
                        &csv_text(energy_type),
                        &csv_text(accounting.as_deref().unwrap_or_default()),
                        &supply,
                        &return_flow,
                        &declared,
                        &material,
                        &mismatch,
                        &provenance,
                        utility_status,
                        &if utility_diagnostic.is_empty() {
                            String::new()
                        } else {
                            csv_text(utility_diagnostic)
                        },
                    ],
                );
            }
            let boundary = std::iter::once((0, "Plant boundary", self.boundary(quantity)));
            let blocks = document.blocks.iter().filter_map(|block| {
                self.block(quantity, block.id)
                    .map(|balance| (block.id, block.name.as_str(), balance))
            });
            let stages = document.stages().iter().filter_map(|stage| {
                self.stage(quantity, stage.id)
                    .map(|balance| (stage.id, stage.name.as_str(), balance))
            });
            let balances = boundary
                .chain(blocks)
                .map(|row| ("balance", row))
                .chain(stages.map(|row| ("stage", row)));
            for (kind, (id, name, balance)) in balances {
                let mut status = balance.status.label().to_owned();
                for (direction, port) in self.missing_ports(quantity, id) {
                    let _ = write!(status, " · {} {} is unconnected", direction.label(), port);
                }
                if let Some(notes) = duty_notes.get(&id) {
                    for note in notes {
                        let _ = write!(status, " · {note}");
                    }
                }
                let [inlet, outlet, residual] = [balance.inlet, balance.outlet, balance.residual]
                    .map(|value| value.map(number).unwrap_or_default());
                csv_row(
                    &mut csv,
                    &separator,
                    [
                        kind,
                        &id.to_string(),
                        &csv_text(name),
                        "",
                        "",
                        label,
                        unit,
                        "",
                        &inlet,
                        &outlet,
                        &residual,
                        &csv_text(&status),
                        "",
                        &csv_text(reference),
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                        "",
                    ],
                );
            }
        }
        csv
    }
}

fn csv_row(output: &mut String, separator: &str, cells: [&str; 28]) {
    output.push_str(&cells.join(separator));
    output.push_str("\r\n");
}

fn csv_text(value: &str) -> String {
    let prefix = if value.trim_start().starts_with(['=', '+', '-', '@'])
        || value.starts_with(['\t', '\r', '\n'])
    {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

fn origin(flow: &Flow, quantity: Quantity) -> &'static str {
    match (quantity, &flow.spec) {
        (
            Quantity::Mass,
            FlowSpec::Material {
                mass: Some(MassSpec::Fixed(_)),
                ..
            },
        ) => "Fixed rate",
        (
            Quantity::Mass,
            FlowSpec::Material {
                mass: Some(MassSpec::Share(_)),
                ..
            },
        ) => "Inlet share",
        (
            Quantity::Mass,
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                ..
            },
        ) => "Remainder",
        (Quantity::Energy, FlowSpec::Material { energy, .. } | FlowSpec::Energy { energy }) => {
            match energy {
                Some(EnergySpec::Fixed(_)) => "Fixed rate",
                Some(EnergySpec::SpecificEnthalpy(_)) => "Specific enthalpy",
                Some(EnergySpec::FromState) => "Temperature-pressure flash",
                Some(EnergySpec::FromUtility) => "Utility flow and enthalpy change",
                Some(EnergySpec::InletShare(_)) => "Inlet energy share",
                Some(EnergySpec::FollowMassSplit) => "Energy proportional to outlet mass",
                Some(EnergySpec::Remainder) => "Remainder",
                None => "",
            }
        }
        _ => "",
    }
}

fn rule(
    document: &Document,
    flow: &Flow,
    quantity: Quantity,
    mass: Option<&QuantityResult>,
    properties: &PropertyResults,
) -> Rule {
    if quantity == Quantity::Mass {
        return match flow.spec {
            FlowSpec::Material { mass, .. } => match mass {
                Some(MassSpec::Fixed(value)) if value >= 0.0 => Rule::Value(value),
                Some(MassSpec::Fixed(_)) => Rule::Invalid("Invalid mass rate"),
                Some(MassSpec::Share(value)) if (0.0..=1.0).contains(&value) => Rule::Share(value),
                Some(MassSpec::Share(_)) => Rule::Invalid("Share must be between 0 and 100%"),
                Some(MassSpec::Remainder) => Rule::Remainder,
                None => Rule::Missing,
            },
            FlowSpec::Energy { .. } => Rule::NotApplicable,
        };
    }
    if !document.energy_enabled {
        return Rule::NotApplicable;
    }
    let (energy, material) = match flow.spec {
        FlowSpec::Material { energy, .. } => (energy, true),
        FlowSpec::Energy { energy } => (energy, false),
    };
    if flow.spec.has_manual_material_energy() {
        let reference = document.energy_reference.trim();
        if reference.is_empty() {
            return Rule::Invalid("Declare the material energy reference");
        }
        if flow.confirmed_energy_reference.as_deref() != Some(reference) {
            return Rule::Invalid(
                "Review and confirm this material energy on the current reference",
            );
        }
    }
    let inlet_mass = mass
        .and_then(|result| result.blocks.get(&flow.from))
        .and_then(|balance| balance.inlet);
    let mass = mass
        .and_then(|result| result.rates.get(&flow.id))
        .and_then(|rate| rate.value());
    if material && mass == Some(0.0) {
        return match energy {
            Some(EnergySpec::Fixed(value)) if value != 0.0 => {
                Rule::Invalid("Zero mass cannot carry energy")
            }
            Some(EnergySpec::Remainder) => Rule::Remainder,
            Some(EnergySpec::InletShare(value)) if (0.0..=1.0).contains(&value) => {
                Rule::Share(value)
            }
            Some(EnergySpec::InletShare(_)) => {
                Rule::Invalid("Energy share must be between 0 and 100%")
            }
            _ => Rule::Value(0.0),
        };
    }
    if energy == Some(EnergySpec::FromState) && material {
        let enthalpy = match properties.state(flow.id) {
            Some(Ok(state)) => state,
            Some(Err(_)) => return Rule::Invalid("Property state could not be calculated"),
            None if properties.setup_error.is_some() => {
                return Rule::Invalid("Property package could not be prepared");
            }
            None => return Rule::Pending,
        };
        if document.energy_reference.trim() != enthalpy.caloric_reference {
            return Rule::Invalid("Adopt the property's caloric reference");
        }
        return mass.map_or(
            Rule::Invalid("Property enthalpy needs a mass rate"),
            |mass| Rule::Value(mass * enthalpy.specific_enthalpy_j_kg),
        );
    }
    if energy == Some(EnergySpec::FromUtility) && !material {
        return utility_duty(document, flow, properties);
    }
    if material && energy.is_some() && document.energy_reference.trim().is_empty() {
        return Rule::Invalid("Declare the material energy reference");
    }
    match energy {
        Some(EnergySpec::Fixed(value)) if material || value >= 0.0 => Rule::Value(value),
        Some(EnergySpec::Fixed(_)) => Rule::Invalid("Energy links require a nonnegative rate"),
        Some(EnergySpec::SpecificEnthalpy(value)) if material => mass.map_or(
            Rule::Invalid("Specific enthalpy needs a mass rate"),
            |mass| Rule::Value(mass * value),
        ),
        Some(EnergySpec::SpecificEnthalpy(_)) => {
            Rule::Invalid("Specific enthalpy requires a material link")
        }
        Some(EnergySpec::FromState) => Rule::Invalid("Property enthalpy requires a material link"),
        Some(EnergySpec::FromUtility) => Rule::Invalid("Utility duty requires an energy link"),
        Some(EnergySpec::InletShare(value)) if (0.0..=1.0).contains(&value) => Rule::Share(value),
        Some(EnergySpec::InletShare(_)) => Rule::Invalid("Energy share must be between 0 and 100%"),
        Some(EnergySpec::FollowMassSplit) if material => match mass.zip(inlet_mass) {
            Some((outlet, inlet))
                if inlet > 0.0 && outlet - inlet <= 16.0 * f64::EPSILON * inlet =>
            {
                Rule::MaterialShare((outlet / inlet).min(1.0))
            }
            Some(_) => Rule::Invalid("The outlet mass exceeds the available inlet mass"),
            None => Rule::Invalid("A mass split needs known inlet and outlet rates"),
        },
        Some(EnergySpec::FollowMassSplit) => Rule::Invalid("A mass split requires a material link"),
        Some(EnergySpec::Remainder) => Rule::Remainder,
        None => Rule::Missing,
    }
}

fn utility_sign(document: &Document, flow: &Flow) -> Option<f64> {
    let from = document
        .blocks
        .iter()
        .find(|block| block.id == flow.from)?
        .role;
    let to = document
        .blocks
        .iter()
        .find(|block| block.id == flow.to)?
        .role;
    match (from, to) {
        (Role::Source, Role::Process) => Some(1.0),
        (Role::Process, Role::Sink) => Some(-1.0),
        _ => None,
    }
}

fn utility_duty(document: &Document, flow: &Flow, properties: &PropertyResults) -> Rule {
    if !flow.energy_kind.allows_thermal_utility() {
        return Rule::Invalid("Thermal utilities require a heat or cooling link");
    }
    let Some(sign) = utility_sign(document, flow) else {
        return Rule::Invalid("Assign a utility to a boundary energy flow");
    };
    let Some(entry) = &flow.utility else {
        return Rule::Invalid("Set the utility service and its supply and return states");
    };
    let Some(rate) = entry.mass_rate_kg_s else {
        return Rule::Missing;
    };
    if !rate.is_finite() || rate < 0.0 {
        return Rule::Invalid("Set a nonnegative utility mass rate");
    }
    let utility = match properties.utility(flow.id) {
        Some(Ok(utility)) => utility,
        Some(Err(_)) => return Rule::Invalid("Utility states could not be calculated"),
        None => return Rule::Pending,
    };
    let Some(heat) = utility.heat_to_process_j_kg() else {
        return Rule::Invalid("The utility needs a defined water balance");
    };
    let duty = sign * rate * heat;
    if duty < 0.0 || (rate > 0.0 && heat != 0.0 && duty == 0.0) {
        Rule::Invalid(
            "Utility state change is incompatible with the energy link direction or range",
        )
    } else {
        Rule::Value(duty)
    }
}

type UtilityAssociations = BTreeMap<Id, Result<(Id, Id), &'static str>>;

fn utility_associations(document: &Document, roles: &BTreeMap<Id, Role>) -> UtilityAssociations {
    if document
        .flows
        .iter()
        .all(|flow| flow.utility_material_pair.is_none())
    {
        return BTreeMap::new();
    }
    let flows: BTreeMap<_, _> = document.flows.iter().map(|flow| (flow.id, flow)).collect();
    let mut uses = BTreeMap::<Id, usize>::new();
    for pair in document
        .flows
        .iter()
        .filter_map(|flow| flow.utility_material_pair)
    {
        for id in [pair.supply, pair.return_flow].into_iter().flatten() {
            *uses.entry(id).or_default() += 1;
        }
    }
    document
        .flows
        .iter()
        .filter_map(|flow| {
            let pair = flow.utility_material_pair?;
            let validate = || {
                let block = match (roles.get(&flow.from), roles.get(&flow.to)) {
                    (Some(Role::Source), Some(Role::Process)) => flow.to,
                    (Some(Role::Process), Some(Role::Sink)) => flow.from,
                    _ => return Err("Only a boundary thermal duty can link material flows"),
                };
                if !flow
                    .duty_kind()
                    .is_some_and(EnergyKind::allows_thermal_utility)
                {
                    return Err("Only a boundary thermal duty can link material flows");
                }
                let supply = pair
                    .supply
                    .and_then(|id| flows.get(&id))
                    .filter(|supply| {
                        supply.spec.medium() == FlowMedium::Material
                            && supply.to == block
                            && roles.get(&supply.from) == Some(&Role::Source)
                    })
                    .ok_or("Select a material supply from a source to this block")?;
                let return_flow = pair
                    .return_flow
                    .and_then(|id| flows.get(&id))
                    .filter(|returned| {
                        returned.spec.medium() == FlowMedium::Material
                            && returned.from == block
                            && roles.get(&returned.to) == Some(&Role::Sink)
                    })
                    .ok_or("Select a material return from this block to a sink")?;
                if uses[&supply.id] > 1 || uses[&return_flow.id] > 1 {
                    return Err("A material flow can only be linked to one duty");
                }
                Ok((supply.id, return_flow.id))
            };
            Some((flow.id, validate()))
        })
        .collect()
}

fn resolve(
    document: &Document,
    quantity: Quantity,
    ports: &BTreeMap<Id, Ports>,
    roles: &BTreeMap<Id, Role>,
    mass: Option<&QuantityResult>,
    properties: &PropertyResults,
    associations: &UtilityAssociations,
) -> QuantityResult {
    let missing_ports = unconnected_ports(document, quantity);
    let rules: Vec<_> = document
        .flows
        .iter()
        .map(|flow| {
            if quantity == Quantity::Energy
                && let Some(association) = associations.get(&flow.id)
            {
                return match association {
                    Ok(_) => Rule::NotApplicable,
                    Err(message) => Rule::Invalid(message),
                };
            }
            let energy = flow.spec.energy();
            let outlet_rule = match quantity {
                Quantity::Mass => matches!(
                    flow.spec,
                    FlowSpec::Material { mass: Some(spec), .. } if spec.is_outlet_rule()
                ),
                Quantity::Energy => {
                    document.energy_enabled && energy.is_some_and(EnergySpec::is_outlet_rule)
                }
            };
            if outlet_rule {
                if roles.get(&flow.from) != Some(&Role::Process) {
                    return Rule::Invalid("A calculated outlet must start at a process block");
                }
                let needs_material =
                    quantity == Quantity::Mass || energy == Some(EnergySpec::FollowMassSplit);
                let has_inlet = ports[&flow.from].inlet.iter().any(|&index| {
                    !needs_material || document.flows[index].spec.medium() == FlowMedium::Material
                });
                if !has_inlet {
                    return Rule::Invalid(if needs_material {
                        "Connect a material inlet to calculate this outlet"
                    } else {
                        "Connect an inlet to calculate this energy outlet"
                    });
                }
            }
            rule(document, flow, quantity, mass, properties)
        })
        .collect();
    let mut rates: Vec<_> = document
        .flows
        .iter()
        .zip(&rules)
        .map(|(flow, rule)| match *rule {
            Rule::Value(value) => checked_rate(value, quantity),
            Rule::Missing => Rate::Missing,
            Rule::Pending => Rate::Pending,
            Rule::Invalid(message) => Rate::Invalid(message),
            Rule::NotApplicable => Rate::NotApplicable,
            Rule::Remainder | Rule::Share(_) | Rule::MaterialShare(_)
                if missing_ports.get(&flow.from).is_some_and(|ports| {
                    ports
                        .iter()
                        .any(|(direction, _)| *direction == Direction::Inlet)
                }) =>
            {
                Rate::Invalid("Connect the required inlets")
            }
            Rule::Remainder if missing_ports.contains_key(&flow.from) => {
                Rate::Invalid("Connect the required outlets before calculating a remainder")
            }
            Rule::Remainder
                if ports[&flow.from]
                    .outlet
                    .iter()
                    .filter(|&&index| matches!(rules[index], Rule::Remainder))
                    .count()
                    > 1 =>
            {
                Rate::Invalid("Specify at most one remainder per block")
            }
            Rule::Share(0.0) => Rate::Value(0.0),
            Rule::Remainder | Rule::Share(_) | Rule::MaterialShare(_) => Rate::Unresolved,
        })
        .collect();
    loop {
        let mut changed = false;
        for (index, flow) in document.flows.iter().enumerate() {
            if rates[index] != Rate::Unresolved {
                continue;
            }
            let block = &ports[&flow.from];
            let rule = rules[index];
            let inlet_flows = block.inlet.iter().copied().filter(|&inlet| {
                !matches!(rule, Rule::MaterialShare(_))
                    || document.flows[inlet].spec.medium() == FlowMedium::Material
            });
            let Some(inlet) = sum(inlet_flows, &rates) else {
                continue;
            };
            let value = match rule {
                Rule::Share(fraction) | Rule::MaterialShare(fraction) => inlet * fraction,
                Rule::Remainder => {
                    let Some(outlet) = sum(
                        block.outlet.iter().copied().filter(|other| *other != index),
                        &rates,
                    ) else {
                        continue;
                    };
                    let rest = inlet - outlet;
                    if rest.abs() <= 16.0 * f64::EPSILON * inlet.abs().max(outlet.abs()) {
                        0.0
                    } else {
                        rest
                    }
                }
                _ => unreachable!("only calculated rules can be unresolved"),
            };
            rates[index] = if quantity == Quantity::Energy
                && value < 0.0
                && matches!(flow.spec, FlowSpec::Energy { .. })
            {
                Rate::Invalid("The calculated energy would flow into the block")
            } else if quantity == Quantity::Energy
                && value != 0.0
                && mass.and_then(|result| result.rates.get(&flow.id)) == Some(&Rate::Value(0.0))
            {
                Rate::Invalid("Zero mass cannot carry energy")
            } else {
                checked_rate(value, quantity)
            };
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let blocks = roles
        .iter()
        .filter(|&(_, role)| *role == Role::Process)
        .map(|(&id, _)| {
            let ports = &ports[&id];
            let mut result = balance(quantity, &rates, &ports.inlet, &ports.outlet);
            if let Some(missing) = missing_ports.get(&id) {
                for (direction, _) in missing {
                    match direction {
                        Direction::Inlet => result.inlet = None,
                        Direction::Outlet => result.outlet = None,
                    }
                }
                result.residual = None;
                result.status = Status::Incomplete;
            }
            (id, result)
        })
        .collect();
    let mut plant = Ports::default();
    let mut by_energy_kind = BTreeMap::<Option<EnergyKind>, Ports>::new();
    let membership = document.stage_membership();
    let mut stage_boundaries: BTreeMap<_, _> = document
        .stages()
        .iter()
        .map(|stage| (stage.id, Ports::default()))
        .collect();
    for (index, flow) in document.flows.iter().enumerate() {
        let from_stage = membership.get(&flow.from).map(|stage| stage.id);
        let to_stage = membership.get(&flow.to).map(|stage| stage.id);
        if from_stage != to_stage {
            if let Some(id) = from_stage {
                stage_boundaries
                    .get_mut(&id)
                    .expect("stage")
                    .outlet
                    .push(index);
            }
            if let Some(id) = to_stage {
                stage_boundaries
                    .get_mut(&id)
                    .expect("stage")
                    .inlet
                    .push(index);
            }
        }
        let inlet = roles.get(&flow.from) == Some(&Role::Source);
        let outlet = roles.get(&flow.to) == Some(&Role::Sink);
        if inlet {
            plant.inlet.push(index);
        }
        if outlet {
            plant.outlet.push(index);
        }
        if quantity == Quantity::Energy && rates[index] != Rate::NotApplicable {
            if inlet {
                by_energy_kind
                    .entry(flow.duty_kind())
                    .or_default()
                    .inlet
                    .push(index);
            }
            if outlet {
                by_energy_kind
                    .entry(flow.duty_kind())
                    .or_default()
                    .outlet
                    .push(index);
            }
        }
    }
    let energy_boundary_rates = by_energy_kind
        .into_iter()
        .map(|(kind, flows)| EnergyBoundaryRates {
            kind,
            inlet: total_rate(quantity, &rates, &flows.inlet),
            outlet: total_rate(quantity, &rates, &flows.outlet),
        })
        .collect();
    QuantityResult {
        boundary: balance(quantity, &rates, &plant.inlet, &plant.outlet),
        energy_boundary_rates,
        blocks,
        stages: stage_boundaries
            .into_iter()
            .map(|(id, ports)| (id, balance(quantity, &rates, &ports.inlet, &ports.outlet)))
            .collect(),
        missing_ports,
        rates: document
            .flows
            .iter()
            .zip(rates)
            .map(|(flow, rate)| (flow.id, rate))
            .collect(),
    }
}

fn unconnected_ports(
    document: &Document,
    quantity: Quantity,
) -> BTreeMap<Id, Vec<(Direction, String)>> {
    if quantity == Quantity::Energy && !document.energy_enabled {
        return BTreeMap::new();
    }
    let connected: BTreeSet<_> = document
        .flows
        .iter()
        .flat_map(|flow| {
            [
                flow.from_port.map(|port| (flow.from, port)),
                flow.to_port.map(|port| (flow.to, port)),
            ]
            .into_iter()
            .flatten()
        })
        .collect();
    let mut missing = BTreeMap::<_, Vec<_>>::new();
    for block in &document.blocks {
        let Some(template) = &block.template else {
            continue;
        };
        for (index, port) in template.ports.iter().enumerate() {
            if port.required
                && (quantity == Quantity::Energy
                    || port.specification.medium() == FlowMedium::Material)
                && !connected.contains(&(block.id, index))
            {
                missing
                    .entry(block.id)
                    .or_default()
                    .push((port.direction, port.name.clone()));
            }
        }
    }
    missing
}

fn checked_rate(value: f64, quantity: Quantity) -> Rate {
    if !value.is_finite() || !quantity.to_display(value).is_finite() {
        Rate::Invalid("Rate exceeds the numeric range")
    } else if quantity == Quantity::Mass && value < 0.0 {
        Rate::Invalid("The remaining mass would flow into the block")
    } else {
        Rate::Value(value)
    }
}

fn sum(indexes: impl Iterator<Item = usize>, rates: &[Rate]) -> Option<f64> {
    indexes
        .filter_map(|index| (rates[index] != Rate::NotApplicable).then_some(rates[index]))
        .try_fold(0.0, |total, rate| rate.value().map(|value| total + value))
        .filter(|value| value.is_finite())
}

fn balance(quantity: Quantity, rates: &[Rate], inlet: &[usize], outlet: &[usize]) -> Balance {
    let present = inlet
        .iter()
        .chain(outlet)
        .any(|&index| rates[index] != Rate::NotApplicable);
    let total_in = total_rate(quantity, rates, inlet);
    let total_out = total_rate(quantity, rates, outlet);
    let residual = total_in
        .zip(total_out)
        .map(|(left, right)| left - right)
        .filter(|value| quantity.to_display(*value).is_finite());
    let magnitude = |indices: &[usize]| {
        indices
            .iter()
            .filter_map(|&index| rates[index].value())
            .map(|value| value.abs() * RELATIVE_CLOSURE_TOLERANCE)
            .sum::<f64>()
    };
    let tolerance = closure_tolerance(quantity, magnitude(inlet), magnitude(outlet));
    let status = match (present, residual) {
        (false, _) => Status::Empty,
        (_, None) => Status::Incomplete,
        (_, Some(residual)) if residual.abs() <= tolerance => Status::Closed,
        _ => Status::Unbalanced,
    };
    Balance {
        inlet: total_in,
        outlet: total_out,
        residual,
        status,
    }
}

fn closure_tolerance(quantity: Quantity, inlet: f64, outlet: f64) -> f64 {
    let floor = match quantity {
        Quantity::Mass => 1e-9,
        Quantity::Energy => 1e-3,
    };
    inlet.max(outlet).max(floor)
}

fn total_rate(quantity: Quantity, rates: &[Rate], indexes: &[usize]) -> Option<f64> {
    sum(indexes.iter().copied(), rates).filter(|value| quantity.to_display(*value).is_finite())
}
