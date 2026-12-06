//! Stream properties view: connections, results, phases and provenance.

use eframe::egui::{self, RichText, Ui};
use flowsheet_core::{PortMedium, PortRef, Stream, StreamId, UnitId};
use flowsheet_project::format_utc;

use super::presentation::{StreamProperty, component_names, fraction_text, stream_result};
use super::{result_warning, status_line, value_text};
use crate::canvas::stream_tag_name;
use crate::editor::{Editor, ItemStatus, Selection};
use crate::ui_style::section_heading;
use crate::units::{DisplayUnitsExt, Quantity, format_quantity, format_value};

pub(super) fn stream_properties(ui: &mut Ui, ed: &mut Editor, id: StreamId) {
    let Some(stream) = ed.fs.stream(id).cloned() else {
        return;
    };
    let mut name = stream.name.clone();
    ui.horizontal(|ui| {
        let label = ui.label("Stream");
        let width = ui.available_width().min(190.0);
        let tag = ui
            .add(egui::TextEdit::singleline(&mut name).desired_width(width))
            .labelled_by(label.id)
            .on_hover_text(&stream.name);
        if tag.changed() {
            ed.rename(Selection::Stream(id), name.clone(), Some(tag.id));
        }
    });
    let energy = ed.fs.stream_medium(id) == Some(PortMedium::Energy);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(if energy {
                "Energy stream"
            } else {
                "Material stream"
            })
            .weak(),
        );
        let tag = stream_tag_name(&ed.fs, ed.fs.stream(id).unwrap());
        if tag != name {
            ui.separator();
            ui.label(format!("Canvas tag {tag}"));
        }
    });
    if energy {
        energy_stream_properties(ui, ed, &stream);
        return;
    }
    let (from_unit, from) = endpoint(ed, stream.from);
    let (to_unit, to) = endpoint(ed, stream.to);
    egui::Grid::new(("stream", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("From");
            if ui.link(from).clicked() {
                ed.selection = Some(Selection::Unit(from_unit));
            }
            ui.end_row();
            ui.label("To");
            if ui.link(to).clicked() {
                ed.selection = Some(Selection::Unit(to_unit));
            }
            ui.end_row();
        });
    let fps = ed.fingerprints();
    crate::stream_phase::show(ui, ed, id, &fps);
    section_heading(ui, "Results");
    let u = ed.units;
    let components = component_names(ed);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let Some((status, r)) = stream_result(ed, id, &fps) else {
            if ed.stream_status(id, &fps) == Some(ItemStatus::Stale) {
                status_line(ui, ItemStatus::Stale);
                ui.label("Solve again to calculate values for the updated components.");
            } else {
                ui.label(RichText::new("Not solved — no values.").weak());
            }
            return;
        };
        status_line(ui, status);
        let stale = status == ItemStatus::Stale;
        let row = |ui: &mut Ui, label: &str, text: String| {
            ui.label(label);
            ui.label(value_text(text, stale));
            ui.end_row();
        };
        egui::Grid::new(("stream_results", id))
            .num_columns(2)
            .show(ui, |ui| {
                for property in StreamProperty::PANEL_FLOWS {
                    row(ui, property.label(), property.panel_text(r, u));
                }
                if r.state.is_some() {
                    for property in StreamProperty::PANEL_STATE {
                        row(ui, property.label(), property.panel_text(r, u));
                    }
                }
            });
        let Some(s) = &r.state else {
            ui.label(RichText::new("Absent phase: zero flow and no thermodynamic state.").weak());
            return;
        };
        ui.add_space(6.0);
        egui::Grid::new(("phases", id))
            .num_columns(s.phases.len() + 1)
            .striped(true)
            .show(ui, |ui| {
                ui.label("");
                ui.strong("Overall");
                for p in &s.phases {
                    ui.strong(&p.label);
                }
                ui.end_row();
                ui.label("Fraction");
                ui.label("");
                for p in &s.phases {
                    ui.label(value_text(format_value(p.fraction), stale));
                }
                ui.end_row();
                ui.label(format!("Density, {}", u.symbol(Quantity::Density)));
                ui.label("");
                for p in &s.phases {
                    ui.label(value_text(format_value(p.density_kg_m3), stale));
                }
                ui.end_row();
                ui.label("Z");
                ui.label("");
                for p in &s.phases {
                    ui.label(value_text(format_value(p.compressibility), stale));
                }
                ui.end_row();
                type PhaseProperty = fn(&flowsheet_project::PhaseResult) -> Option<f64>;
                let properties: [(&str, PhaseProperty); 6] = [
                    ("Cp (J/mol K)", |p| p.cp_j_mol_k),
                    ("Cv (J/mol K)", |p| p.cv_j_mol_k),
                    ("Speed of sound (m/s)", |p| p.speed_of_sound_m_s),
                    ("Viscosity (Pa s)", |p| p.dynamic_viscosity_pa_s),
                    ("Thermal conductivity (W/m K)", |p| {
                        p.thermal_conductivity_w_m_k
                    }),
                    ("Surface tension (N/m)", |p| p.surface_tension_n_m),
                ];
                for (label, property) in properties {
                    ui.label(label);
                    ui.label("");
                    for phase in &s.phases {
                        let text =
                            property(phase).map_or_else(|| "Unavailable".to_owned(), format_value);
                        ui.label(value_text(text, stale));
                    }
                    ui.end_row();
                }
                for (i, c) in components.iter().enumerate() {
                    ui.label(format!("x {c}"));
                    ui.label(value_text(fraction_text(&s.mole_fractions, i), stale));
                    for p in &s.phases {
                        ui.label(value_text(fraction_text(&p.mole_fractions, i), stale));
                    }
                    ui.end_row();
                }
            });
        for w in &r.warnings {
            result_warning(ui, w, stale);
        }
        ui.collapsing("Diagnostics and provenance", |ui| {
            if let Some(results) = ed.result_values() {
                let p = r.provenance.as_ref().unwrap_or(&results.provenance);
                if let Some(r) = &results.recycle {
                    ui.label(format!(
                        "Recycle: {} iterations, max scaled residual {:.2e}",
                        r.iterations, r.max_scaled_residual
                    ));
                    for (id, residual) in &r.tears {
                        ui.label(format!("Tear S{id}: {residual:.2e}"));
                    }
                }
                ui.label(format!("Model {} ({})", p.model, p.model_version));
                ui.label(format!("Data {} ({})", p.data, p.data_version));
                if let Some(reference) = &p.caloric_reference {
                    ui.label(format!("Caloric reference {reference}"));
                }
                ui.label(format!(
                    "{} · solved {}",
                    p.engine,
                    format_utc(results.solved_at_unix_s)
                ));
            }
            ui.label(format!(
                "Iterations {}, max |ln f residual| {:.1e}",
                s.iterations, s.max_ln_fugacity_residual
            ));
            for p in &s.phases {
                ui.label(format!("{} phase validity: {}", p.label, p.validity));
                if let Some(t) = &p.transport {
                    ui.label(format!(
                        "{} phase transport: {} ({}), data {}, {}",
                        p.label,
                        t.regime.as_deref().unwrap_or("not evaluated"),
                        t.method.as_deref().unwrap_or("no method"),
                        t.data.as_deref().unwrap_or("none"),
                        t.validity.as_deref().unwrap_or("unavailable")
                    ));
                    for reason in &t.unavailable {
                        ui.label(RichText::new(format!("Unavailable {reason}")).small());
                    }
                }
            }
            for d in &s.diagnostics {
                ui.label(RichText::new(d).small());
            }
        });
    });
    ui.add_space(12.0);
    if ui.button("Delete stream").clicked() {
        ed.delete_selection();
    }
}

/// Connections and duty of an energy stream (#171).
fn energy_stream_properties(ui: &mut Ui, ed: &mut Editor, stream: &Stream) {
    let id = stream.id;
    let (from_unit, from) = endpoint(ed, stream.from);
    let (to_unit, to) = endpoint(ed, stream.to);
    egui::Grid::new(("energy_stream", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("From");
            if ui.link(from).clicked() {
                ed.selection = Some(Selection::Unit(from_unit));
            }
            ui.end_row();
            ui.label("To");
            if ui.link(to).clicked() {
                ed.selection = Some(Selection::Unit(to_unit));
            }
            ui.end_row();
        });
    super::energy::utility_field(ui, ed, id);
    let fps = ed.fingerprints();
    let status = ed.stream_status(id, &fps);
    section_heading(ui, "Results");
    let u = ed.units;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (Some(status), Some(r)) = (
            status,
            ed.result_values().and_then(|r| r.energy_streams.get(&id)),
        ) else {
            ui.label(RichText::new("Not solved — no values.").weak());
            return;
        };
        status_line(ui, status);
        egui::Grid::new(("energy_stream_results", id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Duty (positive along stream)");
                ui.label(value_text(
                    format_quantity(u, Quantity::Duty, r.duty_w),
                    status == ItemStatus::Stale,
                ));
                ui.end_row();
            });
    });
    let current_duty = ed
        .result_values()
        .and_then(|results| results.energy_streams.get(&id))
        .filter(|_| {
            status == Some(ItemStatus::Solved)
                && !ed.unit_failed(from_unit, &fps)
                && !ed.unit_failed(to_unit, &fps)
        });
    super::energy::utility_results(ui, ed, id, &fps, current_duty);
    ui.add_space(12.0);
    if ui.button("Delete stream").clicked() {
        ed.delete_selection();
    }
}

pub(super) fn endpoint(ed: &Editor, port: PortRef) -> (UnitId, String) {
    let unit_name = ed
        .fs
        .unit(port.unit)
        .map(|u| u.name.as_str())
        .unwrap_or("?");
    let port_name = ed.fs.port_spec(port).map(|p| p.name).unwrap_or("?");
    (port.unit, format!("{unit_name} · {port_name}"))
}
