use eframe::egui::{self, Id, RichText, ScrollArea, TextEdit, Ui};
use flowsheet_core::units::simple_logical::module_assembly::{
    MAX_MODULE_SOURCE_BYTES, MODULE_INTERFACE_VERSION, ModuleAssemblySpec, ModuleDefinition,
    ModuleImplementation, ModuleInstance, ModuleKind, SourceDiagnostic,
};
use flowsheet_core::units::simple_logical::{
    EquationModelSpec, MAX_EXPRESSION_NESTING, MAX_FORMULA_BYTES,
};

use super::{
    Edit, ModelBuilder, PaletteEntry, direction_label, instance, next_id, port_label, replace,
};
use crate::symbols::Theme;
use crate::ui_style::section_heading;

const HEATER_EQUATION: &str = "Q = UA * (T_utility - (T_in + T_out) / 2)";
const HEATER_ROUTINE: &str = "let driving_force = T_utility - (T_in + T_out) / 2
if driving_force < 0 => 0
else => UA * driving_force";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Implementation {
    Equation,
    Routine,
}

#[derive(Clone)]
pub(super) struct Draft {
    pub(super) module: u32,
    definition: Option<u32>,
    content: DraftContent,
    original: DraftContent,
    pub(super) opener: Option<Id>,
    pub(super) reveal_line: Option<usize>,
}

#[derive(Clone, PartialEq, Eq)]
struct DraftContent {
    name: String,
    implementation: Implementation,
    equation: String,
    routine: String,
}

impl Draft {
    fn new(module: u32, definition: Option<&ModuleDefinition>) -> Self {
        let mut content = DraftContent {
            name: definition.map_or_else(
                || "Authored heater law".into(),
                |definition| definition.name.clone(),
            ),
            implementation: Implementation::Equation,
            equation: HEATER_EQUATION.into(),
            routine: HEATER_ROUTINE.into(),
        };
        if let Some(definition) = definition {
            match &definition.implementation {
                ModuleImplementation::Equation { source } => content.equation = source.clone(),
                ModuleImplementation::Routine { source } => {
                    content.implementation = Implementation::Routine;
                    content.routine = source.clone();
                }
            }
        }
        Self {
            module,
            definition: definition.map(|definition| definition.id),
            original: content.clone(),
            content,
            opener: None,
            reveal_line: None,
        }
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.content != self.original
    }

    fn source(&mut self) -> &mut String {
        match self.content.implementation {
            Implementation::Equation => &mut self.content.equation,
            Implementation::Routine => &mut self.content.routine,
        }
    }

    fn to_definition(&self, id: u32) -> ModuleDefinition {
        let implementation = match self.content.implementation {
            Implementation::Equation => ModuleImplementation::Equation {
                source: self.content.equation.clone(),
            },
            Implementation::Routine => ModuleImplementation::Routine {
                source: self.content.routine.clone(),
            },
        };
        ModuleDefinition {
            id,
            name: self.content.name.trim().into(),
            interface_version: MODULE_INTERFACE_VERSION,
            implementation,
        }
    }
}

pub(super) fn draft_for_diagnostic(
    assembly: &ModuleAssemblySpec,
    id: u32,
    line: usize,
) -> Option<Draft> {
    let ModuleKind::Authored { definition } = instance(assembly, id)?.kind else {
        return None;
    };
    let definition = assembly
        .definitions
        .iter()
        .find(|item| item.id == definition)?;
    let mut draft = Draft::new(id, Some(definition));
    draft.reveal_line = Some(line);
    Some(draft)
}

pub(super) fn save(
    assembly: &mut ModuleAssemblySpec,
    draft: &Draft,
    replace_instance: bool,
) -> Result<(), String> {
    let id = match draft.definition {
        Some(id) => id,
        None => next_id(assembly.definitions.iter().map(|definition| definition.id))
            .ok_or("No definition IDs are available.")?,
    };
    let definition = draft.to_definition(id);
    definition.validate()?;
    if let Some(id) = draft.definition {
        let saved = assembly
            .definitions
            .iter_mut()
            .find(|saved| saved.id == id)
            .ok_or("This definition was removed. Reopen the module editor.")?;
        *saved = definition;
    } else {
        assembly.definitions.push(definition);
    }
    if replace_instance {
        replace(
            assembly,
            draft.module,
            ModuleKind::Authored { definition: id },
        )?;
    }
    Ok(())
}

impl ModelBuilder {
    pub(super) fn open_source(
        &mut self,
        assembly: &ModuleAssemblySpec,
        module: &ModuleInstance,
        opener: Id,
    ) {
        let definition = match module.kind {
            ModuleKind::Authored { definition } => assembly
                .definitions
                .iter()
                .find(|item| item.id == definition),
            _ => None,
        };
        let mut draft = Draft::new(module.id, definition);
        draft.opener = Some(opener);
        self.source = Some(draft);
    }

    pub(super) fn source_actions(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        module: &ModuleInstance,
        catalog: &[PaletteEntry],
        edit: &mut Option<Edit>,
    ) {
        let current = match module.kind {
            ModuleKind::Authored { definition } => assembly
                .definitions
                .iter()
                .find(|item| item.id == definition),
            ModuleKind::HeatTransferLaw => None,
            _ => return,
        };
        ui.separator();
        let label = if let Some(definition) = current {
            ui.label(format!("Definition · {}", definition.name));
            "Edit module source"
        } else {
            "Fork heat-transfer law"
        };
        let opener = ui.button(label);
        if opener.clicked() {
            self.open_source(assembly, module, opener.id);
            ui.close();
        }
        ui.menu_button("Replace module", |ui| {
            if current.is_some() && ui.button(ModuleKind::HeatTransferLaw.label()).clicked() {
                *edit = Some(Edit::Replace(
                    module.id,
                    PaletteEntry::BuiltIn(ModuleKind::HeatTransferLaw),
                ));
                ui.close();
            }
            for entry in catalog {
                if let PaletteEntry::Authored(definition) = entry
                    && current.is_none_or(|current| !super::same_definition(current, definition))
                    && ui.button(&definition.name).clicked()
                {
                    *edit = Some(Edit::Replace(module.id, entry.clone()));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(
            "Replace the implementation while keeping the module's wires and instance parameters.",
        );
    }

    pub(super) fn source_editor(
        &mut self,
        ui: &mut Ui,
        assembly: Option<&ModuleAssemblySpec>,
        edit: &mut Option<Edit>,
    ) {
        let Some(draft) = &mut self.source else {
            return;
        };
        let module = assembly.and_then(|assembly| instance(assembly, draft.module));
        let mut cancel = false;
        ScrollArea::vertical().id_salt("module_source_editor").show(ui, |ui| {
            section_heading(ui, "Module source");
            let name = ui.label("Definition name");
            ui.add(TextEdit::singleline(&mut draft.content.name).char_limit(96)).labelled_by(name.id);
            ui.label(if draft.definition.is_some() {
                "Saving updates every instance of this definition in this assembly. The instance inspector edits individual parameter values."
            } else {
                "Save this copy to the module library. A replacement keeps the selected instance's parameters and wires."
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Implementation");
                ui.radio_value(&mut draft.content.implementation, Implementation::Equation, "Equation");
                ui.radio_value(&mut draft.content.implementation, Implementation::Routine, "Piecewise routine");
            });
            let source_label = ui.label("Module implementation source");
            ui.small("Use SI units and decimal points (1.5). p_out is absolute pressure in Pa.");
            let editor_id = ui.make_persistent_id("module_source_text");
            let actions = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
            let to_actions = ui.memory(|memory| memory.has_focus(editor_id))
                && ui.input_mut(|input| input.consume_shortcut(&actions));
            let mut source = TextEdit::multiline(draft.source())
                .id(editor_id)
                .code_editor()
                .desired_rows(7)
                .desired_width(ui.available_width())
                .show(ui);
            let response = (*source.response).clone().labelled_by(source_label.id);
            let definition = draft.to_definition(draft.definition.unwrap_or(1));
            let text = definition.implementation.source();
            source_limits(ui, text.len(), MAX_MODULE_SOURCE_BYTES);
            ui.small(format!(
                "Press {} from the source to focus validation or Save. Use Tab to move through the controls.",
                ui.ctx().format_shortcut(&actions)
            ));
            let validation = definition.validate_source().and_then(|()| {
                if definition.name.is_empty() || definition.name.len() > 96 {
                    Err(SourceDiagnostic::from("Enter a definition name of 1 to 96 bytes."))
                } else {
                    Ok(())
                }
            });
            let theme = Theme::for_ui(ui);
            let mut reveal_line = draft.reveal_line.take();
            match &validation {
                Ok(()) => { ui.colored_label(theme.ok, "Definition valid"); }
                Err(error) => {
                    let result = if let Some(line) = error.line {
                        let label = if let Some(span) = &error.expression {
                            let before = text[..span.start].rsplit('\n').next().unwrap_or_default();
                            format!("{} · Expression at column {}", error.message, before.chars().count() + 1)
                        } else {
                            error.message.clone()
                        };
                        let link = ui.link(RichText::new(label).color(theme.error))
                            .accessible_name(format!("Go to source line {line}: {error}"))
                            .on_hover_text("Select the source expression or line");
                        if link.clicked() {
                            reveal_line = Some(line);
                        }
                        link
                    } else {
                        ui.add(egui::Label::new(RichText::new(&error.message).color(theme.error))
                            .sense(egui::Sense::focusable_noninteractive()))
                    };
                    if to_actions {
                        result.request_focus();
                        result.scroll_to_me(None);
                    }
                }
            }
            if let Some(line) = reveal_line {
                let start = text.split_inclusive('\n')
                    .take(line.saturating_sub(1)).map(|line| line.chars().count()).sum::<usize>();
                let span = validation.as_ref().err().filter(|error| error.line == Some(line))
                    .and_then(|error| error.expression.as_ref());
                let range = span.map_or(start..start, |span| {
                    let start = text[..span.start].chars().count();
                    start..start + text[span.clone()].chars().count()
                });
                let cursor = egui::text::CCursor::new(range.start);
                source.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    cursor, egui::text::CCursor::new(range.end)
                )));
                source.state.store(ui.ctx(), response.id);
                response.request_focus();
                ui.scroll_to_rect(
                    source.galley.pos_from_cursor(cursor).translate(source.galley_pos.to_vec2()),
                    Some(egui::Align::Center),
                );
            }
            ui.horizontal_wrapped(|ui| {
                let save = ui.add_enabled(assembly.is_some() && validation.is_ok(), egui::Button::new("Save to module library"));
                if save.clicked() {
                    *edit = Some(Edit::SaveSource(draft.clone(), false));
                }
                if draft.definition.is_none() && ui.add_enabled(
                    validation.is_ok() && module.is_some(),
                    egui::Button::new("Save and replace module"),
                ).clicked() {
                    *edit = Some(Edit::SaveSource(draft.clone(), true));
                }
                let cancel_button = ui.button("Cancel source edit");
                cancel = cancel_button.clicked();
                if to_actions && validation.is_ok() {
                    let target = if save.enabled() { save } else { cancel_button };
                    target.request_focus();
                    target.scroll_to_me(None);
                }
            });
            source_interface(ui, draft.content.implementation);
        });
        if cancel {
            self.selected = Some(draft.module);
            self.source_return_focus = Some(draft.opener.unwrap_or(Id::NULL));
            self.source = None;
            ui.ctx().request_repaint();
        }
    }
}

pub(crate) fn source_limits(ui: &mut Ui, bytes: usize, max_bytes: usize) {
    ui.small(format!(
        "Program size {bytes} / {max_bytes} UTF-8 bytes · up to {} statements",
        EquationModelSpec::MAX_STATEMENTS
    ));
    ui.small(format!("Each expression allows up to {MAX_FORMULA_BYTES} bytes and {MAX_EXPRESSION_NESTING} nesting levels."));
    ui.small("Split a long expression by defining a part above it, for example let mean_T = (T_in + T_out) / 2.");
}

fn source_interface(ui: &mut Ui, implementation: Implementation) {
    ui.collapsing("Interface and syntax", |ui| {
        for port in ModuleKind::HeatTransferLaw.ports() {
            ui.label(format!("{} · {}", direction_label(port.direction), port_label(port.port)));
        }
        for parameter in ModuleKind::HeatTransferLaw.parameters() {
            ui.label(format!("Parameter {} · {} · default {}", parameter.name, parameter.quantity.unit(), parameter.default));
        }
        ui.label("The coupled balance solves for T_out (K) using the inlet temperature as its starting reference.");
        match implementation {
            Implementation::Equation => {
                ui.label("Write optional let bindings, then one relation for Q in watts.");
                ui.monospace(HEATER_EQUATION);
            }
            Implementation::Routine => {
                ui.label("Write optional let bindings, ordered if branches, then an else branch. Return Q in watts or use error followed by a domain message.");
                ui.monospace(HEATER_ROUTINE);
            }
        }
        ui.label("Use # for comments. Operators +, -, *, / and ^. Functions abs, exp, ln and sqrt.");
    });
}
