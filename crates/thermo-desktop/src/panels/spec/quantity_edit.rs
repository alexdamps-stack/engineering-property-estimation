use eframe::egui::{
    DragValue, Id, Key, Modifiers, Response, RichText, TextEdit, Ui,
    accesskit::{Action, ActionData, Live, Role},
    text::{CCursor, CCursorRange},
    vec2,
};

use crate::symbols::Theme;
use crate::ui_style::{NUMBER_WIDTH, right_aligned};
use crate::units::{Quantity, UnitDisplay};

#[derive(Clone, Default)]
struct Draft {
    original: Option<f64>,
    units: UnitDisplay,
    text: String,
    redisplayed: Option<(String, Result<f64, String>)>,
}

struct Control {
    response: Response,
    error: Option<String>,
    draft_open: bool,
}

#[derive(Clone, Copy)]
struct Field {
    quantity: Quantity,
    units: UnitDisplay,
    molar: bool,
}

pub(super) fn input(
    ui: &mut Ui,
    label: Id,
    value: &mut Option<f64>,
    quantity: Quantity,
    units: UnitDisplay,
    placeholder: f64,
    focus: bool,
) -> (Response, bool) {
    Field {
        quantity,
        units,
        molar: false,
    }
    .show(ui, label, value, placeholder, focus)
}

pub(in crate::panels) fn mole_fraction(
    ui: &mut Ui,
    label: Id,
    si: &mut f64,
    units: UnitDisplay,
) -> Response {
    let mut value = Some(*si);
    let response = Field {
        quantity: Quantity::Fraction,
        units,
        molar: true,
    }
    .show(ui, label, &mut value, *si, false)
    .0;
    *si = value.unwrap_or(*si);
    response
}

impl Field {
    fn show(
        self,
        ui: &mut Ui,
        label: Id,
        value: &mut Option<f64>,
        placeholder: f64,
        focus: bool,
    ) -> (Response, bool) {
        let symbol = if self.molar {
            self.units.mole_fraction_symbol()
        } else {
            self.units.symbol(self.quantity)
        };
        ui.vertical(|ui| {
            let control = ui
                .horizontal(|ui| {
                    let mut control = right_aligned(ui, NUMBER_WIDTH, |ui| {
                        self.show_control(ui, value, placeholder, focus)
                    });
                    control.response = control.response.labelled_by(label);
                    let unit = ui.label(RichText::new(symbol).weak());
                    if let Some(si) = *value {
                        let full = format!("{} {symbol}", self.text(si));
                        unit.on_hover_text(&full);
                        control.response = control.response.on_hover_text(full);
                    }
                    control
                })
                .inner;
            let description = if let Some(message) = control.error {
                let notice = ui.colored_label(Theme::for_ui(ui).error, &message);
                ui.ctx()
                    .accesskit_node_builder(notice.id, |node| node.set_live(Live::Polite));
                message
            } else if let Some(si) = *value {
                format!("{} {symbol}", self.text(si))
            } else {
                "Press Enter to apply or Escape to cancel.".into()
            };
            ui.ctx()
                .accesskit_node_builder(control.response.id, |node| {
                    node.set_description(description)
                });
            (control.response, control.draft_open)
        })
        .inner
    }

    fn parse(self, draft: &Draft) -> Result<f64, String> {
        if let Some((text, parsed)) = &draft.redisplayed
            && draft.text == *text
        {
            return parsed.clone();
        }
        if self.molar {
            self.units.validate_mole_fraction(&draft.text)
        } else {
            self.units.validate_quantity(self.quantity, &draft.text)
        }
    }

    fn text(self, si: f64) -> String {
        let shown = self.units.si_to_display(self.quantity, si);
        self.units.decimal().format(format!("{shown:?}"))
    }

    fn show_control(
        self,
        ui: &mut Ui,
        value: &mut Option<f64>,
        placeholder: f64,
        focus: bool,
    ) -> Control {
        let id = ui.next_auto_id();
        let key = id.with(("quantity draft", self.quantity as u8));
        let original = *value;
        let focused = ui.memory(|mem| mem.has_focus(id));
        let existing = ui
            .data_mut(|data| data.remove_temp::<Draft>(key))
            .filter(|draft| draft.original == original && (self.molar || draft.units == self.units))
            .map(|mut draft| {
                if draft.units != self.units {
                    let parsed = (Self {
                        units: draft.units,
                        ..self
                    })
                    .parse(&draft);
                    if let Ok(si) = parsed {
                        draft.text = self.text(si);
                    }
                    draft.redisplayed = Some((draft.text.clone(), parsed));
                    draft.units = self.units;
                }
                draft
            });
        let min = self.units.display_min(self.quantity);
        let max = self.units.display_max(self.quantity);
        let speed = self.units.drag_speed(self.quantity);
        let size = vec2(NUMBER_WIDTH, ui.spacing().interact_size.y);
        if let Some(si) = original
            && !focused
            && existing.is_none()
        {
            // egui provides the bounded drag interaction. Focused edits
            // use our text draft and never reach DragValue's clamping parser.
            let mut shown = self.units.si_to_display(self.quantity, si);
            let response = ui.add(
                DragValue::new(&mut shown)
                    .min_size(size)
                    .speed(speed)
                    .range(min..=max)
                    .max_decimals(if self.molar { 12 } else { 6 })
                    .clamp_existing_to_range(false),
            );
            if response.changed() {
                let si = self.units.display_to_si(self.quantity, shown);
                if (min..=max).contains(&shown) && si.is_finite() {
                    *value = Some(si);
                }
            }
            return Control {
                response,
                error: None,
                draft_open: false,
            };
        }

        ui.skip_ahead_auto_ids(1);
        let initial_text = original.map_or_else(String::new, |si| self.text(si));
        let new_draft = existing.is_none();
        let mut draft = existing.unwrap_or_else(|| Draft {
            original,
            units: self.units,
            text: initial_text.clone(),
            redisplayed: None,
        });
        let mut field = TextEdit::singleline(&mut draft.text)
            .id(id)
            .hint_text(if original.is_none() {
                self.text(placeholder)
            } else {
                String::new()
            })
            .min_size(size)
            .desired_width(NUMBER_WIDTH)
            .align(ui.layout().align2())
            .font(ui.style().drag_value_text_style.clone())
            .return_key(None)
            .show(ui);
        if focus {
            field.response.request_focus();
        }
        if focus || field.response.gained_focus() {
            field.response.scroll_to_me(None);
        }
        if new_draft && focused && !field.response.changed() {
            field.state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(draft.text.chars().count()),
            )));
            field.state.store(ui.ctx(), id);
        }
        let adjustment = ui.input_mut(|input| {
            let keyboard_step = if focused {
                input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as f64
                    - input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as f64
            } else {
                0.0
            };
            let steps = keyboard_step
                + input.num_accesskit_action_requests(id, Action::Increment) as f64
                - input.num_accesskit_action_requests(id, Action::Decrement) as f64;
            input
                .accesskit_action_requests(id, Action::SetValue)
                .find_map(|request| match request.data {
                    Some(ActionData::NumericValue(value)) => Some(value),
                    _ => None,
                })
                .or_else(|| {
                    let shown = self.units.si_to_display(self.quantity, original?);
                    (steps != 0.0).then(|| (shown + speed * steps).clamp(min, max))
                })
        });
        if let Some(shown) = adjustment {
            draft.text = self.units.decimal().format(shown.to_string());
            draft.redisplayed = None;
        }
        let blurred = field.response.lost_focus();
        let (enter, cancel) = ui.input(|input| {
            (
                focused && input.key_pressed(Key::Enter),
                (focused || blurred) && input.key_pressed(Key::Escape),
            )
        });
        let changed = draft.text != initial_text;
        let accepting = enter || adjustment.is_some() || (blurred && original.is_some());
        let dismiss = cancel
            || (enter && (!changed || draft.text.trim().is_empty()))
            || (blurred && (original.is_none() || !changed));
        let parsed = changed.then(|| self.parse(&draft));
        let mut control = Control {
            response: field.response.response,
            error: None,
            draft_open: false,
        };
        if dismiss {
            control.response.surrender_focus();
        } else if accepting && let Some(Ok(si)) = parsed {
            *value = Some(si);
            if original.is_none() || adjustment.is_none() {
                control.response.surrender_focus();
            }
        } else {
            control.error = parsed.and_then(Result::err);
            control.draft_open = true;
            ui.data_mut(|data| data.insert_temp(key, draft));
        }
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(Role::SpinButton);
            if min.is_finite() {
                node.set_min_numeric_value(min);
            }
            if max.is_finite() {
                node.set_max_numeric_value(max);
            }
            node.add_action(Action::SetValue);
            if let Some(si) = *value {
                let shown = self.units.si_to_display(self.quantity, si);
                node.set_numeric_value(shown);
                node.set_numeric_value_step(speed);
                if shown < max {
                    node.add_action(Action::Increment);
                }
                if shown > min {
                    node.add_action(Action::Decrement);
                }
            }
        });
        control
    }
}
