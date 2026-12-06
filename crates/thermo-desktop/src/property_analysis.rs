//! Session-only analysis with the selected model in the Properties workspace.

#[cfg(test)]
mod tests;
mod view;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

use eframe::egui::Context;
use flowsheet_project::{PackageSelection, PreparedPackage};
use property_packages::{EquilibriumCo2PartialPressure, EquilibriumState};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::units::{Quantity, UnitDisplay};

const MAX_SAMPLES: usize = 41;

#[derive(Default)]
pub(crate) struct PropertyAnalysis {
    project_generation: u64,
    selection: Option<PackageSelection>,
    revision: u64,
    draft: Draft,
    plot_quantity: view::PlotQuantity,
    job: Option<Job>,
    result: Option<Report>,
    amine_result: Option<Result<EquilibriumCo2PartialPressure, String>>,
    error: Option<String>,
}

impl PropertyAnalysis {
    pub(crate) fn sync_project(&mut self, generation: u64, selection: Option<&PackageSelection>) {
        if self.project_generation != generation {
            *self = Self {
                project_generation: generation,
                ..Self::default()
            };
        }
        if self.selection.as_ref() != selection {
            let previous = self.selection.as_ref().map(|package| &package.components);
            let roster = selection.map(|package| &package.components);
            if previous != roster {
                self.draft.fractions = vec![String::new(); roster.map_or(0, Vec::len)];
            }
            self.selection = selection.cloned();
            self.inputs_changed();
        }
    }

    fn inputs_changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
        self.amine_result = None;
    }

    fn start(&mut self, package: &PreparedPackage, ctx: &Context) {
        let job = self
            .draft
            .validate(&package.selection().components)
            .and_then(|input| Job::spawn(self.revision, input, package.clone(), ctx.clone()));
        match job {
            Ok(job) => {
                self.job = Some(job);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.receiver.try_recv() {
            Ok(report) => {
                self.result = Some(report);
                self.job = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.error = Some("The analysis stopped unexpectedly. Run it again.".into());
                self.job = None;
            }
            Err(TryRecvError::Empty) => (),
        }
    }

    fn is_current(&self, report: &Report) -> bool {
        report.revision == self.revision && self.job.is_none()
    }
}

/// Keep the SI value from the last edit so formatting on a display-unit
/// switch cannot change the physical input. Invalid text remains invalid.
#[derive(Default)]
struct Measurement {
    text: String,
    si: Option<f64>,
}

impl Measurement {
    fn parse(&mut self, units: UnitDisplay, quantity: Quantity) {
        self.si = units
            .parse_quantity(quantity, &self.text)
            .map(|value| units.display_to_si(quantity, value))
            .filter(|value| value.is_finite());
    }

    fn redisplay(&mut self, units: UnitDisplay, quantity: Quantity) {
        if let Some(value) = self.si {
            self.text = units
                .decimal()
                .format(units.si_to_display(quantity, value).to_string());
        }
    }

    fn positive(&self, field: &str, unit: &str) -> Result<f64, String> {
        self.si
            .filter(|&value| value > 0.0)
            .ok_or_else(|| format!("{field} must be finite and above 0 {unit}."))
    }
}

struct Draft {
    fractions: Vec<String>,
    pressure: Measurement,
    first_temperature: Measurement,
    last_temperature: Measurement,
    sweep: bool,
    samples: String,
    units: UnitDisplay,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            fractions: Vec::new(),
            pressure: Measurement::default(),
            first_temperature: Measurement::default(),
            last_temperature: Measurement::default(),
            sweep: false,
            samples: "11".into(),
            units: UnitDisplay::default(),
        }
    }
}

impl Draft {
    fn set_units(&mut self, units: UnitDisplay) {
        if units != self.units {
            let old_decimal = self.units.decimal();
            if old_decimal != units.decimal() {
                for fraction in &mut self.fractions {
                    if let Some(value) = old_decimal.parse(fraction) {
                        *fraction = units.decimal().format(value.to_string());
                    }
                }
            }
            self.pressure.redisplay(units, Quantity::Pressure);
            self.first_temperature
                .redisplay(units, Quantity::Temperature);
            self.last_temperature
                .redisplay(units, Quantity::Temperature);
            self.units = units;
        }
    }

    fn parse_fractions(&self, roster: &[String]) -> Result<Vec<f64>, String> {
        if roster.is_empty() || self.fractions.len() != roster.len() {
            return Err("Review the project component roster before running analysis.".into());
        }
        let fractions = roster
            .iter()
            .zip(&self.fractions)
            .map(|(component, text)| {
                self.units
                    .decimal()
                    .parse(text)
                    .filter(|value| (0.0..=1.0).contains(value))
                    .ok_or_else(|| format!("Enter a mole fraction from 0 to 1 for {component}."))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let total: f64 = fractions.iter().sum();
        if (total - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(format!(
                "Mole fractions must add up to 1. Entered total: {total}."
            ));
        }

        Ok(fractions)
    }

    fn validate(&self, roster: &[String]) -> Result<Input, String> {
        let fractions = self.parse_fractions(roster)?;
        let pressure_pa = self.pressure.positive("Absolute pressure", "Pa(a)")?;
        let first = self.first_temperature.positive("Temperature", "K")?;
        let temperatures_k = if self.sweep {
            let last = self.last_temperature.positive("End temperature", "K")?;
            if last <= first {
                return Err("End temperature must be above start temperature.".into());
            }
            let count = self
                .samples
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|count| (2..=MAX_SAMPLES).contains(count))
                .ok_or_else(|| format!("Enter a whole sample count from 2 to {MAX_SAMPLES}."))?;
            let step = (last - first) / (count - 1) as f64;
            let mut temperatures: Vec<_> = (0..count - 1)
                .map(|index| step.mul_add(index as f64, first))
                .collect();
            temperatures.push(last);
            if temperatures.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err("Increase the temperature range or reduce the sample count.".into());
            }
            temperatures
        } else {
            vec![first]
        };
        Ok(Input {
            pressure_pa,
            temperatures_k,
            fractions,
        })
    }
}

struct Input {
    pressure_pa: f64,
    temperatures_k: Vec<f64>,
    fractions: Vec<f64>,
}

struct PointFailure {
    temperature_k: f64,
    error: String,
}

struct Report {
    revision: u64,
    input: Input,
    package: PreparedPackage,
    points: Vec<EquilibriumState>,
    failure: Option<PointFailure>,
}

impl Report {
    fn calculate(
        revision: u64,
        input: Input,
        package: PreparedPackage,
        cancelled: &AtomicBool,
    ) -> Self {
        let mut points = Vec::with_capacity(input.temperatures_k.len());
        let mut failure = None;
        for &temperature_k in &input.temperatures_k {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let result = package
                .package()
                .tp(&input.fractions, temperature_k, input.pressure_pa)
                .map_err(|error| error.to_string())
                .and_then(|state| {
                    if state.phases.is_empty() || !state.enthalpy().is_finite() {
                        Err("The package returned no usable molar enthalpy.".into())
                    } else if state
                        .vapor_fraction()
                        .is_some_and(|value| !value.is_finite())
                    {
                        Err("The package returned a nonfinite vapor mole fraction.".into())
                    } else {
                        Ok(state)
                    }
                });
            match result {
                Ok(point) => points.push(point),
                Err(error) => {
                    failure = Some(PointFailure {
                        temperature_k,
                        error,
                    });
                    break;
                }
            }
        }
        Self {
            revision,
            input,
            package,
            points,
            failure,
        }
    }
}

struct Job {
    receiver: Receiver<Report>,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    fn spawn(
        revision: u64,
        input: Input,
        package: PreparedPackage,
        ctx: Context,
    ) -> Result<Self, String> {
        let (sender, receiver) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        std::thread::Builder::new()
            .name("property-analysis".into())
            .spawn(move || {
                let report = Report::calculate(revision, input, package, &worker_cancelled);
                let _ = sender.send(report);
                ctx.request_repaint();
            })
            .map_err(|error| format!("Could not start property analysis. Run it again. {error}"))?;
        Ok(Self {
            receiver,
            cancelled,
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
