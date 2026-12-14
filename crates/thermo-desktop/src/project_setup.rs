use eframe::egui::{self, Id, Key, Modifiers, RichText, ScrollArea, Ui};
use flowsheet_project::{PackageChoice, PackageSelection};
use property_packages::InteractionData;

use crate::app::DIALOG_INTERACTIONS;
use crate::component_picker::ComponentPicker;
use crate::package_display::{name_details, operating_range, picker_width};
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
        let footer_height = ui.spacing().interact_size.y + 2.0 * ui.spacing().item_spacing.y + 8.0;
        let body_height = (ui.clip_rect().bottom() - ui.cursor().top() - footer_height)
            .max(ui.spacing().interact_size.y);
        let can_submit = ScrollArea::vertical()
            .id_salt("new_project_model_body")
            .auto_shrink([false, true])
            .max_height(body_height)
            .show(ui, |ui| self.model_fields(ui, entering))
            .inner;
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
                let submit = ui.add_enabled(
                    can_submit,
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

    fn model_fields(&mut self, ui: &mut Ui, entering: bool) -> bool {
        ui.strong("Property model");
        let mut model = self.model;
        let picker_width_limit = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            for (index, choice) in PackageChoice::ALL.into_iter().enumerate() {
                let descriptor = choice.descriptor();
                let width = picker_width(ui, descriptor).min(picker_width_limit);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        let radio =
                            ui.radio_value(&mut model, Some(choice), descriptor.display_name);
                        ui.ctx().accesskit_node_builder(radio.id, |node| {
                            let maturity = descriptor.maturity.label();
                            if let Some(code) = descriptor.secondary_code() {
                                node.set_description(format!("{code} · {maturity}"));
                            } else {
                                node.set_description(maturity);
                            }
                        });
                        if entering
                            && (self.model == Some(choice) || self.model.is_none() && index == 0)
                        {
                            radio.request_focus();
                        }
                        if radio.gained_focus() {
                            radio.scroll_to_me(None);
                        }
                        name_details(ui, descriptor);
                    },
                );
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
                            format!("{id} (unsupported by {})", model.descriptor().short_code),
                        );
                    } else {
                        ui.label(id);
                    }
                }
            });
        let mut incomplete_roster = false;
        if let Some(model) = self.model {
            let descriptor = model.descriptor();
            incomplete_roster = !descriptor
                .roster_rule
                .meets_requirements(&self.picker.selected);
            if has_unsupported || incomplete_roster {
                ui.colored_label(Theme::for_ui(ui).error, descriptor.roster_message);
                ui.label("Choose a different model or edit the mixture.");
            }
            let scope = format!(
                "{}. {}",
                operating_range(descriptor.envelope),
                descriptor.limitations
            );
            if descriptor.interactions == InteractionData::CubicMatrix {
                ui.label(
                    RichText::new(
                        "All binary interaction coefficients are set to zero as an approximation.",
                    )
                    .small(),
                );
            } else {
                ui.label(RichText::new(descriptor.embedded_data).small());
            }
            ui.label(RichText::new(scope).small());
            if let Some(analysis) = descriptor.analysis_only {
                ui.label(analysis.operating_basis);
            }
            if descriptor.capabilities.ph {
                let [minimum, maximum] = model.temperature_range();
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
        self.supported.is_some() && !has_unsupported && !incomplete_roster
    }

    fn show_error(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
    }
}
