use eframe::egui::{self, Id, Key, Modifiers, RichText, ScrollArea, Ui};
use flowsheet_project::{PackageChoice, PackageSelection};
use property_packages::{
    AminePackage, EosCgKnockoutPackage, KclBrinePackage, ReactiveMeaPackage, RefrigerantPackage,
};

use crate::app::DIALOG_INTERACTIONS;
use crate::component_picker::{ComponentPicker, unsupported_reason};
use crate::symbols::Theme;

/// Draft package settings for a new project or the current sketch.
#[derive(Debug)]
pub(crate) struct ProjectSetup {
    pub(crate) replace_project: bool,
    picker: ComponentPicker,
    choosing_model: bool,
    entering: bool,
    model: Option<PackageChoice>,
    supported: Option<Vec<String>>,
    ph_interval: [f64; 2],
    error: Option<String>,
}

impl ProjectSetup {
    pub(crate) fn open(replace_project: bool) -> Self {
        let (picker, error) = match ComponentPicker::new(Vec::new()) {
            Ok(picker) => (picker, None),
            Err(error) => (ComponentPicker::default(), Some(error.to_string())),
        };
        Self {
            replace_project,
            picker,
            choosing_model: false,
            entering: true,
            model: None,
            supported: None,
            ph_interval: [0.0; 2],
            error,
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui) -> (Option<(PackageSelection, Id)>, bool) {
        let title = if self.replace_project {
            "New project"
        } else {
            "Set up property package"
        };
        crate::dialog_focus::name_window(ui.ctx(), ui.unique_id(), title);
        let popup_was_open = egui::Popup::is_any_open(ui.ctx());
        ui.heading(title);
        if !self.replace_project {
            ui.label("Choose a property package for the current drawing.");
        }
        let entering =
            ui.is_enabled() && !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
        let (create, cancel) = if self.choosing_model {
            self.choose_model(ui, entering)
        } else {
            self.picker.show(ui, None, entering);
            self.show_error(ui);
            ui.add_space(8.0);
            let cancel = ui
                .horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.picker.selected.is_empty(),
                            egui::Button::new("Choose property model"),
                        )
                        .on_disabled_hover_text("Choose at least one component for the mixture.")
                        .clicked()
                    {
                        self.choosing_model = true;
                        self.entering = true;
                        ui.request_repaint();
                    }
                    ui.button("Cancel").clicked()
                })
                .inner;
            (None, cancel)
        };
        (
            create,
            cancel
                || ui.is_enabled()
                    && !popup_was_open
                    && !egui::Popup::is_any_open(ui.ctx())
                    && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)),
        )
    }

    fn choose_model(
        &mut self,
        ui: &mut Ui,
        entering: bool,
    ) -> (Option<(PackageSelection, Id)>, bool) {
        let footer_gap = 8.0;
        let footer_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y + footer_gap;
        let body_height = (ui.available_height() - footer_height).max(0.0);
        let can_create = ScrollArea::vertical()
            .id_salt("project_model_settings")
            .max_height(body_height)
            .show(ui, |ui| self.model_settings(ui, entering))
            .inner;
        ui.add_space(footer_gap);
        let mut create = None;
        let cancel = ui
            .horizontal(|ui| {
                if ui.button("Back to components").clicked() {
                    self.choosing_model = false;
                    self.entering = true;
                    self.error = None;
                    ui.request_repaint();
                }
                let submit = ui.add_enabled(
                    can_create,
                    egui::Button::new(if self.replace_project {
                        "Create"
                    } else {
                        "Apply package"
                    }),
                );
                if submit.clicked()
                    && let Some(model) = self.model
                {
                    let mut selection = PackageSelection::default_for(
                        model,
                        self.picker.selected.clone(),
                        DIALOG_INTERACTIONS,
                    );
                    [
                        selection.ph_minimum_temperature_k,
                        selection.ph_maximum_temperature_k,
                    ] = self.ph_interval;
                    match selection.build() {
                        Ok(_) => create = Some((selection, submit.id)),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                ui.button("Cancel").clicked()
            })
            .inner;
        (create, cancel)
    }

    fn model_settings(&mut self, ui: &mut Ui, entering: bool) -> bool {
        ui.strong("Property model");
        let mut model = self.model;
        ui.horizontal_wrapped(|ui| {
            for (index, choice) in PackageChoice::ALL.into_iter().enumerate() {
                let radio = ui.radio_value(&mut model, Some(choice), choice.label());
                if entering && (self.model == Some(choice) || self.model.is_none() && index == 0) {
                    radio.request_focus();
                }
            }
        });
        if model != self.model
            && let Some(model) = model
        {
            self.ph_interval = model.temperature_range();
            (self.supported, self.error) = match PackageSelection::available_components_for(model) {
                Ok(supported) => (Some(supported), None),
                Err(error) => (None, Some(error.to_string())),
            };
            self.model = self.supported.as_ref().map(|_| model);
        }

        let unsupported =
            |id: &String| self.supported.as_ref().is_some_and(|ids| !ids.contains(id));
        ui.add_space(6.0);
        ui.strong("Mixture");
        let mut has_unsupported = false;
        ScrollArea::vertical()
            .id_salt("new_project_model_mixture")
            .max_height(ui.ctx().content_rect().height() * 0.27)
            .show(ui, |ui| {
                for id in &self.picker.selected {
                    if let Some(model) = self.model
                        && unsupported(id)
                    {
                        has_unsupported = true;
                        ui.colored_label(
                            Theme::for_ui(ui).error,
                            format!("{id} (unsupported by {})", model.label()),
                        );
                    } else {
                        ui.label(id);
                    }
                }
            });
        if has_unsupported {
            if let Some(model) = self.model {
                ui.label(unsupported_reason(model));
            }
            ui.label("Choose a different model or edit the mixture.");
        }
        let is_amine = self.model == Some(PackageChoice::Amine);
        let incomplete_amine_roster =
            is_amine && self.picker.selected.len() != AminePackage::COMPONENTS.len();
        if incomplete_amine_roster {
            ui.colored_label(Theme::for_ui(ui).error, AminePackage::ROSTER_REQUIREMENT);
        }
        let incomplete_reactive_mea_roster = self.model == Some(PackageChoice::ReactiveMea)
            && !ReactiveMeaPackage::accepts_roster(&self.picker.selected);
        if incomplete_reactive_mea_roster {
            ui.colored_label(
                Theme::for_ui(ui).error,
                ReactiveMeaPackage::ROSTER_REQUIREMENT,
            );
        }
        let incomplete_brine_roster = self.model == Some(PackageChoice::KclBrine)
            && !KclBrinePackage::accepts_roster(&self.picker.selected);
        if incomplete_brine_roster {
            ui.colored_label(Theme::for_ui(ui).error, KclBrinePackage::ROSTER_REQUIREMENT);
        }
        let invalid_refrigerant = self.model == Some(PackageChoice::Refrigerant)
            && !RefrigerantPackage::accepts_roster(&self.picker.selected);
        if invalid_refrigerant {
            ui.colored_label(
                Theme::for_ui(ui).error,
                RefrigerantPackage::ROSTER_REQUIREMENT,
            );
        }
        let incomplete_knockout_roster = self.model == Some(PackageChoice::EosCg2021Water)
            && !EosCgKnockoutPackage::accepts_roster(&self.picker.selected);
        if incomplete_knockout_roster {
            ui.colored_label(
                Theme::for_ui(ui).error,
                EosCgKnockoutPackage::ROSTER_REQUIREMENT,
            );
        }
        if let Some(model) = self.model {
            let interactions = match model {
                PackageChoice::Refrigerant => RefrigerantPackage::SCOPE,
                PackageChoice::Gerg2008 => {
                    "Embedded GERG-2008 interactions. Flash pressure range: 0.1–10 MPa."
                }
                PackageChoice::EosCg2021 => {
                    "Gas branch only, 330–350 K and 0.1–2 MPa. Independent references cover CO₂/normal H₂."
                }
                PackageChoice::EosCg2021Water => {
                    "Binary CO₂–fresh-water TP and PH, 308.15–318.15 K and 0.49–2.001 MPa absolute."
                }
                PackageChoice::NrtlIdealGas => {
                    "Embedded methanol–water interactions. Ideal-gas vapor. Flash pressure range: 100–500,000 Pa."
                }
                PackageChoice::AqueousHenryIdealGas => {
                    "Requires water. Molecular solubility in dilute water, 300–320 K and 1–120 kPa. No reaction chemistry."
                }
                PackageChoice::Amine => AminePackage::SOLVE_LIMITATION,
                PackageChoice::ReactiveMea => {
                    "Reactive electrolyte NRTL liquid and ideal vapor. Bounded TP and PH for aqueous MEA capture conditions."
                }
                PackageChoice::KclBrine => {
                    "Binary liquid TP and PH, 4.5–5.0 mol KCl/kg water and 95–105 kPa absolute. Crystal formation is a separate unit operation."
                }
                _ => "Binary interactions: all kij = 0, recorded as a synthetic approximation.",
            };
            ui.label(RichText::new(interactions).small());
            let [minimum, maximum] = model.temperature_range();
            if is_amine {
                let [loading_min, loading_max] = AminePackage::LOADING_RANGE;
                ui.label(format!(
                    "Nominal 30 wt% unloaded MEA · {minimum:.2}–{maximum:.2} K · {loading_min:.2}–{loading_max:.2} mol CO₂/mol MEA."
                ));
            } else {
                let [lo, hi] = &mut self.ph_interval;
                ui.horizontal_wrapped(|ui| {
                    ui.label("PH search interval");
                    ui.add(
                        crate::units::decimal_drag(ui, lo)
                            .range(minimum..=maximum)
                            .suffix(" K"),
                    );
                    ui.label("to");
                    ui.add(
                        crate::units::decimal_drag(ui, hi)
                            .range(minimum..=maximum)
                            .suffix(" K"),
                    );
                });
            }
        }
        self.show_error(ui);
        self.supported.is_some()
            && !has_unsupported
            && !incomplete_amine_roster
            && !incomplete_reactive_mea_roster
            && !incomplete_knockout_roster
            && !invalid_refrigerant
            && !incomplete_brine_roster
    }

    fn show_error(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
    }
}
