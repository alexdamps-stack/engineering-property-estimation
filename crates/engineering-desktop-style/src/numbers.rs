//! Apply localized numeric editing to egui controls.

use std::{cell::Cell, ops::RangeInclusive, rc::Rc};

use egui::{Context, DragValue, Id, Ui, emath::Numeric};
use engineering_units::{DecimalSeparator, Quantity, STANDARD_ATMOSPHERE_PA, UnitOverride};

fn decimal_id() -> Id {
    Id::unique("desktop_decimal_separator")
}

pub fn decimal_for_context(ctx: &Context) -> DecimalSeparator {
    ctx.data(|data| data.get_temp(decimal_id()))
        .unwrap_or_default()
}

pub fn install_decimal(ctx: &Context, decimal: DecimalSeparator) {
    use egui::{emath, style::NumberFormatter};
    let id = decimal_id();
    if ctx.data(|data| data.get_temp(id)) != Some(decimal) {
        ctx.all_styles_mut(|style| {
            style.number_formatter = NumberFormatter::new(move |value, decimals| {
                decimal.format(emath::format_with_decimals_in_range(value, decimals))
            });
        });
        ctx.data_mut(|data| data.insert_temp(id, decimal));
    }
}

pub fn decimal_drag<'a>(ui: &Ui, value: &'a mut impl Numeric) -> DragValue<'a> {
    let decimal = decimal_for_context(ui.ctx());
    DragValue::new(value).custom_parser(move |text| decimal.parse(text))
}

/// Edit a canonical SI value through a localized display unit.
pub fn quantity_drag<'a>(
    ui: &Ui,
    value: &'a mut f64,
    quantity: Quantity,
    unit: UnitOverride,
    compatible_units: &'static [UnitOverride],
    si_range: RangeInclusive<f64>,
) -> DragValue<'a> {
    let decimal = decimal_for_context(ui.ctx());
    let reference = STANDARD_ATMOSPHERE_PA;
    let to_display = move |si| unit.to_display(quantity, si, reference);
    let to_si = move |shown| unit.to_si(quantity, shown, reference);
    let range = to_display(*si_range.start())..=to_display(*si_range.end());

    // Expose the displayed value and range to assistive technology while retaining
    // the directly parsed SI value when a compatible typed unit was supplied.
    let parsed = Rc::new(Cell::new(None::<(f64, f64)>));
    let typed = Rc::clone(&parsed);
    let symbol = unit.symbol(quantity);
    let suffix = if symbol == "–" {
        String::new()
    } else {
        format!(" {symbol}")
    };
    DragValue::from_get_set(move |change| {
        if let Some(shown) = change {
            *value = parsed
                .take()
                .filter(|&(parsed_display, _)| parsed_display == shown)
                .map_or_else(|| to_si(shown), |(_, si)| si);
        }
        to_display(*value)
    })
    .speed(unit.drag_speed(quantity))
    .range(range)
    .clamp_existing_to_range(false)
    .suffix(suffix)
    .custom_formatter(move |shown, _| {
        decimal.format(if shown == 0.0 || (0.001..1e9).contains(&shown.abs()) {
            egui::emath::format_with_decimals_in_range(shown, 0..=8)
        } else {
            format!("{shown:e}")
        })
    })
    .custom_parser(move |text| {
        let si = unit.parse_si(quantity, text, decimal, compatible_units, reference)?;
        let shown = to_display(si);
        if !shown.is_finite() {
            return None;
        }
        typed.set(Some((shown, si)));
        Some(shown)
    })
}
