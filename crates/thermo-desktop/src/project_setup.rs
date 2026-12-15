use eframe::egui::{
    self, Id, Key, Modifiers, RichText, ScrollArea, Ui, scroll_area::ScrollBarVisibility,
    style::ScrollAnimation,
};
use engineering_desktop_style::{fields, numbers::quantity_drag, theme::ValueRole};
use flowsheet_project::{PackageChoice, PackageSelection};
use property_packages::{InteractionData, PackageCapabilities, PackageEnvelope, PackageFamily};

use crate::app::DIALOG_INTERACTIONS;
use crate::component_display::{ComponentDisplay, diagnostic_component_names};
use crate::component_picker::ComponentPicker;
use crate::package_display::maturity_badge;
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay, UnitOverride};

const GROUPS: [(&str, &[PackageFamily]); 5] = [
    ("Cubic EOS", &[PackageFamily::Cubic]),
    ("Reference EOS", &[PackageFamily::ReferenceEos]),
    (
        "Activity coefficient",
        &[PackageFamily::ActivityCoefficient],
    ),
    (
        "Aqueous and electrolyte",
        &[PackageFamily::Aqueous, PackageFamily::Electrolyte],
    ),
    ("Utility", &[PackageFamily::Utility]),
];

#[derive(Debug)]
struct PackageOption {
    choice: PackageChoice,
    incompatibility: Option<String>,
}

impl PackageOption {
    fn new(choice: PackageChoice, components: &[String]) -> Self {
        let descriptor = choice.descriptor();
        let incompatibility = if !descriptor.roster_rule.meets_requirements(components) {
            Some(diagnostic_component_names(descriptor.roster_message))
        } else {
            match PackageSelection::available_components_for(choice) {
                Ok(supported) => {
                    let mut missing = components.iter().filter(|id| !supported.contains(id));
                    missing.next().map(|id| {
                        let name = ComponentDisplay::new(id).label().into_owned();
                        let remaining = missing.count();
                        if remaining == 0 {
                            format!("No component data for {name}.")
                        } else {
                            format!("No component data for {name} and {remaining} more.")
                        }
                    })
                }
                Err(error) => Some(error.to_string()),
            }
        };
        Self {
            choice,
            incompatibility,
        }
    }

    fn show(
        &self,
        ui: &mut Ui,
        selected: &mut Option<PackageChoice>,
        focus: bool,
        units: UnitDisplay,
    ) {
        let descriptor = self.choice.descriptor();
        let capabilities = capability_chips(descriptor.capabilities);
        let envelope = envelope_label(descriptor.envelope, units);
        let compatibility = self
            .incompatibility
            .as_ref()
            .map(|reason| format!("Incompatible · {reason}"));

        let row = ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            let radio = ui
                .horizontal_wrapped(|ui| {
                    let radio =
                        ui.radio_value(selected, Some(self.choice), descriptor.display_name);
                    maturity_badge(ui, descriptor.maturity);
                    radio
                })
                .inner;
            let mut description = format!(
                "{}. {}. {}. {}",
                descriptor.short_code,
                descriptor.maturity.label(),
                capabilities.join(", "),
                envelope,
            );
            if let Some(reason) = &compatibility {
                description.push_str(". ");
                description.push_str(reason);
            }
            ui.ctx()
                .accesskit_node_builder(radio.id, |node| node.set_description(description));
            ui.horizontal_wrapped(|ui| {
                for capability in capabilities {
                    egui::Frame::new()
                        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(4, 0))
                        .show(ui, |ui| ui.label(RichText::new(capability).small()));
                }
            });
            let range = match descriptor.secondary_code() {
                Some(code) => format!("{code} · {envelope}"),
                None => envelope,
            };
            ui.label(RichText::new(range).small());
            if let Some(reason) = compatibility {
                ui.label(RichText::new(reason).small().color(Theme::for_ui(ui).error));
            }
            radio
        });
        if focus {
            row.inner.request_focus();
        }
        if focus || row.inner.gained_focus() {
            row.response
                .scroll_to_me_animation(None, ScrollAnimation::none());
        }
    }
}

fn capability_chips(c: PackageCapabilities) -> Vec<&'static str> {
    [
        (c.tp, "TP"),
        (c.ph, "PH"),
        (c.ps, "PS"),
        (c.vlle, "VLLE"),
        (c.transport, "Transport"),
        (c.speciation, "Speciation"),
        (c.flowsheet_solve, "Flowsheet solve"),
        (c.gas_branch_only, "Gas branch only"),
        (!c.flowsheet_solve, "Solve unavailable"),
    ]
    .into_iter()
    .filter_map(|(supported, label)| supported.then_some(label))
    .collect()
}

fn envelope_label(envelope: PackageEnvelope, units: UnitDisplay) -> String {
    let range = |quantity, [low, high]: [f64; 2]| {
        let show = |si| units.compact_value(units.si_to_display(quantity, si));
        format!("{}–{} {}", show(low), show(high), units.symbol(quantity))
    };
    let temperature = range(Quantity::Temperature, envelope.temperature_k);
    match envelope.pressure_pa {
        Some(pressure) => format!("{temperature} · {}", range(Quantity::Pressure, pressure)),
        None => temperature,
    }
}

/// Draft package settings for a new project or the current sketch.
#[derive(Debug)]
pub(crate) struct ProjectSetup {
    pub(crate) replace_project: bool,
    picker: ComponentPicker,
    choosing_package: bool,
    entering: bool,
    choices: Vec<PackageOption>,
    selected_package: Option<PackageChoice>,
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
            choosing_package: false,
            entering: true,
            choices: Vec::new(),
            selected_package: None,
            ph_interval: [0.0; 2],
            error,
        }
    }

    pub(crate) fn width(&self) -> f32 {
        if self.choosing_package { 820.0 } else { 560.0 }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        units: UnitDisplay,
    ) -> (Option<(PackageSelection, Id)>, bool) {
        let title = if self.replace_project {
            "New project"
        } else {
            "Set up property package"
        };
        crate::dialog_focus::name_window(ui.ctx(), ui.unique_id(), title);
        let popup_was_open = egui::Popup::is_any_open(ui.ctx());
        ui.heading(title);
        if !self.replace_project && !self.choosing_package {
            ui.label("Choose a property package for the current drawing.");
        }
        let entering =
            ui.is_enabled() && !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
        let (create, cancel) = if self.choosing_package {
            self.choose_package(ui, entering, units.absolute_pressure())
        } else {
            self.picker.show(ui, None, entering);
            self.show_error(ui);
            ui.add_space(8.0);
            let cancel = ui
                .horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.picker.selected.is_empty(),
                            egui::Button::new("Choose property package"),
                        )
                        .on_disabled_hover_text("Choose at least one component for the mixture.")
                        .clicked()
                    {
                        self.choices = PackageChoice::ALL
                            .into_iter()
                            .map(|choice| PackageOption::new(choice, &self.picker.selected))
                            .collect();
                        self.choosing_package = true;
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

    fn choose_package(
        &mut self,
        ui: &mut Ui,
        entering: bool,
        units: UnitDisplay,
    ) -> (Option<(PackageSelection, Id)>, bool) {
        let footer_height = ui.spacing().interact_size.y + 2.0 * ui.spacing().item_spacing.y + 8.0;
        let body_height = (ui.clip_rect().bottom() - ui.cursor().top() - footer_height)
            .max(ui.spacing().interact_size.y);
        let can_submit = ui.columns(2, |columns| {
            let mut selected = self.selected_package;
            ScrollArea::vertical()
                .id_salt("package_options")
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .max_height(body_height)
                .show(&mut columns[0], |ui| {
                    let mut focus_pending = entering;
                    ui.strong("Property packages");
                    let count = self.picker.selected.len();
                    let noun = if count == 1 {
                        "component"
                    } else {
                        "components"
                    };
                    ui.label(format!("{count} {noun} selected"));
                    for (title, families) in GROUPS {
                        let mut choices = self
                            .choices
                            .iter()
                            .filter(|option| families.contains(&option.choice.descriptor().family))
                            .peekable();
                        if choices.peek().is_some() {
                            crate::ui_style::section_heading(ui, title);
                        }
                        for option in choices {
                            let focus = focus_pending
                                && self
                                    .selected_package
                                    .is_none_or(|choice| choice == option.choice);
                            focus_pending &= !focus;
                            ui.push_id(option.choice.descriptor().short_code, |ui| {
                                option.show(ui, &mut selected, focus, units);
                            });
                            ui.separator();
                        }
                    }
                });

            let selection_changed = selected != self.selected_package;
            if selection_changed && let Some(choice) = selected {
                self.selected_package = selected;
                self.ph_interval = choice.temperature_range();
                self.error = None;
            }
            let mut details = ScrollArea::vertical()
                .id_salt("package_details")
                .auto_shrink([false, false])
                .max_height(body_height);
            if selection_changed {
                details = details.vertical_scroll_offset(0.0);
            }
            details
                .show(&mut columns[1], |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        self.package_details(ui, units)
                    })
                    .inner
                })
                .inner
        });
        ui.add_space(8.0);
        let mut create = None;
        let cancel = ui
            .horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                if ui.button("Back to components").clicked() {
                    self.choosing_package = false;
                    self.entering = true;
                    self.error = None;
                    ui.request_repaint();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let submit = ui.add_enabled(
                        can_submit,
                        egui::Button::new(if self.replace_project {
                            "Create"
                        } else {
                            "Apply package"
                        }),
                    );
                    if submit.clicked()
                        && let Some(choice) = self.selected_package
                    {
                        let mut selection = PackageSelection::default_for(
                            choice,
                            self.picker.selected.clone(),
                            DIALOG_INTERACTIONS,
                        );
                        if choice.descriptor().capabilities.ph {
                            [
                                selection.ph_minimum_temperature_k,
                                selection.ph_maximum_temperature_k,
                            ] = self.ph_interval;
                        }
                        match selection.build() {
                            Ok(_) => create = Some((selection, submit.id)),
                            Err(error) => self.error = Some(error.to_string()),
                        }
                    }
                });
                cancel
            })
            .inner;
        (create, cancel)
    }

    fn package_details(&mut self, ui: &mut Ui, units: UnitDisplay) -> bool {
        let Some(choice) = self.selected_package else {
            ui.label("Select a package to see its limitations and data.");
            return false;
        };
        let descriptor = choice.descriptor();
        ui.heading(descriptor.display_name);
        let compatible = self
            .choices
            .iter()
            .any(|option| option.choice == choice && option.incompatibility.is_none());
        if !compatible {
            ui.label("Choose a compatible package or edit the mixture.");
        }
        ui.label(diagnostic_component_names(descriptor.roster_message));
        ui.add_space(6.0);
        ui.strong("Limitations");
        ui.label(descriptor.limitations);
        if let Some(analysis) = descriptor.analysis_only {
            ui.label(analysis.operating_basis);
        }
        ui.add_space(6.0);
        ui.strong("Embedded data");
        ui.label(descriptor.embedded_data);
        if descriptor.interactions == InteractionData::CubicMatrix {
            ui.label("All binary interaction coefficients are set to zero as an approximation.");
        }
        let ordered =
            !descriptor.capabilities.ph || self.ph_fields(ui, units, choice.temperature_range());
        self.show_error(ui);
        compatible && ordered
    }

    fn ph_fields(&mut self, ui: &mut Ui, units: UnitDisplay, [min, max]: [f64; 2]) -> bool {
        ui.add_space(6.0);
        ui.strong("PH search interval");
        for (label, (value, default)) in ["Minimum temperature", "Maximum temperature"]
            .into_iter()
            .zip(self.ph_interval.iter_mut().zip([min, max]))
        {
            temperature_field(ui, label, value, default, min..=max, units);
        }
        let ordered = self.ph_interval[0] < self.ph_interval[1];
        if !ordered {
            ui.colored_label(
                Theme::for_ui(ui).error,
                "Minimum temperature must be below maximum temperature.",
            );
        }
        ordered
    }

    fn show_error(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
    }
}

fn temperature_field(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    default: f64,
    valid_range: std::ops::RangeInclusive<f64>,
    units: UnitDisplay,
) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        let role = if *value == default {
            ValueRole::Default
        } else {
            ValueRole::Specified
        };
        let temperature = Quantity::Temperature;
        let response = fields::field(ui, role, |ui| {
            ui.add(
                quantity_drag(
                    ui,
                    value,
                    temperature,
                    units.unit(temperature),
                    UnitOverride::choices(temperature),
                    valid_range,
                )
                .min_size(egui::vec2(
                    crate::ui_style::NUMBER_WIDTH,
                    ui.spacing().interact_size.y,
                )),
            )
        })
        .labelled_by(label.id);
        fields::describe(
            ui,
            &response,
            role,
            Some(&format!("Temperature in {}", units.symbol(temperature))),
        );
        if response.gained_focus() {
            response.scroll_to_me_animation(None, ScrollAnimation::none());
        }
        if role == ValueRole::Default {
            fields::default_tag(ui);
        }
    });
}
