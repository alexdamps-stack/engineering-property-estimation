//! Cell editor for the Spreadsheet specification.

use eframe::egui::{ComboBox, TextEdit, Ui};
use flowsheet_core::units::simple_logical::{
    CellAddress, MaterialCellProperty, SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{Flowsheet, PortMedium, Stream, StreamId};

pub(in crate::panels) fn form(ui: &mut Ui, spec: &mut SpreadsheetSpec, fs: &Flowsheet) {
    ui.label("Use +, -, *, / and parentheses, or select a solved stream property. References like A1 use cells on this sheet. Stream values use SI.");
    let (material, energy): (Vec<_>, Vec<_>) = fs
        .streams()
        .partition(|stream| fs.stream_medium(stream.id) == Some(PortMedium::Material));

    let mut remove = None;
    for (&address, cell) in &mut spec.cells {
        ui.push_id(address.to_string(), |ui| {
            let label = ui
                .horizontal(|ui| {
                    let label = ui.strong(address.to_string());
                    let mode = match cell {
                        SpreadsheetCell::Formula(_) => 0,
                        SpreadsheetCell::Material { .. } => 1,
                        SpreadsheetCell::Energy { .. } => 2,
                    };
                    let labels = ["Formula", "Material stream", "Energy stream"];
                    ComboBox::from_id_salt("type")
                        .selected_text(labels[mode])
                        .show_ui(ui, |ui| {
                            for (index, label) in labels.into_iter().enumerate() {
                                if ui.selectable_label(mode == index, label).clicked()
                                    && mode != index
                                {
                                    *cell = match index {
                                        0 => SpreadsheetCell::Formula(String::new()),
                                        1 => SpreadsheetCell::Material {
                                            stream: None,
                                            property: MaterialCellProperty::MolarFlow,
                                        },
                                        _ => SpreadsheetCell::Energy { stream: None },
                                    };
                                }
                            }
                        })
                        .response
                        .accessible_name(format!("{address} input type"));
                    if ui.small_button("Remove").clicked() {
                        remove = Some(address);
                    }
                    label
                })
                .inner;
            match cell {
                SpreadsheetCell::Formula(expression) => {
                    ui.add(TextEdit::singleline(expression).hint_text("=2 * (A1 + 3)"))
                        .labelled_by(label.id);
                }
                SpreadsheetCell::Material { stream, property } => {
                    stream_choice(ui, address, stream, &material);
                    ComboBox::from_id_salt("property")
                        .selected_text(property.label())
                        .show_ui(ui, |ui| {
                            for field in MaterialCellProperty::ALL {
                                ui.selectable_value(property, field, field.label());
                            }
                        })
                        .response
                        .accessible_name(format!("{address} material property"));
                }
                SpreadsheetCell::Energy { stream } => {
                    stream_choice(ui, address, stream, &energy);
                    ui.label("Duty (W, positive into the destination)");
                }
            }
        });
    }
    if let Some(address) = remove {
        spec.cells.remove(&address);
    }
    ui.add_space(4.0);
    let mut available = CellAddress::all()
        .filter(|address| !spec.cells.contains_key(address))
        .peekable();
    if available.peek().is_none() {
        ui.label("All 128 cells are in use.");
        return;
    }
    let mut add = None;
    ComboBox::from_id_salt("add_cell")
        .selected_text("Add cell")
        .show_ui(ui, |ui| {
            for address in available {
                if ui.selectable_label(false, address.to_string()).clicked() {
                    add = Some(address);
                }
            }
        })
        .response
        .accessible_name("Add cell");
    if let Some(address) = add {
        spec.cells
            .insert(address, SpreadsheetCell::Formula(String::new()));
    }
}

fn stream_choice(
    ui: &mut Ui,
    address: CellAddress,
    selected: &mut Option<StreamId>,
    streams: &[&Stream],
) {
    let label = |s: &Stream| format!("{} ({})", s.name, s.id);
    let current = match *selected {
        None => "Choose a stream".into(),
        Some(id) => streams
            .iter()
            .find(|s| s.id == id)
            .map_or_else(|| format!("{id} (unavailable)"), |s| label(s)),
    };
    ComboBox::from_id_salt("stream")
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "Choose a stream");
            for s in streams {
                ui.selectable_value(selected, Some(s.id), label(s));
            }
        })
        .response
        .accessible_name(format!("{address} stream"));
}
