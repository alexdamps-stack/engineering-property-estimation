//! Editors for the native modes of a User unit.

use std::collections::BTreeSet;

use eframe::egui::{ComboBox, Ui};
use flowsheet_core::Flowsheet;
use flowsheet_core::units::simple_logical::{
    CalculatorSpec, CellAddress, CustomThermal, CustomUnitSpec, SetQuantity, SetTarget,
    SetTargetField, SpreadsheetCell, SpreadsheetSpec, UserUnitSpec,
};

use super::spreadsheet;

pub(in crate::panels) fn form(ui: &mut Ui, spec: &mut UserUnitSpec, fs: &Flowsheet) {
    let modes = ["Choose a mode", "Custom Unit", "Calculator"];
    let current = match spec {
        UserUnitSpec::Unconfigured => 0,
        UserUnitSpec::Custom(_) => 1,
        UserUnitSpec::Calculator(_) => 2,
    };
    let mut selected = current;
    ComboBox::from_id_salt("user_unit_mode")
        .selected_text(modes[current])
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut selected, 1, modes[1]);
            ui.selectable_value(&mut selected, 2, modes[2]);
        })
        .response
        .accessible_name("Operating mode")
        .on_hover_text("Changing modes clears the existing mappings.");
    if selected != current {
        *spec = if selected == 1 {
            UserUnitSpec::Custom(CustomUnitSpec::default())
        } else {
            UserUnitSpec::Calculator(CalculatorSpec::default())
        };
    }
    match spec {
        UserUnitSpec::Unconfigured => {
            ui.label("Choose Custom Unit for a material transformation or Calculator for process specification writes.");
        }
        UserUnitSpec::Custom(custom) => custom_form(ui, custom, fs),
        UserUnitSpec::Calculator(calculator) => calculator_form(ui, calculator, fs),
    }
}

fn custom_form(ui: &mut Ui, spec: &mut CustomUnitSpec, fs: &Flowsheet) {
    ui.label("One material inlet and outlet. Flow and composition carry through. Duty is positive into the unit.");
    ui.strong("Output mappings");
    cell_choice(
        ui,
        "Outlet pressure (Pa absolute)",
        "Use inlet pressure",
        &mut spec.outlet_pressure,
        &spec.sheet,
        SetQuantity::Pressure,
    );
    let methods = ["Adiabatic", "Outlet temperature", "Specified duty"];
    let current = match spec.thermal {
        CustomThermal::Adiabatic => 0,
        CustomThermal::OutletTemperature(_) => 1,
        CustomThermal::Duty(_) => 2,
    };
    let mut selected = current;
    ComboBox::from_id_salt("user_thermal")
        .selected_text(methods[current])
        .show_ui(ui, |ui| {
            for (index, method) in methods.into_iter().enumerate() {
                ui.selectable_value(&mut selected, index, method);
            }
        })
        .response
        .accessible_name("Thermal specification");
    if selected != current {
        spec.thermal = match selected {
            1 => CustomThermal::OutletTemperature(None),
            2 => CustomThermal::Duty(None),
            _ => CustomThermal::Adiabatic,
        };
    }
    match &mut spec.thermal {
        CustomThermal::OutletTemperature(cell) => cell_choice(
            ui,
            "Outlet temperature (K)",
            "Choose a cell",
            cell,
            &spec.sheet,
            SetQuantity::Temperature,
        ),
        CustomThermal::Duty(cell) => cell_choice(
            ui,
            "Duty (W)",
            "Choose a cell",
            cell,
            &spec.sheet,
            SetQuantity::Power,
        ),
        CustomThermal::Adiabatic => {}
    }
    ui.separator();
    ui.strong("Inlet values and formulas");
    spreadsheet::form(ui, &mut spec.sheet, fs, true);
}

fn cell_choice(
    ui: &mut Ui,
    label: &str,
    unset: &str,
    selected: &mut Option<CellAddress>,
    sheet: &SpreadsheetSpec,
    quantity: SetQuantity,
) {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        ComboBox::from_id_salt(label.id)
            .selected_text(selected.map_or_else(|| unset.to_owned(), |cell| cell.to_string()))
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, None, unset);
                for (&cell, input) in &sheet.cells {
                    if input.quantity().is_none_or(|actual| actual == quantity) {
                        ui.selectable_value(selected, Some(cell), cell.to_string());
                    }
                }
            })
            .response
            .labelled_by(label.id);
    });
}

fn calculator_form(ui: &mut Ui, spec: &mut CalculatorSpec, fs: &Flowsheet) {
    ui.label("Calculator runs before the units it writes to. Clear each fixed target value before mapping a cell to it.");
    spreadsheet::form(ui, &mut spec.sheet, fs, false);
    ui.separator();
    ui.strong("Process specification writes");
    let cells: BTreeSet<_> = spec
        .sheet
        .cells
        .iter()
        .filter(|(_, input)| !matches!(input, SpreadsheetCell::Text(_)))
        .map(|(&address, _)| address)
        .chain(spec.outputs.keys().copied())
        .collect();
    for address in cells {
        ui.push_id(("calculator_output", address.to_string()), |ui| {
            let mut target = spec.outputs.get(&address).copied();
            let input = spec.sheet.cells.get(&address);
            let quantity = input.and_then(SpreadsheetCell::quantity);
            let title = |target: SetTarget| {
                let unit = fs
                    .unit(target.unit)
                    .map_or_else(|| target.unit.to_string(), |unit| unit.name.clone());
                format!(
                    "{unit} · {} · {}",
                    target.field.label(),
                    target.field.quantity().label()
                )
            };
            ui.horizontal(|ui| {
                let label = ui.label(format!("{address} output"));
                ComboBox::from_id_salt("target")
                    .selected_text(target.map_or_else(|| "No write".into(), title))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut target, None, "No write");
                        if input.is_none_or(|cell| matches!(cell, SpreadsheetCell::Text(_))) {
                            return;
                        }
                        for unit in fs.units() {
                            for field in SetTargetField::ALL {
                                if quantity.is_none_or(|q| q == field.quantity())
                                    && field.input(&unit.spec) == Some(None)
                                {
                                    let write = SetTarget {
                                        unit: unit.id,
                                        field,
                                    };
                                    ui.selectable_value(&mut target, Some(write), title(write));
                                }
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .accessible_name(format!("Write {address} to process spec"));
            });
            if let Some(target) = target {
                spec.outputs.insert(address, target);
            } else {
                spec.outputs.remove(&address);
            }
        });
    }
}
