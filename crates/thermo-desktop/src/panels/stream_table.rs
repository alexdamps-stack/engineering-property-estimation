//! Stream table (proposal section 4.2) and its delimited exports.

use eframe::egui::{
    self, Align, EventFilter, Key, Label, Layout, Modifiers, Rect, Response, RichText, ScrollArea,
    Sense, Ui, UiBuilder,
    accesskit::{Action, NodeId, Role},
};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::{DefaultSpecField, StreamId, UnitSpec};

use super::presentation::{StreamColumn, StreamProperty, component_names, stream_columns};
use super::status_style;
use super::stream_rows::StreamRowKey;
use crate::component_display::{ComponentDisplay, diagnostic_component_names, formula_subscripts};
use crate::editor::{Editor, ItemStatus, Selection};
use crate::symbols::Theme;
use crate::ui_style::{describe_specified_cell, result_cell_text};
use crate::units::UnitDisplay;
#[cfg(test)]
use crate::units::{format_table_value, table_decimals};

const HEADINGS: [&str; 2] = ["Quantity", "Units"];

/// Stream table as tab-separated text, using the visible row layout and full
/// precision in display units.
pub fn stream_table_tsv(ed: &mut Editor) -> String {
    stream_table_export(ed, '\t', false)
}

pub(crate) fn stream_table_export(
    ed: &mut Editor,
    separator: char,
    use_component_ids: bool,
) -> String {
    let fps = ed.fingerprints();
    let cols = stream_columns(ed, &fps);
    let components = component_names(ed);
    let units = ed.display();
    let mut out = if separator == '\t' {
        String::new()
    } else {
        // Excel uses the BOM to identify UTF-8 when opening CSV directly.
        String::from('\u{feff}')
    };
    write_delimited_row(
        &mut out,
        separator,
        HEADINGS
            .into_iter()
            .chain(cols.iter().map(|(_, c)| c.name.as_str())),
    );
    let mut rows: Vec<_> = ed.stream_table_rows.visible(&components).collect();
    if !rows.contains(&StreamRowKey::Status) {
        rows.insert(0, StreamRowKey::Status);
    }
    insert_speciation_rows(&mut rows, speciation_rows(&cols));
    let has_diagnostics = cols.iter().any(|(_, c)| c.result.diagnostic.is_some());
    for row in rows {
        let quantity = match &row {
            StreamRowKey::Fraction(id) if use_component_ids => format!("x {id}"),
            StreamRowKey::SpeciesAmount(id) if use_component_ids => format!("{id} amount"),
            StreamRowKey::SpeciesMolality(id) if use_component_ids => format!("{id} molality"),
            _ => row.label(),
        };
        let unit = row.unit(units);
        let values = cols
            .iter()
            .map(|(id, c)| match row {
                StreamRowKey::From | StreamRowKey::To => row.endpoint(ed, *id).to_owned(),
                StreamRowKey::Status => c
                    .result
                    .status
                    .map_or("Unavailable", |status| super::status_mark(status).1)
                    .to_owned(),
                _ => row.number(c, units).map_or_else(
                    || {
                        row.unavailable_reason(c)
                            .map_or_else(String::new, |reason| format!("Unavailable. {reason}"))
                    },
                    |value| units.decimal().format(value.to_string()),
                ),
            })
            .collect::<Vec<_>>();
        write_delimited_row(
            &mut out,
            separator,
            [quantity.as_str(), unit]
                .into_iter()
                .chain(values.iter().map(String::as_str)),
        );
        if row == StreamRowKey::Status && has_diagnostics {
            let diagnostics = cols
                .iter()
                .map(|(_, c)| {
                    c.result
                        .diagnostic
                        .map(diagnostic_component_names)
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>();
            write_delimited_row(
                &mut out,
                separator,
                ["Diagnostic", ""]
                    .into_iter()
                    .chain(diagnostics.iter().map(String::as_str)),
            );
        }
    }
    out
}

pub(crate) fn write_delimited_row<'a>(
    out: &mut String,
    separator: char,
    cells: impl IntoIterator<Item = &'a str>,
) {
    for (index, cell) in cells.into_iter().enumerate() {
        if index != 0 {
            out.push(separator);
        }
        if separator == '\t' {
            out.push_str(&tsv_cell(cell));
        } else if cell.contains([separator, '"', '\r', '\n']) {
            out.push('"');
            out.push_str(&cell.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(cell);
        }
    }
    if separator == '\t' {
        out.push('\n');
    } else {
        out.push_str("\r\n");
    }
}

/// Streams as columns, properties as rows (proposal section 4.2).
pub(super) fn stream_table(ui: &mut Ui, ed: &mut Editor, reveal_selection: bool) {
    let fps = ed.fingerprints();
    let theme = Theme::for_ui(ui);
    let solve_failed = ed
        .failure
        .as_ref()
        .is_some_and(|f| f.inputs == fps.combined());
    if solve_failed {
        let (glyph, _, color) = status_style(ItemStatus::Failed, &theme);
        ui.colored_label(
            color,
            format!("{glyph} Latest flowsheet solve failed. See Messages."),
        );
    }
    let cols = stream_columns(ed, &fps);
    if cols.is_empty() {
        ui.weak("No streams yet.");
        return;
    }
    let selected = cols
        .iter()
        .map(|(id, _)| {
            ed.selected(Selection::Stream(*id))
                || ed.fs.stream(*id).is_some_and(|stream| {
                    ed.selected(Selection::Unit(stream.from.unit))
                        || ed.selected(Selection::Unit(stream.to.unit))
                })
        })
        .collect::<Vec<_>>();
    let components = component_names(ed);
    let mut keys = ed
        .stream_table_rows
        .visible(&components)
        .collect::<Vec<_>>();
    let liquid_rows = speciation_rows(&cols);
    let mut reveal_speciation = false;
    if !liquid_rows.is_empty() {
        let id = ui.make_persistent_id("liquid_speciation_rows");
        let mut expanded = ui.data_mut(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let icon = if expanded { "▾" } else { "▸" };
        let button = ui
            .add(egui::Button::new((
                RichText::new(icon).monospace(),
                crate::ui_style::button_text(ui, "Liquid speciation"),
            )))
            .accessible_name("Liquid speciation");
        if button.clicked() {
            expanded = !expanded;
            ui.data_mut(|d| d.insert_temp(id, expanded));
            reveal_speciation = expanded;
        }
        ui.ctx()
            .accesskit_node_builder(button.id, |node| node.set_expanded(expanded));
        theme.focus_outline(ui, &button, -1.0);
        if expanded {
            insert_speciation_rows(&mut keys, liquid_rows);
        }
    }
    let rows = keys
        .into_iter()
        .map(|key| TableRow::new(key, ed, &cols, &selected, &theme))
        .collect::<Vec<_>>();
    let mut activated = None;
    let selection_id = ui.make_persistent_id("stream_table_selection");
    let previous = ui.data_mut(|d| d.get_temp::<(u64, Option<Selection>)>(selection_id));
    let current = (ed.project_generation, ed.selection);
    let reveal_col = (reveal_selection || previous != Some(current))
        .then(|| selected.iter().position(|&selected| selected))
        .flatten();
    ui.data_mut(|d| d.insert_temp(selection_id, current));

    ScrollArea::both()
        .min_scrolled_height(0.0)
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let row_height = ui.spacing().interact_size.y;
            let origin = ui.min_rect().min;
            let widths = frozen_widths(ui, &rows, viewport.width());
            let gutter = widths.iter().sum::<f32>();
            // Keep the label pane at the viewport's x position while sharing
            // the scroll area's y offset and scrollbars with the value pane.
            let label_rect = Rect::from_min_size(
                egui::pos2(ui.clip_rect().left(), origin.y),
                egui::vec2(gutter, row_height * (rows.len() + 1) as f32),
            );
            let mut labels = ui.new_child(UiBuilder::new().max_rect(label_rect));
            labels.set_clip_rect(ui.clip_rect().intersect(label_rect));
            let frozen = frozen_columns(&mut labels, &rows, row_height, widths);
            if reveal_speciation {
                ui.scroll_to_rect(frozen[0][0].rect, Some(Align::Min));
            }

            let mut value_rect = ui.max_rect();
            value_rect.min.x = origin.x + gutter;
            let mut value_ui = ui.new_child(UiBuilder::new().max_rect(value_rect));
            let mut value_clip = ui.clip_rect();
            value_clip.min.x = label_rect.right();
            value_ui.set_clip_rect(value_clip);
            let values = ValueColumns {
                cols: &cols,
                rows: &rows,
                selected: &selected,
                labels: &frozen,
                reveal_col,
                solve_failed,
                gutter,
            }
            .show(&mut value_ui);
            ui.advance_cursor_after_rect(value_ui.min_rect());

            if let Some(id) = values.clicked {
                activated = Some(Selection::Stream(id));
            }
            // Both panes share row geometry and form a single accessible grid.
            let cells = frozen
                .into_iter()
                .zip(values.cells)
                .map(|(labels, values)| labels.into_iter().chain(values).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            let mut grid = ui.new_child(UiBuilder::new().id_salt("stream_results_grid"));
            let row_nodes = cells
                .iter()
                .enumerate()
                .map(|(index, cells)| row_node(&mut grid, index, cells))
                .collect::<Vec<_>>();
            ui.ctx().accesskit_node_builder(grid.unique_id(), |node| {
                node.set_role(Role::Grid);
                node.set_label("Stream results");
                node.set_bounds(accessibility_bounds(ui.min_rect()));
                node.set_row_count(row_nodes.len());
                node.set_column_count(cols.len() + HEADINGS.len());
                node.set_children(row_nodes);
            });
        });
    if let Some(item) = activated {
        ed.select(Some(item));
        ui.request_repaint();
    }
}

// Keep the stream identity rows ahead of speciation in the default layout.
fn insert_speciation_rows(rows: &mut Vec<StreamRowKey>, speciation: Vec<StreamRowKey>) {
    if speciation.is_empty() {
        return;
    }
    let first_property = rows
        .iter()
        .position(|key| matches!(key, StreamRowKey::Property(_) | StreamRowKey::Fraction(_)))
        .unwrap_or(rows.len());
    rows.splice(first_property..first_property, speciation);
}

fn speciation_rows(cols: &[(StreamId, StreamColumn<'_>)]) -> Vec<StreamRowKey> {
    let mut descriptors = cols
        .iter()
        .filter_map(|(_, column)| column.speciation)
        .peekable();
    if descriptors.peek().is_none() {
        return Vec::new();
    }
    let mut species = Vec::new();
    for descriptor in descriptors {
        for item in &descriptor.species {
            if !species.contains(&item.id) {
                species.push(item.id);
            }
        }
    }
    let mut rows = vec![
        StreamRowKey::LiquidPh,
        StreamRowKey::LiquidLoading,
        StreamRowKey::LiquidIonicStrength,
    ];
    for id in species {
        rows.extend([
            StreamRowKey::SpeciesAmount(id.into()),
            StreamRowKey::SpeciesMolality(id.into()),
        ]);
    }
    rows
}

struct TableRow {
    key: StreamRowKey,
    quantity: String,
    units: &'static str,
    values: Vec<TableCell>,
}

struct TableCell {
    text: RichText,
    role: Option<ValueRole>,
}

impl TableCell {
    fn styled(&self, ui: &Ui) -> RichText {
        self.role.map_or_else(
            || self.text.clone(),
            |role| result_cell_text(ui, self.text.text(), role),
        )
    }
}

impl TableRow {
    fn new(
        key: StreamRowKey,
        ed: &Editor,
        cols: &[(StreamId, StreamColumn<'_>)],
        selected: &[bool],
        theme: &Theme,
    ) -> Self {
        let units = ed.display();
        let numbers = cols
            .iter()
            .map(|(_, col)| key.number(col, units))
            .collect::<Vec<_>>();
        let decimals = units.table_decimals(numbers.iter().flatten().copied());
        let values = cols
            .iter()
            .zip(numbers)
            .zip(selected)
            .map(|(((id, c), number), &selected)| {
                let role = (number.is_some()
                    && matches!(
                        c.result.status,
                        Some(ItemStatus::Solved | ItemStatus::Warning)
                    ))
                .then(|| {
                    if key.is_specified(ed, *id) {
                        ValueRole::Specified
                    } else {
                        ValueRole::Calculated
                    }
                });
                let text = match key {
                    StreamRowKey::From | StreamRowKey::To => {
                        let text = RichText::new(key.endpoint(ed, *id));
                        if selected {
                            text.color(theme.numeric_ink)
                        } else {
                            text
                        }
                    }
                    StreamRowKey::Status => c.result.status.map_or_else(
                        || missing_value(selected, theme),
                        |status| {
                            let (glyph, label, color) = status_style(status, theme);
                            RichText::new(format!("{glyph} {label}")).color(if selected {
                                theme.numeric_ink
                            } else {
                                color
                            })
                        },
                    ),
                    _ => match number {
                        Some(number) => {
                            let text = units.table_value(number, decimals);
                            let mut text = RichText::new(text).monospace();
                            if c.result.status == Some(ItemStatus::Stale) {
                                text = text.italics().color(theme.stale);
                            }
                            if selected {
                                text = text.color(theme.numeric_ink);
                            }
                            text
                        }
                        None if key.unavailable_reason(c).is_some() => {
                            RichText::new("Unavailable").weak()
                        }
                        None => missing_value(selected, theme).monospace(),
                    },
                };
                TableCell { text, role }
            })
            .collect();
        let quantity = match &key {
            StreamRowKey::Fraction(id) => format!("x {}", ComponentDisplay::new(id).label()),
            _ => key.label(),
        };
        Self {
            quantity,
            units: key.unit(units),
            key,
            values,
        }
    }
}

fn missing_value(selected: bool, theme: &Theme) -> RichText {
    if selected {
        RichText::new("—").color(theme.numeric_ink)
    } else {
        RichText::new("—").weak()
    }
}

const CELL_PADDING: f32 = 6.0;

fn text_width(ui: &Ui, text: RichText) -> f32 {
    let job = egui::WidgetText::from(text).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        Align::Center,
    );
    ui.fonts_mut(|fonts| {
        fonts
            .layout_job(std::sync::Arc::unwrap_or_clone(job))
            .size()
            .x
    })
}

fn row_background(ui: &Ui, rect: Rect, row: usize) {
    if !row.is_multiple_of(2) {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
    }
}

fn cell_ui(ui: &mut Ui, rect: Rect, numeric: bool) -> Ui {
    let layout = if numeric {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(CELL_PADDING, 0.0)))
            .layout(layout),
    )
}

fn move_cell_to_grid(ui: &Ui) {
    // The accessible row owns the cell, so remove its layout-only parent link.
    ui.ctx()
        .accesskit_node_builder(ui.unique_id(), |node| node.clear_children());
}

fn frozen_widths(ui: &Ui, rows: &[TableRow], view_width: f32) -> [f32; 2] {
    HEADINGS.map(|heading| {
        let index = usize::from(heading == "Units");
        rows.iter()
            .map(|row| [row.quantity.as_str(), row.units][index])
            .map(|text| text_width(ui, RichText::new(text)))
            .fold(
                text_width(ui, engineering_desktop_style::semibold(ui, heading)),
                f32::max,
            )
            .clamp(54.0, (view_width / 4.0 - 2.0 * CELL_PADDING).max(54.0))
            + 2.0 * CELL_PADDING
    })
}

fn frozen_columns(
    ui: &mut Ui,
    rows: &[TableRow],
    height: f32,
    widths: [f32; 2],
) -> Vec<[Response; 2]> {
    let total_width = widths.iter().sum();
    let mut cells = Vec::with_capacity(rows.len() + 1);
    let (_, bounds) = ui.allocate_space(egui::vec2(total_width, height * (rows.len() + 1) as f32));
    for (index, row) in std::iter::once(None)
        .chain(rows.iter().map(Some))
        .enumerate()
    {
        let mut min = bounds.min + egui::vec2(0.0, height * index as f32);
        row_background(
            ui,
            Rect::from_min_size(min, egui::vec2(total_width, height)),
            index,
        );
        cells.push(std::array::from_fn(|col| {
            let rect = Rect::from_min_size(min, egui::vec2(widths[col], height));
            min.x += widths[col];
            let text = row.map_or_else(
                || engineering_desktop_style::semibold(ui, HEADINGS[col]),
                |row| {
                    if col == 0 {
                        RichText::new(&row.quantity)
                    } else {
                        RichText::new(row.units).weak()
                    }
                },
            );
            let name = match row {
                Some(row) if col == 0 => row.key.label(),
                _ if text.text() == "–" => "dimensionless".into(),
                _ => text.text().to_owned(),
            };
            let mut cell_ui = cell_ui(ui, rect, false);
            let cell = cell_ui
                .add(Label::new(text).truncate())
                .accessible_name(name);
            let cell = match row.map(|row| &row.key) {
                Some(StreamRowKey::Fraction(id)) if col == 0 => {
                    let component = ComponentDisplay::new(id);
                    if !component.formula.is_empty() {
                        cell.ctx.accesskit_node_builder(cell.id, |node| {
                            node.set_description(format!(
                                "Formula {}",
                                formula_subscripts(component.formula)
                            ));
                        });
                    }
                    cell.on_hover_text(component.label())
                }
                Some(StreamRowKey::SpeciesAmount(_) | StreamRowKey::SpeciesMolality(_))
                    if col == 0 =>
                {
                    cell.on_hover_text(&row.expect("species row").quantity)
                }
                _ => cell,
            };
            move_cell_to_grid(&cell_ui);
            let role = match (index, col) {
                (0, _) => Role::ColumnHeader,
                (_, 0) => Role::RowHeader,
                _ => Role::GridCell,
            };
            set_cell_role(&cell, role, index, col);
            cell
        }));
    }
    cells
}

struct ValueColumns<'a> {
    cols: &'a [(StreamId, StreamColumn<'a>)],
    rows: &'a [TableRow],
    selected: &'a [bool],
    labels: &'a [[Response; 2]],
    reveal_col: Option<usize>,
    solve_failed: bool,
    gutter: f32,
}

struct ValueResponses {
    cells: Vec<Vec<Response>>,
    clicked: Option<StreamId>,
}

impl ValueColumns<'_> {
    fn reveal(&self, ui: &Ui, mut rect: Rect, horizontal_only: bool) {
        rect.min.x -= self.gutter;
        if horizontal_only {
            rect.min.y = ui.clip_rect().center().y;
            rect.max.y = rect.min.y;
        }
        ui.scroll_to_rect(rect, None);
    }

    fn show(self, ui: &mut Ui) -> ValueResponses {
        let height = ui.spacing().interact_size.y;
        let widths = self
            .cols
            .iter()
            .enumerate()
            .map(|(index, (_, col))| {
                let header = text_width(ui, engineering_desktop_style::semibold(ui, &col.name))
                    + 2.0 * ui.spacing().button_padding.x;
                self.rows
                    .iter()
                    .map(|row| text_width(ui, row.values[index].styled(ui)))
                    .fold(header, f32::max)
                    .clamp(88.0, 216.0)
                    + 2.0 * CELL_PADDING
            })
            .collect::<Vec<_>>();
        let mut edges = Vec::with_capacity(widths.len());
        let mut width = 0.0;
        for column_width in &widths {
            edges.push(width);
            width += column_width;
        }
        let count = self.rows.len() + 1;
        let (_, bounds) = ui.allocate_space(egui::vec2(width, height * count as f32));
        for row in 1..count {
            let rect = Rect::from_min_size(
                bounds.min + egui::vec2(0.0, height * row as f32),
                egui::vec2(width, height),
            );
            row_background(ui, rect, row);
        }
        for (index, &selected) in self.selected.iter().enumerate() {
            if selected {
                let rect = Rect::from_min_size(
                    bounds.min + egui::vec2(edges[index], 0.0),
                    egui::vec2(widths[index], bounds.height()),
                );
                ui.painter()
                    .rect_filled(rect, 0.0, ui.visuals().selection.bg_fill);
            }
        }
        let rect_at = |row: usize, col: usize| {
            Rect::from_min_size(
                bounds.min + egui::vec2(edges[col], height * row as f32),
                egui::vec2(widths[col], height),
            )
        };

        let focus_id = ui.make_persistent_id("result_focus");
        let remembered = ui.data_mut(|data| data.get_temp::<(StreamRowKey, StreamId)>(focus_id));
        let mut active = remembered
            .and_then(|(key, id)| {
                let row = self.rows.iter().position(|row| row.key == key)?;
                let col = self.cols.iter().position(|(stream, _)| *stream == id)?;
                Some((row, col))
            })
            .unwrap_or((0, 0));
        let theme = Theme::for_ui(ui);
        let mut clicked = None;
        let headers = self
            .cols
            .iter()
            .enumerate()
            .map(|(index, (id, c))| {
                let selected = self.selected[index];
                let mut text = engineering_desktop_style::semibold(ui, &c.name);
                if selected {
                    text = text.underline().color(theme.numeric_ink);
                }
                let mut cell_ui = cell_ui(ui, rect_at(0, index), false);
                let header = cell_ui
                    .add(egui::Button::selectable(selected, text).truncate())
                    .accessible_name(&c.name)
                    .on_hover_text(&c.name);
                move_cell_to_grid(&cell_ui);
                if header.clicked() {
                    clicked = Some(*id);
                }
                if header.gained_focus() {
                    self.reveal(ui, rect_at(0, index), false);
                } else if self.reveal_col == Some(index) {
                    self.reveal(ui, rect_at(0, index), true);
                }
                theme.focus_outline(ui, &header, -2.0);
                set_cell_role(&header, Role::ColumnHeader, 0, index + HEADINGS.len());
                ui.ctx()
                    .accesskit_node_builder(header.id, |node| node.set_selected(selected));
                header
            })
            .collect::<Vec<_>>();
        let mut cells = Vec::with_capacity(count);
        for (row_index, row) in self.rows.iter().enumerate() {
            let table_row = row_index + 1;
            let mut responses = Vec::with_capacity(self.cols.len());
            for (col, (_, column)) in self.cols.iter().enumerate() {
                let value = &row.values[col];
                let name = row.key.cell_name(
                    column,
                    &row.quantity,
                    row.units,
                    value.text.text(),
                    self.solve_failed,
                );
                let mut cell_ui = cell_ui(ui, rect_at(table_row, col), row.key.is_numeric());
                // Only the active result joins the Tab order. AT can focus any cell.
                let focus_requested = cell_ui.input(|input| {
                    input.has_accesskit_action_request(cell_ui.next_auto_id(), Action::Focus)
                });
                if focus_requested {
                    active = (row_index, col);
                }
                let mut label = Label::new(value.styled(ui)).truncate();
                if active == (row_index, col) {
                    label = label.sense(Sense::focusable_noninteractive());
                }
                let cell = cell_ui.add(label);
                let cell = if let Some(reason) = column.result.diagnostic
                    && !matches!(row.key, StreamRowKey::From | StreamRowKey::To)
                {
                    cell.on_hover_text(format!("Failed. {}", diagnostic_component_names(reason)))
                } else if let Some(reason) = row.key.unavailable_reason(column) {
                    cell.on_hover_text(reason)
                } else {
                    cell
                };
                move_cell_to_grid(&cell_ui);
                if focus_requested {
                    cell.request_focus();
                }
                if focus_requested || cell.gained_focus() {
                    self.reveal(ui, rect_at(table_row, col), false);
                }
                set_cell_role(&cell, Role::GridCell, table_row, col + HEADINGS.len());
                if value.role == Some(ValueRole::Specified) {
                    describe_specified_cell(ui, &cell, value.text.text());
                }
                ui.ctx().accesskit_node_builder(cell.id, |node| {
                    node.set_label(name);
                    node.set_labelled_by(vec![
                        headers[col].id.accesskit_id(),
                        self.labels[table_row][0].id.accesskit_id(),
                        self.labels[table_row][1].id.accesskit_id(),
                    ]);
                    node.remove_action(Action::Click);
                    node.add_action(Action::Focus);
                    node.add_action(Action::ScrollIntoView);
                });
                responses.push(cell);
            }
            cells.push(responses);
        }
        if let Some((row, col, moved)) = navigate_results(ui, &cells, self.cols.len()) {
            active = (row, col);
            let cell = &cells[row][col];
            theme.focus_outline(ui, cell, -2.0);
            if moved {
                self.reveal(ui, rect_at(row + 1, col), false);
            }
        }
        if let Some(row) = self.rows.get(active.0) {
            ui.data_mut(|data| {
                data.insert_temp(focus_id, (row.key.clone(), self.cols[active.1].0))
            });
        }
        cells.insert(0, headers);
        ValueResponses { cells, clicked }
    }
}

impl StreamRowKey {
    fn is_specified(&self, ed: &Editor, id: StreamId) -> bool {
        let stream = ed.fs.stream(id).expect("listed stream");
        let Some(unit) = ed.fs.unit(stream.from.unit) else {
            return false;
        };
        use StreamProperty::{MolarFlow, Pressure, Temperature};
        match (&unit.spec, self) {
            (UnitSpec::Feed { temperature_k, .. }, Self::Property(Temperature)) => {
                temperature_k.is_some()
            }
            (UnitSpec::Feed { pressure_pa, .. }, Self::Property(Pressure)) => pressure_pa.is_some(),
            (
                UnitSpec::Feed {
                    molar_flow_mol_s, ..
                },
                Self::Property(MolarFlow),
            ) => molar_flow_mol_s.is_some(),
            (UnitSpec::ParticleFeed(feed), Self::Property(Temperature)) => {
                feed.carrier_temperature_k.is_some()
            }
            (UnitSpec::ParticleFeed(feed), Self::Property(Pressure)) => feed.pressure_pa.is_some(),
            (UnitSpec::ParticleFeed(_), Self::Property(MolarFlow)) => true,
            (UnitSpec::Feed { .. } | UnitSpec::ParticleFeed(_), Self::Fraction(_)) => {
                ed.feeds.contains_key(&unit.id)
                    && !unit
                        .default_spec_fields
                        .contains(&DefaultSpecField::FeedComposition)
            }
            _ => false,
        }
    }

    fn unit(&self, units: UnitDisplay) -> &'static str {
        match self {
            Self::From | Self::To | Self::Status => "",
            Self::Property(p) => p.unit_symbol(units),
            Self::Fraction(_) => units.mole_fraction_symbol(),
            Self::LiquidPh => "",
            Self::LiquidLoading => "mol CO₂/mol amine",
            Self::LiquidIonicStrength | Self::SpeciesMolality(_) => "mol/kg solvent",
            Self::SpeciesAmount(_) => units.symbol(crate::units::Quantity::MolarFlow),
        }
    }

    fn is_numeric(&self) -> bool {
        !matches!(self, Self::From | Self::To | Self::Status)
    }

    fn endpoint<'a>(&self, ed: &'a Editor, id: StreamId) -> &'a str {
        let stream = ed.fs.stream(id).expect("listed stream");
        let port = if matches!(self, Self::From) {
            stream.from
        } else {
            stream.to
        };
        ed.fs.unit(port.unit).map_or("?", |unit| &unit.name)
    }

    fn number(&self, col: &StreamColumn<'_>, units: UnitDisplay) -> Option<f64> {
        let result = col.result.material?;
        match self {
            Self::Property(p) => p.display_value(result, units),
            Self::Fraction(name) => Some(units.si_to_display(
                crate::units::Quantity::Fraction,
                col.composition?.fraction(name)?,
            )),
            Self::LiquidPh => col.liquid()?.result.ph,
            Self::LiquidLoading => Some(col.liquid()?.result.co2_loading_mol_per_mol_mea),
            Self::LiquidIonicStrength => col.liquid()?.ionic_strength(),
            Self::SpeciesAmount(id) => col.liquid()?.amount(id, units),
            Self::SpeciesMolality(id) => col.liquid()?.molality(id),
            _ => None,
        }
        .filter(|value| value.is_finite())
    }

    fn unavailable_reason(&self, col: &StreamColumn<'_>) -> Option<&'static str> {
        match self {
            Self::LiquidPh => col.liquid()?.ph_reason(),
            _ => None,
        }
    }

    fn cell_name(
        &self,
        c: &StreamColumn<'_>,
        quantity: &str,
        units: &str,
        value: &str,
        solve_failed: bool,
    ) -> String {
        let status = match c.result.status {
            Some(ItemStatus::Solved) => "Current result",
            Some(ItemStatus::Warning) => "Current result with warning",
            Some(ItemStatus::Stale) => "Stale result. Recalculation needed",
            Some(ItemStatus::Failed) => "Failed",
            _ => "No result",
        };
        let failure = if let Some(reason) = c.result.diagnostic {
            format!(". {}", diagnostic_component_names(reason))
        } else if solve_failed
            && !matches!(
                c.result.status,
                Some(ItemStatus::Solved | ItemStatus::Warning)
            )
        {
            ". Latest flowsheet solve failed".into()
        } else {
            String::new()
        };
        let stream = &c.name;
        match self {
            Self::Status => format!("Stream {stream}, Status, {status}{failure}"),
            Self::From | Self::To => format!("Stream {stream}, {quantity}, {value}"),
            _ => {
                let quantity = match self {
                    Self::Fraction(id) => {
                        format!("Mole fraction of {}", ComponentDisplay::new(id).name)
                    }
                    _ => quantity.into(),
                };
                let units = if units == "–" {
                    "dimensionless"
                } else {
                    units
                };
                let reading = if value == "—" {
                    format!("No value ({units})")
                } else if let Some(reason) = self.unavailable_reason(c) {
                    format!("Unavailable. {reason}")
                } else if units.is_empty() {
                    value.into()
                } else {
                    format!("{value} {units}")
                };
                format!("Stream {stream}, {quantity}, {reading}. {status}{failure}")
            }
        }
    }
}

pub(crate) fn set_cell_role(cell: &Response, role: Role, row: usize, col: usize) {
    cell.ctx.accesskit_node_builder(cell.id, |node| {
        node.set_role(role);
        node.set_row_index(row);
        node.set_column_index(col);
    });
}

pub(crate) fn finish_row(ui: &mut Ui, index: usize, cells: &[Response]) -> NodeId {
    let id = row_node(ui, index, cells);
    ui.end_row();
    id
}

fn row_node(ui: &mut Ui, index: usize, cells: &[Response]) -> NodeId {
    let row = ui.new_child(
        UiBuilder::new()
            .id_salt(("row", index))
            .accessibility_role(Role::Row),
    );
    let id = row.unique_id();
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_row_index(index);
        let rect = cells
            .iter()
            .fold(Rect::NOTHING, |rect, cell| rect.union(cell.rect));
        node.set_bounds(accessibility_bounds(rect));
        node.set_children(
            cells
                .iter()
                .map(|cell| cell.id.accesskit_id())
                .collect::<Vec<_>>(),
        );
    });
    id.accesskit_id()
}

pub(crate) fn accessibility_bounds(rect: Rect) -> egui::accesskit::Rect {
    egui::accesskit::Rect::new(
        rect.min.x.into(),
        rect.min.y.into(),
        rect.max.x.into(),
        rect.max.y.into(),
    )
}

fn navigate_results(
    ui: &Ui,
    cells: &[Vec<Response>],
    columns: usize,
) -> Option<(usize, usize, bool)> {
    let (row, col) = cells.iter().enumerate().find_map(|(row, cells)| {
        cells
            .iter()
            .position(Response::has_focus)
            .map(|col| (row, col))
    })?;
    let (next_row, next_col) = ui.input_mut(|input| {
        let mut consume = |key| input.consume_key(Modifiers::NONE, key);
        if consume(Key::ArrowUp) {
            (row.saturating_sub(1), col)
        } else if consume(Key::ArrowDown) {
            ((row + 1).min(cells.len() - 1), col)
        } else if consume(Key::ArrowLeft) {
            (row, col.saturating_sub(1))
        } else if consume(Key::ArrowRight) {
            (row, (col + 1).min(columns - 1))
        } else {
            (row, col)
        }
    });
    let target = &cells[next_row][next_col];
    let moved = (row, col) != (next_row, next_col);
    if moved {
        target.request_focus();
    }
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            target.id,
            EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    Some((next_row, next_col, moved))
}

/// A user-entered name as one tab-separated cell: tabs and line breaks would
/// split the cell or the row, so they become spaces.
fn tsv_cell(name: &str) -> String {
    name.replace(['\t', '\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_mixture_exports_by_species() {
        let (mut ed, _, _) = crate::editor::scoped_mixture(&["methane", "ethane"]);
        for (sep, ids) in [('\t', false), (',', false), (',', true)] {
            let text = stream_table_export(&mut ed, sep, ids);
            assert!(
                text.contains(&format!("x methane{sep}mol%{sep}20{sep}80")),
                "{text}"
            );
            assert!(
                text.contains(&format!("x ethane{sep}mol%{sep}80{sep}20")),
                "{text}"
            );
        }
        let (mut ed, _, _) = crate::editor::scoped_mixture(&["methane", "propane"]);
        let text = stream_table_tsv(&mut ed);
        assert!(text.contains("x ethane\tmol%\t80\t\n"), "{text}");
        assert!(text.contains("x propane\tmol%\t\t20"), "{text}");
    }

    #[test]
    fn tsv_cells_keep_one_cell_per_name() {
        assert_eq!(tsv_cell("a\tb\nc\r\nd"), "a b c  d");
        assert_eq!(tsv_cell("plain"), "plain");
    }

    #[test]
    fn copied_stream_table_survives_names_with_tabs_and_newlines() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let id = ed.fs.streams().next().unwrap().id;
        ed.fs.rename_stream(id, "bad\tname\nwith\rbreaks");
        let tsv = stream_table_tsv(&mut ed);
        let lines: Vec<&str> = tsv.lines().collect();
        let columns = lines[0].split('\t').count();
        assert_eq!(columns, 2 + ed.fs.streams().count());
        assert!(lines[0].contains(&format!("{id} · bad name with breaks")));
        assert!(lines.iter().all(|l| l.split('\t').count() == columns));
    }

    #[test]
    fn csv_uses_catalog_names_unless_component_ids_are_selected() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.package.as_mut().unwrap().components[0] = "carbon-dioxide".into();
        let names = stream_table_export(&mut ed, ',', false);
        let ids = stream_table_export(&mut ed, ',', true);
        assert!(names.contains("\r\nx carbon dioxide,"));
        assert_eq!(names.replace("x carbon dioxide,", "x carbon-dioxide,"), ids);
        assert!(stream_table_tsv(&mut ed).contains("\nx carbon dioxide\t"));
    }

    #[test]
    fn csv_exports_liquid_speciation_on_the_solved_liquid_basis() {
        let project = flowsheet_project::Project::from_json(include_str!(
            "../../../../examples/reactive-mea-valve.flowsheet.json"
        ))
        .unwrap();
        let mut ed = Editor::default();
        ed.load_project(project);
        ed.units = crate::units::DisplayUnits::Si;
        ed.display_options.decimal = crate::units::DecimalPreference::Dot.resolve();
        ed.start_solve(None);
        ed.wait_for_solve();
        let stream = &ed.results.as_ref().unwrap().streams[&StreamId(2)];
        let phase = &stream.state.as_ref().unwrap().phases[0];
        let speciation = phase.speciation.as_ref().unwrap();
        let water_kg = speciation.amount("aqueous:water").unwrap() * 0.01801528;
        let carbamate = speciation.amount("aqueous:mea-carbamate").unwrap();
        let flow = stream.molar_flow_mol_s * phase.fraction;
        let ionic_strength = [
            "aqueous:monoethanolammonium",
            "aqueous:mea-carbamate",
            "aqueous:bicarbonate",
        ]
        .into_iter()
        .map(|id| speciation.amount(id).unwrap())
        .sum::<f64>()
            / (2.0 * water_kg);
        let csv = stream_table_export(&mut ed, ',', false);
        let read = |label: &str, unit: &str| {
            csv.lines()
                .map(|line| line.split(',').collect::<Vec<_>>())
                .find(|cells| cells[0] == label && cells[1] == unit)
                .unwrap()[3]
        };
        let value = |label: &str, unit: &str| read(label, unit).parse::<f64>().unwrap();
        for (actual, expected) in [
            (
                value("MEA carbamate (MEACOO⁻) amount", "mol/s"),
                carbamate * flow,
            ),
            (
                value("MEA carbamate (MEACOO⁻) molality", "mol/kg solvent"),
                carbamate / water_kg,
            ),
            (value("Ionic strength", "mol/kg solvent"), ionic_strength),
            (value("CO₂ loading", "mol CO₂/mol amine"), 0.20),
        ] {
            assert!((actual - expected).abs() < 1e-12);
        }
        assert_eq!(read("Water (H₂O) molality", "mol/kg solvent"), "");
        assert_eq!(
            read("pH", ""),
            "Unavailable. The reduced chemistry omits hydrogen ions."
        );
        let ids = stream_table_export(&mut ed, ',', true);
        assert!(ids.contains("\r\naqueous:mea-carbamate molality,mol/kg solvent,"));
    }

    #[test]
    fn csv_keeps_precision_and_escapes_cells_for_the_chosen_separator() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.units = crate::units::DisplayUnits::Si;
        let id = ed.fs.streams().next().unwrap().id;
        ed.fs
            .rename_stream(id, "comma, semicolon; quote\"\nnewline");
        ed.start_solve(None);
        ed.wait_for_solve();
        let value = 321.123_456_789_012_3;
        ed.results
            .as_mut()
            .unwrap()
            .streams
            .get_mut(&id)
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .temperature_k = value;
        for separator in [',', ';'] {
            let csv = stream_table_export(&mut ed, separator, false);
            assert!(csv.starts_with(&format!(
                "\u{feff}Quantity{separator}Units{separator}\"{id} · comma, semicolon; quote\"\"\nnewline\"{separator}"
            )), "{csv}");
            assert!(csv.contains(&format!(
                "Temperature{separator}K{separator}{value}{separator}"
            )));
            assert!(csv.ends_with("\r\n"));
        }
        let comma = crate::units::DecimalPreference::Comma.resolve();
        ed.display_options.decimal = comma;
        let csv = stream_table_export(&mut ed, comma.csv_separator(), false);
        assert!(csv.contains("Temperature;K;321,1234567890123;"));
        let csv = stream_table_export(&mut ed, ',', false);
        assert!(csv.contains("Temperature,K,\"321,1234567890123\","));

        ed.units = crate::units::DisplayUnits::ProcessMetric;
        ed.fs.rename_stream(id, "Kühlung 2 m³");
        for separator in [comma.csv_separator(), ','] {
            let csv = stream_table_export(&mut ed, separator, false);
            assert!(csv.starts_with(&format!(
                "\u{feff}Quantity{separator}Units{separator}{id} · Kühlung 2 m³{separator}"
            )));
            assert!(csv.contains(&format!("Temperature{separator}°C{separator}")));
            assert!(csv.contains(&format!("Status{separator}{separator}")));
        }
        assert!(
            stream_table_tsv(&mut ed)
                .starts_with(&format!("Quantity\tUnits\t{id} · Kühlung 2 m³\t"))
        );
    }

    #[test]
    fn fraction_export_values_follow_the_unit_override() {
        use crate::units::{
            DecimalPreference, DisplayOptions, DisplayUnits, Quantity, UnitOverride,
        };
        use std::collections::BTreeMap;

        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.units = DisplayUnits::Si;
        ed.start_solve(None);
        ed.wait_for_solve();
        let id = ed.fs.streams().next().unwrap().id;
        let name = ed.fs.stream(id).unwrap().name.clone();
        let state = ed
            .results
            .as_mut()
            .unwrap()
            .streams
            .get_mut(&id)
            .unwrap()
            .state
            .as_mut()
            .unwrap();
        state.vapor_fraction = Some(0.425);
        state.mole_fractions[0] = 0.425;
        for (choice, symbol, value) in [
            (UnitOverride::ProcessMetric, "mol%", "42,5"),
            (UnitOverride::Si, "mol/mol", "0,425"),
        ] {
            ed.display_options = DisplayOptions::new(
                &BTreeMap::from([(Quantity::Fraction, choice)]),
                101_325.0,
                DecimalPreference::Comma.resolve(),
                3,
            );
            for separator in [';', '\t'] {
                let export = stream_table_export(&mut ed, separator, false);
                let column = export
                    .lines()
                    .next()
                    .unwrap()
                    .split(separator)
                    .position(|field| field == name)
                    .unwrap();
                for label in ["Vapor mole fraction", "x methane"] {
                    let row = export
                        .lines()
                        .find(|line| line.split(separator).next() == Some(label))
                        .unwrap();
                    let fields = row.split(separator).collect::<Vec<_>>();
                    assert_eq!(fields[1], symbol);
                    assert_eq!(fields[column], value);
                }
            }
        }
    }

    #[test]
    fn stream_table_rows_share_precision_with_exponent_exceptions() {
        for (row, expected) in [
            (
                [12_345.0, 1.2, -1.2, 0.0],
                ["12300", "1.20e0", "-1.20e0", "0"],
            ),
            (
                [12.345, 0.0012, -0.0012, 0.0],
                ["12.3", "1.20e-3", "-1.20e-3", "0.0"],
            ),
        ] {
            let decimals = table_decimals(row.into_iter(), 3);
            assert_eq!(
                row.map(|value| format_table_value(value, decimals, 3)),
                expected
            );
        }
        let row = [9.376_291, -123.456_789, 0.000_123_456_789, 0.0, f64::NAN];
        let decimals = table_decimals(row.into_iter(), crate::units::DEFAULT_TABLE_FIGURES);
        assert_eq!(decimals, 2);
        assert_eq!(
            row.map(|value| format_table_value(
                value,
                decimals,
                crate::units::DEFAULT_TABLE_FIGURES
            )),
            ["9.38", "-123.46", "1.2346e-4", "0.00", "—",]
        );
        assert_eq!(
            table_decimals([1e-10].into_iter(), crate::units::DEFAULT_TABLE_FIGURES),
            0
        );
        assert_eq!(
            table_decimals([1e10].into_iter(), crate::units::DEFAULT_TABLE_FIGURES),
            0
        );
        assert_eq!(
            table_decimals(
                [f64::NAN, 0.0].into_iter(),
                crate::units::DEFAULT_TABLE_FIGURES
            ),
            0
        );
    }

    #[test]
    fn stream_table_with_results_shorter_than_the_component_list_does_not_panic() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.start_solve(None);
        ed.wait_for_solve();
        // A package with one component more than the stored results, as in a
        // hand-edited file whose results were left in place.
        ed.package.as_mut().unwrap().components.push("extra".into());
        let tsv = stream_table_tsv(&mut ed);
        let extra = tsv
            .lines()
            .find_map(|line| line.strip_prefix("x extra\tmol%\t"))
            .unwrap();
        assert!(extra.split('\t').all(str::is_empty), "{tsv}");
    }
}
