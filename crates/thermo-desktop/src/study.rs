//! Sensitivity and case studies using the project and property solve APIs.

mod execution;
mod view;

use flowsheet_core::{
    Flowsheet, PressureSpec, SeparatorThermal, StreamId, ThermalSpec, UnitId, UnitSpec,
};
use flowsheet_project::{PackageSelection, Provenance};
use serde::{Deserialize, Serialize};

use crate::units::{Quantity, UnitDisplay};

#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use execution::process_tests::coordinate_test_run;
pub use execution::worker;
pub(crate) use view::Studies;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StudyAction {
    Open,
    Run,
    Cancel,
    Resume,
    Export,
}

impl StudyAction {
    pub(crate) const ALL: [Self; 5] = [
        Self::Open,
        Self::Run,
        Self::Cancel,
        Self::Resume,
        Self::Export,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => "Open saved study run…",
            Self::Run => "Run study",
            Self::Cancel => "Cancel study",
            Self::Resume => "Resume ordered study",
            Self::Export => "Export study CSV…",
        }
    }
}

const MAX_POINTS: usize = 100;
const MAX_INPUTS: usize = 4;
const MAX_OUTPUTS: usize = 8;
const MAX_WORKERS: usize = 4;

const fn serial_workers() -> usize {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Field {
    Temperature,
    Pressure,
    MolarFlow,
    OutletTemperature,
    OutletPressure,
    Duty,
    SplitFraction,
}

impl Field {
    const ALL: [Self; 7] = [
        Self::Temperature,
        Self::Pressure,
        Self::MolarFlow,
        Self::OutletTemperature,
        Self::OutletPressure,
        Self::Duty,
        Self::SplitFraction,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature (K)",
            Self::Pressure => "Absolute pressure (Pa)",
            Self::MolarFlow => "Molar flow (mol/s)",
            Self::OutletTemperature => "Outlet temperature (K)",
            Self::OutletPressure => "Outlet absolute pressure (Pa)",
            Self::Duty => "Duty (W)",
            Self::SplitFraction => "First outlet fraction (mol/mol)",
        }
    }

    fn quantity(self) -> Quantity {
        match self {
            Self::Temperature | Self::OutletTemperature => Quantity::Temperature,
            Self::Pressure | Self::OutletPressure => Quantity::Pressure,
            Self::MolarFlow => Quantity::MolarFlow,
            Self::Duty => Quantity::Duty,
            Self::SplitFraction => Quantity::Fraction,
        }
    }

    fn display_label(self, units: UnitDisplay) -> String {
        quantity_label(self.label(), self.quantity(), units)
    }

    fn slot(self, spec: &mut UnitSpec) -> Option<&mut Option<f64>> {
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

    fn accepts(self, value: f64) -> bool {
        value.is_finite()
            && match self {
                Self::Duty => true,
                Self::SplitFraction => (0.0..=1.0).contains(&value),
                Self::MolarFlow => value >= 0.0,
                _ => value > 0.0,
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Input {
    Unit(u64, Field),
    Property(Field),
}

impl Input {
    fn field(self) -> Field {
        match self {
            Self::Unit(_, field) | Self::Property(field) => field,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Output {
    StreamFlow(u64),
    StreamTemperature(u64),
    StreamPressure(u64),
    StreamFraction(u64, String),
    Duty(u64),
    ReactionExtent(u64, u64),
    RecycleResidual,
    Enthalpy,
    Entropy,
    VaporFraction,
}

impl Output {
    fn quantity(&self) -> Quantity {
        match self {
            Self::StreamFlow(_) | Self::ReactionExtent(..) => Quantity::MolarFlow,
            Self::StreamTemperature(_) => Quantity::Temperature,
            Self::StreamPressure(_) => Quantity::Pressure,
            Self::StreamFraction(..) | Self::VaporFraction => Quantity::Fraction,
            Self::Duty(_) => Quantity::Duty,
            Self::RecycleResidual => Quantity::Factor,
            Self::Enthalpy => Quantity::MolarEnthalpy,
            Self::Entropy => Quantity::MolarEntropy,
        }
    }
}

/// Saved labels retain the captured tags and the original SI suffix.
fn quantity_label(label: &str, quantity: Quantity, units: UnitDisplay) -> String {
    if quantity == Quantity::Factor {
        return label.into();
    }
    let label = label
        .rsplit_once(" (")
        .filter(|(_, suffix)| suffix.ends_with(')'))
        .map_or(label, |(name, _)| name);
    let symbol = match quantity {
        Quantity::Fraction => units.mole_fraction_symbol(),
        _ => units.symbol(quantity),
    };
    let label = if quantity == Quantity::Pressure && units.pressure_label() == "Gauge pressure" {
        if let Some(prefix) = label.strip_suffix("Absolute pressure") {
            format!("{prefix}Gauge pressure")
        } else if let Some(prefix) = label.strip_suffix("absolute pressure") {
            format!("{prefix}gauge pressure")
        } else {
            label.into()
        }
    } else {
        label.into()
    };
    format!("{label} ({symbol})")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Binding<T> {
    key: T,
    label: String,
}

#[derive(Debug, Serialize, Deserialize)]
enum Baseline {
    Flowsheet {
        fingerprint: String,
        revision: u64,
        input_values: Vec<f64>,
    },
    Property {
        package: PackageSelection,
        fractions: Vec<f64>,
        temperature_k: f64,
        pressure_pa: f64,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum StudyMode {
    #[default]
    Independent,
    OrderedContinuation {
        on_failure: OnFailure,
    },
}

impl StudyMode {
    fn is_independent(&self) -> bool {
        *self == Self::Independent
    }

    fn label(self) -> &'static str {
        match self {
            Self::Independent => "Independent points",
            Self::OrderedContinuation { .. } => "Ordered Continuation",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum OnFailure {
    #[default]
    Continue,
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    captured_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_project: Option<String>,
    baseline: Baseline,
    provenance: Provenance,
    inputs: Vec<Binding<Input>>,
    outputs: Vec<Binding<Output>>,
    rows: Vec<Vec<Option<f64>>>,
    // Absent in older runs, whose plan type cannot always be recovered from the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grid: Option<bool>,
    timeout_seconds: u64,
    #[serde(default = "serial_workers")]
    workers: usize,
    #[serde(default, skip_serializing_if = "StudyMode::is_independent")]
    mode: StudyMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Status {
    Solved,
    InvalidInput,
    SolveFailed,
    IncompleteOutput,
    TimedOut,
    WorkerError,
    Cancelled,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Solved => "Solved",
            Self::InvalidInput => "Invalid input",
            Self::SolveFailed => "Solve failed",
            Self::IncompleteOutput => "Converged · outputs unavailable",
            Self::TimedOut => "Timed out",
            Self::WorkerError => "Worker error",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Attempt {
    status: Status,
    elapsed_ms: u64,
    detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<AttemptStart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum AttemptStart {
    Baseline,
    Point(usize),
}

impl AttemptStart {
    fn label(self) -> String {
        match self {
            Self::Baseline => "Baseline recycle guesses".into(),
            Self::Point(index) => format!("Recycle seed from point {}", index + 1),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Point {
    applied: Vec<f64>,
    outputs: Vec<Option<f64>>,
    attempts: Vec<Attempt>,
}

impl Point {
    fn status(&self) -> Status {
        self.attempts
            .last()
            .map_or(Status::WorkerError, |attempt| attempt.status)
    }

    fn converged(&self) -> bool {
        // Even in legacy records, incomplete observations follow a successful solve.
        matches!(self.status(), Status::Solved | Status::IncompleteOutput)
    }

    fn matches_plan(&self, manifest: &Manifest, index: usize) -> bool {
        !self.attempts.is_empty()
            && (self.applied.is_empty() || self.applied.len() == manifest.inputs.len())
            && (self.outputs.is_empty() || self.outputs.len() == manifest.outputs.len())
            && (!self.converged()
                || self.applied.len() == manifest.inputs.len()
                    && self.outputs.len() == manifest.outputs.len()
                    && self
                        .applied
                        .iter()
                        .zip(&manifest.rows[index])
                        .all(|(applied, value)| value.is_none_or(|value| *applied == value)))
    }
}

fn input_value(flowsheet: &Flowsheet, input: Input) -> Option<f64> {
    let Input::Unit(id, field) = input else {
        return None;
    };
    field
        .slot(&mut flowsheet.unit(UnitId(id))?.spec.clone())
        .copied()
        .flatten()
}

fn apply_row(
    flowsheet: &mut Flowsheet,
    inputs: &[Binding<Input>],
    row: &[Option<f64>],
) -> Result<Vec<f64>, String> {
    let mut applied = Vec::with_capacity(inputs.len());
    for (binding, value) in inputs.iter().zip(row) {
        let Input::Unit(id, field) = binding.key else {
            return Err("Expected a flowsheet specification.".into());
        };
        let id = UnitId(id);
        let mut spec = flowsheet
            .unit(id)
            .ok_or("The unit no longer exists.")?
            .spec
            .clone();
        let slot = field
            .slot(&mut spec)
            .filter(|slot| slot.is_some())
            .ok_or_else(|| {
                format!(
                    "{} is unavailable or owned by another specification.",
                    binding.label
                )
            })?;
        let value = value.or(*slot).expect("specified field");
        if !field.accepts(value) {
            return Err(format!("{} is outside its allowed range.", binding.label));
        }
        if *slot != Some(value) {
            *slot = Some(value);
            flowsheet
                .try_set_spec(id, spec)
                .map_err(|error| error.to_string())?;
        }
        applied.push(value);
    }
    Ok(applied)
}

fn stream(id: u64) -> StreamId {
    StreamId(id)
}

fn grid(start: f64, end: f64, count: usize) -> Result<Vec<Vec<Option<f64>>>, String> {
    if !(2..=MAX_POINTS).contains(&count) || !start.is_finite() || !end.is_finite() || start == end
    {
        return Err(format!(
            "Enter distinct finite endpoints and a count from 2 to {MAX_POINTS}."
        ));
    }
    let step = (end - start) / (count - 1) as f64;
    let mut values: Vec<_> = (0..count - 1)
        .map(|i| step.mul_add(i as f64, start))
        .collect();
    values.push(end);
    if !values.iter().all(|v| v.is_finite()) || values.windows(2).any(|p| p[0] == p[1]) {
        return Err("The requested grid cannot be represented at this spacing.".into());
    }
    Ok(values.into_iter().map(|value| vec![Some(value)]).collect())
}
