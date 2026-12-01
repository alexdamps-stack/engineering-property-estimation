//! Cell editor for the Spreadsheet specification.

use eframe::egui::{self, ComboBox, DragValue, RichText, TextEdit, Ui};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    CellAddress, MaterialCellProperty, SetQuantity, SetSource, SetSpec, SetTarget, SetTargetField,
    SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{Flowsheet, PortMedium, Stream, StreamId, UnitId, UnitKind, UnitSpec};

use crate::editor::{Editor, Selection};
use crate::panels::numeric_readout;
use crate::symbols::Theme;
use crate::ui_style::section_heading;

pub(in crate::panels) fn panel(ui: &mut Ui, ed: &mut Editor, id: UnitId) {
    let input = |ed: &Editor| {
        SpreadsheetSpec::of(&ed.fs.unit(id).expect("sheet").spec)
            .unwrap()
            .clone()
    };
    let mut spec = input(ed);
    if ui.button("Replace cells from CSV…").clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .pick_file()
    {
        match ed.import_spreadsheet_csv(id, &path) {
            Ok(()) => spec = input(ed),
            Err(error) => ed.status = Some(error),
        }
    }
    let fps = ed.fingerprints();
    let can_export = !spec.uses_streams() || ed.current_spreadsheet_values(id, &fps).is_some();
    if ui
        .add_enabled(can_export, egui::Button::new("Export values to CSV…"))
        .on_disabled_hover_text("Solve to update stream values before exporting.")
        .clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("spreadsheet.csv")
            .save_file()
        && let Err(error) = ed.export_spreadsheet_csv(id, &path)
    {
        ed.status = Some(error);
    }
    let mut export = None;
    ComboBox::from_id_salt("export_via_set")
        .selected_text("Export cell via Set")
        .show_ui(ui, |ui| {
            for (&cell, input) in &spec.cells {
                if let Some(source) = set_source(id, cell, input)
                    && ui
                        .selectable_label(false, format!("Export {cell}"))
                        .clicked()
                {
                    export = Some(source);
                }
            }
        })
        .response
        .accessible_name("Export cell via Set");
    for writer in ed.fs.units() {
        if let Some(SetSource::SpreadsheetCell { sheet, cell, .. }) =
            SetSpec::of(&writer.spec).and_then(|s| s.source)
            && sheet == id
            && ui.link(format!("{cell} → {}", writer.name)).clicked()
        {
            ed.selection = Some(Selection::Unit(writer.id));
        }
    }

    form(ui, &mut spec, &ed.fs, false);
    if let Err(error) = ed.fs.try_set_spec(
        id,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec.clone())),
    ) {
        ed.status = Some(format!("Spreadsheet was not changed: {error}."));
        return;
    }
    if let Some(source) = export {
        let hint = ed.layout.get(&id).copied().unwrap_or_default() + egui::vec2(50.0, 50.0);
        if let Some(writer) = ed.try_add_unit_near(UnitKind::Set, hint) {
            ed.fs.set_spec(
                writer,
                UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
                    source: Some(source),
                    target: None,
                })),
            );
        }
    }
    show_values(ui, ed, id, &spec);
}

pub(super) fn set_source(
    sheet: UnitId,
    cell: CellAddress,
    input: &SpreadsheetCell,
) -> Option<SetSource> {
    let quantity = input.quantity();
    (!matches!(input, SpreadsheetCell::Text(_))
        && quantity.is_none_or(|q| SetQuantity::WRITABLE.contains(&q)))
    .then_some(SetSource::SpreadsheetCell {
        sheet,
        cell,
        quantity,
    })
}

pub(in crate::panels) fn show_values(
    ui: &mut Ui,
    ed: &mut Editor,
    id: UnitId,
    spec: &SpreadsheetSpec,
) {
    section_heading(ui, "Results");
    let fps = ed.fingerprints();
    let current = ed.current_spreadsheet_values(id, &fps);
    let preview = current.is_none().then(|| spec.preview(&ed.fs));
    if spec.cells.is_empty() {
        ui.label("No cells configured.");
        return;
    }
    if preview.is_some() && spec.uses_streams() {
        ui.label("Solve to update stream values.");
    }
    let error_color = Theme::from_visuals(ui.visuals()).error;
    egui::Grid::new(("spreadsheet_results", id))
        .num_columns(2)
        .show(ui, |ui| {
            for (address, cell) in &spec.cells {
                let address_label = address.to_string();
                ui.label(&address_label);
                if let SpreadsheetCell::Text(text) = cell {
                    ui.label(text);
                } else if let Some(result) = current
                    .and_then(|values| values.get(&address_label))
                    .cloned()
                    .or_else(|| {
                        preview
                            .as_ref()?
                            .get(address)
                            .map(|value| value.map_err(|e| e.to_string()))
                    })
                {
                    match result {
                        Ok(value) => numeric_readout(ui, format!("{value:.8e}"), "", false),
                        Err(error) => ui.colored_label(error_color, error),
                    };
                } else {
                    ui.label(RichText::new("No current value").weak());
                }
                ui.end_row();
            }
        });
}

pub(super) fn form(ui: &mut Ui, spec: &mut SpreadsheetSpec, fs: &Flowsheet, local_inlet: bool) {
    ui.label("Use A1-style references and +, -, *, / in formulas. Process values use SI units.");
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
                        SpreadsheetCell::Number(_) => 1,
                        SpreadsheetCell::Text(_) => 2,
                        SpreadsheetCell::Specification(_) => 3,
                        SpreadsheetCell::Material { .. } => 4,
                        SpreadsheetCell::Energy { .. } => 5,
                    };
                    let labels = [
                        "Formula",
                        "Number",
                        "Text",
                        "Process input",
                        if local_inlet {
                            "Inlet value"
                        } else {
                            "Material stream"
                        },
                        "Energy stream",
                    ];
                    ComboBox::from_id_salt("type")
                        .selected_text(labels[mode])
                        .show_ui(ui, |ui| {
                            for (index, label) in labels.into_iter().enumerate() {
                                if local_inlet && !matches!(index, 0 | 1 | 4) {
                                    continue;
                                }
                                if ui.selectable_label(mode == index, label).clicked()
                                    && mode != index
                                {
                                    *cell = match index {
                                        0 => SpreadsheetCell::Formula(String::new()),
                                        1 => SpreadsheetCell::Number(0.0),
                                        2 => SpreadsheetCell::Text(String::new()),
                                        3 => SpreadsheetCell::Specification(None),
                                        4 => SpreadsheetCell::Material {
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
                SpreadsheetCell::Number(value) => {
                    ui.add(DragValue::new(value)).labelled_by(label.id);
                }
                SpreadsheetCell::Text(text) => {
                    ui.add(TextEdit::multiline(text).desired_rows(1))
                        .labelled_by(label.id);
                }
                SpreadsheetCell::Specification(input) => input_choice(ui, address, input, fs),
                SpreadsheetCell::Material { stream, property } => {
                    if !local_inlet {
                        stream_choice(ui, address, stream, &material);
                    }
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

fn input_choice(
    ui: &mut Ui,
    address: CellAddress,
    selected: &mut Option<SetTarget>,
    fs: &Flowsheet,
) {
    let label = |input: SetTarget| {
        let name = fs
            .unit(input.unit)
            .map_or_else(|| input.unit.to_string(), |unit| unit.name.clone());
        format!("{name} · {}", input.field.label())
    };
    ComboBox::from_id_salt("process_input")
        .selected_text(selected.map_or_else(|| "Choose a fixed input".into(), label))
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "Choose a fixed input");
            for unit in fs.units() {
                for field in SetTargetField::ALL {
                    if matches!(field.input(&unit.spec), Some(Some(_))) {
                        let input = SetTarget {
                            unit: unit.id,
                            field,
                        };
                        ui.selectable_value(selected, Some(input), label(input));
                    }
                }
            }
        })
        .response
        .accessible_name(format!("{address} fixed process input"));
    if let Some(input) = selected {
        ui.label(input.field.quantity().label());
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
