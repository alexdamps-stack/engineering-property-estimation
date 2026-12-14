//! Session-only analysis with the selected model in the Properties workspace.

#[cfg(test)]
mod tests;
mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

use eframe::egui::Context;
use flowsheet_project::{PackageChoice, PackageSelection, PreparedPackage};
use property_packages::{EquilibriumCo2PartialPressure, EquilibriumState};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::app::commands::AnalysisAction;
use crate::units::{Measurement, Quantity, UnitDisplay};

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
    amine_result: Option<(u64, EquilibriumCo2PartialPressure)>,
    error: Option<String>,
}

impl PropertyAnalysis {
    pub(crate) fn command_reason(
        &self,
        action: AnalysisAction,
        package: Option<&Result<PreparedPackage, String>>,
    ) -> Option<String> {
        let package = match package {
            None => return Some("Create or open a project first.".into()),
            Some(Err(error)) => {
                return Some(format!(
                    "Review the default property model before running analysis. {error}"
                ));
            }
            Some(Ok(package)) => package,
        };
        let amine = package
            .package()
            .supports_equilibrium_co2_partial_pressure();
        match action {
            AnalysisAction::Run if amine => Some("Use Estimate CO₂ partial pressure for this model.".into()),
            AnalysisAction::Run if package.selection().variant == PackageChoice::EosCg2021 => {
                Some("EOS-CG-2021 provides gas-branch properties only. Select an equilibrium property model to run TP analysis.".into())
            }
            AnalysisAction::Run if self.job.is_some() => Some("A property analysis is running.".into()),
            AnalysisAction::Estimate if !amine => Some("Select the Amine property model first.".into()),
            _ => None,
        }
    }

    pub(crate) fn execute(
        &mut self,
        action: AnalysisAction,
        package: &PreparedPackage,
        ctx: &Context,
    ) {
        self.draft.attempted = true;
        ctx.request_repaint();
        if let Some(index) = self.draft.first_invalid_fraction() {
            self.draft.reveal_fraction = Some(index);
            self.error = None;
            return;
        }
        if !self.draft.conditions_valid(action) {
            self.error = None;
            return;
        }
        match action {
            AnalysisAction::Run => self.start(package, ctx),
            AnalysisAction::Estimate => {
                let result = self
                    .draft
                    .first_temperature
                    .positive("Temperature", "K")
                    .and_then(|temperature| {
                        let fractions = self
                            .draft
                            .parse_fractions(&package.selection().components)?;
                        package
                            .package()
                            .equilibrium_co2_partial_pressure(&fractions, temperature)
                            .map_err(|error| error.to_string())
                    });
                self.error = match result {
                    Ok(result) => {
                        self.amine_result = Some((self.revision, result));
                        None
                    }
                    Err(error) => Some(error),
                };
            }
        }
    }

    pub(crate) fn sync_project(&mut self, generation: u64, selection: Option<&PackageSelection>) {
        if self.project_generation != generation {
            *self = Self {
                project_generation: generation,
                ..Self::default()
            };
        }
        if self.selection.as_ref() != selection {
            let previous = self
                .selection
                .as_ref()
                .map_or(&[][..], |p| p.components.as_slice());
            let roster = selection.map_or(&[][..], |p| p.components.as_slice());
            if previous != roster {
                self.draft.reconcile_fractions(previous, roster);
            }
            self.selection = selection.cloned();
            self.inputs_changed();
        }
    }

    fn inputs_changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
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

struct Draft {
    fractions: Vec<Option<f64>>,
    new_fractions: BTreeSet<String>,
    review_sum: bool,
    composition_history: Vec<CompositionSnapshot>,
    invalid_draft: Option<usize>,
    reveal_fraction: Option<usize>,
    attempted: bool,
    edited_fractions: BTreeSet<String>,
    pressure: Condition,
    first_temperature: Condition,
    last_temperature: Condition,
    sweep: bool,
    samples: String,
    samples_edited: bool,
    units: UnitDisplay,
}

#[derive(Default)]
struct Condition {
    measurement: Measurement,
    edited: bool,
}

impl Condition {
    fn positive(&self, field: &str, unit: &str) -> Result<f64, String> {
        self.measurement.positive(field, unit)
    }

    fn is_valid(&self) -> bool {
        self.measurement.si.is_some_and(|value| value > 0.0)
    }
}

struct CompositionSnapshot {
    fractions: Vec<Option<f64>>,
    new_fractions: BTreeSet<String>,
    review_sum: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            fractions: Vec::new(),
            new_fractions: BTreeSet::new(),
            review_sum: false,
            composition_history: Vec::new(),
            invalid_draft: None,
            reveal_fraction: None,
            attempted: false,
            edited_fractions: BTreeSet::new(),
            pressure: Condition::default(),
            first_temperature: Condition::default(),
            last_temperature: Condition::default(),
            sweep: false,
            samples: "11".into(),
            samples_edited: false,
            units: UnitDisplay::default(),
        }
    }
}

impl Draft {
    fn composition_snapshot(&self) -> CompositionSnapshot {
        CompositionSnapshot {
            fractions: self.fractions.clone(),
            new_fractions: self.new_fractions.clone(),
            review_sum: self.review_sum,
        }
    }

    fn undo_composition(&mut self) -> bool {
        let Some(previous) = self.composition_history.pop() else {
            return false;
        };
        self.fractions = previous.fractions;
        self.new_fractions = previous.new_fractions;
        self.review_sum = previous.review_sum;
        true
    }

    fn first_invalid_fraction(&self) -> Option<usize> {
        self.fractions
            .iter()
            .enumerate()
            .position(|(index, si)| si.is_none() || self.invalid_draft == Some(index))
    }

    fn fraction_error(&self, component: &str) -> String {
        let max = self.units.si_to_display(Quantity::Fraction, 1.0);
        let symbol = self.units.mole_fraction_symbol();
        let name = crate::component_display::ComponentDisplay::new(component).name;
        format!("Enter a mole fraction from 0 to {max} {symbol} for {name}.")
    }

    fn reconcile_fractions(&mut self, previous: &[String], roster: &[String]) {
        self.composition_history.clear();
        self.invalid_draft = None;
        self.reveal_fraction = None;
        let mut values: BTreeMap<_, _> = previous
            .iter()
            .zip(std::mem::take(&mut self.fractions))
            .collect();
        self.new_fractions.retain(|id| roster.contains(id));
        self.edited_fractions.retain(|id| roster.contains(id));
        self.fractions = roster
            .iter()
            .map(|id| {
                values.remove(id).unwrap_or_else(|| {
                    if !previous.is_empty() {
                        self.new_fractions.insert(id.clone());
                    }
                    None
                })
            })
            .collect();
        self.review_sum |= values.values().flatten().any(|&si| si > 0.0);
    }

    fn set_units(&mut self, units: UnitDisplay) {
        if units != self.units {
            self.pressure
                .measurement
                .redisplay(units, Quantity::Pressure);
            self.first_temperature
                .measurement
                .redisplay(units, Quantity::Temperature);
            self.last_temperature
                .measurement
                .redisplay(units, Quantity::Temperature);
            self.units = units;
        }
    }

    fn sample_count(&self) -> Result<usize, String> {
        self.samples
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| (2..=MAX_SAMPLES).contains(count))
            .ok_or_else(|| format!("Enter a whole sample count from 2 to {MAX_SAMPLES}."))
    }

    fn conditions_valid(&self, action: AnalysisAction) -> bool {
        self.first_temperature.is_valid()
            && (matches!(action, AnalysisAction::Estimate)
                || (self.pressure.is_valid()
                    && (!self.sweep
                        || (self.last_temperature.is_valid() && self.sample_count().is_ok()))))
    }

    fn parse_fractions(&self, roster: &[String]) -> Result<Vec<f64>, String> {
        if roster.is_empty() || self.fractions.len() != roster.len() {
            return Err("Review the project component roster before running analysis.".into());
        }
        let fractions = roster
            .iter()
            .zip(&self.fractions)
            .map(|(component, &value)| value.ok_or_else(|| self.fraction_error(component)))
            .collect::<Result<Vec<_>, _>>()?;
        let total: f64 = fractions.iter().sum();
        if (total - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(format!(
                "Mole fractions must add up to {}. Sum {}.",
                self.units.mole_fraction_value(Some(1.0)),
                self.units.mole_fraction_value(Some(total)),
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
            let count = self.sample_count()?;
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
        let _ = thermo_types::parallel::ordered(
            input.temperatures_k.len(),
            |i| {
                if cancelled.load(Ordering::Relaxed) {
                    return None;
                }
                Some(
                    package
                        .package()
                        .tp(&input.fractions, input.temperatures_k[i], input.pressure_pa)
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
                        }),
                )
            },
            |i, result| match result {
                None => std::ops::ControlFlow::Break(()),
                Some(Ok(point)) => {
                    points.push(point);
                    std::ops::ControlFlow::Continue(())
                }
                Some(Err(error)) => {
                    failure = Some(PointFailure {
                        temperature_k: input.temperatures_k[i],
                        error,
                    });
                    std::ops::ControlFlow::Break(())
                }
            },
        );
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
