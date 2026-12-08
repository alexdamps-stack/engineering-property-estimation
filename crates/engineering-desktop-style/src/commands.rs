use egui::{Button, Context, KeyboardShortcut, Response, Ui, accesskit::Role};

/// Render the same command metadata on a menu, toolbar or search result.
pub fn command_button(
    ui: &mut Ui,
    label: &str,
    shortcut: Option<KeyboardShortcut>,
    disabled: Option<&str>,
    menu: bool,
    selected: bool,
) -> Response {
    let shortcut = shortcut.map(|key| ui.ctx().format_shortcut(&key));
    let mut button = Button::new(label).selected(selected);
    if let Some(shortcut) = &shortcut {
        button = button.shortcut_text(shortcut);
    }
    let response = ui.add_enabled(disabled.is_none(), button);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(label);
        if menu {
            node.set_role(Role::MenuItem);
        }
        if let Some(reason) = disabled {
            node.set_description(reason);
        }
        if let Some(shortcut) = shortcut {
            node.set_keyboard_shortcut(shortcut);
        }
    });
    if let Some(reason) = disabled {
        response.clone().on_disabled_hover_text(reason);
    }
    if menu && response.clicked() {
        ui.close();
    }
    response
}

pub fn shortcuts_available(ctx: &Context) -> bool {
    !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx)
}

use egui::{Id, Key, Modal, Modifiers, ScrollArea, TextEdit};

use crate::dialog::{DialogFocus, name_dialog};

pub struct SearchResult<T> {
    pub target: T,
    pub label: String,
    pub detail: &'static str,
    pub disabled: Option<&'static str>,
    pub shortcut: Option<KeyboardShortcut>,
}

impl<T> SearchResult<T> {
    pub fn item(target: T, label: &str, detail: &'static str) -> Self {
        Self {
            target,
            label: label.into(),
            detail,
            disabled: None,
            shortcut: None,
        }
    }
}

pub struct SearchUi {
    query: String,
    selected: usize,
    pub focus: DialogFocus,
}

impl SearchUi {
    pub fn new(opener: Option<Id>) -> Self {
        Self {
            query: String::new(),
            selected: 0,
            focus: DialogFocus::new(opener),
        }
    }

    /// Returns an item on activation or an empty result on dismissal.
    pub fn show<T: Copy>(
        &mut self,
        ctx: &Context,
        prompt: &str,
        results: impl FnOnce(&str) -> Vec<SearchResult<T>>,
    ) -> Option<Option<T>> {
        let id = Id::unique("command_search");
        let dialog = Modal::new(id)
            .area(
                Modal::default_area(id)
                    .role(Role::Dialog)
                    .accessible_name("Command search"),
            )
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 32.0).clamp(120.0, 440.0));
                ui.heading("Command search");
                let field = ui.make_persistent_id("query");
                let (up, down, enter) = if ctx.memory(|memory| memory.has_focus(field)) {
                    ctx.input_mut(|input| {
                        (
                            input.consume_key(Modifiers::NONE, Key::ArrowUp),
                            input.consume_key(Modifiers::NONE, Key::ArrowDown),
                            input.consume_key(Modifiers::NONE, Key::Enter),
                        )
                    })
                } else {
                    (false, false, false)
                };
                if up || down {
                    ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                }
                let response = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .id(field)
                        .hint_text(prompt)
                        .return_key(None),
                );
                ctx.accesskit_node_builder(field, |node| node.set_label(prompt));
                self.focus.initial(ui, &response);
                if response.changed() {
                    self.selected = 0;
                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                }
                let results = results(self.query.trim());
                let Some(last) = results.len().checked_sub(1) else {
                    ui.label("No matches");
                    return None;
                };
                if up {
                    self.selected = self.selected.saturating_sub(1);
                }
                if down {
                    self.selected += 1;
                }
                self.selected = self.selected.min(last);
                let mut target = None;
                let mut group = "";
                ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    for (index, row) in results.into_iter().enumerate() {
                        if row.detail != group {
                            group = row.detail;
                            ui.strong(group);
                        }
                        let active = index == self.selected;
                        let button = command_button(
                            ui,
                            &row.label,
                            row.shortcut,
                            row.disabled,
                            false,
                            active,
                        );
                        if active && (up || down) {
                            button.scroll_to_me(Some(egui::Align::Center));
                        }
                        if button.clicked() || (enter && active && row.disabled.is_none()) {
                            target = Some(row.target);
                        }
                    }
                });
                target
            });
        name_dialog(ctx, id, "Command search", true);
        dialog
            .inner
            .map(Some)
            .or_else(|| dialog.should_close().then_some(None))
    }
}
