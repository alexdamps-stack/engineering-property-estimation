use eframe::egui::{
    self, Button, FocusDirection, Key, Modifiers, PointerButton, Popup, Response, Ui,
    accesskit::{Action, HasPopup, Role},
};

use crate::app::commands::{Check, Command};
use crate::ui_style;

#[derive(Clone, Copy)]
pub(crate) enum Menu {
    File,
    Edit,
    View,
    Insert,
    Flowsheet,
    Tools,
    Help,
}

impl Menu {
    const ALL: [Self; 7] = [
        Self::File,
        Self::Edit,
        Self::View,
        Self::Insert,
        Self::Flowsheet,
        Self::Tools,
        Self::Help,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::View => "View",
            Self::Insert => "Insert",
            Self::Flowsheet => "Flowsheet",
            Self::Tools => "Tools",
            Self::Help => "Help",
        }
    }
}

fn width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let spacing = ui.spacing();
    Menu::ALL
        .iter()
        .map(|&menu| {
            ui.painter()
                .layout_no_wrap(
                    menu.label().into(),
                    font.clone(),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
                + 2.0 * spacing.button_padding.x
                + spacing.item_spacing.x
        })
        .sum()
}

pub(crate) fn show(ui: &mut Ui, enabled: bool, commands: impl FnOnce(&mut Ui, Menu, egui::Id)) {
    if width(ui) > ui.available_width() {
        ui.spacing_mut().button_padding.x = 1.0;
        ui.spacing_mut().item_spacing.x = 1.0;
    }
    if width(ui) > ui.available_width() {
        let font = egui::TextStyle::Small.resolve(ui.style());
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Body, font);
    }
    egui::MenuBar::new().style(ui_style::menu).ui(ui, |ui| {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::MenuBar);
        });
        if !enabled {
            ui.disable();
        }
        let menus = Menu::ALL;
        let triggers = menus.map(|menu| {
            let expanded = ui
                .ctx()
                .read_response(ui.next_auto_id())
                .is_some_and(|previous| {
                    Popup::is_id_open(ui.ctx(), Popup::default_response_id(&previous))
                });
            ui.add(Button::selectable(expanded, menu.label()))
        });
        let popup_ids = triggers.each_ref().map(Popup::default_response_id);
        let open = popup_ids
            .iter()
            .position(|id| Popup::is_id_open(ui.ctx(), *id));
        let (next, entry_focus) = if enabled {
            navigate(ui, &triggers, open)
        } else {
            (None, None)
        };
        if let Some(previous) = open.filter(|_| open != next) {
            Popup::close_id(ui.ctx(), popup_ids[previous]);
            ui.data_mut(|d| d.remove::<FocusDirection>(popup_ids[previous].with("entry_focus")));
        }
        if let Some(index) = next {
            let trigger = &triggers[index];
            let popup_id = popup_ids[index];
            if open != next {
                Popup::open_id(ui.ctx(), popup_id);
            }
            let focus_id = popup_id.with("entry_focus");
            let pending_focus = ui.data_mut(|d| d.remove_temp(focus_id));
            let entry_focus = entry_focus.or(pending_focus);
            let popup = Popup::menu(trigger)
                .open_memory(None)
                .accessible_name(menus[index].label())
                .style(ui_style::menu)
                .show(|ui| {
                    if let Some(direction) = entry_focus {
                        if ui.is_sizing_pass() {
                            ui.data_mut(|d| d.insert_temp(focus_id, direction));
                        } else {
                            // Let egui's popup navigation enter from the trigger once
                            // the commands are visible and can register for focus.
                            trigger.request_focus();
                            ui.memory_mut(|mem| mem.move_focus(direction));
                        }
                    }
                    commands(ui, menus[index], trigger.id);
                });
            if popup.is_some_and(|popup| popup.response.should_close())
                && !ui.input(|input| input.pointer.any_click())
            {
                trigger.request_focus();
                ui.request_repaint();
            }
        }
        for (trigger, popup_id) in triggers.iter().zip(popup_ids) {
            let expanded = Popup::is_id_open(ui.ctx(), popup_id);
            describe_trigger(ui, trigger, expanded);
            ui.ctx().accesskit_node_builder(trigger.id, |node| {
                if trigger.enabled() {
                    node.add_action(if expanded {
                        Action::Collapse
                    } else {
                        Action::Expand
                    });
                }
            });
        }
    });
}

fn navigate(
    ui: &Ui,
    triggers: &[Response],
    open: Option<usize>,
) -> (Option<usize>, Option<FocusDirection>) {
    let consume = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    if let Some(index) = open
        && (consume(Key::Escape) || expansion_requested(ui, &triggers[index], Action::Collapse))
    {
        triggers[index].request_focus();
        return (None, None);
    }

    let focused = triggers.iter().position(Response::has_focus);
    let active = ui
        .memory(|mem| mem.focused())
        .and_then(|id| ui.ctx().read_response(id));
    let inside_submenu = open.is_some()
        && active.as_ref().is_some_and(|row| {
            ui.data(|data| {
                data.get_temp::<()>(row.layer_id.id.with("desktop_submenu"))
                    .is_some()
            })
        });
    let on_submenu_trigger = open.is_some()
        && active.as_ref().is_some_and(|row| {
            ui.data(|data| {
                data.get_temp::<()>(row.id.with("desktop_submenu_trigger"))
                    .is_some()
            })
        });
    if let Some(index) = open.or(focused)
        && !inside_submenu
    {
        let offset = if consume(Key::ArrowLeft) {
            Some(triggers.len() - 1)
        } else {
            (!on_submenu_trigger && consume(Key::ArrowRight)).then_some(1)
        };
        if let Some(offset) = offset {
            let adjacent = (index + offset) % triggers.len();
            // egui sets its own spatial navigation direction before we consume the key.
            ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
            triggers[adjacent].request_focus();
            return if open.is_some() {
                (Some(adjacent), Some(FocusDirection::Down))
            } else {
                (None, None)
            };
        }
    }

    if let Some(index) = triggers
        .iter()
        .position(|trigger| expansion_requested(ui, trigger, Action::Expand))
    {
        return (Some(index), Some(FocusDirection::Down));
    }
    if let Some(index) = triggers.iter().position(Response::clicked) {
        let trigger = &triggers[index];
        if Some(index) == open {
            return (None, None);
        }
        let enter = !trigger.clicked_by(PointerButton::Primary);
        return (Some(index), enter.then_some(FocusDirection::Down));
    }
    if open.is_none()
        && let Some(index) = focused
    {
        if consume(Key::ArrowDown) {
            return (Some(index), Some(FocusDirection::Down));
        }
        if consume(Key::ArrowUp) {
            return (Some(index), Some(FocusDirection::Up));
        }
    }

    // Hover switches menus while the pointer is moving. A stationary pointer
    // over a trigger must not undo keyboard navigation on the next frame.
    if open.is_some()
        && ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO && !input.pointer.any_down())
        && let Some(index) = triggers.iter().position(Response::hovered)
    {
        return (Some(index), None);
    }
    (open, None)
}

fn expansion_requested(ui: &Ui, trigger: &Response, action: Action) -> bool {
    trigger.enabled() && ui.input(|input| input.has_accesskit_action_request(trigger.id, action))
}

fn describe_trigger(ui: &Ui, trigger: &Response, expanded: bool) {
    ui.ctx().accesskit_node_builder(trigger.id, |node| {
        node.set_role(Role::MenuItem);
        node.clear_toggled();
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(expanded);
        // AccessKit's AT-SPI adapter doesn't map the expanded property.
        #[cfg(target_os = "linux")]
        node.set_description(if expanded { "Expanded" } else { "Collapsed" });
    });
}

pub(crate) fn submenu(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    let (trigger, popup) = egui::containers::menu::SubMenuButton::new(label)
        .config(egui::containers::menu::MenuConfig::default().style(ui_style::menu))
        .ui(ui, |ui| {
            ui.data_mut(|data| data.insert_temp(ui.layer_id().id.with("desktop_submenu"), ()));
            ui.ctx()
                .accesskit_node_builder(ui.layer_id().id, |node| node.set_label(label));
            content(ui);
        });
    ui.data_mut(|data| data.insert_temp(trigger.id.with("desktop_submenu_trigger"), ()));
    describe_trigger(ui, &trigger, popup.is_some());
}

/// A context action without a global command or shortcut.
pub(crate) fn context_action(ui: &mut Ui, label: &str) -> bool {
    let response = ui.button(ui_style::button_text(ui, label));
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
    item(ui, &response, Role::MenuItem)
}

pub(crate) fn command(
    ui: &mut Ui,
    command: &Command,
    label: &str,
    disabled: Option<&str>,
    check: Check,
) -> bool {
    let shortcut = command.shortcut_label(ui.ctx());
    let (response, role) = match check {
        Check::None => {
            let mut button = Button::new(ui_style::button_text(ui, label));
            if let Some(shortcut) = &shortcut {
                button = button.shortcut_text(shortcut);
            }
            (ui.add_enabled(disabled.is_none(), button), Role::MenuItem)
        }
        Check::Checkbox(mut checked) => {
            let checkbox = egui::Checkbox::new(&mut checked, label);
            let response = if let Some(shortcut) = &shortcut {
                ui.horizontal(|ui| {
                    let response = ui.add_enabled(disabled.is_none(), checkbox);
                    ui.label(egui::RichText::new(shortcut).weak());
                    response
                })
                .inner
            } else {
                ui.add_enabled(disabled.is_none(), checkbox)
            };
            (response, Role::MenuItemCheckBox)
        }
        Check::Radio(checked) => {
            let response = if let Some(shortcut) = &shortcut {
                ui.horizontal(|ui| {
                    let response =
                        ui.add_enabled(disabled.is_none(), egui::RadioButton::new(checked, label));
                    ui.label(egui::RichText::new(shortcut).weak());
                    response
                })
                .inner
            } else {
                ui.add_enabled(disabled.is_none(), egui::RadioButton::new(checked, label))
            };
            (response, Role::MenuItemRadio)
        }
    };
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(label);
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
    item(ui, &response, role)
}

fn item(ui: &Ui, response: &Response, role: Role) -> bool {
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(role);
    });
    if response.clicked() {
        ui.close();
        true
    } else {
        false
    }
}
