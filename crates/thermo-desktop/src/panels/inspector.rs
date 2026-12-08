//! Pinned selection header and navigation for long inspector forms.

use eframe::egui::{
    self, Button, FontId, Frame, Id, Key, Popup, Response, RichText, TextEdit, TextStyle, Ui,
    accesskit::{Action, HasPopup, Live},
    style::ScrollAnimation,
};
use flowsheet_core::UnitKind;

use super::{ProjectAction, spec::FieldLookup, status_style};
use crate::app::commands::{Check, Command};
use crate::editor::{Editor, ItemStatus, Selection};
use crate::symbols::Theme;
use crate::{menu_bar, ui_style};

pub(super) fn header(
    ui: &mut Ui,
    ed: &mut Editor,
    name: String,
    kind: &str,
    status: ItemStatus,
    items: &[(Command, Option<String>)],
    focus: bool,
) -> Option<ProjectAction> {
    let selection = ed.selection?;
    let theme = Theme::for_ui(ui);
    let action = ui
        .push_id(("inspector_header", selection), |ui| {
            let draft_id = ui.make_persistent_id(("tag draft", ed.project_generation));
            let mut draft = ui
                .data_mut(|data| data.remove_temp::<TagDraft>(draft_id))
                .filter(|draft| draft.original == name)
                .unwrap_or_else(|| TagDraft {
                    original: name.clone(),
                    text: name,
                    error: None,
                });
            let (action, id) = ui
                .horizontal(|ui| {
                    let font = FontId::monospace(ui.text_style_height(&TextStyle::Heading));
                    let width = (ui.available_width() - 42.0).clamp(48.0, 150.0);
                    let tag = ui
                        .add(
                            TextEdit::singleline(&mut draft.text)
                                .desired_width(width)
                                .font(font),
                        )
                        .accessible_name(match selection {
                            Selection::Unit(_) => "Tag",
                            Selection::Stream(_) => "Stream",
                        });
                    if tag.changed() {
                        draft.error = None;
                    }
                    if tag.lost_focus() {
                        if !ui.input(|input| input.key_pressed(Key::Escape))
                            && draft.original != draft.text
                        {
                            match ed.rename(selection, &draft.text) {
                                Ok(()) => draft.original = draft.text.trim().to_owned(),
                                Err(message) => draft.error = Some(message),
                            }
                        }
                        draft.text.clone_from(&draft.original);
                        ui.request_repaint();
                    }
                    if ui_style::short_workspace(ui) && tag.gained_focus() {
                        tag.scroll_to_me(None);
                    }
                    let id = tag.id;
                    tag.on_hover_text(&draft.text);
                    (actions_menu(ui, items, &theme, focus), id)
                })
                .inner;
            if let Some(message) = draft.error {
                tag_error(ui, id, message);
            }
            ui.data_mut(|data| data.insert_temp(draft_id, draft));
            action
        })
        .inner;
    let (glyph, label, color) = status_style(status, &theme);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(kind).weak());
        Frame::new()
            .fill(color.gamma_multiply(0.10))
            .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.65)))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(RichText::new(format!("{glyph} {label}")).color(color))
                    .accessible_name(format!("Status: {label}"));
            });
    });
    action
}

#[derive(Clone, Default)]
struct TagDraft {
    original: String,
    text: String,
    error: Option<&'static str>,
}

pub(crate) fn tag_error(ui: &mut Ui, field: Id, message: &'static str) {
    let response = ui.colored_label(Theme::for_ui(ui).error, message);
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
    ui.ctx()
        .accesskit_node_builder(field, |node| node.set_description(message));
}

fn actions_menu(
    ui: &mut Ui,
    items: &[(Command, Option<String>)],
    theme: &Theme,
    focus: bool,
) -> Option<ProjectAction> {
    let trigger = ui.button("···").accessible_name("Inspector actions");
    if focus {
        trigger.request_focus();
    }
    if ui_style::short_workspace(ui) && (focus || trigger.gained_focus()) {
        trigger.scroll_to_me(None);
    }
    theme.focus_outline(ui, &trigger, -1.0);
    let popup = Popup::menu(&trigger)
        .accessible_name("Inspector actions menu")
        .style(ui_style::menu)
        .show(|ui| {
            let mut selected = None;
            for (command, disabled) in items {
                if menu_bar::command(ui, command, command.label, disabled.as_deref(), Check::None) {
                    selected = Some(ProjectAction::SelectionCommand(command.id, trigger.clone()));
                }
            }
            selected
        });
    ui.ctx().accesskit_node_builder(trigger.id, |node| {
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(popup.is_some());
    });
    popup.and_then(|popup| {
        if popup.response.should_close() && !ui.input(|input| input.pointer.any_click()) {
            trigger.request_focus();
        }
        popup.inner
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Section {
    id: &'static str,
    title: &'static str,
}

impl Section {
    pub(super) const fn new(id: &'static str, title: &'static str) -> Self {
        Self { id, title }
    }

    fn state_id(self, kind: UnitKind) -> Id {
        Id::unique(("inspector_section_open", kind, self.id))
    }

    pub(super) fn open(ui: &Ui, id: Id) {
        ui.data_mut(|data| data.insert_persisted(id, true));
    }

    pub(super) fn open_for(self, ctx: &egui::Context, kind: UnitKind) {
        ctx.data_mut(|data| data.insert_persisted(self.state_id(kind), true));
    }
}

pub(super) struct Sections {
    kind: UnitKind,
    jump: Option<Section>,
    collapsible: bool,
}

impl Sections {
    pub(super) fn navigation(ui: &mut Ui, kind: UnitKind, sections: &[Section]) -> Self {
        let mut jump = None;
        if !sections.is_empty() {
            let theme = Theme::for_ui(ui);
            ui.horizontal_wrapped(|ui| {
                for &section in sections {
                    let chip = ui
                        .button(RichText::new(section.title).small())
                        .accessible_name(format!("Jump to {}", section.title));
                    theme.focus_outline(ui, &chip, -1.0);
                    if ui_style::short_workspace(ui) && chip.gained_focus() {
                        chip.scroll_to_me(None);
                    }
                    if chip.clicked() {
                        jump = Some(section);
                    }
                }
            });
        }
        Self {
            kind,
            jump,
            collapsible: !sections.is_empty(),
        }
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        section: Section,
        editable: bool,
        body: impl FnOnce(&mut Ui),
    ) {
        if !self.collapsible {
            ui_style::section_heading(ui, section.title);
            body(ui);
            return;
        }
        let jump = self.jump == Some(section);
        let id = section.state_id(self.kind);
        let mut open = jump || ui.data_mut(|data| data.get_persisted(id)).unwrap_or(true);
        ui.add_space(ui_style::SECTION_SPACE);
        let header = ui
            .push_id(section.id, |ui| {
                section_toggle(ui, section.title, &mut open)
            })
            .inner;
        if jump || header.changed() {
            ui.data_mut(|data| data.insert_persisted(id, open));
        }
        if !jump && header.gained_focus() {
            header.scroll_to_me(None);
        }
        let lookup = editable && FieldLookup::enter_section(ui, id, !open);
        if open || lookup {
            ui.push_id((section.id, "body"), body);
        }
        if lookup {
            FieldLookup::leave_section(ui);
        }
        if jump {
            header.scroll_to_me_animation(Some(egui::Align::TOP), ScrollAnimation::none());
            if !ui.is_sizing_pass() {
                header.request_focus();
                Theme::for_ui(ui).focus_outline(ui, &header, -1.0);
                ui.request_repaint();
            }
        }
    }
}

fn section_toggle(ui: &mut Ui, title: &str, open: &mut bool) -> Response {
    let marker = if *open { "−" } else { "+" };
    let mut button = ui
        .add(Button::new(RichText::new(format!("{marker} {title}")).strong()).frame(false))
        .accessible_name(title);
    if button.clicked()
        || ui.input(|input| {
            input.num_accesskit_action_requests(
                button.id,
                if *open {
                    Action::Collapse
                } else {
                    Action::Expand
                },
            ) > 0
        })
    {
        *open = !*open;
        button.mark_changed();
        ui.request_repaint();
    }
    ui.ctx().accesskit_node_builder(button.id, |node| {
        node.set_expanded(*open);
        node.add_action(if *open {
            Action::Collapse
        } else {
            Action::Expand
        });
    });
    Theme::for_ui(ui).focus_outline(ui, &button, -1.0);
    button
}
