//! Session-only analysis with the active property package.

mod calculation;
mod tables;
#[cfg(test)]
mod tests;
mod view;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

use eframe::egui::Context;
use flowsheet_project::{PackageSelection, PreparedPackage, StateResult};
use property_packages::{EquilibriumCo2PartialPressure, EquilibriumState, SaturationState};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, ComponentId, Composition, CompositionBasis, MolarMass,
    NormalizationPolicy,
};

use crate::app::commands::AnalysisAction;
use crate::units::{Measurement, Quantity, UnitDisplay};
use calculation::Calculation;

const MAX_SAMPLES: usize = 41;

#[derive(Default)]
pub(crate) struct PropertyAnalysis {
    project_generation: u64,
    selection: Option<PackageSelection>,
    calculations: OnceCell<Vec<Calculation>>,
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
                    "Review the default property package before running analysis. {error}"
                ));
            }
            Some(Ok(package)) => package,
        };
        let amine = package
            .package()
            .supports_equilibrium_co2_partial_pressure();
        match action {
            AnalysisAction::Run if amine => {
                Some("Use Estimate CO₂ partial pressure for this package.".into())
            }
            AnalysisAction::Run if self.calculations(package).is_empty() => {
                Some("This property package has no supported calculations here.".into())
            }
            AnalysisAction::Run if self.job.is_some() => {
                Some("A property analysis is running.".into())
            }
            AnalysisAction::Estimate if !amine => Some(
                "Choose a property package that supports CO₂ partial-pressure estimation.".into(),
            ),
            _ => None,
        }
    }

    fn calculations(&self, package: &PreparedPackage) -> &[Calculation] {
        self.calculations
            .get_or_init(|| Calculation::available(package.package()))
    }

    fn sync_calculation(&mut self, package: &PreparedPackage) {
        let calculations = self.calculations(package);
        if let Some(&first) = calculations.first()
            && !calculations.contains(&self.draft.calculation)
        {
            self.draft.calculation = first;
            self.draft.attempted = false;
            self.inputs_changed();
        }
    }

    pub(crate) fn execute(
        &mut self,
        action: AnalysisAction,
        package: &PreparedPackage,
        ctx: &Context,
    ) {
        if matches!(action, AnalysisAction::Run) {
            self.sync_calculation(package);
        }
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
                        let fractions = self.draft.mole_fractions(package)?;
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
            if self.draft.basis == CompositionBasis::Mass
                && selection
                    .and_then(|s| s.prepare().ok())
                    .is_some_and(|p| p.package().component_molar_masses_kg_mol().is_err())
            {
                let converted = self
                    .selection
                    .as_ref()
                    .and_then(|s| s.prepare().ok())
                    .is_some_and(|previous| {
                        self.draft
                            .change_basis(CompositionBasis::Mole, &previous)
                            .is_ok()
                    });
                if !converted {
                    self.draft.basis = CompositionBasis::Mole;
                    self.draft.fractions.fill(None);
                    self.draft.composition_history.clear();
                    self.draft.invalid_draft = None;
                }
            }
            let previous = self
                .selection
                .as_ref()
                .map_or(&[][..], |p| p.components.as_slice());
            let roster = selection.map_or(&[][..], |p| p.components.as_slice());
            if previous != roster {
                self.draft.reconcile_fractions(previous, roster);
            }
            self.selection = selection.cloned();
            self.calculations.take();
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
            .validate(package)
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
    calculation: Calculation,
    basis: CompositionBasis,
    composition_version: u64,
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
    enthalpy: Condition,
    entropy: Condition,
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
            calculation: Calculation::Tp,
            basis: CompositionBasis::Mole,
            composition_version: 0,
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
            enthalpy: Condition::default(),
            entropy: Condition::default(),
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
        let basis = fraction_name(self.basis);
        let max = self.units.si_to_display(Quantity::Fraction, 1.0);
        let symbol = self.units.composition_fraction_symbol(self.basis);
        let name = crate::component_display::ComponentDisplay::new(component).name;
        format!("Enter a {basis} fraction from 0 to {max} {symbol} for {name}.")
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
            self.enthalpy
                .measurement
                .redisplay(units, Quantity::MolarEnthalpy);
            self.entropy
                .measurement
                .redisplay(units, Quantity::MolarEntropy);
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
        if matches!(action, AnalysisAction::Estimate) {
            return self.first_temperature.is_valid();
        }
        self.pressure.is_valid()
            && match self.calculation {
                Calculation::Tp => {
                    self.first_temperature.is_valid()
                        && (!self.sweep
                            || (self.last_temperature.is_valid() && self.sample_count().is_ok()))
                }
                Calculation::Transport => self.first_temperature.is_valid(),
                Calculation::Ph => self.enthalpy.measurement.si.is_some(),
                Calculation::Ps => self.entropy.measurement.si.is_some(),
                Calculation::Bubble | Calculation::Dew => true,
            }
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
                "{} fractions must add up to {}. Sum {}.",
                basis_label(self.basis),
                self.units.composition_fraction_value(Some(1.0), self.basis),
                self.units
                    .composition_fraction_value(Some(total), self.basis),
            ));
        }

        Ok(fractions)
    }

    fn mole_fractions(&self, package: &PreparedPackage) -> Result<Vec<f64>, String> {
        let fractions = self.parse_fractions(&package.selection().components)?;
        convert_fractions(package, fractions, self.basis, CompositionBasis::Mole)
    }

    fn change_basis(
        &mut self,
        selected: CompositionBasis,
        package: &PreparedPackage,
    ) -> Result<(), String> {
        if selected == self.basis {
            return Ok(());
        }
        if self.fractions.iter().any(Option::is_some) || self.invalid_draft.is_some() {
            let fractions = self.parse_fractions(&package.selection().components);
            let fractions = fractions
                .ok()
                .filter(|_| self.invalid_draft.is_none())
                .ok_or("Complete and normalize the composition before changing its basis.")?;
            self.fractions = convert_fractions(package, fractions, self.basis, selected)?
                .into_iter()
                .map(Some)
                .collect();
        }
        self.basis = selected;
        self.composition_history.clear();
        Ok(())
    }

    fn copy_stream(
        &mut self,
        state: &StateResult,
        package: &PreparedPackage,
    ) -> Result<(), String> {
        let fractions = convert_fractions(
            package,
            state.mole_fractions.clone(),
            CompositionBasis::Mole,
            self.basis,
        )?;
        self.composition_history.push(self.composition_snapshot());
        self.composition_version = self.composition_version.wrapping_add(1);
        self.fractions = fractions.into_iter().map(Some).collect();
        self.invalid_draft = None;
        self.reveal_fraction = None;
        self.new_fractions.clear();
        self.review_sum = false;
        self.first_temperature = Condition {
            measurement: Measurement::from_si(
                Some(state.temperature_k),
                self.units,
                Quantity::Temperature,
            ),
            edited: true,
        };
        self.pressure = Condition {
            measurement: Measurement::from_si(
                Some(state.pressure_pa),
                self.units,
                Quantity::Pressure,
            ),
            edited: true,
        };
        Ok(())
    }

    fn validate(&self, package: &PreparedPackage) -> Result<Input, String> {
        let fractions = self.mole_fractions(package)?;
        let pressure_pa = self.pressure.positive("Absolute pressure", "Pa(a)")?;
        let values = match self.calculation {
            Calculation::Tp => self.temperatures()?,
            Calculation::Transport => vec![self.first_temperature.positive("Temperature", "K")?],
            Calculation::Ph => vec![
                self.enthalpy
                    .measurement
                    .si
                    .ok_or("Enter a finite molar enthalpy.")?,
            ],
            Calculation::Ps => vec![
                self.entropy
                    .measurement
                    .si
                    .ok_or("Enter a finite molar entropy.")?,
            ],
            Calculation::Bubble | Calculation::Dew => Vec::new(),
        };
        Ok(Input {
            calculation: self.calculation,
            pressure_pa,
            values,
            fractions,
        })
    }

    fn temperatures(&self) -> Result<Vec<f64>, String> {
        let first = self.first_temperature.positive("Temperature", "K")?;
        if self.sweep {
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
            Ok(temperatures)
        } else {
            Ok(vec![first])
        }
    }
}

fn basis_label(basis: CompositionBasis) -> &'static str {
    match basis {
        CompositionBasis::Mole => "Mole",
        CompositionBasis::Mass => "Mass",
    }
}

fn fraction_name(basis: CompositionBasis) -> &'static str {
    match basis {
        CompositionBasis::Mole => "mole",
        CompositionBasis::Mass => "mass",
    }
}

fn convert_fractions(
    package: &PreparedPackage,
    fractions: Vec<f64>,
    from: CompositionBasis,
    to: CompositionBasis,
) -> Result<Vec<f64>, String> {
    if from == to {
        return Ok(fractions);
    }
    let convert = || {
        let ids = package
            .package()
            .component_ids()
            .into_iter()
            .map(ComponentId::new)
            .collect::<Result<Vec<_>, _>>()?;
        let masses = package.package().component_molar_masses_kg_mol()?;
        let masses = ids
            .iter()
            .cloned()
            .zip(masses.into_iter().map(MolarMass::new))
            .map(|(id, mass)| Ok((id, mass?)))
            .collect::<Result<Vec<_>, thermo_types::InputError>>()?;
        let converted = Composition::new(
            from,
            ids.into_iter().zip(fractions).collect(),
            NormalizationPolicy::RequireUnitSum,
        )?
        .convert(to, &masses)?;
        Ok::<_, thermo_types::CalculationError>(
            converted.entries().iter().map(|(_, f)| *f).collect(),
        )
    };
    convert().map_err(|error| error.to_string())
}

struct Input {
    calculation: Calculation,
    pressure_pa: f64,
    values: Vec<f64>,
    fractions: Vec<f64>,
}

struct PointFailure {
    value: Option<f64>,
    error: String,
}

struct Report {
    revision: u64,
    input: Input,
    package: PreparedPackage,
    points: Vec<EquilibriumState>,
    saturation: Option<SaturationState>,
    failure: Option<PointFailure>,
}

impl Report {
    fn calculate(
        revision: u64,
        input: Input,
        package: PreparedPackage,
        cancelled: &AtomicBool,
    ) -> Self {
        let mut points = Vec::with_capacity(input.values.len());
        let mut failure = None;
        let mut saturation = None;
        let backend = package.package();
        if let Some(kind) = input.calculation.saturation() {
            if !cancelled.load(Ordering::Relaxed) {
                match backend.saturation_temperature(&input.fractions, input.pressure_pa, kind) {
                    Ok(state) => saturation = Some(state),
                    Err(error) => {
                        failure = Some(PointFailure {
                            value: None,
                            error: error.to_string(),
                        })
                    }
                }
            }
        } else {
            let _ = thermo_types::parallel::ordered(
                input.values.len(),
                |i| {
                    if cancelled.load(Ordering::Relaxed) {
                        return None;
                    }
                    let z = &input.fractions;
                    let p = input.pressure_pa;
                    let value = input.values[i];
                    Some(
                        match input.calculation {
                            Calculation::Tp | Calculation::Transport => backend.tp(z, value, p),
                            Calculation::Ph => backend.ph(z, p, value),
                            Calculation::Ps => backend.ps(z, p, value),
                            Calculation::Bubble | Calculation::Dew => unreachable!(),
                        }
                        .map_err(|error| error.to_string())
                        .and_then(|mut state| {
                            if state.phases.is_empty() || !state.enthalpy().is_finite() {
                                Err("The package returned no usable molar enthalpy.".into())
                            } else if state
                                .vapor_fraction()
                                .is_some_and(|value| !value.is_finite())
                            {
                                Err("The package returned a nonfinite vapor mole fraction.".into())
                            } else {
                                if input.calculation == Calculation::Transport {
                                    property_packages::annotate_transport(backend, &mut state);
                                }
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
                            value: Some(input.values[i]),
                            error,
                        });
                        std::ops::ControlFlow::Break(())
                    }
                },
            );
        }
        Self {
            revision,
            input,
            package,
            points,
            saturation,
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
