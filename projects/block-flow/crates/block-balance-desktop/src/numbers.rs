use block_balance::ProjectUnits;
use eframe::egui::{Id, Ui};
use engineering_desktop_style::numbers::{decimal_for_context, quantity_drag};
use engineering_units::{DecimalSeparator, Quantity, UnitOverride};

pub fn install_project_units(ui: &Ui, units: &ProjectUnits) {
    ui.data_mut(|data| data.insert_temp(Id::unique("block_flow_units"), units.clone()));
}

pub fn project_units(ui: &Ui) -> ProjectUnits {
    ui.data(|data| data.get_temp(Id::unique("block_flow_units")))
        .unwrap_or_default()
}

pub fn decimal(ui: &Ui) -> DecimalSeparator {
    decimal_for_context(ui.ctx())
}

pub fn quantity_field(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    quantity: Quantity,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    let unit = project_units(ui).unit(quantity);
    field_with_unit(ui, label, value, quantity, unit, range)
}

pub fn field_with_unit(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    quantity: Quantity,
    unit: UnitOverride,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        let widget = quantity_drag(
            ui,
            value,
            quantity,
            unit,
            ProjectUnits::choices(quantity),
            range,
        );
        let field = ui.add(widget).labelled_by(label.id);
        field.changed()
    })
    .inner
}
