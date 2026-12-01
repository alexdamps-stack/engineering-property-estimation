use eframe::egui::{
    self, Button, FocusDirection, Key, Modifiers, PointerButton, Popup, Response, Ui,
    accesskit::{Action, HasPopup, Role},
};

use crate::ui_style;

#[derive(Clone, Copy)]
pub(crate) enum Menu {
    File,
    Flowsheet,
    View,
}

impl Menu {
    fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Flowsheet => "Flowsheet",
            Self::View => "View",
        }
    }
}

pub(crate) fn show(ui: &mut Ui, enabled: bool, commands: impl FnOnce(&mut Ui, Menu, egui::Id)) {
    egui::MenuBar::new().style(ui_style::menu).ui(ui, |ui| {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::MenuBar);
        });
        if !enabled {
            ui.disable();
        }
        let menus = [Menu::File, Menu::Flowsheet, Menu::View];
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
            ui.ctx().accesskit_node_builder(trigger.id, |node| {
                node.set_role(Role::MenuItem);
                node.clear_toggled();
                node.set_has_popup(HasPopup::Menu);
                node.set_expanded(expanded);
                // AccessKit's AT-SPI adapter doesn't map the expanded property.
                #[cfg(target_os = "linux")]
                node.set_description(if expanded { "Expanded" } else { "Collapsed" });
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
    if let Some(index) = open.or(focused) {
        let offset = if consume(Key::ArrowLeft) {
            Some(triggers.len() - 1)
        } else {
            consume(Key::ArrowRight).then_some(1)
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

pub(crate) fn command(ui: &mut Ui, label: &str) -> bool {
    let response = ui.button(label);
    item(ui, &response, Role::MenuItem)
}

pub(crate) fn item(ui: &Ui, response: &Response, role: Role) -> bool {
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
