use engineering_desktop_style::dialog::{DialogFocus, escape_window, name_dialog};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use block_balance::{
    Document, PROCESS_MODELS, ProcessPackage, PropertyRequest, PropertyResults, StreamState,
    UtilityEntry, UtilityService, UtilityState, available_components_for, required_utility_package,
};
use eframe::egui::{self, ComboBox, ScrollArea, Ui};
use engineering_desktop_style::numbers::decimal_drag;
use engineering_units::{Quantity as Measure, UnitOverride};

use crate::numbers::{decimal, field_with_unit, quantity_field};

const QUALIFICATION_URL: &str = "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/projects/block-flow/docs/block-flow-property-qualification.md";

#[derive(Default)]
pub struct PropertyWorker {
    request: Option<PropertyRequest>,
    active: Option<PropertyJob>,
    result: Option<PropertyResults>,
    error: Option<String>,
    stale: bool,
}

struct PropertyJob {
    results: Receiver<PropertyResults>,
    superseded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PropertyStatus {
    Idle,
    Calculating,
    Stale,
    Current,
    Failed,
}

impl PropertyWorker {
    pub fn update(&mut self, document: &Document, ctx: &egui::Context) {
        let request = document.property_request();
        if self.request.as_ref() != Some(&request) {
            self.stale = !request.is_empty()
                && (self.stale || self.result.is_some() || self.active.is_some());
            if let Some(job) = &mut self.active {
                job.superseded = true;
            }
            self.request = Some(request.clone());
            self.result = None;
            self.error = None;
        }
        if let Some(job) = &self.active {
            match job.results.try_recv() {
                Ok(result) => {
                    if !job.superseded {
                        self.result = Some(result);
                        self.stale = false;
                    }
                    self.active = None;
                }
                Err(TryRecvError::Disconnected) => {
                    if !job.superseded {
                        self.error = Some("The property worker stopped unexpectedly.".into());
                    }
                    self.active = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.active.is_some()
            || self.result.is_some()
            || self.error.is_some()
            || request.is_empty()
        {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("block-properties".into())
            .spawn(move || {
                if let Ok(result) = std::panic::catch_unwind(|| request.calculate()) {
                    let _ = sender.send(result);
                }
                drop(sender);
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.active = Some(PropertyJob {
                    results: receiver,
                    superseded: false,
                });
            }
            Err(error) => {
                self.error = Some(format!("Could not start the property worker: {error}"))
            }
        }
    }

    pub fn result(&self) -> Option<&PropertyResults> {
        self.result.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn status(&self) -> PropertyStatus {
        if self.error.is_some() {
            PropertyStatus::Failed
        } else if self.result.is_some() {
            PropertyStatus::Current
        } else if self.stale {
            PropertyStatus::Stale
        } else if self
            .request
            .as_ref()
            .is_some_and(|request| !request.is_empty())
        {
            PropertyStatus::Calculating
        } else {
            PropertyStatus::Idle
        }
    }

    pub fn retry(&mut self, ctx: &egui::Context) {
        self.error = None;
        ctx.request_repaint();
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PropertySection {
    #[default]
    Package,
    Components,
    Interactions,
}

pub fn package_window(
    ctx: &egui::Context,
    open: &mut bool,
    focus: &mut DialogFocus,
    fallback: Option<egui::Id>,
    document: &mut Document,
) {
    let title = "Process properties";
    let id = egui::Id::unique(title);
    if !*open {
        return;
    }
    if escape_window(ctx, id) {
        *open = false;
        focus.restore(ctx, fallback);
        return;
    }
    let before = document.process_package.clone();
    let section_id = id.with("section");
    let mut section = ctx
        .data(|data| data.get_temp::<PropertySection>(section_id))
        .unwrap_or_default();
    egui::Window::new(title)
        .id(id)
        .collapsible(false)
        .open(open)
        .default_width(430.0)
        .show(ctx, |ui| {
            if document.process_package.is_none() {
                section = PropertySection::Package;
            }
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    for (candidate, label) in [
                        (PropertySection::Package, "Package"),
                        (PropertySection::Components, "Components"),
                        (PropertySection::Interactions, "Interactions"),
                    ] {
                        let enabled = candidate == PropertySection::Package
                            || document.process_package.is_some();
                        let item = ui.add_enabled(
                            enabled,
                            egui::Button::selectable(section == candidate, label),
                        );
                        if candidate == section && candidate != PropertySection::Package {
                            focus.initial(ui, &item);
                        }
                        if item.clicked() {
                            section = candidate;
                        }
                    }
                });
                ui.separator();
                ScrollArea::vertical()
                    .id_salt(section as u8)
                    .max_height(490.0)
                    .show(ui, |ui| {
                        let Some(package) = &mut document.process_package else {
                            let select = ui.button("Select a process package");
                            focus.initial(ui, &select);
                            if select.clicked() {
                                document.process_package = Some(ProcessPackage::default());
                            }
                            return;
                        };
                        match section {
                            PropertySection::Package => {
                                ui.hyperlink_to("Process model qualification", QUALIFICATION_URL);
                                ui.label(
                                    "Use one process package for the material energy balance.",
                                );
                                let previous = package.model;
                                let model = ComboBox::from_label("Model")
                                    .selected_text(package.model.label())
                                    .show_ui(ui, |ui| {
                                        for model in PROCESS_MODELS {
                                            ui.selectable_value(
                                                &mut package.model,
                                                model,
                                                model.label(),
                                            );
                                        }
                                    });
                                focus.initial(ui, &model.response);
                                if previous != package.model {
                                    package.clear_interactions();
                                }
                                if ui.button("Clear property package").clicked() {
                                    document.process_package = None;
                                }
                            }
                            PropertySection::Components => package_components(ui, package),
                            PropertySection::Interactions => {
                                if !package.model.uses_kij() {
                                    ui.label("This package has no editable interactions.");
                                } else if package.components.is_empty() {
                                    ui.label("Select components to edit interactions.");
                                } else {
                                    cubic_interactions(ui, package);
                                }
                            }
                        }
                    });
            });
            if ui.button("Close").clicked() {
                ui.close();
            }
        });
    ctx.data_mut(|data| data.insert_temp(section_id, section));
    name_dialog(ctx, id, title, false);
    if !*open {
        focus.restore(ctx, fallback);
    }
    if document.process_package != before {
        ctx.request_repaint();
    }
}

fn package_components(ui: &mut Ui, package: &mut ProcessPackage) {
    let available = match available_components_for(package.model) {
        Ok(available) => available,
        Err(error) => {
            ui.label(error.to_string());
            return;
        }
    };
    let mut selected = package.components.clone();
    for id in &available {
        let mut present = selected.contains(id);
        if ui.checkbox(&mut present, id).changed() {
            if present {
                selected.push(id.clone());
            } else {
                selected.retain(|component| component != id);
            }
        }
    }
    for id in package
        .components
        .iter()
        .filter(|id| !available.contains(id))
    {
        if ui
            .button(format!("Remove unsupported component {id}"))
            .clicked()
        {
            selected.retain(|component| component != id);
        }
    }
    if selected != package.components {
        package.components = selected;
        package.clear_interactions();
    }
}

fn cubic_interactions(ui: &mut Ui, package: &mut ProcessPackage) {
    ui.separator();
    ui.strong("Cubic interactions");
    ui.horizontal_wrapped(|ui| {
        if ui.button("Use zero approximation").clicked() {
            package.use_zero_interactions();
        }
        if ui.button("Enter interaction data").clicked() {
            if package.kij.is_empty() {
                let count = package.components.len();
                package.kij = vec![vec![0.0; count]; count];
            }
            package.interaction_source.clear();
        }
    });
    let count = package.components.len();
    if package.kij.len() != count || package.kij.iter().any(|row| row.len() != count) {
        ui.label("Set the interactions for this component roster.");
        return;
    }
    let source = ui.label("Parameter source");
    ui.text_edit_singleline(&mut package.interaction_source)
        .labelled_by(source.id);
    for first in 0..count {
        for second in first + 1..count {
            let mut value = package.kij[first][second];
            let title = format!(
                "{} / {}",
                package.components[first], package.components[second]
            );
            if named_number(ui, &title, &mut value, "", -100.0..=100.0) {
                package.kij[first][second] = value;
                package.kij[second][first] = value;
                if package
                    .interaction_source
                    .starts_with("Explicit zero interaction approximation")
                {
                    package.interaction_source.clear();
                }
            }
        }
    }
}

pub fn stream_editor(
    ui: &mut Ui,
    state: &mut Option<StreamState>,
    package: Option<&ProcessPackage>,
) {
    let mut draft = StreamState::default();
    let inputs = state.as_mut().unwrap_or(&mut draft);
    let before = inputs.clone();
    optional_number(
        ui,
        "Temperature",
        &mut inputs.temperature_k,
        Measure::Temperature,
        298.15,
        0.0..=1e8,
    );
    optional_number(
        ui,
        "Absolute pressure",
        &mut inputs.pressure_pa,
        Measure::Pressure,
        100_000.0,
        0.0..=1e13,
    );
    if let Some(package) = package {
        ui.strong("Mole composition");
        if let [id] = package.components.as_slice()
            && ui.button("Use pure component").clicked()
        {
            inputs.mole_fractions.clear();
            inputs.mole_fractions.insert(id.clone(), 1.0);
        }
        let mut total = 0.0;
        for id in &package.components {
            let mut fraction = inputs.mole_fractions.get(id).copied().unwrap_or(0.0);
            if field_with_unit(
                ui,
                id,
                &mut fraction,
                Measure::Fraction,
                UnitOverride::ProcessMetric,
                0.0..=1.0,
            ) {
                inputs.mole_fractions.insert(id.clone(), fraction);
            }
            total += fraction * 100.0;
        }
        ui.label(format!(
            "Total: {}%",
            decimal(ui).format(format!("{total:.8}"))
        ));
        let obsolete = inputs
            .mole_fractions
            .keys()
            .any(|id| !package.components.contains(id));
        if obsolete
            && ui
                .button("Clear fractions for removed components")
                .clicked()
        {
            inputs
                .mole_fractions
                .retain(|id, _| package.components.contains(id));
        }
    } else {
        ui.label("Select a package in Process properties.");
    }
    if *inputs != before {
        if state.is_none() {
            *state = Some(draft);
        }
        ui.ctx().request_repaint();
    }
}

pub fn utility_editor(ui: &mut Ui, entry: &mut Option<UtilityEntry>, from_rate: bool) {
    let before = entry.clone();
    ui.separator();
    ui.strong("Utility");
    let Some(utility) = entry else {
        if ui.button("Set utility service").clicked() {
            *entry = Some(UtilityEntry::new(UtilityService::Water));
            ui.ctx().request_repaint();
        }
        return;
    };
    let mut service = utility.spec.service;
    ComboBox::from_label("Service")
        .selected_text(service.label())
        .show_ui(ui, |ui| {
            for choice in UtilityService::ALL {
                ui.selectable_value(&mut service, choice, choice.label());
            }
        });
    if service != utility.spec.service {
        *utility = UtilityEntry::new(service);
    }
    ui.label(required_utility_package(service));
    ui.hyperlink_to(
        "Utility operating limits",
        concat!("https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/projects/block-flow/docs/block-flow-property-qualification.md", "#utility-services"),
    );
    if matches!(
        service,
        UtilityService::EthyleneGlycol | UtilityService::PropyleneGlycol
    ) {
        let mut fraction = utility.spec.glycol_mass_fraction.unwrap_or(0.0);
        if field_with_unit(
            ui,
            "Glycol mass fraction",
            &mut fraction,
            Measure::Fraction,
            UnitOverride::ProcessMetric,
            0.0..=1.0,
        ) {
            utility.spec.glycol_mass_fraction = Some(fraction);
        }
    }
    for (supply, title, state) in [
        (true, "Supply", &mut utility.spec.supply),
        (false, "Return", &mut utility.spec.return_state),
    ] {
        ui.collapsing(title, |ui| utility_state(ui, service, supply, state));
    }
    if from_rate {
        let label = if service == UtilityService::HumidAir {
            "Dry air mass rate"
        } else {
            "Utility mass rate"
        };
        optional_number(
            ui,
            label,
            &mut utility.mass_rate_kg_s,
            Measure::MassFlow,
            0.0,
            0.0..=1e8 / 3600.0,
        );
    }
    if ui.button("Clear utility service").clicked() {
        *entry = None;
    }
    if *entry != before {
        ui.ctx().request_repaint();
    }
}

fn utility_state(ui: &mut Ui, service: UtilityService, supply: bool, state: &mut UtilityState) {
    use UtilityState::*;
    let tp = (
        "Temperature and pressure",
        TemperaturePressure {
            temperature_k: 0.0,
            pressure_pa: 0.0,
        },
    );
    let liquid = (
        "Saturated condensate",
        SaturatedCondensate { pressure_pa: 0.0 },
    );
    let vapor = ("Saturated steam", SaturatedSteam { pressure_pa: 0.0 });
    let wet = (
        "Wet steam",
        WetSteam {
            pressure_pa: 0.0,
            quality_mass_fraction: 0.0,
        },
    );
    let superheated = (
        "Superheated steam",
        SuperheatedSteam {
            temperature_k: 0.0,
            pressure_pa: 0.0,
        },
    );
    let humid = (
        "Humid air",
        HumidAir {
            temperature_k: 0.0,
            pressure_pa: 0.0,
            humidity_ratio_kg_kg_dry_air: 0.0,
        },
    );
    let cooling = (
        "Equilibrium cooling return",
        HumidAirCoolingReturn { temperature_k: 0.0 },
    );
    let choices = match service {
        UtilityService::SteamLp | UtilityService::SteamMp | UtilityService::SteamHp => {
            if supply {
                vec![vapor, wet, superheated]
            } else {
                vec![liquid, tp, vapor, wet, superheated]
            }
        }
        UtilityService::Water => vec![tp, liquid],
        UtilityService::HumidAir => {
            if supply {
                vec![humid]
            } else {
                vec![humid, cooling]
            }
        }
        _ => vec![tp],
    };
    let active = choices
        .iter()
        .position(|(_, option)| std::mem::discriminant(option) == std::mem::discriminant(state));
    ComboBox::from_label("State")
        .selected_text(active.map_or("Select a state", |index| choices[index].0))
        .show_ui(ui, |ui| {
            for (index, (label, condition)) in choices.into_iter().enumerate() {
                if ui.selectable_label(active == Some(index), label).clicked()
                    && active != Some(index)
                {
                    *state = condition;
                }
            }
        });
    match state {
        TemperaturePressure {
            temperature_k,
            pressure_pa,
        }
        | SuperheatedSteam {
            temperature_k,
            pressure_pa,
        } => {
            quantity_field(
                ui,
                "Temperature",
                temperature_k,
                Measure::Temperature,
                0.0..=3000.0,
            );
            pressure_field(ui, pressure_pa);
        }
        SaturatedSteam { pressure_pa } | SaturatedCondensate { pressure_pa } => {
            pressure_field(ui, pressure_pa)
        }
        WetSteam {
            pressure_pa,
            quality_mass_fraction,
        } => {
            pressure_field(ui, pressure_pa);
            field_with_unit(
                ui,
                "Vapor mass fraction",
                quality_mass_fraction,
                Measure::Fraction,
                UnitOverride::Si,
                0.0..=1.0,
            );
        }
        HumidAir {
            temperature_k,
            pressure_pa,
            humidity_ratio_kg_kg_dry_air,
        } => {
            quantity_field(
                ui,
                "Temperature",
                temperature_k,
                Measure::Temperature,
                0.0..=3000.0,
            );
            pressure_field(ui, pressure_pa);
            named_number(
                ui,
                "Humidity",
                humidity_ratio_kg_kg_dry_air,
                " kg water/kg dry air",
                0.0..=10.0,
            );
        }
        HumidAirCoolingReturn { temperature_k } => {
            quantity_field(
                ui,
                "Return temperature",
                temperature_k,
                Measure::Temperature,
                0.0..=3000.0,
            );
        }
    }
}

fn pressure_field(ui: &mut Ui, pressure_pa: &mut f64) {
    quantity_field(ui, "Pressure", pressure_pa, Measure::Pressure, 0.0..=1e10);
}

fn optional_number(
    ui: &mut Ui,
    name: &str,
    value: &mut Option<f64>,
    quantity: Measure,
    initial: f64,
    range: std::ops::RangeInclusive<f64>,
) {
    match value {
        Some(number) => {
            quantity_field(ui, name, number, quantity, range);
        }
        None => {
            if ui.button(format!("Set {}", name.to_lowercase())).clicked() {
                *value = Some(initial);
            }
        }
    }
}

pub(crate) fn named_number(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    suffix: &str,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        ui.add(
            decimal_drag(ui, value)
                .suffix(suffix)
                .range(range)
                .max_decimals(8),
        )
        .labelled_by(label.id)
        .changed()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_superseded_job_cannot_become_current_even_if_the_inputs_return() {
        use block_balance::{EnergySpec, FlowSpec};

        let mut first = Document::example();
        first.flows[0].spec = FlowSpec::Material {
            mass: None,
            energy: Some(EnergySpec::FromState),
        };
        let request = first.property_request();
        assert!(!request.is_empty());
        let (sender, results) = mpsc::channel();
        let mut worker = PropertyWorker {
            request: Some(request.clone()),
            active: Some(PropertyJob {
                results,
                superseded: false,
            }),
            ..PropertyWorker::default()
        };
        let ctx = egui::Context::default();
        let mut second = first.clone();
        second.process_package = Some(ProcessPackage::default());
        worker.update(&second, &ctx);
        assert!(worker.status() == PropertyStatus::Stale);
        sender.send(request.calculate()).unwrap();
        worker.update(&first, &ctx);
        assert!(worker.result().is_none());
        assert!(worker.status() == PropertyStatus::Stale);
    }
}
