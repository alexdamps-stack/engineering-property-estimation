//! Sensitivity and case studies using the project and property solve APIs.

mod execution;
mod view;

use flowsheet_core::{
    Flowsheet, PressureSpec, SeparatorThermal, StreamId, ThermalSpec, UnitId, UnitSpec,
};
use flowsheet_project::{PackageSelection, Provenance};
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use execution::process_tests::coordinate_test_run;
pub use execution::worker;
pub(crate) use view::Studies;

const MAX_POINTS: usize = 100;
const MAX_INPUTS: usize = 4;
const MAX_OUTPUTS: usize = 8;
const MAX_WORKERS: usize = 4;

const fn serial_workers() -> usize {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Input {
    Unit(u64, Field),
    Property(Field),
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
    baseline: Baseline,
    provenance: Provenance,
    inputs: Vec<Binding<Input>>,
    outputs: Vec<Binding<Output>>,
    rows: Vec<Vec<Option<f64>>>,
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
            Self::IncompleteOutput => "Incomplete output",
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

fn cases(text: &str, width: usize) -> Result<Vec<Vec<Option<f64>>>, String> {
    let mut rows = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if rows.len() == MAX_POINTS {
            return Err(format!("A run can contain at most {MAX_POINTS} cases."));
        }
        let row: Result<Vec<_>, _> = line
            .split(',')
            .take(width + 1)
            .map(|cell| {
                let cell = cell.trim();
                if cell.is_empty() || cell.eq_ignore_ascii_case("baseline") {
                    Ok(None)
                } else {
                    cell.parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .map(Some)
                        .ok_or_else(|| {
                            format!(
                                "Case {} contains a value that is not a finite number.",
                                rows.len() + 1
                            )
                        })
                }
            })
            .collect();
        let row = row?;
        if row.len() != width {
            return Err(format!("Case {} needs {width} fields.", rows.len() + 1));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("Enter at least one case.".into());
    }
    Ok(rows)
}
