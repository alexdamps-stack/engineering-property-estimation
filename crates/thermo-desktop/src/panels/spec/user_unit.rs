//! Editors for the native modes of a User unit.

use std::collections::BTreeSet;

use eframe::egui::{self, ComboBox, Id, TextEdit, Ui};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_core::Flowsheet;
use flowsheet_core::units::simple_logical::module_assembly::ModuleTarget;
use flowsheet_core::units::simple_logical::{
    CalculatorSpec, CellAddress, CustomThermal, CustomUnitSpec, EquationModelSpec,
    ModuleAssemblySpec, SetQuantity, SetTarget, SetTargetField, SpreadsheetCell, SpreadsheetSpec,
    UserUnitSpec,
};

use super::spreadsheet;
use crate::panels::inspector::wrapped_note;
use crate::symbols::Theme;
use crate::units::UnitDisplay;

pub(in crate::panels) fn form(
    ui: &mut Ui,
    spec: &mut UserUnitSpec,
    fs: &Flowsheet,
    units: UnitDisplay,
) -> Option<(ModuleTarget, Id)> {
    let modes = [
        ("Choose a mode", ""),
        (
            "Custom unit",
            "Map worksheet cells to outlet pressure, temperature or duty.",
        ),
        (
            "Equation model",
            "Write equations for the outlet conditions and solve for unknowns.",
        ),
        (
            "Calculator",
            "Use a portless worksheet to set other units' inputs.",
        ),
        (
            "Module assembly",
            "Wire modules together in a visual heater model.",
        ),
    ];
    let current = match spec {
        UserUnitSpec::Unconfigured => 0,
        UserUnitSpec::Custom(_) => 1,
        UserUnitSpec::EquationModel(_) => 2,
        UserUnitSpec::Calculator(_) => 3,
        UserUnitSpec::ModuleAssembly(_) => 4,
    };
    let mut selected = current;
    ComboBox::from_id_salt("user_unit_mode")
        .selected_text(modes[current].0)
        .show_ui(ui, |ui| {
            for (index, (label, description)) in modes.into_iter().enumerate().skip(1) {
                let choice = ui.selectable_value(&mut selected, index, label);
                ui.ctx()
                    .accesskit_node_builder(choice.id, |node| node.set_description(description));
                choice.on_hover_text(description);
            }
        })
        .response
        .accessible_name("Operating mode")
        .on_hover_text("Changing modes starts a new configuration.");
    if selected != current {
        *spec = match selected {
            1 => UserUnitSpec::Custom(CustomUnitSpec::default()),
            2 => UserUnitSpec::EquationModel(EquationModelSpec::default()),
            4 => UserUnitSpec::ModuleAssembly(ModuleAssemblySpec::default()),
            _ => UserUnitSpec::Calculator(CalculatorSpec::default()),
        };
    }
    match spec {
        UserUnitSpec::Unconfigured => {
            for (label, description) in modes.into_iter().skip(1) {
                ui.label(format!("{label} · {description}"));
            }
        }
        UserUnitSpec::Custom(custom) => custom_form(ui, custom, fs),
        UserUnitSpec::EquationModel(model) => equation_form(ui, model),
        UserUnitSpec::Calculator(calculator) => calculator_form(ui, calculator, fs),
        UserUnitSpec::ModuleAssembly(assembly) => {
            let locate = crate::model_builder::exposed_form(ui, assembly, units);
            crate::model_builder::assembly_law_summary(ui, assembly);
            return locate;
        }
    }
    None
}

const TEMPERATURE_OFFSET: &str =
    "# Temperature rise in K\nparam delta_T = 30\nlet T_out = T_in + delta_T";

const RADIANT_HEATER: &str = "\
# Steady wall balance with the process film referenced to inlet temperature.
param T_source = 650  # K
param rad = 3e-8      # Emissivity × area × Stefan–Boltzmann constant, W/K^4
param UA = 120        # Process film conductance, W/K
unknown T_wall = 350  # Initial guess, K
unknown Q = 5000      # Initial guess, W
eq Q = rad * (T_source^4 - T_wall^4)
eq Q = UA * (T_wall - T_in)";

fn equation_form(ui: &mut Ui, model: &mut EquationModelSpec) {
    wrapped_note(
        ui,
        "Define outlet pressure, temperature or duty with named expressions. Add unknowns and equations to solve them together.",
    );
    ui.menu_button("Load model example", |ui| {
        for (label, source) in [
            ("Temperature offset", TEMPERATURE_OFFSET),
            ("Radiant heater", RADIANT_HEATER),
        ] {
            if ui.button(label).clicked() {
                model.source = source.into();
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Replace the model text with an editable example.");
    let label = ui.label("Model equations");
    wrapped_note(
        ui,
        egui::RichText::new(
            "Use SI units and decimal points (1.5). p_out is absolute pressure in Pa.",
        )
        .small(),
    );
    let role = if model.source.trim().is_empty() {
        ValueRole::Required
    } else {
        ValueRole::Specified
    };
    fields::field(ui, role, |ui| {
        ui.add(fields::required_hint(
            ui,
            role,
            TextEdit::multiline(&mut model.source)
                .code_editor()
                .desired_rows(9)
                .desired_width(ui.available_width()),
        ))
    })
    .labelled_by(label.id);
    crate::model_builder::source_limits(
        ui,
        model.source.len(),
        EquationModelSpec::MAX_SOURCE_BYTES,
    );
    if !model.source.trim().is_empty()
        && let Err(error) = model.validate()
    {
        ui.colored_label(crate::symbols::Theme::for_ui(ui).error, error);
    }
    ui.collapsing("Equation syntax and units", |ui| {
        wrapped_note(ui, "One statement per line. Use # for comments. Declare names before use.");
        ui.monospace("param delta_T = 30");
        ui.monospace("let T_out = T_in + delta_T");
        ui.monospace("unknown x = 1");
        ui.monospace("eq x^2 = 4");
        wrapped_note(ui, "Operators +, -, *, / and ^. Functions abs, exp, ln and sqrt.");
        wrapped_note(ui, "Inlet values in SI\nT_in (K), p_in (Pa absolute), n_in (mol/s), m_in (kg/s), h_in (J/mol).");
        wrapped_note(ui, "Use p_out (Pa absolute), T_out (K) or Q (W into the unit). Choose at most one thermal output. Omitting both gives an adiabatic outlet.");
    });
}

fn custom_form(ui: &mut Ui, spec: &mut CustomUnitSpec, fs: &Flowsheet) {
    wrapped_note(
        ui,
        "One material inlet and outlet. Flow and composition carry through. Duty is positive into the unit.",
    );
    ui.strong("Output mappings");
    let pressure_cell = cell_choice(
        ui,
        "Outlet pressure (Pa absolute)",
        "Use inlet pressure",
        &mut spec.outlet_pressure,
        &spec.sheet,
        SetQuantity::Pressure,
        false,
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
    let thermal_cell = match &mut spec.thermal {
        CustomThermal::OutletTemperature(cell) => cell_choice(
            ui,
            "Outlet temperature (K)",
            "Choose a cell",
            cell,
            &spec.sheet,
            SetQuantity::Temperature,
            true,
        ),
        CustomThermal::Duty(cell) => cell_choice(
            ui,
            "Duty (W)",
            "Choose a cell",
            cell,
            &spec.sheet,
            SetQuantity::Power,
            true,
        ),
        CustomThermal::Adiabatic => None,
    };
    ui.separator();
    ui.strong("Inlet values and formulas");
    spreadsheet::form(
        ui,
        &mut spec.sheet,
        fs,
        true,
        pressure_cell.or(thermal_cell),
    );
}

fn cell_choice(
    ui: &mut Ui,
    label: &str,
    unset: &str,
    selected: &mut Option<CellAddress>,
    sheet: &SpreadsheetSpec,
    quantity: SetQuantity,
    required: bool,
) -> Option<CellAddress> {
    let invalid = selected.and_then(|address| {
        CustomUnitSpec::validate_output_cell(sheet, address, quantity)
            .err()
            .map(|detail| (address, detail))
    });
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        let value = match (&invalid, *selected) {
            (Some((address, _)), _) => format!("{address} (invalid)"),
            (_, Some(address)) => address.to_string(),
            _ if required => "Required".to_owned(),
            _ => unset.to_owned(),
        };
        let role = match (*selected, required) {
            (Some(_), _) => ValueRole::Specified,
            (None, true) => ValueRole::Required,
            (None, false) => ValueRole::Default,
        };
        let choice = fields::field(ui, role, |ui| {
            ComboBox::from_id_salt(label.id)
                .selected_text(if role == ValueRole::Required && invalid.is_none() {
                    fields::required_text(ui)
                } else {
                    egui::RichText::new(value)
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(selected, None, unset);
                    for &address in sheet.cells.keys() {
                        if CustomUnitSpec::validate_output_cell(sheet, address, quantity).is_ok() {
                            ui.selectable_value(selected, Some(address), address.to_string());
                        }
                    }
                })
                .response
        })
        .labelled_by(label.id);
        if role == ValueRole::Default {
            fields::default_tag(ui);
        }
        if let Some((_, detail)) = &invalid {
            fields::describe(ui, &choice, role, Some(detail));
        }
    });
    let (address, detail) = invalid?;
    if *selected != Some(address) {
        ui.request_repaint();
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(Theme::for_ui(ui).warning, detail);
        let label = if sheet.cells.contains_key(&address) {
            "Go to"
        } else {
            "Add"
        };
        let response = ui.link(format!("{label} {address}"));
        Theme::for_ui(ui).focus_outline(ui, &response, -1.0);
        response.clicked().then_some(address)
    })
    .inner
}

fn calculator_form(ui: &mut Ui, spec: &mut CalculatorSpec, fs: &Flowsheet) {
    wrapped_note(
        ui,
        "Calculator runs before the units it writes to. Clear each fixed target value before mapping a cell to it.",
    );
    spreadsheet::form(ui, &mut spec.sheet, fs, false, None);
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
                            ui.label("Use a formula, number or bound value to write to a process specification.");
                            return;
                        }
                        let mut has_targets = false;
                        for unit in fs.units() {
                            for field in SetTargetField::ALL {
                                let Some(fixed) = field.input(&unit.spec) else {
                                    continue;
                                };
                                has_targets = true;
                                let write = SetTarget { unit: unit.id, field };
                                let reason = match quantity {
                                    Some(q) if q != field.quantity() => Some(format!(
                                        "Incompatible quantity · cell supplies {}", q.label()
                                    )),
                                    _ if fixed.is_some() => Some("Clear the fixed value first".into()),
                                    _ => None,
                                };
                                if let Some(reason) = reason {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new(format!("{} · {reason}", title(write)))
                                            .wrap_mode(egui::TextWrapMode::Wrap),
                                    );
                                } else {
                                    ui.selectable_value(&mut target, Some(write), title(write));
                                }
                            }
                        }
                        if !has_targets {
                            ui.label("This project has no Calculator targets.");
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
