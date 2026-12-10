use egui::{
    Color32, Key, Modifiers, PointerButton, Popup, PopupCloseBehavior, Response, RichText, Sense,
    TextStyle, Ui,
    accesskit::{Action, HasPopup, Role},
};

use crate::{
    fields,
    theme::{Theme, ValueRole},
};

/// Width of a label and its trigger so a wrapping toolbar can move them together.
pub fn inline_width(ui: &Ui, label: &str, value: &str) -> f32 {
    text_width(ui, label, TextStyle::Body) + ui.spacing().item_spacing.x + trigger_width(ui, value)
}

pub fn trigger_width(ui: &Ui, value: &str) -> f32 {
    let spacing = ui.spacing();
    let trigger = text_width(ui, value, TextStyle::Button)
        + spacing.icon_width
        + spacing.icon_spacing
        + 2.0 * spacing.button_padding.x;
    trigger.max(spacing.combo_width)
}

fn text_width(ui: &Ui, text: &str, style: TextStyle) -> f32 {
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.into(), style.resolve(ui.style()), Color32::PLACEHOLDER)
            .size()
            .x
            .ceil()
    })
}

/// A selection popup with keyboard focus on the current option when opened
/// from the keyboard, and back on the trigger when accepted or cancelled.
pub fn dropdown<T: Copy + PartialEq, Label: AsRef<str>>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    selected: T,
    option_label: impl Fn(T) -> Label,
    options: impl IntoIterator<Item = (T, Option<String>)>,
) -> Option<T> {
    dropdown_inner(
        ui,
        id_salt,
        label,
        (true, None),
        selected,
        option_label,
        options,
    )
}

/// A selection whose current value has inspector provenance.
pub fn value_dropdown<T: Copy + PartialEq, Label: AsRef<str>>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    selected: T,
    option_label: impl Fn(T) -> Label,
    options: impl IntoIterator<Item = (T, Option<String>)>,
    role: ValueRole,
) -> Option<T> {
    dropdown_inner(
        ui,
        id_salt,
        label,
        (true, Some(role)),
        selected,
        option_label,
        options,
    )
}

pub fn standalone_dropdown<T: Copy + PartialEq, Label: AsRef<str>>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    selected: T,
    option_label: impl Fn(T) -> Label,
    options: impl IntoIterator<Item = (T, Option<String>)>,
) -> Option<T> {
    dropdown_inner(
        ui,
        id_salt,
        label,
        (false, None),
        selected,
        option_label,
        options,
    )
}

fn dropdown_inner<T: Copy + PartialEq, Label: AsRef<str>>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    (show_label, role): (bool, Option<ValueRole>),
    selected: T,
    option_label: impl Fn(T) -> Label,
    options: impl IntoIterator<Item = (T, Option<String>)>,
) -> Option<T> {
    let label_response = show_label.then(|| ui.label(label));
    let selected_label = option_label(selected);
    let selected_label = selected_label.as_ref();
    let trigger_id = trigger_id(ui, id_salt);
    let popup_id = trigger_id.with("popup");
    let enabled = ui.is_enabled();
    let action_requested = |action| {
        enabled && ui.input(|input| input.has_accesskit_action_request(trigger_id, action))
    };
    let expand = action_requested(Action::Expand);
    let collapse = action_requested(Action::Collapse);
    if expand {
        Popup::open_id(ui.ctx(), popup_id);
    }
    if collapse {
        Popup::close_id(ui.ctx(), popup_id);
    }

    let mut selected_option = None;
    let mut first_option = None;
    let mut restore_focus = collapse;
    let style = ui.style().clone();
    let draw = |ui: &mut Ui| {
        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(match role {
                Some(ValueRole::Required) => crate::semibold(ui, "Required"),
                Some(ValueRole::Specified) => crate::semibold(ui, selected_label),
                Some(ValueRole::Default) => RichText::new(selected_label).italics(),
                _ => RichText::new(selected_label),
            })
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                if role.is_some() {
                    ui.set_style(style);
                }
                let cancelled =
                    ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
                let mut choice = None;
                for (value, refusal) in options {
                    let is_selected = value == selected;
                    let text = option_label(value);
                    let response = option_row(ui, text.as_ref(), is_selected, refusal.as_deref());
                    if refusal.is_none() && !cancelled && response.clicked() {
                        choice = Some(value);
                        restore_focus = !response.clicked_by(PointerButton::Primary);
                    }
                    if is_selected {
                        selected_option = Some(response.clone());
                    }
                    if refusal.is_none() && first_option.is_none() {
                        first_option = Some(response);
                    }
                }
                restore_focus |= cancelled;
                if cancelled || choice.is_some() {
                    ui.close();
                }
                choice
            })
    };
    let (response, inner) = if let Some(role) = role {
        let mut inner = None;
        let response = fields::field(ui, role, |ui| {
            let combo = draw(ui);
            inner = combo.inner;
            combo.response
        });
        if role == ValueRole::Default {
            fields::default_tag(ui);
        }
        (response, inner)
    } else {
        let combo = draw(ui);
        (combo.response, combo.inner)
    };
    let trigger = match label_response {
        Some(label) => response.labelled_by(label.id),
        None => response,
    };
    let expanded = egui::ComboBox::is_open(ui.ctx(), trigger.id);
    if crate::short_workspace(ui) && trigger.gained_focus() {
        trigger.scroll_to_me(None);
    }
    if expanded {
        Theme::for_ui(ui).focus_outline(ui, &trigger, 0.0);
    }
    ui.ctx().accesskit_node_builder(trigger.id, |node| {
        if !show_label {
            node.set_label(label);
        }
        node.set_has_popup(HasPopup::Listbox);
        node.set_expanded(expanded);
        if enabled {
            node.add_action(if expanded {
                Action::Collapse
            } else {
                Action::Expand
            });
        }
        // The Windows Value pattern reads the current text set by ComboBox.
        #[cfg(target_os = "windows")]
        node.set_read_only();
        // AccessKit's AT-SPI adapter exposes a numeric Value interface and
        // omits the expanded state, so expose both through Description there.
        #[cfg(target_os = "linux")]
        node.set_description(format!(
            "{}{selected_label}. {}.",
            role.map_or_else(String::new, |role| format!("{}. ", role.description())),
            if expanded { "Expanded" } else { "Collapsed" }
        ));
    });
    if restore_focus {
        trigger.request_focus();
        ui.request_repaint();
    } else if (expand || (trigger.clicked() && !trigger.clicked_by(PointerButton::Primary)))
        && let Some(option) = selected_option.or(first_option)
    {
        // Move focus after laying out the options so the key that opened the
        // popup cannot also activate an option in the same pass.
        option.request_focus();
        ui.request_repaint();
    }
    inner.flatten()
}

pub fn trigger_id(ui: &Ui, id_salt: &str) -> egui::Id {
    // ComboBox uses the default Popup ID for its persistent button ID.
    ui.make_persistent_id(egui::IdSalt::new(id_salt))
}

pub fn option_row(ui: &mut Ui, label: &str, selected: bool, refusal: Option<&str>) -> Response {
    let button = if refusal.is_some() {
        // Let keyboard navigation reach the reason without making the row actionable.
        egui::Button::selectable(selected, RichText::new(label).weak())
            .sense(Sense::focusable_noninteractive())
    } else {
        egui::Button::selectable(selected, label)
    };
    let response = ui.add(button);
    if refusal.is_some() {
        Theme::for_ui(ui).focus_outline(ui, &response, 0.0);
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(Role::ListBoxOption);
        node.clear_toggled();
        node.set_selected(selected);
        if let Some(reason) = refusal {
            node.set_disabled();
            node.set_description(reason);
        }
    });
    if let Some(reason) = refusal {
        if response.has_focus() {
            response.show_tooltip_ui(|ui| {
                ui.set_max_width(ui.spacing().tooltip_width);
                ui.label(reason);
            });
        } else {
            return response.on_hover_text(reason);
        }
    }
    response
}
