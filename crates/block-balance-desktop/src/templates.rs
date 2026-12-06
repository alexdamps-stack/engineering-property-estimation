use block_balance::{
    BlockTemplate, BuiltinTemplate, Direction, EnergyKind, FlowMedium, FlowSpec, TemplatePort,
};
use eframe::egui::{self, ComboBox, ScrollArea, Ui};
use rfd::FileDialog;

use crate::app::{energy_editor, energy_kind_editor, mass_editor};

pub enum LibraryAction {
    Place(BlockTemplate),
    Example(BuiltinTemplate),
}

pub struct Library {
    pub open: bool,
    custom: bool,
    preset: BuiltinTemplate,
    draft: BlockTemplate,
    notice: Option<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            open: false,
            custom: false,
            preset: BuiltinTemplate::Mixer,
            draft: BlockTemplate::blank(),
            notice: None,
        }
    }
}

impl Library {
    pub fn edit(&mut self, template: BlockTemplate) {
        self.draft = template;
        self.custom = true;
        self.open = true;
        self.notice = None;
    }

    pub fn show(&mut self, context: &egui::Context) -> Option<LibraryAction> {
        if !self.open {
            return None;
        }
        let mut open = self.open;
        let mut action = None;
        egui::Window::new("Block library")
            .open(&mut open)
            .default_width(510.0)
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.custom, false, "Process templates");
                    ui.selectable_value(&mut self.custom, true, "Custom Modeler");
                });
                ui.separator();
                action = if self.custom {
                    self.modeler(ui)
                } else {
                    self.presets(ui)
                };
            });
        self.open = open && action.is_none();
        action
    }

    fn presets(&mut self, ui: &mut Ui) -> Option<LibraryAction> {
        ComboBox::from_label("Process unit")
            .selected_text(self.preset.label())
            .show_ui(ui, |ui| {
                for preset in BuiltinTemplate::ALL {
                    ui.selectable_value(&mut self.preset, preset, preset.label());
                }
            });
        let template = self.preset.template();
        ui.label(&template.description);
        for port in &template.ports {
            ui.label(format!(
                "{} · {} · {}",
                port.direction.label(),
                port.specification.medium().label(),
                port.name
            ));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Insert block").clicked() {
                return Some(LibraryAction::Place(template));
            }
            if ui.button("Open unit example").clicked() {
                return Some(LibraryAction::Example(self.preset));
            }
            if ui.button("Edit a copy").clicked() {
                self.edit(template);
            }
            None
        })
        .inner
    }

    fn modeler(&mut self, ui: &mut Ui) -> Option<LibraryAction> {
        ui.horizontal(|ui| {
            if ui.button("Blank template").clicked() {
                self.draft = BlockTemplate::blank();
                self.notice = None;
            }
            if ui.button("Open template…").clicked()
                && let Some(path) = template_dialog().pick_file()
            {
                match BlockTemplate::open(&path) {
                    Ok(template) => self.edit(template),
                    Err(error) => self.notice = Some(format!("Open failed: {error}")),
                }
            }
        });
        let name = ui.label("Template name");
        ui.text_edit_singleline(&mut self.draft.name)
            .labelled_by(name.id);
        let notes = ui.label("Description");
        ui.text_edit_singleline(&mut self.draft.description)
            .labelled_by(notes.id);
        ui.separator();
        ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            let mut remove = None;
            for (index, port) in self.draft.ports.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.group(|ui| {
                        if port_editor(ui, port) {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                self.draft.ports.remove(index);
            }
        });
        if ui
            .add_enabled(
                self.draft.ports.len() < BlockTemplate::MAX_PORTS,
                egui::Button::new("Add port"),
            )
            .clicked()
        {
            self.draft.ports.push(TemplatePort::new(
                &format!("Port {}", self.draft.ports.len() + 1),
                Direction::Outlet,
                FlowMedium::Material,
            ));
        }
        let validation = self.draft.validate();
        if let Err(error) = &validation {
            ui.label(error);
        }
        if let Some(notice) = &self.notice {
            ui.label(notice);
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(validation.is_ok(), egui::Button::new("Insert custom block"))
                .clicked()
            {
                return Some(LibraryAction::Place(self.draft.clone()));
            }
            if ui
                .add_enabled(validation.is_ok(), egui::Button::new("Save template…"))
                .clicked()
                && let Some(path) = template_dialog()
                    .set_file_name("custom.block-template.json")
                    .save_file()
            {
                self.notice = Some(match self.draft.save(&path) {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(error) => format!("Save failed: {error}"),
                });
            }
            None
        })
        .inner
    }
}

fn port_editor(ui: &mut Ui, port: &mut TemplatePort) -> bool {
    let name = ui.label("Port name");
    ui.text_edit_singleline(&mut port.name).labelled_by(name.id);
    let previous = port.direction;
    let mut medium = port.specification.medium();
    ui.horizontal_wrapped(|ui| {
        ComboBox::from_label("Direction")
            .selected_text(port.direction.label())
            .show_ui(ui, |ui| {
                for direction in [Direction::Inlet, Direction::Outlet] {
                    ui.selectable_value(&mut port.direction, direction, direction.label());
                }
            });
        ComboBox::from_label("Medium")
            .selected_text(medium.label())
            .show_ui(ui, |ui| {
                for choice in [FlowMedium::Material, FlowMedium::Energy] {
                    ui.selectable_value(&mut medium, choice, choice.label());
                }
            });
    });
    if previous != port.direction || medium != port.specification.medium() {
        port.specification = medium.empty_spec();
    }
    if medium == FlowMedium::Energy {
        energy_kind_editor(ui, &mut port.energy_kind);
    } else {
        port.energy_kind = EnergyKind::Unspecified;
    }
    ui.checkbox(&mut port.required, "Required");
    if port.direction == Direction::Outlet {
        match &mut port.specification {
            FlowSpec::Material { mass, energy } => {
                mass_editor(ui, mass, true);
                energy_editor(ui, energy, FlowMedium::Material, true, false);
            }
            FlowSpec::Energy { energy } => energy_editor(
                ui,
                energy,
                FlowMedium::Energy,
                true,
                port.energy_kind.allows_thermal_utility(),
            ),
        }
    }
    ui.button("Remove port").clicked()
}

fn template_dialog() -> FileDialog {
    FileDialog::new().add_filter("Block template", &["block-template.json"])
}
