//! Cell editor for the Spreadsheet specification.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Button, ComboBox, EventFilter, Key, Modifiers, Popup, Response, RichText, Sense,
    TextEdit, Ui, UiBuilder, accesskit::Role, style::ScrollAnimation, vec2,
};
use engineering_desktop_style::{fields, semibold, theme::ValueRole, value_text};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    CellAddress, MAX_EXPRESSION_NESTING, MAX_FORMULA_BYTES, MaterialCellProperty,
    SPREADSHEET_COLUMNS, SPREADSHEET_ROWS, SetQuantity, SetSource, SetSpec, SetTarget,
    SetTargetField, SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{Flowsheet, PortMedium, Stream, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{SpreadsheetCsvDialect, SpreadsheetCsvSource};

use crate::app::commands::{CommandId, WorksheetAction};
use crate::dialog_focus;
use crate::editor::{Editor, FeedbackAction, Selection, edit_field};
use crate::panels::numeric_readout;
use crate::panels::stream_table::{finish_row, set_cell_role};
use crate::symbols::Theme;
use crate::ui_style::section_heading;
use crate::units::UnitDisplay;

fn window_id(id: UnitId) -> egui::Id {
    egui::Id::unique(("worksheet_window", id))
}

#[derive(Clone)]
struct CsvDialog {
    format: SpreadsheetCsvDialect,
    import: Option<CsvImport>,
    focus: dialog_focus::DialogFocus,
}

#[derive(Clone)]
struct CsvImport {
    path: PathBuf,
    comma: Result<SpreadsheetSpec, String>,
    semicolon: Result<SpreadsheetSpec, String>,
}

fn csv_dialog_id(ed: &Editor, id: UnitId) -> egui::Id {
    window_id(id).with(("csv", ed.project_generation))
}

fn open_csv_dialog(ed: &Editor, ctx: &egui::Context, id: UnitId, import: Option<CsvImport>) {
    let format = if ed.display().decimal().csv_separator() == ';' {
        SpreadsheetCsvDialect::SemicolonComma
    } else {
        SpreadsheetCsvDialect::CommaDot
    };
    let focus = dialog_focus::DialogFocus::new(ctx.memory(|memory| memory.focused()));
    ctx.data_mut(|data| {
        data.insert_temp(
            csv_dialog_id(ed, id),
            Some(CsvDialog {
                format,
                import,
                focus,
            }),
        )
    });
    ctx.request_repaint();
}

pub(crate) fn preview_csv(
    ed: &mut Editor,
    ctx: &egui::Context,
    id: UnitId,
    path: &Path,
) -> Result<(), String> {
    if let Some(reason) = worksheet_reason(ed, id, WorksheetAction::Import) {
        return Err(reason);
    }
    let source =
        SpreadsheetCsvSource::read(path).map_err(|error| format!("CSV import failed. {error}"))?;
    let import = CsvImport {
        path: path.to_path_buf(),
        comma: source.parse(SpreadsheetCsvDialect::CommaDot),
        semicolon: source.parse(SpreadsheetCsvDialect::SemicolonComma),
    };
    open_csv_dialog(ed, ctx, id, Some(import));
    Ok(())
}

fn show_csv_dialog(ui: &Ui, ed: &mut Editor, id: UnitId) {
    let ctx = ui.ctx();
    let dialog_id = csv_dialog_id(ed, id);
    let Some(mut pending) = ctx
        .data_mut(|data| data.remove_temp::<Option<CsvDialog>>(dialog_id))
        .flatten()
    else {
        return;
    };
    let title = if pending.import.is_some() {
        "Preview worksheet CSV"
    } else {
        "Export worksheet CSV"
    };
    let mut confirmed = false;
    let dialog = dialog_focus::modal(ctx, dialog_id, title, |ui| {
        ui.set_width(ctx.content_rect().width().min(440.0));
        ui.heading(title);
        ui.label("CSV format");
        let first = ui.radio_value(
            &mut pending.format,
            SpreadsheetCsvDialect::CommaDot,
            SpreadsheetCsvDialect::CommaDot.label(),
        );
        let second = ui.radio_value(
            &mut pending.format,
            SpreadsheetCsvDialect::SemicolonComma,
            SpreadsheetCsvDialect::SemicolonComma.label(),
        );
        let theme = Theme::for_ui(ui);
        for response in [&first, &second] {
            theme.focus_outline(ui, response, -2.0);
        }
        let mut valid = true;
        if let Some(import) = &pending.import {
            ui.label(
                import
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
            );
            match import.spec(pending.format) {
                Ok(spec) => {
                    let unit = ed.fs.unit(id).expect("worksheet");
                    let count = spec.cells.len();
                    let noun = if count == 1 { "cell" } else { "cells" };
                    ui.label(format!(
                        "Replace all cells in {} with {count} imported {noun}?",
                        unit.name
                    ));
                    csv_preview(ui, spec, pending.format);
                }
                Err(error) => {
                    valid = false;
                    ui.colored_label(theme.error, error);
                }
            }
        }
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            pending.focus.initial(ui, &cancel);
            let label = if pending.import.is_some() {
                "Replace cells"
            } else {
                "Choose save location…"
            };
            let apply = ui.add_enabled(valid, Button::new(label));
            for response in [&cancel, &apply] {
                theme.focus_outline(ui, response, -2.0);
            }
            dialog_focus::tab_edges(ui, &first, if valid { &apply } else { &cancel });
            confirmed = apply.clicked();
            cancel.clicked()
        })
        .inner
    });
    if confirmed {
        if let Some(import) = pending.import.take() {
            let spec = match pending.format {
                SpreadsheetCsvDialect::CommaDot => import.comma,
                SpreadsheetCsvDialect::SemicolonComma => import.semicolon,
            };
            let result = spec.and_then(|spec| ed.replace_spreadsheet_csv(id, &import.path, spec));
            if let Err(error) = result {
                ed.report_action(FeedbackAction::ImportSpreadsheet, Err(error));
            }
        } else if let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("spreadsheet.csv")
            .save_file()
        {
            let _ = ed.export_spreadsheet_csv_with_format(id, &path, pending.format);
        }
    }
    if confirmed || dialog.inner || dialog.should_close() {
        dialog_focus::restore(ctx, pending.focus.opener());
    } else {
        ctx.data_mut(|data| data.insert_temp(dialog_id, Some(pending)));
    }
}

impl CsvImport {
    fn spec(&self, format: SpreadsheetCsvDialect) -> &Result<SpreadsheetSpec, String> {
        match format {
            SpreadsheetCsvDialect::CommaDot => &self.comma,
            SpreadsheetCsvDialect::SemicolonComma => &self.semicolon,
        }
    }
}

fn csv_preview(ui: &mut Ui, spec: &SpreadsheetSpec, format: SpreadsheetCsvDialect) {
    egui::ScrollArea::vertical()
        .max_height((ui.ctx().content_rect().height() * 0.3).max(56.0))
        .show(ui, |ui| {
            egui::Grid::new("csv_preview")
                .max_col_width((ui.available_width() - 112.0).max(64.0))
                .striped(true)
                .show(ui, |ui| {
                    for (address, cell) in &spec.cells {
                        ui.strong(address.to_string());
                        match cell {
                            SpreadsheetCell::Number(value) => {
                                ui.label("Number");
                                let text = value.to_string();
                                ui.label(match format {
                                    SpreadsheetCsvDialect::CommaDot => text,
                                    SpreadsheetCsvDialect::SemicolonComma => text.replace('.', ","),
                                });
                            }
                            SpreadsheetCell::Text(text) => {
                                ui.label("Text");
                                ui.add(egui::Label::new(text).wrap());
                            }
                            _ => unreachable!("CSV only imports literals"),
                        }
                        ui.end_row();
                    }
                });
        });
}

pub(crate) fn command_reason(ed: &mut Editor, action: WorksheetAction) -> Option<String> {
    match ed.selection.filter(|_| ed.selection_count() == 1) {
        Some(Selection::Unit(id)) => worksheet_reason(ed, id, action),
        _ => Some("Select a single Spreadsheet unit first.".into()),
    }
}

fn worksheet_reason(ed: &mut Editor, id: UnitId, action: WorksheetAction) -> Option<String> {
    let Some(spec) = ed
        .fs
        .unit(id)
        .and_then(|unit| SpreadsheetSpec::of(&unit.spec))
    else {
        return Some("Select a single Spreadsheet unit first.".into());
    };
    match action {
        WorksheetAction::Export if spec.uses_streams() => {
            let fps = ed.fingerprints();
            ed.current_spreadsheet_values(id, &fps)
                .is_none()
                .then(|| "Solve to update stream values before exporting.".into())
        }
        WorksheetAction::Set
            if !spec
                .cells
                .iter()
                .any(|(&cell, input)| set_source(id, cell, input).is_some()) =>
        {
            Some("Add a numeric cell that can be exported via Set.".into())
        }
        _ => None,
    }
}

pub(crate) fn execute_command(
    ed: &mut Editor,
    ctx: &egui::Context,
    id: UnitId,
    action: WorksheetAction,
) {
    if worksheet_reason(ed, id, action).is_some() {
        return;
    }
    match action {
        WorksheetAction::Open => {
            ctx.data_mut(|data| {
                if !data.get_temp::<bool>(window_id(id)).unwrap_or(false) {
                    data.insert_temp(window_id(id), true);
                    data.insert_temp(window_id(id).with("entering"), true);
                }
            });
        }
        WorksheetAction::Import => {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("CSV", &["csv"])
                .pick_file()
                && let Err(error) = ed.preview_spreadsheet_csv(ctx, id, &path)
            {
                ed.status = Some(error);
            }
        }
        WorksheetAction::Export => {
            open_csv_dialog(ed, ctx, id, None);
        }
        WorksheetAction::Set => {
            ctx.data_mut(|data| data.insert_temp(window_id(id).with("set"), true));
        }
    }
    ctx.request_repaint();
}

pub(in crate::panels) fn panel(ui: &mut Ui, ed: &mut Editor, id: UnitId) {
    let window_id = window_id(id);
    let mut expanded = ui.data_mut(|data| data.get_temp::<bool>(window_id).unwrap_or(false));
    let entering_id = window_id.with("entering");
    let mut entering = ui.data(|data| data.get_temp::<bool>(entering_id).unwrap_or(false));
    let was_expanded = expanded;
    let tag = ed.fs.unit(id).expect("sheet").name.clone();
    let opener = ui.button(if expanded {
        "Close worksheet window"
    } else {
        WorksheetAction::Open.label()
    });
    if opener.clicked() {
        if expanded {
            expanded = false;
        } else {
            execute_command(ed, ui.ctx(), id, WorksheetAction::Open);
            expanded = true;
            entering = true;
        }
    }
    if expanded {
        let view = ui.ctx().content_rect();
        let size = vec2(1300.0, 625.0).min(view.size() - vec2(32.0, 32.0));
        let mut back = false;
        let popup_was_open = egui::Popup::is_any_open(ui.ctx());
        let window = egui::Window::new(&tag)
            .id(window_id)
            .open(&mut expanded)
            .default_size(size)
            .default_pos(view.center() - size / 2.0)
            .collapsible(false)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                let back_button = ui.button("Back to flowsheet");
                dialog_focus::initial(ui, &back_button, &mut entering);
                back = back_button.clicked();
                worksheet_panel(ui, ed, id, true);
            });
        if let Some(window) = window {
            dialog_focus::name_window(ui.ctx(), window.response.id, &format!("Worksheet {tag}"));
            if back
                || dialog_focus::window_escape(ui.ctx(), window.response.layer_id, popup_was_open)
            {
                expanded = false;
            }
        }
    } else {
        worksheet_panel(ui, ed, id, false);
    }
    if was_expanded && !expanded {
        dialog_focus::restore(ui.ctx(), Some(opener.id));
    }
    ui.data_mut(|data| {
        data.insert_temp(window_id, expanded);
        data.insert_temp(entering_id, entering);
    });
    show_csv_dialog(ui, ed, id);
}

fn worksheet_panel(ui: &mut Ui, ed: &mut Editor, id: UnitId, expanded: bool) {
    let input = |ed: &Editor| {
        SpreadsheetSpec::of(&ed.fs.unit(id).expect("sheet").spec)
            .unwrap()
            .clone()
    };
    let mut export = None;
    ui.horizontal_wrapped(|ui| {
        for (action, help) in [
            (
                WorksheetAction::Import,
                "Choose a CSV format and preview the cells before replacing them.",
            ),
            (
                WorksheetAction::Export,
                "Choose a CSV format for the full-precision values.",
            ),
        ] {
            let command = CommandId::Worksheet(action).command();
            let reason = worksheet_reason(ed, id, action);
            if command
                .button(ui, command.label, reason.as_deref())
                .on_hover_text(help)
                .clicked()
            {
                execute_command(ed, ui.ctx(), id, action);
            }
        }
        let action = WorksheetAction::Set;
        let reason = worksheet_reason(ed, id, action);
        let open_request = window_id(id).with("set");
        let mut focus_first = !ui.is_sizing_pass()
            && ui
                .data_mut(|data| data.remove_temp::<bool>(open_request))
                .unwrap_or(false)
            && reason.is_none();
        let trigger = ui
            .add_enabled_ui(reason.is_none(), |ui| {
                let salt = "export_via_set";
                let trigger_id = crate::dropdown::trigger_id(ui, salt);
                if focus_first {
                    egui::Popup::open_id(ui.ctx(), trigger_id.with("popup"));
                }
                ComboBox::from_id_salt(salt)
                    .selected_text(action.label())
                    .show_ui(ui, |ui| {
                        if ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        }) {
                            focus_first = false;
                            ui.close();
                            ui.memory_mut(|mem| mem.request_focus(trigger_id));
                            return;
                        }
                        for (&cell, input) in &input(ed).cells {
                            if let Some(source) = set_source(id, cell, input) {
                                let option = ui.selectable_label(false, format!("Export {cell}"));
                                dialog_focus::initial(ui, &option, &mut focus_first);
                                if option.clicked() {
                                    export = Some(source);
                                }
                            }
                        }
                    })
                    .response
                    .accessible_name(action.label())
            })
            .inner;
        if focus_first {
            ui.data_mut(|data| data.insert_temp(open_request, true));
        }
        if let Some(reason) = reason {
            ui.ctx()
                .accesskit_node_builder(trigger.id, |node| node.set_description(&reason));
            trigger.on_disabled_hover_text(reason);
        }
    });
    let mut spec = input(ed);
    let mut selected_link = None;
    for writer in ed.fs.units() {
        if let Some(SetSource::SpreadsheetCell { sheet, cell, .. }) =
            SetSpec::of(&writer.spec).and_then(|s| s.source)
            && sheet == id
            && ui.link(format!("{cell} → {}", writer.name)).clicked()
        {
            selected_link = Some(Selection::Unit(writer.id));
        }
    }
    if let Some(item) = selected_link {
        ed.select(Some(item));
    }

    edit_worksheet(ui, &mut spec, ed, id, expanded);
    if spec != input(ed) {
        if let Err(error) = ed.set_spec(
            id,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec)),
            edit_field(ui.ctx()),
        ) {
            ed.status = Some(format!("Spreadsheet was not changed: {error}."));
            return;
        }
        ui.ctx().request_repaint();
    }
    if let Some(source) = export {
        let hint = ed.layout.get(&id).copied().unwrap_or_default() + egui::vec2(50.0, 50.0);
        ed.add_configured_unit_near(
            UnitKind::Set,
            hint,
            Some(UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
                source: Some(source),
                target: None,
            }))),
        );
    }
}

fn edit_worksheet(
    ui: &mut Ui,
    spec: &mut SpreadsheetSpec,
    ed: &mut Editor,
    id: UnitId,
    expanded: bool,
) {
    worksheet_legend(ui);
    let selection_id = egui::Id::unique(("worksheet_selection", ed.project_generation, id));
    let active = ui
        .data_mut(|data| data.get_temp::<CellAddress>(selection_id))
        .unwrap_or_else(|| CellAddress::at(0, 0).unwrap());
    let fps = ed.fingerprints();
    let current = ed.current_spreadsheet_values(id, &fps);
    let preview = current.is_none().then(|| spec.preview(&ed.fs));
    let value = |address: CellAddress| {
        current
            .and_then(|values| values.get(&address.to_string()))
            .cloned()
            .or_else(|| {
                preview
                    .as_ref()?
                    .get(&address)
                    .map(|result| result.map_err(|error| error.to_string()))
            })
    };
    if current.is_none() && spec.uses_streams() {
        ui.label("Solve to update stream values.");
    }

    let existing = spec.cells.get(&active);
    let empty = SpreadsheetCell::Formula(String::new());
    let mut draft = existing.cloned().unwrap_or_else(|| empty.clone());
    let mut remove = false;
    let enter_id = ui.make_persistent_id((selection_id, "enter_editor"));
    let enter_editor = !ui.is_sizing_pass()
        && ui.data_mut(|data| data.remove_temp::<bool>(enter_id).unwrap_or(false));
    let popup_was_open = Popup::is_any_open(ui.ctx());
    let previous_focus = dialog_focus::previous_focus(ui.ctx());
    let mut return_to_grid = false;
    ui.push_id(("worksheet_editor", active.to_string()), |ui| {
        let (label, kind, clear) = ui
            .horizontal_wrapped(|ui| {
                let label = ui.strong(active.to_string());
                let kind = cell_type(ui, active, &mut draft, false);
                let clear = ui.add_enabled(existing.is_some(), Button::new("Clear cell"));
                (label, kind, clear)
            })
            .inner;
        remove = clear.clicked();
        let fields = if remove {
            Vec::new()
        } else {
            cell_input(ui, active, &mut draft, &ed.fs, false, label.id)
        };
        if enter_editor {
            let field = fields.first().unwrap_or(&kind);
            field.request_focus();
            field.scroll_to_me_animation(None, ScrollAnimation::none());
        }
        if !popup_was_open
            && fields
                .iter()
                .chain([&kind, &clear])
                .any(|field| field.has_focus() || previous_focus == Some(field.id))
        {
            return_to_grid = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        }
    });
    if matches!(draft, SpreadsheetCell::Formula(_)) {
        ui.small("Formulas use SI units and decimal points (1.5). Typed decimal commas convert to points.");
    }
    if let Some(result) = value(active) {
        match result {
            Ok(value) => {
                ui.small(format!("{} = {}", active, ed.display().table_scalar(value)));
            }
            Err(error) => {
                ui.colored_label(Theme::for_ui(ui).error, error);
            }
        }
    } else {
        ui.small("Select a cell to edit its formula or binding.");
    }

    // The editor can add or remove rows when the active address changes.
    // Give the grid a stable scope so those changes do not reset cell focus.
    let grid_id = ui.make_persistent_id((selection_id, "cells"));
    let (next, edit) = ui
        .scope_builder(UiBuilder::new().scope_id(grid_id), |ui| {
            worksheet_grid(
                ui,
                spec,
                active,
                value,
                expanded,
                ed.display(),
                return_to_grid,
            )
        })
        .inner;
    if next != active {
        ui.data_mut(|data| data.insert_temp(selection_id, next));
        ui.ctx().request_repaint();
    }
    if edit {
        ui.data_mut(|data| data.insert_temp(enter_id, true));
        ui.ctx().request_repaint();
    }
    if remove {
        spec.cells.remove(&active);
    } else if draft != *existing.unwrap_or(&empty) {
        spec.cells.insert(active, draft);
    }
}

#[derive(Clone, Copy)]
enum CellStyle {
    Text,
    Number,
    Formula,
    Linked,
}

impl CellStyle {
    fn of(cell: &SpreadsheetCell) -> Self {
        match cell {
            SpreadsheetCell::Text(_) => Self::Text,
            SpreadsheetCell::Number(_) => Self::Number,
            SpreadsheetCell::Formula(_) => Self::Formula,
            SpreadsheetCell::Specification(_)
            | SpreadsheetCell::Material { .. }
            | SpreadsheetCell::Energy { .. } => Self::Linked,
        }
    }

    fn text(self, value: &str, theme: &Theme) -> RichText {
        match self {
            Self::Text => RichText::new(value),
            Self::Number => RichText::new(value).monospace().color(theme.numeric_ink),
            Self::Formula => RichText::new(format!("fx {value}"))
                .monospace()
                .strong()
                .color(theme.method_ink),
            Self::Linked => RichText::new(format!("link {value}"))
                .monospace()
                .color(theme.operating_ink),
        }
    }
}

fn worksheet_legend(ui: &mut Ui) {
    let theme = Theme::for_ui(ui);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
        |ui| {
            for (style, example) in [
                (CellStyle::Linked, "Bound value"),
                (CellStyle::Formula, "Formula"),
                (CellStyle::Number, "123 Number"),
                (CellStyle::Text, "Aa Text"),
            ] {
                ui.label(style.text(example, &theme).small());
            }
            ui.label(RichText::new("Legend").small().strong());
        },
    );
}

fn worksheet_grid(
    ui: &mut Ui,
    spec: &SpreadsheetSpec,
    active: CellAddress,
    value: impl Fn(CellAddress) -> Option<Result<f64, String>>,
    expanded: bool,
    units: UnitDisplay,
    return_focus: bool,
) -> (CellAddress, bool) {
    const ROW_HEADER: f32 = 30.0;
    const CELL_HEIGHT: f32 = 25.0;
    let width = ((ui.available_width() - ROW_HEADER - 16.0) / SPREADSHEET_COLUMNS as f32)
        .clamp(120.0, 180.0);
    let theme = Theme::for_ui(ui);
    let border = egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
    let header = ui.visuals().faint_bg_color;
    let background = ui.visuals().extreme_bg_color;
    let selection = ui.visuals().selection;
    let height = if expanded { 435.0 } else { 312.0 };
    let scroll = egui::ScrollArea::both()
        .id_salt("worksheet_grid_scroll")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let header_cell = |ui: &mut Ui, width, text: String| {
                ui.add(
                    Button::new(semibold(ui, text))
                        .min_size(vec2(width, CELL_HEIGHT))
                        .sense(egui::Sense::hover())
                        .corner_radius(0)
                        .fill(header)
                        .stroke(border),
                )
            };
            egui::Grid::new("worksheet_grid")
                .num_columns(SPREADSHEET_COLUMNS + 1)
                .min_col_width(0.0)
                .max_col_width(width)
                .spacing(vec2(0.0, 0.0))
                .show(ui, |ui| {
                    let grid_id = ui.unique_id();
                    ui.ctx().accesskit_node_builder(grid_id, |node| {
                        node.set_role(Role::Grid);
                        node.set_label("Worksheet cells");
                        node.set_description(
                            "Use arrow keys to select a cell. Press Enter to edit it. Press Escape in the editor to return to the grid.",
                        );
                        node.set_row_count(SPREADSHEET_ROWS + 1);
                        node.set_column_count(SPREADSHEET_COLUMNS + 1);
                    });
                    ui.allocate_space(vec2(ROW_HEADER, CELL_HEIGHT));
                    let headings = (0..SPREADSHEET_COLUMNS)
                        .map(|column| {
                            let letter = char::from(b'A' + column as u8);
                            let cell = header_cell(ui, width, letter.to_string());
                            set_cell_role(&cell, Role::ColumnHeader, 0, column + 1);
                            cell
                        })
                        .collect::<Vec<_>>();
                    let mut rows = vec![finish_row(ui, 0, &headings)];
                    let mut cells = Vec::with_capacity(SPREADSHEET_ROWS);
                    for row in 0..SPREADSHEET_ROWS {
                        let heading = header_cell(ui, ROW_HEADER, (row + 1).to_string());
                        set_cell_role(&heading, Role::RowHeader, row + 1, 0);
                        let mut row_cells = vec![heading];
                        for column in 0..SPREADSHEET_COLUMNS {
                            let address = CellAddress::at(row, column).unwrap();
                            let address_label = address.to_string();
                            let (display, detail) = match spec.cells.get(&address) {
                                Some(SpreadsheetCell::Text(text)) => {
                                    (CellStyle::Text.text(text, &theme), text.clone())
                                }
                                Some(cell) => {
                                    let style = CellStyle::of(cell);
                                    match value(address) {
                                        Some(Ok(value)) => {
                                            let shown = units.table_scalar(value);
                                            let text = if matches!(cell, SpreadsheetCell::Number(_)) {
                                                value_text(ui, shown, ValueRole::Specified)
                                            } else {
                                                style.text(&shown, &theme)
                                            };
                                            (text, units.decimal().format(value.to_string()))
                                        }
                                        Some(Err(error)) => {
                                            (style.text("#ERR", &theme).color(theme.error), error)
                                        }
                                        None => (
                                            style.text("Pending", &theme),
                                            "No current value".into(),
                                        ),
                                    }
                                }
                                None => (RichText::new(""), String::new()),
                            };
                            let selected = active == address;
                            let response = ui.add(
                                Button::new(display)
                                    .min_size(vec2(width, CELL_HEIGHT))
                                    .sense(if selected { Sense::click() } else { Sense::CLICK })
                                    .truncate()
                                    .corner_radius(0)
                                    .stroke(if selected { selection.stroke } else { border })
                                    .fill(if selected {
                                        selection.bg_fill
                                    } else {
                                        background
                                    }),
                            );
                            set_cell_role(&response, Role::GridCell, row + 1, column + 1);
                            ui.ctx().accesskit_node_builder(response.id, |node| {
                                let letter = char::from(b'A' + column as u8);
                                let reading = if detail.is_empty() { "Blank" } else { &detail };
                                node.set_label(format!("Cell {address_label}, {reading}"));
                                let role = match spec.cells.get(&address) {
                                    Some(SpreadsheetCell::Number(_) | SpreadsheetCell::Text(_)) => ValueRole::Specified,
                                    Some(_) => ValueRole::Calculated,
                                    None => ValueRole::Plain,
                                };
                                node.set_description(format!("Row {}, column {letter}. {}", row + 1, role.description()));
                                node.set_selected(selected);
                            });
                            let response = if detail.is_empty() {
                                response.on_hover_text(address_label)
                            } else {
                                response.on_hover_text(format!("{address_label}: {detail}"))
                            };
                            row_cells.push(response);
                        }
                        rows.push(finish_row(ui, row + 1, &row_cells));
                        cells.push(row_cells);
                    }
                    ui.ctx().accesskit_node_builder(grid_id, |node| node.set_children(rows));
                    navigate_worksheet(ui, &cells, active, return_focus)
                })
                .inner
        });
    let (active, edit, reveal) = scroll.inner;
    if let Some(rect) = reveal {
        // The grid scrolls in both directions inside the inspector or window.
        // Reveal the relevant part of its viewport in the surrounding panel.
        let center = rect.center();
        let visible_center = scroll.inner_rect.clamp(center);
        let visible_rect = rect
            .translate(visible_center - center)
            .intersect(scroll.inner_rect);
        ui.scroll_to_rect_animation(visible_rect, None, ScrollAnimation::none());
    }
    (active, edit)
}

fn navigate_worksheet(
    ui: &Ui,
    cells: &[Vec<Response>],
    active: CellAddress,
    return_focus: bool,
) -> (CellAddress, bool, Option<egui::Rect>) {
    if ui.is_sizing_pass() {
        return (active, false, None);
    }
    let buttons = || cells.iter().flat_map(|row| row.iter().skip(1));
    let index = CellAddress::all()
        .position(|address| address == active)
        .unwrap();
    let row = index / SPREADSHEET_COLUMNS;
    let col = index % SPREADSHEET_COLUMNS;
    let cell_at = |row: usize, col: usize| &cells[row][col + 1];
    let cell = cell_at(row, col);
    let mut edit = false;
    let mut navigated = false;
    let (next_row, next_col) = if let Some(index) =
        buttons().enumerate().find_map(|(index, response)| {
            (index != row * SPREADSHEET_COLUMNS + col && response.clicked()).then_some(index)
        }) {
        (index / SPREADSHEET_COLUMNS, index % SPREADSHEET_COLUMNS)
    } else if cell.has_focus() {
        ui.input_mut(|input| {
            let mut consume = |key| input.consume_key(Modifiers::NONE, key);
            navigated = true;
            if consume(Key::ArrowUp) {
                (row.saturating_sub(1), col)
            } else if consume(Key::ArrowDown) {
                ((row + 1).min(SPREADSHEET_ROWS - 1), col)
            } else if consume(Key::ArrowLeft) {
                (row, col.saturating_sub(1))
            } else if consume(Key::ArrowRight) {
                (row, (col + 1).min(SPREADSHEET_COLUMNS - 1))
            } else {
                navigated = false;
                edit = consume(Key::Enter);
                (row, col)
            }
        })
    } else {
        (row, col)
    };
    if navigated {
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    }
    let next = CellAddress::at(next_row, next_col).unwrap();
    let target = cell_at(next_row, next_col);
    if next != active {
        ui.ctx()
            .accesskit_node_builder(cell.id, |node| node.set_selected(false));
        ui.ctx()
            .accesskit_node_builder(target.id, |node| node.set_selected(true));
    }
    if return_focus || next != active {
        target.request_focus();
    }
    let mut reveal = None;
    if target.has_focus() {
        // Keep Tab available for normal focus traversal.
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(
                target.id,
                EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        Theme::for_ui(ui).focus_outline(ui, target, 2.0);
        if target.gained_focus() || return_focus {
            target.scroll_to_me_animation(None, ScrollAnimation::none());
            reveal = Some(target.rect);
            ui.request_repaint();
        }
    }
    (next, edit, reveal)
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
    let error_color = Theme::for_ui(ui).error;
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
                        Ok(value) => {
                            numeric_readout(ui, ed.display().table_scalar(value), "", false)
                        }
                        Err(error) => ui.colored_label(error_color, error),
                    };
                } else {
                    ui.label(RichText::new("No current value").weak());
                }
                ui.end_row();
            }
        });
}

pub(super) fn form(
    ui: &mut Ui,
    spec: &mut SpreadsheetSpec,
    fs: &Flowsheet,
    local_inlet: bool,
    reveal: Option<CellAddress>,
) {
    ui.label("Use A1-style references and +, -, *, / in formulas. Formulas use SI units and decimal points (1.5). Typed decimal commas convert to points. Outlet pressure is absolute in Pa.");
    ui.small(format!("Each formula allows up to {MAX_FORMULA_BYTES} bytes and {MAX_EXPRESSION_NESTING} nesting levels."));
    let focus_id = ui.make_persistent_id("worksheet_cell_to_focus");
    let focus_cell = if ui.is_sizing_pass() {
        None
    } else {
        ui.data_mut(|data| data.remove_temp::<Option<CellAddress>>(focus_id).flatten())
    };
    if let Some(address) = reveal {
        spec.cells
            .entry(address)
            .or_insert_with(|| SpreadsheetCell::Formula(String::new()));
        // Adding a cell removes the mapping warning above the worksheet.
        // Focus the cell after that layout change.
        ui.data_mut(|data| data.insert_temp(focus_id, Some(address)));
        ui.request_repaint();
    }
    let mut remove = None;
    for (&address, cell) in &mut spec.cells {
        ui.push_id(address.to_string(), |ui| {
            let (label, kind) = ui
                .horizontal(|ui| {
                    let label = ui.strong(address.to_string());
                    let kind = cell_type(ui, address, cell, local_inlet);
                    if ui
                        .small_button("Remove")
                        .accessible_name(format!("Remove {address}"))
                        .clicked()
                    {
                        remove = Some(address);
                    }
                    (label, kind)
                })
                .inner;
            let fields = cell_input(ui, address, cell, fs, local_inlet, label.id);
            if let SpreadsheetCell::Formula(expression) = cell
                && !expression.trim().is_empty()
                && let Err(error) = SpreadsheetSpec::validate_formula(expression)
            {
                ui.colored_label(Theme::for_ui(ui).error, format!("Cell {address} · {error}"));
            }
            if focus_cell == Some(address) {
                let focus = fields.first().unwrap_or(&kind);
                focus.scroll_to_me(Some(egui::Align::Center));
                focus.request_focus();
                ui.request_repaint();
            }
        });
    }
    if let Some(address) = remove {
        spec.cells.remove(&address);
        ui.request_repaint();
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

fn cell_type(
    ui: &mut Ui,
    address: CellAddress,
    cell: &mut SpreadsheetCell,
    local_inlet: bool,
) -> Response {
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
    fields::field(ui, ValueRole::Specified, |ui| {
        ComboBox::from_id_salt("type")
            .selected_text(semibold(ui, labels[mode]))
            .show_ui(ui, |ui| {
                for (index, label) in labels.into_iter().enumerate() {
                    if local_inlet && !matches!(index, 0 | 1 | 4) {
                        continue;
                    }
                    if ui.selectable_label(mode == index, label).clicked() && mode != index {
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
                        ui.request_repaint();
                    }
                }
            })
            .response
    })
    .accessible_name(format!("{address} input type"))
}

fn cell_input(
    ui: &mut Ui,
    address: CellAddress,
    cell: &mut SpreadsheetCell,
    fs: &Flowsheet,
    local_inlet: bool,
    label: egui::Id,
) -> Vec<Response> {
    match cell {
        SpreadsheetCell::Formula(expression) => {
            let role = if expression.is_empty() {
                ValueRole::Plain
            } else {
                ValueRole::Specified
            };
            let response = fields::field(ui, role, |ui| {
                ui.add(
                    TextEdit::singleline(expression)
                        .hint_text("=2.5 * (A1 + 3)")
                        .font(ui.style().drag_value_text_style.clone()),
                )
            })
            .labelled_by(label);
            if response.changed() && expression.contains(',') {
                *expression = expression.replace(',', ".");
            }
            vec![response]
        }
        SpreadsheetCell::Number(value) => vec![
            fields::field(ui, ValueRole::Specified, |ui| {
                ui.add(crate::units::decimal_drag(ui, value))
            })
            .labelled_by(label),
        ],
        SpreadsheetCell::Text(text) => vec![
            fields::field(
                ui,
                if text.is_empty() {
                    ValueRole::Plain
                } else {
                    ValueRole::Specified
                },
                |ui| ui.add(TextEdit::multiline(text).desired_rows(1)),
            )
            .labelled_by(label),
        ],
        SpreadsheetCell::Specification(input) => vec![input_choice(ui, address, input, fs)],
        SpreadsheetCell::Material { stream, property } => {
            let stream_field = if !local_inlet {
                let material = fs
                    .streams()
                    .filter(|stream| fs.stream_medium(stream.id) == Some(PortMedium::Material))
                    .collect::<Vec<_>>();
                Some(stream_choice(ui, address, stream, &material))
            } else {
                None
            };
            let previous = *property;
            let response = fields::field(ui, ValueRole::Specified, |ui| {
                ComboBox::from_id_salt("property")
                    .selected_text(semibold(ui, property.label()))
                    .show_ui(ui, |ui| {
                        for field in MaterialCellProperty::ALL {
                            ui.selectable_value(property, field, field.label());
                        }
                    })
                    .response
            })
            .accessible_name(format!("{address} material property"));
            if *property != previous {
                ui.request_repaint();
            }
            stream_field.into_iter().chain([response]).collect()
        }
        SpreadsheetCell::Energy { stream } => {
            let energy = fs
                .streams()
                .filter(|stream| fs.stream_medium(stream.id) == Some(PortMedium::Energy))
                .collect::<Vec<_>>();
            let field = stream_choice(ui, address, stream, &energy);
            ui.label("Duty (W, positive into the destination)");
            vec![field]
        }
    }
}

fn input_choice(
    ui: &mut Ui,
    address: CellAddress,
    selected: &mut Option<SetTarget>,
    fs: &Flowsheet,
) -> Response {
    let label = |input: SetTarget| {
        let name = fs
            .unit(input.unit)
            .map_or_else(|| input.unit.to_string(), |unit| unit.name.clone());
        format!("{name} · {}", input.field.label())
    };
    let role = if selected.is_some() {
        ValueRole::Specified
    } else {
        ValueRole::Required
    };
    let field = fields::field(ui, role, |ui| {
        let text = if let Some(input) = *selected {
            semibold(ui, label(input))
        } else {
            semibold(ui, "Required").italics()
        };
        ComboBox::from_id_salt("process_input")
            .selected_text(text)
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
    })
    .accessible_name(format!("{address} fixed process input"));
    if let Some(input) = selected {
        ui.label(input.field.quantity().label());
    }
    field
}

fn stream_choice(
    ui: &mut Ui,
    address: CellAddress,
    selected: &mut Option<StreamId>,
    streams: &[&Stream],
) -> Response {
    let label = |s: &Stream| format!("{} ({})", s.name, s.id);
    let current = match *selected {
        None => "Required".into(),
        Some(id) => streams
            .iter()
            .find(|s| s.id == id)
            .map_or_else(|| format!("{id} (unavailable)"), |s| label(s)),
    };
    let role = if selected.is_some() {
        ValueRole::Specified
    } else {
        ValueRole::Required
    };
    fields::field(ui, role, |ui| {
        let mut text = semibold(ui, current);
        if role.italic() {
            text = text.italics();
        }
        ComboBox::from_id_salt("stream")
            .selected_text(text)
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, None, "Choose a stream");
                for s in streams {
                    ui.selectable_value(selected, Some(s.id), label(s));
                }
            })
            .response
    })
    .accessible_name(format!("{address} stream"))
}
