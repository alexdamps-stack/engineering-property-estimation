use std::path::PathBuf;

use eframe::egui::{
    self, Context, Id, Key, Modal, TextEdit, Ui,
    accesskit::Role,
    text::{CCursor, CCursorRange},
};

use super::CommandId;
use crate::{
    canvas,
    editor::{Editor, Selection},
    subflowsheet_solve::{self, SettingsDraft},
};

pub(in crate::app) struct CommandDialog {
    content: Content,
    return_focus: Option<Id>,
    entering: bool,
    closing: bool,
}

#[derive(Clone, Copy)]
enum RenameTarget {
    Item(Selection),
    Subflowsheet(u64),
}

enum Content {
    Rename { target: RenameTarget, name: String },
    AddToSubflowsheet,
    BlockSettings { tag: u64, draft: SettingsDraft },
    Template(TemplateDialog),
    Delete { count: usize, streams: Vec<String> },
    Shortcuts,
    Units,
    About,
}

impl CommandDialog {
    fn new(content: Content, return_focus: Option<Id>) -> Self {
        Self {
            content,
            return_focus,
            entering: true,
            closing: false,
        }
    }

    pub(super) fn rename(ed: &Editor, return_focus: Option<Id>) -> Option<Self> {
        if let Some(window) = ed.selected_window() {
            return Some(Self::new(
                Content::Rename {
                    target: RenameTarget::Subflowsheet(window.tag),
                    name: window.name.clone().unwrap_or_default(),
                },
                return_focus,
            ));
        }
        let target = ed.selection?;
        let name = match target {
            Selection::Unit(id) => &ed.fs.unit(id)?.name,
            Selection::Stream(id) => &ed.fs.stream(id)?.name,
        };
        Some(Self::new(
            Content::Rename {
                target: RenameTarget::Item(target),
                name: name.clone(),
            },
            return_focus,
        ))
    }

    pub(super) fn add_to_subflowsheet(return_focus: Option<Id>) -> Self {
        Self::new(Content::AddToSubflowsheet, return_focus)
    }

    pub(super) fn block_settings(
        window: &flowsheet_project::Subflowsheet,
        return_focus: Option<Id>,
    ) -> Self {
        Self::new(
            Content::BlockSettings {
                tag: window.tag,
                draft: SettingsDraft::new(window.solve_as_block),
            },
            return_focus,
        )
    }

    pub(super) fn save_template(tag: u64, return_focus: Option<Id>) -> Self {
        Self::new(
            Content::Template(TemplateDialog::new(Some(tag))),
            return_focus,
        )
    }

    pub(super) fn insert_template(return_focus: Option<Id>) -> Self {
        Self::new(Content::Template(TemplateDialog::new(None)), return_focus)
    }

    pub(super) fn delete(ed: &Editor, return_focus: Option<Id>) -> Option<Self> {
        let count = ed.selection_count();
        if count == 0 || (count == 1 && matches!(ed.selection, Some(Selection::Stream(_)))) {
            return None;
        }
        let streams = ed
            .fs
            .streams()
            .filter(|stream| {
                ed.selected(Selection::Stream(stream.id))
                    || ed.selected(Selection::Unit(stream.from.unit))
                    || ed.selected(Selection::Unit(stream.to.unit))
            })
            .map(|stream| {
                let tag = canvas::stream_tag_name(&ed.fs, stream);
                if tag == stream.name {
                    tag
                } else {
                    format!("{tag} ({})", stream.name)
                }
            })
            .collect::<Vec<_>>();
        (count > 1 || !streams.is_empty())
            .then(|| Self::new(Content::Delete { count, streams }, return_focus))
    }

    pub(super) fn information(id: CommandId, return_focus: Option<Id>) -> Self {
        let content = match id {
            CommandId::Shortcuts => Content::Shortcuts,
            CommandId::Units => Content::Units,
            CommandId::About => Content::About,
            _ => unreachable!("not an information dialog"),
        };
        Self::new(content, return_focus)
    }

    pub(in crate::app) fn is_open(&self) -> bool {
        !self.closing
    }

    pub(in crate::app) fn show(&mut self, ctx: &Context, ed: &mut Editor) -> bool {
        if self.closing {
            if let Some(id) = self.return_focus {
                ctx.memory_mut(|mem| mem.request_focus(id));
                ctx.request_repaint();
            }
            return true;
        }
        let title = match self.content {
            Content::Rename {
                target: RenameTarget::Subflowsheet(_),
                ..
            } => "Rename sub-flowsheet",
            Content::Rename { .. } => "Rename tag",
            Content::AddToSubflowsheet => "Add to sub-flowsheet",
            Content::BlockSettings { .. } => "Sub-flowsheet solve settings",
            Content::Template(ref template) => template.title(),
            Content::Delete { .. } => "Delete selection",
            Content::Shortcuts => "Keyboard shortcuts",
            Content::Units => "Units and conventions",
            Content::About => "About",
        };
        let id = Id::unique(("command_dialog", title));
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name(title);
        let dialog = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width(ui.ctx().content_rect().width().min(360.0));
            ui.heading(title);
            let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            match &mut self.content {
                Content::Rename { target, name } => return rename(ui, ed, *target, name, entering),
                Content::AddToSubflowsheet => {
                    let mut destination = None;
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() * 0.5).max(40.0))
                        .show(ui, |ui| {
                            for (row, (index, path)) in ed.window_destinations().enumerate() {
                                let button = ui.button(path);
                                if entering && row == 0 {
                                    button.request_focus();
                                }
                                if button.clicked() {
                                    destination = Some(index);
                                }
                            }
                        });
                    if let Some(index) = destination {
                        ed.add_to_window(index);
                        return true;
                    }
                    return ui.button("Cancel").clicked();
                }
                Content::BlockSettings { tag, draft } => {
                    let Some(window) = ed.subflowsheets.iter().find(|w| w.tag == *tag) else {
                        return true;
                    };
                    ui.label(window.title());
                    draft.controls(ui, entering);
                    let settings = draft.settings();
                    if let Err(message) = settings {
                        ui.label(message);
                    }
                    subflowsheet_solve::show_report(ui, ed, *tag);
                    return ui
                        .horizontal(|ui| {
                            let cancel = ui.button("Cancel").clicked();
                            if ui
                                .add_enabled(settings.is_ok(), egui::Button::new("Apply"))
                                .clicked()
                                && let Ok(settings) = settings
                            {
                                ed.edit_infallible(
                                    "change sub-flowsheet solve settings".into(),
                                    None,
                                    |inputs| {
                                        if let Some(window) =
                                            inputs.subflowsheets.iter_mut().find(|w| w.tag == *tag)
                                        {
                                            window.solve_as_block = settings;
                                        }
                                    },
                                );
                                return true;
                            }
                            cancel
                        })
                        .inner;
                }
                Content::Template(template) => return template.show(ui, ed, entering),
                Content::Delete { count, streams } => {
                    if *count == 1 {
                        ui.label("Delete the selected unit?");
                    } else {
                        ui.label(format!("Delete {count} selected items?"));
                    }
                    if !streams.is_empty() {
                        ui.strong("Streams to delete");
                        egui::ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() * 0.4).max(40.0))
                            .show(ui, |ui| {
                                for stream in streams {
                                    ui.label(stream.as_str());
                                }
                            });
                    }
                    return ui
                        .horizontal(|ui| {
                            let cancel = ui.button("Cancel");
                            if entering {
                                cancel.request_focus();
                            }
                            if ui.button("Delete").clicked() {
                                ed.delete_selection();
                                return true;
                            }
                            cancel.clicked()
                        })
                        .inner;
                }
                Content::Shortcuts => {
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() - 100.0).max(60.0))
                        .show(ui, |ui| {
                            super::show_shortcuts(ui);
                            ui.separator();
                            ui.strong("Canvas");
                            ui.label("Drag from an outlet to an inlet to connect.");
                            ui.label("Drag blocks to move them.");
                            ui.label("Drag the background or scroll to pan. Ctrl+scroll to zoom.");
                            ui.label("Shift+drag the background to select an area.");
                            ui.label("Ctrl+click to add or remove an item.");
                            ui.label("Dashed lines are energy streams (W, + in flow direction).");
                        });
                }
                Content::Units => {
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() - 100.0).max(60.0))
                        .show(ui, units);
                }
                Content::About => about(ui, ed),
            }
            let close = ui.button("Close");
            if entering {
                close.request_focus();
            }
            close.clicked()
        });
        ctx.accesskit_node_builder(id, |node| node.set_modal());
        if dialog.inner || dialog.should_close() {
            self.closing = true;
            ctx.request_repaint();
        }
        false
    }
}

struct TemplateDialog {
    save_tag: Option<u64>,
    path: String,
    replace: bool,
    error: Option<String>,
}

impl TemplateDialog {
    fn new(save_tag: Option<u64>) -> Self {
        Self {
            save_tag,
            path: String::new(),
            replace: false,
            error: None,
        }
    }

    fn title(&self) -> &'static str {
        if self.save_tag.is_some() {
            "Save sub-flowsheet template"
        } else {
            "Insert sub-flowsheet from template"
        }
    }

    fn show(&mut self, ui: &mut Ui, ed: &mut Editor, entering: bool) -> bool {
        let label = ui.label("Template file");
        let path = ui
            .add(TextEdit::singleline(&mut self.path).desired_width(f32::INFINITY))
            .labelled_by(label.id);
        if entering {
            path.request_focus();
        }
        if path.changed() {
            self.error = None;
            self.replace = false;
        }
        if let Some(error) = &self.error {
            crate::panels::tag_error(ui, path.id, error);
        }
        if self.replace {
            ui.label("A file already exists at this path.");
        }
        let enter = path.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        let has_path = !self.path.trim().is_empty();
        let (browse, cancel, submit) = ui
            .horizontal(|ui| {
                let browse = ui.button("Browse…").clicked();
                let cancel = ui.button("Cancel").clicked();
                let action = match (self.save_tag, self.replace) {
                    (Some(_), true) => "Replace file",
                    (Some(_), false) => "Save template",
                    (None, _) => "Insert template",
                };
                let submit = ui
                    .add_enabled(has_path, egui::Button::new(action))
                    .clicked();
                (browse, cancel, submit)
            })
            .inner;
        if browse {
            let picker = rfd::FileDialog::new().add_filter("Sub-flowsheet template", &["json"]);
            let chosen = if let Some(tag) = self.save_tag {
                picker
                    .set_file_name(format!("SF-{tag:02}.template.json"))
                    .save_file()
            } else {
                picker.pick_file()
            };
            if let Some(chosen) = chosen {
                self.path = chosen.to_string_lossy().into_owned();
                self.error = None;
                self.replace = false;
                path.request_focus();
            }
        }
        if submit || (enter && has_path && !self.replace) {
            let path_value = PathBuf::from(&self.path);
            let result = if let Some(tag) = self.save_tag {
                match path_value.try_exists() {
                    Ok(true) if !self.replace => {
                        self.replace = true;
                        return false;
                    }
                    Ok(_) => ed.save_subflowsheet_template(tag, &path_value),
                    Err(error) => Err(error.to_string()),
                }
            } else {
                ed.insert_subflowsheet_template(&path_value)
            };
            match result {
                Ok(()) => return true,
                Err(error) => {
                    self.error = Some(error);
                    path.request_focus();
                }
            }
        }
        cancel
    }
}

fn units(ui: &mut Ui) {
    ui.label("The solver uses SI units and absolute pressure. Use the toolbar to set display units and Preferences to set the gauge reference.");
    ui.strong("Value roles");
    ui.label(
        "Specified · Entered input. Semibold text and a solid outline in the specified colour.",
    );
    ui.label("Calculated · Result. Full-strength text without an outline.");
    ui.label("Default · Built-in, estimated or inherited value. Muted italic text in a dotted outline, with a default or baseline cue.");
    ui.label(
        "Required · Missing input. Dashed outline in the required colour and the word Required.",
    );
    ui.hyperlink_to(
        "Read the units and conventions guide",
        "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/docs/flowsheet-and-ui.md#43-units-of-measure",
    );
}

fn rename(
    ui: &mut Ui,
    ed: &mut Editor,
    target: RenameTarget,
    name: &mut String,
    entering: bool,
) -> bool {
    let label = ui.label(match target {
        RenameTarget::Item(_) => "Tag",
        RenameTarget::Subflowsheet(_) => "Name (optional)",
    });
    let mut field = TextEdit::singleline(name).show(ui);
    field.response.response = field.response.response.labelled_by(label.id);
    if entering {
        field.response.request_focus();
        field.state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(name.chars().count()),
        )));
        field.state.store(ui.ctx(), field.response.id);
    }
    let enter = field.response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    let validation = match target {
        RenameTarget::Item(_) => Editor::validated_tag(name),
        RenameTarget::Subflowsheet(_) => Ok(name.trim()),
    };
    if let Err(message) = validation {
        crate::panels::tag_error(ui, field.response.id, message);
        if enter {
            field.response.request_focus();
        }
    }
    let (save, cancel) = ui
        .horizontal(|ui| {
            let save = ui.add_enabled(validation.is_ok(), egui::Button::new("Rename"));
            (save.clicked(), ui.button("Cancel").clicked())
        })
        .inner;
    cancel
        || ((save || enter)
            && match target {
                RenameTarget::Item(item) => ed.rename(item, name).is_ok(),
                RenameTarget::Subflowsheet(tag) => {
                    ed.rename_window(tag, name);
                    true
                }
            })
}

fn about(ui: &mut Ui, ed: &mut Editor) {
    ui.strong("Property Estimation Flowsheet");
    ui.label(concat!("Application version ", env!("CARGO_PKG_VERSION")));
    ui.separator();
    if let Some(package) = &ed.package {
        let descriptor = package.variant.descriptor();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Property package · {}", descriptor.display_name));
            crate::package_display::name_details(ui, descriptor);
        });
        ui.label(descriptor.limitations);
        if let Some(provenance) = &ed.package_cache.get(package).provenance {
            ui.label(format!(
                "Model · {} ({})",
                provenance.model, provenance.model_version
            ));
            ui.label(format!(
                "Data · {} ({})",
                provenance.data, provenance.data_version
            ));
        }
    } else {
        ui.label("No project property package");
    }
}
