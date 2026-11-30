use eframe::egui::{self, Key, Modifiers, PointerButton, Ui};

/// A selection popup with keyboard focus on the current option when opened
/// from the keyboard, and back on the trigger when accepted or cancelled.
pub(crate) fn dropdown<T: Copy + PartialEq>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    selected: T,
    option_label: impl Fn(T) -> &'static str,
    options: impl IntoIterator<Item = (T, Option<String>)>,
) -> Option<T> {
    let label = ui.label(label);
    let mut selected_option = None;
    let mut restore_focus = false;
    let combo = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(option_label(selected))
        .show_ui(ui, |ui| {
            let cancelled = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            let mut choice = None;
            for (value, refusal) in options {
                let is_selected = value == selected;
                let response = ui.add_enabled(
                    refusal.is_none(),
                    egui::Button::selectable(is_selected, option_label(value)),
                );
                if let Some(reason) = refusal {
                    response.on_disabled_hover_text(reason);
                    continue;
                }
                if !cancelled && response.clicked() {
                    choice = Some(value);
                    restore_focus = !response.clicked_by(PointerButton::Primary);
                }
                if is_selected {
                    selected_option = Some(response);
                }
            }
            restore_focus |= cancelled;
            if cancelled || choice.is_some() {
                ui.close();
            }
            choice
        });
    let trigger = combo.response.labelled_by(label.id);
    if restore_focus {
        trigger.request_focus();
        ui.request_repaint();
    } else if trigger.clicked()
        && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space))
        && !trigger.clicked_by(PointerButton::Primary)
        && let Some(option) = selected_option
    {
        // Move focus after laying out the options so the key that opened the
        // popup cannot also activate an option in the same pass.
        option.request_focus();
        ui.request_repaint();
    }
    combo.inner.flatten()
}
