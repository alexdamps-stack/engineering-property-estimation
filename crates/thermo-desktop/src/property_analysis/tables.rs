use eframe::egui::{self, Label, RichText, Sense, Ui, accesskit::Role};
use property_packages::{EquilibriumState, SaturationState};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use super::view::result_status;
use crate::component_display::ComponentDisplay;
use crate::panels::{accessibility_bounds, finish_row, set_cell_role};
use crate::solve::plain_diagnostic;
use crate::symbols::Theme;
use crate::ui_style::calculated_cell_text;
use crate::units::{Quantity, UnitDisplay, format_quantity};

pub(super) fn saturation(
    ui: &mut Ui,
    state: &SaturationState,
    roster: &[String],
    units: UnitDisplay,
    current: bool,
) {
    ui.label(calculated_cell_text(
        ui,
        &format!(
            "Saturation temperature · {}",
            format_quantity(units, Quantity::Temperature, state.temperature_k),
        ),
        !current,
    ));
    for diagnostic in &state.diagnostics {
        ui.label(&diagnostic.message);
    }

    let symbol = units.mole_fraction_symbol();
    let mut phases = vec![
        ("Liquid", &state.liquid_composition),
        ("Vapor", &state.vapor_composition),
    ];
    if let Some(liquid) = &state.second_liquid {
        phases[0].0 = "Light liquid";
        phases.insert(1, ("Heavy liquid", &liquid.composition));
    }
    let mut headers = vec!["Component".into()];
    headers.extend(
        phases
            .iter()
            .map(|(phase, _)| format!("{phase} ({symbol})")),
    );
    let display = |f| units.si_to_display(Quantity::Fraction, f);
    let mut rows: Vec<_> = roster
        .iter()
        .map(|id| vec![ComponentDisplay::new(id).label().into_owned()])
        .collect();
    for (_, fractions) in phases {
        let decimals = units.table_decimals(fractions.iter().copied().map(display));
        for (row, &fraction) in rows.iter_mut().zip(fractions) {
            row.push(units.table_value(display(fraction), decimals));
        }
    }
    table(ui, &headers, &rows, current);
}

pub(super) fn transport(ui: &mut Ui, state: &EquilibriumState, units: UnitDisplay, current: bool) {
    let headers = [
        "Phase".into(),
        format!(
            "Dynamic viscosity ({})",
            units.symbol(Quantity::GasViscosity)
        ),
        "Thermal conductivity (W/(m K))".into(),
        "Surface tension (N/m)".into(),
    ];
    let mut notes = Vec::new();
    let mut rows = Vec::new();
    for phase in &state.phases {
        let name = phase_name(phase.phase);
        let mut row = vec![name.into()];
        match &phase.state.transport {
            Some(Ok(transport)) => {
                for (property, value, conversion) in [
                    (
                        "Dynamic viscosity",
                        &transport.viscosity,
                        Some(Quantity::GasViscosity),
                    ),
                    (
                        "Thermal conductivity",
                        &transport.thermal_conductivity,
                        None,
                    ),
                    ("Surface tension", &transport.surface_tension, None),
                ] {
                    row.push(match value {
                        Ok(number) => units
                            .value(conversion.map_or(*number, |q| units.si_to_display(q, *number))),
                        Err(error) => {
                            notes.push(format!("{name} · {property} · {}", transport_error(error)));
                            "Unavailable".into()
                        }
                    });
                }
                if transport.validity == ValidityStatus::Unassessed {
                    notes.push(format!("{name} · Transport validity is unassessed."));
                }
            }
            result => {
                if let Some(Err(error)) = result {
                    notes.push(format!("{name} · {}", transport_error(error)));
                }
                row.extend((1..headers.len()).map(|_| "Unavailable".into()));
            }
        }
        rows.push(row);
    }
    table(ui, &headers, &rows, current);
    for note in notes {
        ui.label(note);
    }
}

fn transport_error(error: &CalculationError) -> String {
    plain_diagnostic(&error.to_string())
}

pub(super) fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Vapor => "Vapor",
        Phase::Liquid => "Liquid",
        Phase::Supercritical => "Supercritical",
    }
}

fn table(ui: &mut Ui, headers: &[String], rows: &[Vec<String>], current: bool) {
    named_table(
        ui,
        "Property analysis results",
        headers,
        rows,
        current,
        calculated_header,
        |_, _| None,
    );
}

pub(super) fn calculated_header(ui: &Ui, value: &str, stale: bool) -> Label {
    Label::new(calculated_cell_text(ui, value, stale))
}

pub(crate) fn named_table(
    ui: &mut Ui,
    name: &str,
    headers: &[String],
    rows: &[Vec<String>],
    current: bool,
    row_header: impl Fn(&Ui, &str, bool) -> Label,
    cell_hint: impl Fn(usize, usize) -> Option<&'static str>,
) {
    if !current {
        ui.strong("Previous-run table");
    }
    let theme = Theme::for_ui(ui);
    egui::Grid::new(("analysis_results", name))
        .striped(true)
        .max_col_width((ui.available_width() / headers.len() as f32 - 8.0).max(64.0))
        .show(ui, |ui| {
            let header_cells: Vec<_> = headers
                .iter()
                .enumerate()
                .map(|(column, title)| {
                    let cell = ui
                        .add(Label::new(RichText::new(title).strong()).wrap())
                        .accessible_name(title);
                    set_cell_role(&cell, Role::ColumnHeader, 0, column);
                    cell
                })
                .collect();
            let mut ids = vec![finish_row(ui, 0, &header_cells)];
            for (index, row) in rows.iter().enumerate() {
                let cells: Vec<_> = row
                    .iter()
                    .enumerate()
                    .map(|(column, text)| {
                        let label = if column == 0 {
                            row_header(ui, text, !current).sense(Sense::focusable_noninteractive())
                        } else {
                            Label::new(calculated_cell_text(ui, text, !current))
                        };
                        let cell = ui.add(label).accessible_name(text);
                        set_cell_role(
                            &cell,
                            if column == 0 {
                                Role::RowHeader
                            } else {
                                Role::Cell
                            },
                            index + 1,
                            column,
                        );
                        ui.ctx().accesskit_node_builder(cell.id, |node| {
                            node.set_labelled_by(vec![header_cells[column].id.accesskit_id()]);
                            if column == 0 {
                                let values = headers
                                    .iter()
                                    .zip(row)
                                    .enumerate()
                                    .skip(1)
                                    .map(|(col, (header, value))| {
                                        let value = cell_hint(index, col).unwrap_or(value);
                                        format!("{header} {value}.")
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                node.set_description(format!("{}{values}", result_status(current)));
                            } else if let Some(hint) = cell_hint(index, column) {
                                node.set_description(hint);
                            }
                        });
                        if column == 0 {
                            if cell.gained_focus() {
                                cell.scroll_to_me(None);
                            }
                            theme.focus_outline(ui, &cell, -2.0);
                        }
                        if let Some(hint) = cell_hint(index, column) {
                            cell.on_hover_text(hint)
                        } else {
                            cell
                        }
                    })
                    .collect();
                ids.push(finish_row(ui, index + 1, &cells));
            }
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::Table);
                node.set_label(if current {
                    name.to_owned()
                } else {
                    format!("Previous {}", name.to_lowercase())
                });
                node.set_bounds(accessibility_bounds(ui.min_rect()));
                node.set_row_count(ids.len());
                node.set_column_count(headers.len());
                node.set_children(ids);
            });
        });
}
