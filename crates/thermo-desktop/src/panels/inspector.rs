//! Pinned selection header and navigation for long inspector forms.

use eframe::egui::{
    self, Button, FontId, FontSelection, Frame, Id, Key, Popup, Response, RichText, TextEdit,
    TextStyle, TextWrapMode, Ui, WidgetText,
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
    (focus, scrolls): (bool, bool),
) -> Option<ProjectAction> {
    let selection = ed.selection?;
    let theme = Theme::for_ui(ui);
    if let Selection::Stream(id) = selection
        && let Some(stream) = ed.fs.stream(id)
    {
        let label = crate::canvas::stream_full_label(&ed.fs, stream);
        if label != name {
            ui_style::section_heading(ui, label);
        }
    }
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
                    if scrolls && tag.gained_focus() {
                        tag.scroll_to_me(None);
                    }
                    let id = tag.id;
                    tag.on_hover_text(&draft.text);
                    (actions_menu(ui, items, &theme, focus, scrolls), id)
                })
                .inner;
            if let Some(message) = draft.error {
                tag_error(ui, id, message);
            }
            ui.data_mut(|data| data.insert_temp(draft_id, draft));
            action
        })
        .inner;
    let sizing_incomplete = match selection {
        Selection::Unit(id) => ed
            .fs
            .unit(id)
            .is_some_and(|unit| !super::spec::vessel_sizing::missing_fields(&unit.spec).is_empty()),
        Selection::Stream(_) => false,
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(kind).weak());
        status_badge(ui, status_style(status, &theme));
        if sizing_incomplete {
            let (glyph, _, color) = status_style(ItemStatus::Underspecified, &theme);
            status_badge(ui, (glyph, "FEL sizing underspecified", color));
        }
    });
    action
}

fn status_badge(ui: &mut Ui, (glyph, label, color): (&str, &str, egui::Color32)) {
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.65)))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{glyph} {label}")).color(color))
                .accessible_name(format!("Status: {label}"));
        });
}

pub(super) fn wrapped_note(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
    // Grids in the scrollable inspector can have more layout space than the
    // viewport. Keep notes within the visible width at their starting column.
    let visible_width = ui.clip_rect().right() - ui.cursor().left();
    let width = ui.available_width().min(visible_width).max(0.0);
    let galley =
        text.into()
            .into_galley(ui, Some(TextWrapMode::Wrap), width, FontSelection::Default);
    let tooltip = (galley.size().x > width).then(|| galley.text().to_owned());
    let response = ui.label(galley);
    if let Some(tooltip) = tooltip {
        response.on_hover_text(tooltip)
    } else {
        response
    }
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
    scrolls: bool,
) -> Option<ProjectAction> {
    let trigger = ui.button("···").accessible_name("Inspector actions");
    if focus {
        trigger.request_focus();
    }
    if scrolls && (focus || trigger.gained_focus()) {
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

pub(super) fn handoff_button(ui: &mut Ui, label: &str, disabled: Option<&str>) -> Response {
    let response = ui
        .scope(|ui| {
            ui.set_max_width(ui.available_width().min(ui.clip_rect().width()));
            ui.add_enabled(
                disabled.is_none(),
                Button::new(ui_style::button_text(ui, label)).wrap(),
            )
        })
        .inner
        .accessible_name(label);
    if response.gained_focus() {
        response.scroll_to_me_animation(None, ScrollAnimation::none());
    }
    Theme::for_ui(ui).focus_outline(ui, &response, -1.0);
    if let Some(reason) = disabled {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(reason));
        response.on_disabled_hover_text(reason)
    } else {
        response
    }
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
    pub(super) fn navigation(
        ui: &mut Ui,
        kind: UnitKind,
        sections: &[Section],
        scrolls: bool,
    ) -> Self {
        let mut jump = None;
        if !sections.is_empty() {
            let theme = Theme::for_ui(ui);
            ui.horizontal_wrapped(|ui| {
                for &section in sections {
                    let chip = ui
                        .button(RichText::new(section.title).small())
                        .accessible_name(format!("Jump to {}", section.title));
                    theme.focus_outline(ui, &chip, -1.0);
                    if scrolls && chip.gained_focus() {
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
        if header.has_focus() && !jump {
            let clip = ui.clip_rect();
            let key = header.id.with("focus viewport");
            let resized = ui.data_mut(|data| {
                let previous = data.get_temp(key);
                data.insert_temp(key, clip);
                previous != Some(clip)
            });
            if header.gained_focus() || (resized && !clip.contains_rect(header.rect)) {
                header.scroll_to_me_animation(None, ScrollAnimation::none());
            }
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
