//! Stream table (proposal section 4.2) and its tab-separated export.

use eframe::egui::{
    self, EventFilter, Key, Label, Modifiers, Rect, Response, RichText, ScrollArea, Sense, Ui,
    UiBuilder,
    accesskit::{Action, NodeId, Role},
};
use flowsheet_core::StreamId;

use super::presentation::{
    StreamColumn, StreamProperty, component_names, fraction_text, fraction_value, stream_columns,
};
use super::status_style;
use crate::editor::{Editor, ItemStatus, Selection};
use crate::symbols::Theme;
use crate::units::{DisplayUnits, format_value};

/// Stream table as tab-separated text with display units, a status row and
/// one row per property; empty cells where no value exists.
pub fn stream_table_tsv(ed: &mut Editor) -> String {
    let u = ed.units;
    let fps = ed.fingerprints();
    let cols = stream_columns(ed, &fps);
    let components = component_names(ed);
    let mut out = String::from("Stream\tUnit");
    for (_, c) in &cols {
        out.push('\t');
        out.push_str(&tsv_cell(c.name));
    }
    out.push_str("\nStatus\t");
    for (_, c) in &cols {
        out.push('\t');
        out.push_str(match c.status {
            Some(ItemStatus::Solved) => "solved",
            Some(ItemStatus::Warning) => "warning",
            Some(ItemStatus::Stale) => "stale",
            _ => "",
        });
    }
    for property in StreamProperty::TABLE {
        out.push('\n');
        out.push_str(property.label());
        out.push('\t');
        out.push_str(property.unit_symbol(u));
        for (_, c) in &cols {
            out.push('\t');
            if let Some(shown) = c.result.and_then(|r| property.display_value(r, u))
                && shown.is_finite()
            {
                out.push_str(&shown.to_string());
            }
        }
    }
    for (i, name) in components.iter().enumerate() {
        out.push_str(&format!("\nx {}\tmol/mol", tsv_cell(name)));
        for (_, c) in &cols {
            out.push('\t');
            if let Some(x) = c
                .result
                .and_then(|r| r.state.as_ref())
                .and_then(|s| fraction_value(&s.mole_fractions, i))
            {
                out.push_str(&x.to_string());
            }
        }
    }
    out.push('\n');
    out
}

/// Streams as columns, properties as rows (proposal section 4.2).
pub(super) fn stream_table(ui: &mut Ui, ed: &mut Editor) {
    let fps = ed.fingerprints();
    let theme = Theme::from_visuals(ui.visuals());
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
        ui.label(RichText::new("No streams yet.").weak());
        return;
    }
    let u = ed.units;
    let components = component_names(ed);
    let rows = [StreamRow::From, StreamRow::To, StreamRow::Status]
        .into_iter()
        .chain(StreamProperty::TABLE.map(StreamRow::Property))
        .chain(
            components
                .iter()
                .enumerate()
                .map(|(i, name)| StreamRow::Fraction(i, name)),
        )
        .collect::<Vec<_>>();
    let mut selection = ed.selection;
    ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        egui::Grid::new("stream_table")
            .striped(true)
            .min_col_width(70.0)
            .show(ui, |ui| {
                let focus_id = ui.make_persistent_id("result_focus");
                let remembered = ui.data_mut(|data| data.get_temp::<(usize, StreamId)>(focus_id));
                let mut active = remembered
                    .filter(|(row, id)| *row < rows.len() && cols.iter().any(|(s, _)| s == id))
                    .unwrap_or((0, cols[0].0));
                let mut headers = vec![
                    ui.strong("Quantity").accessible_name("Quantity"),
                    ui.strong("Units").accessible_name("Units"),
                ];
                for (id, c) in &cols {
                    let selected = selection == Some(Selection::Stream(*id));
                    let header = ui.selectable_label(selected, RichText::new(c.name).strong());
                    if header.clicked() {
                        selection = Some(Selection::Stream(*id));
                    }
                    headers.push(header);
                }
                for (col, header) in headers.iter().enumerate() {
                    set_cell_role(header, Role::ColumnHeader, 0, col);
                }
                let mut column_widths = headers[2..]
                    .iter()
                    .map(|header| header.rect.width().max(100.0))
                    .collect::<Vec<_>>();
                let mut row_nodes = vec![finish_row(ui, 0, &headers)];
                let mut cells = Vec::with_capacity(rows.len());
                for (row_index, row) in rows.iter().enumerate() {
                    let (quantity, units) = row.heading(u);
                    let heading = ui.label(&quantity).accessible_name(&quantity);
                    let unit =
                        ui.label(RichText::new(units).weak())
                            .accessible_name(if units == "–" {
                                "dimensionless"
                            } else {
                                units
                            });
                    let table_row = row_index + 1;
                    set_cell_role(&heading, Role::RowHeader, table_row, 0);
                    set_cell_role(&unit, Role::GridCell, table_row, 1);
                    let mut responses = vec![heading, unit];
                    for (col, (id, c)) in cols.iter().enumerate() {
                        let text = row.value(ed, *id, c, u, &theme);
                        let name = row.cell_name(c, &quantity, units, text.text(), solve_failed);
                        let cell_id = ui.next_auto_id();
                        // Only the active result joins the Tab order. AT can focus any cell.
                        let focus_requested = ui.input(|input| {
                            input.has_accesskit_action_request(cell_id, Action::Focus)
                        });
                        if focus_requested {
                            active = (row_index, *id);
                        }
                        let numeric =
                            matches!(row, StreamRow::Property(_) | StreamRow::Fraction(..));
                        let mut label = if numeric {
                            numeric_cell(ui, text, column_widths[col])
                        } else {
                            Label::new(text)
                        };
                        if active == (row_index, *id) {
                            label = label.sense(Sense::focusable_noninteractive());
                        }
                        let cell = ui.add(label);
                        if !numeric {
                            column_widths[col] = column_widths[col].max(cell.rect.width());
                        }
                        if focus_requested {
                            cell.request_focus();
                        }
                        if focus_requested || cell.gained_focus() {
                            cell.scroll_to_me(None);
                        }
                        set_cell_role(&cell, Role::GridCell, table_row, col + 2);
                        ui.ctx().accesskit_node_builder(cell.id, |node| {
                            node.set_label(name);
                            node.set_labelled_by(vec![
                                headers[col + 2].id.accesskit_id(),
                                responses[0].id.accesskit_id(),
                                responses[1].id.accesskit_id(),
                            ]);
                            node.remove_action(Action::Click);
                            node.add_action(Action::Focus);
                            node.add_action(Action::ScrollIntoView);
                        });
                        responses.push(cell);
                    }
                    row_nodes.push(finish_row(ui, table_row, &responses));
                    cells.push(responses);
                }
                if let Some((row, col)) = navigate_results(ui, &cells, cols.len()) {
                    active = (row, cols[col].0);
                    theme.focus_outline(ui, &cells[row][col + 2], -2.0);
                }
                ui.data_mut(|data| data.insert_temp(focus_id, active));
                // egui lays out the grid in a single Ui. Give its cells row parents
                // in the accessibility tree without changing the visual layout.
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(Role::Grid);
                    node.set_label("Stream results");
                    node.set_bounds(accessibility_bounds(ui.min_rect()));
                    node.set_row_count(row_nodes.len());
                    node.set_column_count(headers.len());
                    node.set_children(row_nodes);
                });
            });
    });
    ed.selection = selection;
}

enum StreamRow<'a> {
    From,
    To,
    Status,
    Property(StreamProperty),
    Fraction(usize, &'a str),
}

fn numeric_cell(ui: &mut Ui, text: RichText, width: f32) -> Label {
    // A Grid aligns widget bounds to the left. Pad the galley to the column
    // width so the value aligns to the right while keeping a single grid cell.
    let job = egui::WidgetText::from(text).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    let mut job = std::sync::Arc::unwrap_or_clone(job);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
    job.sections[0].leading_space = (width - galley.size().x).max(0.0);
    Label::new(ui.fonts_mut(|fonts| fonts.layout_job(job)))
}

impl StreamRow<'_> {
    fn heading(&self, u: DisplayUnits) -> (String, &'static str) {
        match self {
            Self::From => ("From".into(), ""),
            Self::To => ("To".into(), ""),
            Self::Status => ("Status".into(), ""),
            Self::Property(p) => (p.label().into(), p.unit_symbol(u)),
            Self::Fraction(_, name) => (format!("x {name}"), "mol/mol"),
        }
    }

    fn value(
        &self,
        ed: &Editor,
        id: StreamId,
        c: &StreamColumn<'_>,
        u: DisplayUnits,
        theme: &Theme,
    ) -> RichText {
        let value = match self {
            Self::From | Self::To => {
                let s = ed.fs.stream(id).expect("listed stream");
                let port = if matches!(self, Self::From) {
                    s.from
                } else {
                    s.to
                };
                return RichText::new(ed.fs.unit(port.unit).map_or("?", |u| &u.name));
            }
            Self::Status => {
                return c.status.map_or_else(
                    || RichText::new("—").weak(),
                    |s| {
                        let (glyph, label, color) = status_style(s, theme);
                        RichText::new(format!("{glyph} {label}")).color(color)
                    },
                );
            }
            Self::Property(p) => c
                .result
                .and_then(|r| p.display_value(r, u))
                .map(format_value),
            Self::Fraction(i, _) => c
                .result
                .and_then(|r| r.state.as_ref())
                .map(|s| fraction_text(&s.mole_fractions, *i)),
        };
        match value {
            Some(v) if v != "—" && c.status == Some(ItemStatus::Stale) => {
                RichText::new(v).monospace().italics().color(theme.stale)
            }
            Some(v) if v != "—" => RichText::new(v).monospace(),
            _ => RichText::new("—").monospace().weak(),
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
        let status = match c.status {
            Some(ItemStatus::Solved) => "Current result",
            Some(ItemStatus::Warning) => "Current result with warning",
            Some(ItemStatus::Stale) => "Stale result. Recalculation needed",
            _ => "No result",
        };
        let failure = if solve_failed
            && !matches!(c.status, Some(ItemStatus::Solved | ItemStatus::Warning))
        {
            ". Latest flowsheet solve failed"
        } else {
            ""
        };
        let stream = c.name;
        match self {
            Self::Status => format!("Stream {stream}, Status, {status}{failure}"),
            Self::From | Self::To => format!("Stream {stream}, {quantity}, {value}"),
            Self::Property(_) | Self::Fraction(..) => {
                let quantity = match self {
                    Self::Fraction(_, name) => format!("Mole fraction of {name}"),
                    _ => quantity.into(),
                };
                let units = if units == "–" {
                    "dimensionless"
                } else {
                    units
                };
                let reading = if value == "—" {
                    format!("No value ({units})")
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
    ui.end_row();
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

fn navigate_results(ui: &Ui, cells: &[Vec<Response>], columns: usize) -> Option<(usize, usize)> {
    let (row, col) = cells.iter().enumerate().find_map(|(row, cells)| {
        cells[2..]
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
    let target = &cells[next_row][next_col + 2];
    if (row, col) != (next_row, next_col) {
        target.request_focus();
        target.scroll_to_me(None);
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
    Some((next_row, next_col))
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
        assert!(lines[0].contains("bad name with breaks"));
        assert!(lines.iter().all(|l| l.split('\t').count() == columns));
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
        assert!(tsv.contains("\nx extra\tmol/mol"), "{tsv}");
    }
}
