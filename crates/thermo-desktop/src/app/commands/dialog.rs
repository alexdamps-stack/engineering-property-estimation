use eframe::egui::{
    self, Context, Id, Key, Modal, TextEdit, Ui,
    accesskit::Role,
    text::{CCursor, CCursorRange},
};

use super::CommandId;
use crate::editor::{Editor, Selection};

pub(in crate::app) struct CommandDialog {
    content: Content,
    return_focus: Option<Id>,
    entering: bool,
    closing: bool,
}

enum Content {
    Rename { target: Selection, name: String },
    Shortcuts,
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
        let target = ed.selection?;
        let name = match target {
            Selection::Unit(id) => &ed.fs.unit(id)?.name,
            Selection::Stream(id) => &ed.fs.stream(id)?.name,
        };
        Some(Self::new(
            Content::Rename {
                target,
                name: name.clone(),
            },
            return_focus,
        ))
    }

    pub(super) fn information(id: CommandId, return_focus: Option<Id>) -> Self {
        let content = match id {
            CommandId::Shortcuts => Content::Shortcuts,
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
            Content::Rename { .. } => "Rename tag",
            Content::Shortcuts => "Keyboard shortcuts",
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
                Content::Shortcuts => shortcuts(ui),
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

fn rename(
    ui: &mut Ui,
    ed: &mut Editor,
    target: Selection,
    name: &mut String,
    entering: bool,
) -> bool {
    let label = ui.label("Tag");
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
    ui.horizontal(|ui| {
        let tag = name.trim();
        let save = ui.add_enabled(!tag.is_empty(), egui::Button::new("Rename"));
        if !tag.is_empty() && (save.clicked() || enter) {
            ed.rename(target, tag.to_owned(), None);
            true
        } else {
            ui.button("Cancel").clicked()
        }
    })
    .inner
}

fn shortcuts(ui: &mut Ui) {
    use CommandId::*;
    egui::Grid::new("shortcuts").striped(true).show(ui, |ui| {
        for id in [
            New,
            Open,
            Save,
            SaveAs,
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            Duplicate,
            Solve,
            CancelSolve,
            Delete,
            Rename,
            Shortcuts,
        ] {
            let command = id.command();
            if let Some(shortcut) = command.shortcut {
                ui.label(command.label.trim_end_matches('…'));
                let mut keys = ui.ctx().format_shortcut(&shortcut);
                if let Some(alternate) = command.alternate_shortcut {
                    keys.push_str(" / ");
                    keys.push_str(&ui.ctx().format_shortcut(&alternate));
                }
                ui.label(keys);
                ui.end_row();
            }
        }
    });
}

fn about(ui: &mut Ui, ed: &mut Editor) {
    ui.strong("Property Estimation Flowsheet");
    ui.label(concat!("Application version ", env!("CARGO_PKG_VERSION")));
    ui.separator();
    if let Some(package) = &ed.package {
        ui.label(format!("Property package · {}", package.variant.label()));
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
