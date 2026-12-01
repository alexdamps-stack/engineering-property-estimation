use eframe::egui::{self, Context, Id, Modal, RichText, ScrollArea, Ui, accesskit::Role};
use flowsheet_project::{PackageChoice, PackageSelection};

use crate::app::DIALOG_INTERACTIONS;
use crate::component_picker::{ComponentPicker, component_database};
use crate::symbols::Theme;

/// Draft settings for a new flowsheet.
#[derive(Debug)]
pub struct NewProjectDialog {
    picker: ComponentPicker,
    choosing_model: bool,
    entering: bool,
    model: Option<PackageChoice>,
    supported: Option<Vec<String>>,
    ph_interval: [f64; 2],
    error: Option<String>,
}

impl NewProjectDialog {
    pub(crate) fn open() -> Self {
        let (picker, error) = match component_database() {
            Ok(database) => (ComponentPicker::new(database, Vec::new()), None),
            Err(error) => (ComponentPicker::default(), Some(error.to_string())),
        };
        Self {
            picker,
            choosing_model: false,
            entering: true,
            model: None,
            supported: None,
            ph_interval: [0.0; 2],
            error,
        }
    }

    pub(crate) fn show(&mut self, ctx: &Context) -> (Option<PackageSelection>, bool) {
        let id = Id::unique("new_project");
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name("New project");
        let response = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("New project");
            let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            if self.choosing_model {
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
                            .on_disabled_hover_text("Add at least one component to the mixture.")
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
            }
        });
        ctx.accesskit_node_builder(id, |node| node.set_modal());
        let close = response.inner.1 || response.should_close();
        (response.inner.0, close)
    }

    fn choose_model(&mut self, ui: &mut Ui, entering: bool) -> (Option<PackageSelection>, bool) {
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
                            Theme::from_visuals(ui.visuals()).error,
                            format!("{id} (unsupported by {})", model.label()),
                        );
                    } else {
                        ui.label(id);
                    }
                }
            });
        if has_unsupported {
            ui.label("Choose a different model or edit the mixture.");
        }
        if let Some(model) = self.model {
            let interactions = match model {
                PackageChoice::Gerg2008 => {
                    "Embedded GERG-2008 interactions. Flash pressure range: 0.1–10 MPa."
                }
                PackageChoice::EosCg2021 => {
                    "CO₂ and normal hydrogen, single gas phase. Pressure range 0.1–2 MPa."
                }
                PackageChoice::NrtlIdealGas => {
                    "Embedded methanol–water interactions. Ideal-gas vapor. Flash pressure range: 100–500,000 Pa."
                }
                _ => "Binary interactions: all kij = 0, recorded as a synthetic approximation.",
            };
            ui.label(RichText::new(interactions).small());
            let [minimum, maximum] = model.temperature_range();
            let [lo, hi] = &mut self.ph_interval;
            ui.horizontal_wrapped(|ui| {
                ui.label("PH search interval");
                ui.add(
                    egui::DragValue::new(lo)
                        .range(minimum..=maximum)
                        .suffix(" K"),
                );
                ui.label("to");
                ui.add(
                    egui::DragValue::new(hi)
                        .range(minimum..=maximum)
                        .suffix(" K"),
                );
            });
        }
        self.show_error(ui);
        ui.add_space(8.0);
        let mut create = None;
        let cancel = ui
            .horizontal(|ui| {
                if ui.button("Back to components").clicked() {
                    self.choosing_model = false;
                    self.entering = true;
                    self.error = None;
                    ui.request_repaint();
                }
                if ui
                    .add_enabled(
                        self.supported.is_some() && !has_unsupported,
                        egui::Button::new("Create"),
                    )
                    .clicked()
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
                        Ok(_) => create = Some(selection),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                ui.button("Cancel").clicked()
            })
            .inner;
        (create, cancel)
    }

    fn show_error(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(Theme::from_visuals(ui.visuals()).error, error);
        }
    }
}
