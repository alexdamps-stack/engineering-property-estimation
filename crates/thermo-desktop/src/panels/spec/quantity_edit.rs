use eframe::egui::{
    Context, DragValue, Id, Key, Modifiers, Response, RichText, TextEdit, Ui,
    accesskit::{Action, ActionData, Live, Role},
    style::ScrollAnimation,
    text::{CCursor, CCursorRange},
    vec2,
};
use engineering_desktop_style::{fields, theme::ValueRole};
use thermo_types::CompositionBasis;

use crate::symbols::Theme;
use crate::ui_style::{NUMBER_WIDTH, right_aligned};
use crate::units::{Quantity, UnitDisplay};

#[derive(Clone, Default)]
struct Draft {
    original: Option<f64>,
    units: UnitDisplay,
    text: String,
    redisplayed: Option<(String, Result<f64, String>)>,
    edited: bool,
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
    composition_basis: Option<CompositionBasis>,
    compact_reading: bool,
    integer: Option<(u16, u16)>,
    bounds: Option<BoundedInput>,
    role: ValueRole,
}

/// Parameter bounds are in SI. The inventory is always in mol.
#[derive(Clone, Copy)]
pub(crate) enum BoundedInput {
    Parameter(Quantity, f64, f64),
    Inventory(f64),
}

impl BoundedInput {
    fn display_bounds(self, units: UnitDisplay) -> (f64, f64) {
        match self {
            Self::Parameter(q, min, max) => {
                (units.si_to_display(q, min), units.si_to_display(q, max))
            }
            Self::Inventory(scale) => (0.0, scale),
        }
    }
}

pub(crate) fn bounded_input(
    ui: &mut Ui,
    label: Id,
    value: &mut f64,
    units: UnitDisplay,
    input: BoundedInput,
) -> Response {
    let field = Field {
        quantity: match input {
            BoundedInput::Parameter(q, ..) => q,
            BoundedInput::Inventory(_) => Quantity::Factor,
        },
        units,
        composition_basis: None,
        compact_reading: false,
        integer: None,
        bounds: Some(input),
        role: ValueRole::Specified,
    };
    let mut numeric = Some(*value);
    let control = field.show_control(ui, &mut numeric, *value, false, NUMBER_WIDTH);
    *value = numeric.expect("bounded value is always present");
    let response = control.response.labelled_by(label);
    if let Some(message) = &control.error {
        let notice = ui.colored_label(Theme::for_ui(ui).error, message);
        ui.ctx()
            .accesskit_node_builder(notice.id, |node| node.set_live(Live::Polite));
    }
    fields::describe(ui, &response, field.role, control.error.as_deref());
    Theme::for_ui(ui).focus_outline(ui, &response, -1.0);
    response
}

fn stacked_units(ui: &Ui) -> bool {
    ui.clip_rect().width() < 210.0 && ui.ctx().content_rect().width() <= 600.0
}

pub(super) fn caption(ui: &mut Ui, label: &str) -> Response {
    if stacked_units(ui) {
        ui.small(label)
    } else {
        ui.label(label)
    }
}

pub(super) fn stage(
    ui: &mut Ui,
    label: Id,
    value: &mut u16,
    min: u16,
    max: u16,
    role: ValueRole,
) -> (Response, Option<String>) {
    let field = Field {
        quantity: Quantity::Factor,
        units: UnitDisplay::default(),
        composition_basis: None,
        compact_reading: false,
        bounds: None,
        integer: Some((min, max)),
        role,
    };
    let mut numeric = Some(f64::from(*value));
    let control = field.show_control(ui, &mut numeric, 0.0, false, ui.spacing().interact_size.x);
    *value = numeric.expect("stage is always present") as u16;
    let response = control.response.labelled_by(label);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    fields::describe(ui, &response, field.role, control.error.as_deref());
    (response, control.error)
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
    let role = if value.is_some() {
        ValueRole::Specified
    } else {
        ValueRole::Plain
    };
    input_role(
        ui,
        label,
        value,
        quantity,
        units,
        placeholder,
        (focus, role),
    )
}

pub(super) fn input_role(
    ui: &mut Ui,
    label: Id,
    value: &mut Option<f64>,
    quantity: Quantity,
    units: UnitDisplay,
    placeholder: f64,
    (focus, role): (bool, ValueRole),
) -> (Response, bool) {
    Field {
        quantity,
        units,
        composition_basis: None,
        compact_reading: false,
        bounds: None,
        integer: None,
        role,
    }
    .show(ui, label, value, placeholder, focus)
}

pub(in crate::panels) fn mole_fraction(
    ui: &mut Ui,
    label: Id,
    si: &mut f64,
    units: UnitDisplay,
    role: ValueRole,
    compact_reading: bool,
) -> Response {
    let mut value = Some(*si);
    let response = Field {
        quantity: Quantity::Fraction,
        units,
        composition_basis: Some(CompositionBasis::Mole),
        compact_reading,
        bounds: None,
        integer: None,
        role,
    }
    .show(ui, label, &mut value, *si, false)
    .0;
    *si = value.unwrap_or(*si);
    response
}

/// Draw the shared composition field and report whether it is missing or invalid.
pub(crate) fn composition_fraction(
    ui: &mut Ui,
    label: Id,
    value: &mut Option<f64>,
    units: UnitDisplay,
    (basis, compact_reading): (CompositionBasis, bool),
    focus: bool,
    show_missing_error: bool,
) -> (Response, bool) {
    let field = Field {
        quantity: Quantity::Fraction,
        units,
        composition_basis: Some(basis),
        compact_reading,
        bounds: None,
        integer: None,
        role: if value.is_some() {
            ValueRole::Specified
        } else {
            ValueRole::Required
        },
    };
    let (response, _, invalid) = field.number_row(ui, label, value, 0.0, focus, show_missing_error);
    (response, invalid)
}

fn committed_focus(id: Id) -> Id {
    id.with("committed quantity focus")
}

pub(crate) fn committed_quantity_focused(ctx: &Context) -> bool {
    ctx.memory(|mem| mem.focused())
        .is_some_and(|id| ctx.data(|data| data.get_temp(committed_focus(id))) == Some(true))
}

fn parse_quantity(
    units: UnitDisplay,
    quantity: Quantity,
    molar: bool,
    text: &str,
) -> Result<f64, String> {
    if molar {
        units.validate_mole_fraction(text)
    } else {
        units.validate_quantity(quantity, text)
    }
}

/// Text cells that validate while typing, including optional study inputs.
#[derive(Default)]
pub(crate) struct QuantityText {
    pub(crate) text: String,
    units: Option<UnitDisplay>,
    parsed: Option<Result<f64, String>>,
}

impl QuantityText {
    pub(crate) fn from_si(value: f64, units: UnitDisplay, quantity: Quantity) -> Self {
        Self {
            text: units.decimal().format(engineering_units::format_edit_value(
                units.si_to_display(quantity, value),
            )),
            units: Some(units),
            parsed: Some(Ok(value)),
        }
    }

    pub(crate) fn redisplay(&mut self, units: UnitDisplay, quantity: Quantity) {
        if self.units != Some(units) {
            if let Some(Ok(value)) = self.parsed {
                *self = Self::from_si(value, units, quantity);
            }
            self.units = Some(units);
        }
    }

    pub(crate) fn parse_edit(&mut self, units: UnitDisplay, quantity: Quantity, molar: bool) {
        self.units = Some(units);
        self.parsed = (!self.text.trim().is_empty())
            .then(|| parse_quantity(units, quantity, molar, &self.text));
    }

    pub(crate) fn si(&self) -> Result<Option<f64>, String> {
        self.parsed.clone().transpose()
    }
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
        let (response, open, _) = self.number_row(ui, label, value, placeholder, focus, false);
        (response, open)
    }

    fn number_row(
        self,
        ui: &mut Ui,
        label: Id,
        value: &mut Option<f64>,
        placeholder: f64,
        focus: bool,
        show_missing_error: bool,
    ) -> (Response, bool, bool) {
        let symbol = if let Some(basis) = self.composition_basis {
            self.units.composition_fraction_symbol(basis)
        } else {
            self.units.symbol(self.quantity)
        };
        let stack = stacked_units(ui);
        ui.vertical(|ui| {
            let reading = |ui: &mut Ui| {
                let width = if stack {
                    (ui.clip_rect().right() - ui.cursor().left() - ui.spacing().button_padding.x)
                        .clamp(16.0, NUMBER_WIDTH)
                } else {
                    NUMBER_WIDTH
                };
                let mut control = right_aligned(ui, width, |ui| {
                    self.show_control(ui, value, placeholder, focus, width)
                });
                control.response = control.response.labelled_by(label);
                let units = |ui: &mut Ui| {
                    let unit = ui.label(RichText::new(symbol).small().weak());
                    if self.role == ValueRole::Default {
                        fields::default_tag(ui);
                    }
                    unit
                };
                let unit = if stack {
                    ui.horizontal(units).inner
                } else {
                    units(ui)
                };
                if let Some(si) = *value {
                    let full = format!("{} {symbol}", self.text(si));
                    unit.on_hover_text(&full);
                    control.response = control.response.on_hover_text(full);
                }
                control
            };
            let row = if stack {
                ui.vertical(reading)
            } else {
                ui.horizontal(reading)
            };
            let control = row.inner;
            let mut field_rect = control.response.rect;
            let error = control.error.or_else(|| {
                (show_missing_error && value.is_none()).then(|| self.parse_value("").unwrap_err())
            });
            let invalid = error.is_some() || value.is_none();
            let description = if let Some(message) = error {
                let notice = ui.colored_label(Theme::for_ui(ui).error, &message);
                field_rect = field_rect.union(notice.rect);
                ui.ctx()
                    .accesskit_node_builder(notice.id, |node| node.set_live(Live::Polite));
                message
            } else if let Some(si) = *value {
                format!("{} {symbol}", self.text(si))
            } else {
                "Press Enter to apply or Escape to cancel.".into()
            };
            if focus || control.response.gained_focus() {
                field_rect = field_rect.union(row.response.rect);
                if let Some(caption) = ui.ctx().read_response(label) {
                    field_rect = field_rect.union(caption.rect);
                }
                ui.scroll_to_rect_animation(field_rect, None, ScrollAnimation::none());
            }
            Theme::for_ui(ui).focus_outline(ui, &control.response, -1.0);
            let role = if value.is_some() && self.role == ValueRole::Required {
                ValueRole::Specified
            } else {
                self.role
            };
            fields::describe(ui, &control.response, role, Some(&description));
            (control.response, control.draft_open, invalid)
        })
        .inner
    }

    fn parse(self, draft: &Draft) -> Result<f64, String> {
        if let Some((min, max)) = self.integer {
            return draft
                .text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .map(f64::from)
                .ok_or_else(|| {
                    if min == max {
                        format!("Enter whole-number stage {min}.")
                    } else {
                        format!("Enter a whole-number stage from {min} to {max}.")
                    }
                });
        }
        if let Some((text, parsed)) = &draft.redisplayed
            && draft.text == *text
        {
            return parsed.clone();
        }
        self.parse_value(&draft.text)
    }

    fn parse_value(self, text: &str) -> Result<f64, String> {
        if let Some(bounds) = self.bounds {
            let (min, max) = bounds.display_bounds(self.units);
            return self.units.validate_bounded(
                self.quantity,
                text,
                min..=max,
                matches!(bounds, BoundedInput::Inventory(_)).then_some("mol"),
            );
        }
        match self.composition_basis {
            Some(CompositionBasis::Mole) => self.units.validate_mole_fraction(text),
            Some(CompositionBasis::Mass) => self.units.validate_mass_fraction(text),
            None => self.units.validate_quantity(self.quantity, text),
        }
    }

    fn text(self, si: f64) -> String {
        self.display_text(self.units.si_to_display(self.quantity, si))
    }

    fn display_text(self, shown: f64) -> String {
        if self.integer.is_some() {
            return shown.to_string();
        }
        self.units
            .decimal()
            .format(engineering_units::format_edit_value(shown))
    }

    fn show_control(
        self,
        ui: &mut Ui,
        value: &mut Option<f64>,
        placeholder: f64,
        focus: bool,
        width: f32,
    ) -> Control {
        let id = ui.next_auto_id();
        let key = id.with(("quantity draft", self.quantity as u8));
        let original = *value;
        let had_focus = ui.memory(|mem| mem.has_focus(id));
        // A committed field keeps keyboard focus, but a new pointer press
        // should be able to start a drag just as on an unfocused reading.
        let starting_drag = had_focus
            && original.is_some()
            && ui.data(|data| data.get_temp(committed_focus(id))) == Some(true)
            && ui
                .ctx()
                .read_response(id)
                .is_some_and(|response| response.is_pointer_button_down_on());
        if starting_drag {
            ui.memory_mut(|mem| mem.surrender_focus(id));
        }
        let focused = had_focus && !starting_drag;
        let existing = ui
            .data_mut(|data| data.remove_temp::<Draft>(key))
            .filter(|draft| !starting_drag && draft.original == original)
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
        let (min, max, speed, step, size) = if let Some((min, max)) = self.integer {
            (
                f64::from(min),
                f64::from(max),
                0.05,
                1.0,
                ui.spacing().interact_size,
            )
        } else {
            let (min, max) = self.bounds.map_or_else(
                || {
                    (
                        self.units.display_min(self.quantity),
                        self.units.display_max(self.quantity),
                    )
                },
                |input| input.display_bounds(self.units),
            );
            let speed = match self.bounds {
                Some(BoundedInput::Inventory(scale)) => scale / 200.0,
                _ => self.units.drag_speed(self.quantity),
            };
            (
                min,
                max,
                speed,
                speed,
                vec2(width, ui.spacing().interact_size.y),
            )
        };
        let setting_value = (self.integer.is_some() || self.bounds.is_some())
            && ui.input(|input| {
                [Action::SetValue, Action::Increment, Action::Decrement]
                    .into_iter()
                    .any(|action| input.num_accesskit_action_requests(id, action) > 0)
            });
        if let Some(si) = original
            && !focused
            && existing.is_none()
            && !setting_value
        {
            // egui provides the bounded drag interaction. Focused edits
            // use our text draft and never reach DragValue's clamping parser.
            let mut shown = self.units.si_to_display(self.quantity, si);
            let drag = DragValue::new(&mut shown)
                .speed(speed)
                .range(min..=max)
                .clamp_existing_to_range(false);
            let response = if let Some(bounds) = self.bounds {
                // Preserve the original compact reading and precision when idle.
                if matches!(bounds, BoundedInput::Inventory(_)) {
                    ui.add(drag)
                } else {
                    ui.add(drag.max_decimals(6))
                }
            } else {
                let drag = drag.min_size(size).custom_formatter(move |shown, _| {
                    if self.compact_reading {
                        self.units.compact_value(shown)
                    } else {
                        self.display_text(shown)
                    }
                });
                fields::field(ui, self.role, |ui| ui.add(drag))
            };
            if response.lost_focus() && ui.input(|input| input.key_pressed(Key::Escape)) {
                response.request_focus();
                ui.request_repaint();
            } else {
                ui.data_mut(|data| data.remove::<bool>(committed_focus(id)));
            }
            if response.changed() {
                if self.integer.is_some() {
                    shown = shown.round();
                }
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
            edited: false,
        });
        let hint =
            if original.is_none() && self.composition_basis.is_none() && placeholder.is_finite() {
                self.text(placeholder)
            } else {
                String::new()
            };
        let mut output = None;
        fields::field(ui, self.role, |ui| {
            let edit = TextEdit::singleline(&mut draft.text)
                .id(id)
                .hint_text(hint)
                .min_size(size)
                .desired_width(size.x)
                .align(ui.layout().align2())
                .font(ui.style().drag_value_text_style.clone())
                .return_key(None);
            let field = fields::required_hint(ui, self.role, edit).show(ui);
            let response = field.response.response.clone();
            output = Some(field);
            response
        });
        let mut field = output.expect("field was rendered");
        draft.edited |= field.response.changed();
        if focus {
            field.response.request_focus();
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
                    (steps != 0.0).then(|| (shown + step * steps).clamp(min, max))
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
        let changed =
            draft.text != initial_text || (self.role == ValueRole::Default && draft.edited);
        let accepting = enter
            || adjustment.is_some()
            || (blurred && (original.is_some() || self.composition_basis.is_some()));
        let dismiss = cancel
            || (enter && (!changed || draft.text.trim().is_empty()))
            || (blurred && (!changed || (original.is_none() && self.composition_basis.is_none())));
        let parsed = changed.then(|| self.parse(&draft));
        let mut control = Control {
            response: field.response.response,
            error: None,
            draft_open: false,
        };
        if self.role == ValueRole::Default {
            control
                .response
                .flags
                .remove(eframe::egui::response::Flags::CHANGED);
        }
        if dismiss {
            if cancel || enter {
                control.response.request_focus();
                ui.data_mut(|data| data.insert_temp(committed_focus(id), true));
                ui.request_repaint();
            }
        } else if accepting && let Some(Ok(si)) = parsed {
            *value = Some(si);
            control.response.mark_changed();
            if enter {
                control.response.request_focus();
                ui.data_mut(|data| data.insert_temp(committed_focus(id), true));
                ui.request_repaint();
            }
        } else {
            control.error = parsed.and_then(Result::err);
            control.draft_open = true;
            ui.data_mut(|data| data.insert_temp(key, draft));
        }
        if (blurred && !cancel) || (changed && control.draft_open) {
            ui.data_mut(|data| data.remove::<bool>(committed_focus(id)));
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
                node.set_numeric_value_step(step);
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
