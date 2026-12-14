use eframe::egui::{
    self, Label, Rect, RichText, Sense, Stroke, StrokeKind, Ui, accesskit::Role, pos2, vec2,
};
use flowsheet_core::StreamId;
use flowsheet_project::Fingerprints;
use property_packages::{CubicSaturationKind, EnvelopeStop, PhaseEnvelope};

use super::{BRANCHES, STEP_K, Source, StreamPhase, Traces};
use crate::app::commands::CommandId;
use crate::canvas::stream_tag_name;
use crate::editor::Editor;
use crate::panels::{
    accessibility_bounds, finish_row, project_section, set_cell_role, show_project_section,
};
use crate::symbols::Theme;
use crate::ui_style::calculated_cell_text;
use crate::units::{Quantity, UnitDisplay, format_quantity};

pub(crate) fn show(ui: &mut Ui, ed: &mut Editor, id: StreamId, fps: &Fingerprints) {
    ui.push_id(("stream_phase", ed.project_generation, id), |ui| {
        let reveal = !ui.is_sizing_pass() && ed.stream_phase.reveal == Some(id);
        if reveal {
            ed.stream_phase.reveal = None;
        }
        show_project_section(ui, "Stream phase plot", reveal, |ui| {
            let source = match ed.stream_phase_source(id, fps) {
                Ok(source) => source,
                Err(reason) => {
                    ui.label(reason);
                    return;
                }
            };
            let tag = stream_tag_name(&ed.fs, ed.fs.stream(id).expect("selected stream"));
            show_source(ui, &tag, source, ed.display(), &mut ed.stream_phase);
        });
    });
}

fn show_source(
    ui: &mut Ui,
    tag: &str,
    source: Source,
    units: UnitDisplay,
    phase: &mut StreamPhase,
) {
    let theme = Theme::for_ui(ui);
    let operating_point = [source.key.temperature_k, source.key.pressure_pa];
    ui.strong(format!(
        "{tag} · {}",
        source.package.selection().variant.descriptor().display_name
    ));
    if let Some((key, _)) = &phase.job {
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            ui.label(if key.as_ref() == Some(&source.key) {
                "Calculating stream phase plot…"
            } else {
                "Waiting for the previous phase calculation to finish."
            });
        });
    }
    let result = phase.result.as_ref().filter(|(key, _)| key == &source.key);
    if let Some((_, Err(error))) = result {
        ui.colored_label(theme.error, error);
    }
    ui.label(format!(
        "Operating point · {} · {}",
        format_quantity(units, Quantity::Temperature, operating_point[0]),
        pressure_range(units, [operating_point[1]; 2])
    ));
    ui.label(concat!(
        "Bounded sampled branches for the solved stream’s overall mole fractions. ",
        "Near-critical and retrograde continuation are outside the scope."
    ));
    ui.label(format!(
        "Search · {} · {} · up to {} per step",
        range(
            units,
            Quantity::Temperature,
            [
                source.bounds.minimum_temperature_k,
                source.bounds.maximum_temperature_k
            ]
        ),
        pressure_range(
            units,
            [
                source.bounds.minimum_pressure_pa,
                source.bounds.maximum_pressure_pa
            ]
        ),
        format_quantity(units, Quantity::TemperatureDifference, STEP_K)
    ));
    let command = CommandId::CalculatePhasePlot.command();
    let run = command.button(ui, command.label, phase.command_reason());
    if run.gained_focus() {
        run.scroll_to_me(None);
    }
    theme.focus_outline(ui, &run, -2.0);
    if run.clicked() {
        phase.start(source, ui.ctx());
    } else if let Some((_, Ok(traces))) = result {
        show_traces(ui, traces, operating_point, units, &theme);
    }
}

fn branch_label(kind: CubicSaturationKind) -> &'static str {
    match kind {
        CubicSaturationKind::Bubble => "Bubble",
        CubicSaturationKind::Dew => "Dew",
    }
}

fn range(units: UnitDisplay, quantity: Quantity, [low, high]: [f64; 2]) -> String {
    if low == high {
        return format_quantity(units, quantity, low);
    }
    let low = units.value(units.si_to_display(quantity, low));
    format!("{low} to {}", format_quantity(units, quantity, high))
}

fn pressure_range(units: UnitDisplay, pressures: [f64; 2]) -> String {
    format!(
        "{} {}",
        units.pressure_label(),
        range(units, Quantity::Pressure, pressures)
    )
}

fn show_traces(
    ui: &mut Ui,
    traces: &Traces,
    operating_point: [f64; 2],
    units: UnitDisplay,
    theme: &Theme,
) {
    let branches: Vec<_> = traces
        .iter()
        .filter_map(|trace| trace.as_ref().ok())
        .collect();
    if branches.iter().any(|branch| !branch.points.is_empty()) {
        chart(ui, &branches, operating_point, units, theme);
    }
    for (kind, trace) in BRANCHES.into_iter().zip(traces) {
        let label = branch_label(kind);
        match trace {
            Ok(trace) => branch_summary(ui, label, trace, units, theme),
            Err(error) => {
                ui.colored_label(theme.error, format!("{label} branch unavailable. {error}"));
            }
        }
    }
    if branches.iter().any(|branch| !branch.points.is_empty()) {
        project_section(ui, "Phase plot data", |ui| {
            results_table(ui, &branches, units, theme)
        });
    }
}

fn branch_summary(
    ui: &mut Ui,
    label: &str,
    trace: &PhaseEnvelope,
    units: UnitDisplay,
    theme: &Theme,
) {
    if let (Some(t), Some(p)) = (
        trace.supported_temperature_range_k,
        trace.supported_pressure_range_pa,
    ) {
        ui.label(format!(
            "{label} · {} verified samples · {} · {}",
            trace.points.len(),
            range(units, Quantity::Temperature, t),
            pressure_range(units, p)
        ));
    } else {
        ui.label(format!("{label} · No verified samples"));
    }
    let (temperature, reason, diagnostic) = match &trace.stop {
        EnvelopeStop::RequestedRangeComplete => {
            ui.label(format!(
                "{label} branch reached the end of the requested range."
            ));
            return;
        }
        EnvelopeStop::NearCritical {
            temperature_k,
            diagnostic,
        } => (*temperature_k, "near-critical guard", diagnostic),
        EnvelopeStop::UnverifiedBoundary {
            temperature_k,
            diagnostic,
        } => (*temperature_k, "unverified boundary", diagnostic),
    };
    ui.colored_label(
        theme.warning,
        format!(
            "{label} branch stopped at {} ({reason}). {diagnostic}",
            format_quantity(units, Quantity::Temperature, temperature)
        ),
    );
}

fn chart(
    ui: &mut Ui,
    branches: &[&PhaseEnvelope],
    operating_point: [f64; 2],
    units: UnitDisplay,
    theme: &Theme,
) {
    let (mut low, mut high) = (operating_point, operating_point);
    for point in branches.iter().flat_map(|branch| &branch.points) {
        for (axis, value) in [point.temperature_k, point.pressure_pa]
            .into_iter()
            .enumerate()
        {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    }
    let y = pressure_range(units, [low[1], high[1]]);
    let x = format!(
        "Temperature · {}",
        range(units, Quantity::Temperature, [low[0], high[0]])
    );
    ui.label(&y);
    let width = ui.available_width().clamp(0.0, 360.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 120.0), Sense::hover());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(Role::Image);
        node.set_label(format!(
            "Bounded sampled branches. {y} vs {x}. Phase plot data lists the samples."
        ));
    });
    let painter = ui.painter_at(rect);
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme.muted), StrokeKind::Inside);
    let inner = rect.shrink(7.0);
    let position = |temperature, pressure| {
        let proportion = |value, axis: usize| {
            if high[axis] == low[axis] {
                0.5
            } else {
                ((value - low[axis]) / (high[axis] - low[axis])) as f32
            }
        };
        pos2(
            inner.left() + proportion(temperature, 0) * inner.width(),
            inner.bottom() - proportion(pressure, 1) * inner.height(),
        )
    };
    // Discrete sample markers also handle one-point and coincident (pure
    // component) branches without implying a continuous boundary.
    for branch in branches {
        for point in &branch.points {
            let center = position(point.temperature_k, point.pressure_pa);
            match branch.kind {
                CubicSaturationKind::Bubble => painter.circle_filled(center, 2.4, theme.select),
                CubicSaturationKind::Dew => painter.rect_stroke(
                    Rect::from_center_size(center, vec2(8.0, 8.0)),
                    0.0,
                    Stroke::new(1.1, theme.line),
                    StrokeKind::Inside,
                ),
            };
        }
    }
    let center = position(operating_point[0], operating_point[1]);
    for delta in [vec2(5.0, 5.0), vec2(5.0, -5.0)] {
        painter.line_segment([center - delta, center + delta], Stroke::new(2.0, theme.ok));
    }
    ui.label(x);
    ui.label("Circle · Bubble    Square · Dew    × · Operating point");
}

fn results_table(ui: &mut Ui, branches: &[&PhaseEnvelope], units: UnitDisplay, theme: &Theme) {
    let temperatures = branches
        .iter()
        .flat_map(|branch| &branch.points)
        .map(|point| units.si_to_display(Quantity::Temperature, point.temperature_k));
    let pressures = branches
        .iter()
        .flat_map(|branch| &branch.points)
        .map(|point| units.si_to_display(Quantity::Pressure, point.pressure_pa));
    let t_decimals = units.table_decimals(temperatures);
    let p_decimals = units.table_decimals(pressures);
    egui::Grid::new("phase_plot_data")
        .striped(true)
        .max_col_width((ui.available_width() / 3.0 - 8.0).max(56.0))
        .show(ui, |ui| {
            let t_unit = units.symbol(Quantity::Temperature);
            let p_unit = units.symbol(Quantity::Pressure);
            let pressure_label = units.pressure_label();
            let headers = [
                "Sample".into(),
                format!("Temperature ({t_unit})"),
                format!("{pressure_label} ({p_unit})"),
            ]
            .map(|title| {
                ui.add(Label::new(RichText::new(&title).strong()).wrap())
                    .accessible_name(title)
            });
            for (column, header) in headers.iter().enumerate() {
                set_cell_role(header, Role::ColumnHeader, 0, column);
            }
            let mut rows = vec![finish_row(ui, 0, &headers)];
            for branch in branches {
                for (index, point) in branch.points.iter().enumerate() {
                    let name = format!("{} {}", branch_label(branch.kind), index + 1);
                    let temperature = units.table_value(
                        units.si_to_display(Quantity::Temperature, point.temperature_k),
                        t_decimals,
                    );
                    let pressure = units.table_value(
                        units.si_to_display(Quantity::Pressure, point.pressure_pa),
                        p_decimals,
                    );
                    let heading = ui
                        .add(Label::new(&name).sense(Sense::focusable_noninteractive()))
                        .accessible_name(name);
                    if heading.gained_focus() {
                        heading.scroll_to_me(None);
                    }
                    theme.focus_outline(ui, &heading, -2.0);
                    let description = format!(
                        "Temperature {temperature} {t_unit}. {pressure_label} {pressure} {p_unit}."
                    );
                    ui.ctx().accesskit_node_builder(heading.id, |node| {
                        node.set_description(description)
                    });
                    let cells = [
                        heading,
                        ui.label(calculated_cell_text(ui, &temperature, false))
                            .accessible_name(format!("{temperature} {t_unit}")),
                        ui.label(calculated_cell_text(ui, &pressure, false))
                            .accessible_name(format!("{pressure} {p_unit}")),
                    ];
                    let row = rows.len();
                    for (column, cell) in cells.iter().enumerate() {
                        let role = if column == 0 {
                            Role::RowHeader
                        } else {
                            Role::Cell
                        };
                        set_cell_role(cell, role, row, column);
                        ui.ctx().accesskit_node_builder(cell.id, |node| {
                            node.set_labelled_by(vec![headers[column].id.accesskit_id()]);
                        });
                    }
                    rows.push(finish_row(ui, row, &cells));
                }
            }
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::Table);
                node.set_label("Stream phase plot data");
                node.set_bounds(accessibility_bounds(ui.min_rect()));
                node.set_row_count(rows.len());
                node.set_column_count(headers.len());
                node.set_children(rows);
            });
        });
}
