//! Stream properties view: connections, results, phases and provenance.

use eframe::egui::{self, RichText, Ui};
use flowsheet_core::{PortMedium, PortRef, Stream, StreamId, UnitId};
use flowsheet_project::{StreamResult, format_utc};

use super::liquid_speciation;
use super::presentation::{
    StreamProperty, component_names, dry_mass_share, duty_text, fraction_value,
};
use super::{ProjectAction, result_value, result_warning, stale_notice};
use crate::editor::{Editor, ItemStatus, Selection};
use crate::ui_style::section_heading;
use crate::units::{Quantity, UnitDisplay, format_quantity, particle_bounds};

fn phase_readings(
    ui: &mut Ui,
    units: UnitDisplay,
    readings: impl Iterator<Item = Option<f64>> + Clone,
    missing: &str,
    stale: bool,
) {
    let decimals = units.table_decimals(readings.clone().flatten());
    for reading in readings {
        let text = reading.map_or_else(|| missing.to_owned(), |v| units.table_value(v, decimals));
        result_value(ui, text, stale);
    }
}

pub(super) fn stream_properties(
    ui: &mut Ui,
    ed: &mut Editor,
    id: StreamId,
) -> Option<ProjectAction> {
    let stream = ed.fs.stream(id).cloned()?;
    let energy = ed.fs.stream_medium(id) == Some(PortMedium::Energy);
    if energy {
        return energy_stream_properties(ui, ed, &stream);
    }
    let (from_unit, from) = endpoint(ed, stream.from);
    let (to_unit, to) = endpoint(ed, stream.to);
    egui::Grid::new(("stream", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("From");
            if ui.link(from).clicked() {
                ed.select(Some(Selection::Unit(from_unit)));
            }
            ui.end_row();
            ui.label("To");
            if ui.link(to).clicked() {
                ed.select(Some(Selection::Unit(to_unit)));
            }
            ui.end_row();
        });
    let fps = ed.fingerprints();
    let status = ed.stream_status(id, &fps);
    if status != Some(ItemStatus::Failed)
        && !ed
            .stream_presentation(id, &fps)
            .material
            .is_some_and(|r| r.state.is_none() && !r.particle_populations.is_empty())
    {
        crate::stream_phase::show(ui, ed, id, &fps);
    }
    section_heading(ui, "Results");
    let u = ed.display();
    let components = ed
        .stream_presentation(id, &fps)
        .material
        .and_then(|result| ed.package_library.get(&result.package_id?))
        .map_or_else(
            || component_names(ed),
            |entry| entry.selection.components.clone(),
        );
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let stale = status == Some(ItemStatus::Stale);
        if stale {
            stale_notice(ui, ed);
        }
        let result = ed.stream_presentation(id, &fps);
        if let Some(reason) = result.diagnostic {
            ui.label(crate::component_display::diagnostic_component_names(reason));
            return;
        }
        let Some(r) = result.material else {
            if stale {
                ui.label("Solve again to calculate values for the updated components.");
            } else {
                ui.label(RichText::new("Not solved — no values.").weak());
            }
            return;
        };
        let speciation = liquid_speciation::descriptor(ed, Some(r));
        let row = |ui: &mut Ui, label: &str, text: String| {
            ui.label(label);
            result_value(ui, text, stale);
            ui.end_row();
        };
        egui::Grid::new(("stream_results", id))
            .num_columns(2)
            .show(ui, |ui| {
                for property in StreamProperty::PANEL_FLOWS {
                    let label = if r.particle_populations.is_empty() {
                        property.label()
                    } else if property == StreamProperty::MolarFlow {
                        "Carrier molar flow"
                    } else {
                        "Total mass flow"
                    };
                    row(ui, label, property.table_text(r, u));
                }
                if r.state.is_some() {
                    for property in StreamProperty::PANEL_STATE {
                        row(ui, property.label(), property.table_text(r, u));
                    }
                }
            });
        particle_results(ui, r, u, stale);
        let Some(s) = &r.state else {
            if r.upstream_package_id.is_some() {
                ui.collapsing("Diagnostics and provenance", |ui| {
                    package_provenance(ui, ed, r)
                });
            }
            if r.particle_populations.is_empty() {
                ui.label(
                    RichText::new("Absent phase: zero flow and no thermodynamic state.").weak(),
                );
            }
            return;
        };
        if let Some(descriptor) = speciation {
            liquid_speciation::show(ui, descriptor, r, &s.phases, u, stale);
        }
        ui.add_space(6.0);
        egui::Grid::new(("phases", id))
            .num_columns(s.phases.len() + 2)
            .striped(true)
            .show(ui, |ui| {
                ui.label("");
                ui.strong("Overall");
                for p in &s.phases {
                    ui.strong(&p.label);
                }
                ui.end_row();
                ui.label(format!(
                    "Phase mole fraction ({})",
                    u.mole_fraction_symbol()
                ));
                ui.label("");
                phase_readings(
                    ui,
                    u,
                    s.phases.iter().map(|p| {
                        (!p.label.eq_ignore_ascii_case("supercritical"))
                            .then(|| u.si_to_display(Quantity::Fraction, p.fraction))
                    }),
                    "Unavailable",
                    stale,
                );
                ui.end_row();
                ui.label(format!("Density, {}", u.symbol(Quantity::Density)));
                ui.label("");
                phase_readings(
                    ui,
                    u,
                    s.phases
                        .iter()
                        .map(|p| Some(u.si_to_display(Quantity::Density, p.density_kg_m3))),
                    "Unavailable",
                    stale,
                );
                ui.end_row();
                ui.label("Z");
                ui.label("");
                phase_readings(
                    ui,
                    u,
                    s.phases.iter().map(|p| Some(p.compressibility)),
                    "Unavailable",
                    stale,
                );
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
                    phase_readings(ui, u, s.phases.iter().map(property), "Unavailable", stale);
                    ui.end_row();
                }
                for (i, id) in components.iter().enumerate() {
                    let component = crate::component_display::ComponentDisplay::new(id);
                    ui.label(format!(
                        "{} mole fraction ({})",
                        component.label(),
                        u.mole_fraction_symbol()
                    ));
                    phase_readings(
                        ui,
                        u,
                        std::iter::once(fraction_value(&s.mole_fractions, i, u)).chain(
                            s.phases
                                .iter()
                                .map(|p| fraction_value(&p.mole_fractions, i, u)),
                        ),
                        "—",
                        stale,
                    );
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
                        "Recycle: {} iterations, max scaled residual {}",
                        r.iterations,
                        u.decimal().format(format!("{:.2e}", r.max_scaled_residual))
                    ));
                    for (id, residual) in &r.tears {
                        let label = ed.fs.stream(StreamId(*id)).map_or_else(
                            || format!("S{id}"),
                            |stream| crate::canvas::stream_full_label(&ed.fs, stream),
                        );
                        ui.label(format!(
                            "Tear {label}: {}",
                            u.decimal().format(format!("{residual:.2e}"))
                        ));
                    }
                }
                package_provenance(ui, ed, r);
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
                if let Some(descriptor) = speciation {
                    liquid_speciation::verification(ui, descriptor, p, u, stale);
                }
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
    None
}

fn package_provenance(ui: &mut Ui, ed: &Editor, result: &StreamResult) {
    if let Some(source) = result.upstream_package_id {
        let destination = result
            .package_id
            .unwrap_or(flowsheet_core::PackageId::DEFAULT);
        ui.label(format!("Source package: {}", ed.package_name(source)));
        ui.label(format!(
            "Destination package: {}",
            ed.package_name(destination)
        ));
    } else if let Some(id) = result.package_id {
        ui.label(format!("Property package: {}", ed.package_name(id)));
    }
}

pub(super) fn particle_results(ui: &mut Ui, r: &StreamResult, u: UnitDisplay, stale: bool) {
    if r.particle_populations.is_empty() {
        return;
    }
    if let Some(h) = r.enthalpy_flow_w {
        ui.label("Total enthalpy flow");
        result_value(ui, format_quantity(u, Quantity::Duty, h), stale);
    }
    for (i, p) in r.particle_populations.iter().enumerate() {
        let inventory = &p.inventory;
        ui.push_id(("particle_result", i), |ui| {
            ui.collapsing(&inventory.name, |ui| {
                let row = |ui: &mut Ui, label: &str, value: String| {
                    ui.label(label);
                    result_value(ui, value, stale);
                    ui.end_row();
                };
                egui::Grid::new("inventory").num_columns(2).show(ui, |ui| {
                    for (label, quantity, value) in [
                        (
                            "Particle temperature",
                            Quantity::Temperature,
                            inventory.temperature_k,
                        ),
                        ("Dry mass flow", Quantity::MassFlow, p.dry_mass_flow_kg_s),
                        (
                            "Retained liquid flow",
                            Quantity::MassFlow,
                            p.retained_mass_flow_kg_s,
                        ),
                        ("Dry enthalpy flow", Quantity::Duty, p.dry_enthalpy_flow_w),
                        (
                            "Retained enthalpy flow",
                            Quantity::Duty,
                            p.retained_enthalpy_flow_w,
                        ),
                    ] {
                        row(ui, label, format_quantity(u, quantity, value));
                    }
                    for (id, mass) in &inventory.retained_liquid_kg_s {
                        row(
                            ui,
                            &format!("Retained {id}"),
                            format_quantity(u, Quantity::MassFlow, *mass),
                        );
                    }
                    if let Some(fractions) = &p.bin_mass_fractions {
                        row(
                            ui,
                            "Size distribution",
                            "Share of population dry mass".into(),
                        );
                        for (i, (&fraction, edge)) in fractions
                            .iter()
                            .zip(inventory.mesh_edges_m.windows(2))
                            .enumerate()
                        {
                            let bounds = particle_bounds(u, edge[0], edge[1]);
                            row(
                                ui,
                                &format!("Bin {} ({bounds})", i + 1),
                                dry_mass_share(fraction, u),
                            );
                        }
                    } else {
                        let description = if p.dry_mass_flow_kg_s == 0.0 {
                            "Undefined at zero dry mass"
                        } else {
                            "Bulk, size unknown"
                        };
                        row(ui, "Size distribution", description.into());
                    }
                    for constituent in &inventory.dry_constituents {
                        for (i, mass) in constituent.class_mass_kg_s.iter().enumerate() {
                            let label = if inventory.mesh_edges_m.is_empty() {
                                constituent.component.clone()
                            } else {
                                format!("{} bin {}", constituent.component, i + 1)
                            };
                            row(ui, &label, format_quantity(u, Quantity::MassFlow, *mass));
                        }
                    }
                });
                ui.collapsing("Particle properties and provenance", |ui| {
                    ui.label(&p.dry_enthalpy_reference);
                    if let Some(liquid) = &p.retained_liquid_state {
                        ui.label(format!(
                            "Retained liquid enthalpy reference {}",
                            liquid.caloric_reference
                        ));
                        ui.label(format!(
                            "{} ({}) · {} ({})",
                            liquid.model, liquid.model_version, liquid.data, liquid.data_version
                        ));
                        ui.label(format!("Retained liquid validity {}", liquid.validity));
                        if liquid.inferred_regression_interval {
                            ui.label("The interaction regression interval is inferred.");
                        }
                        result_value(
                            ui,
                            format_quantity(u, Quantity::Pressure, liquid.pressure_pa),
                            stale,
                        );
                    }
                    for (id, data) in &p.dry_properties {
                        ui.strong(id);
                        ui.label(format!(
                            "{} · {} ({})",
                            data.method, data.source, data.data_version
                        ));
                        ui.label(format!(
                            "Temperature validity {}–{} K",
                            data.temperature_range_k[0], data.temperature_range_k[1]
                        ));
                        result_value(ui, format!("Cp {} J/kg K", u.value(data.cp_j_kg_k)), stale);
                        let density = data.density_kg_m3.map_or_else(
                            || "Unavailable".into(),
                            |rho| format_quantity(u, Quantity::Density, rho),
                        );
                        result_value(ui, format!("Solid density {density}"), stale);
                        let formation = data.formation_enthalpy_j_kg.map_or_else(
                            || "Unavailable".into(),
                            |h| format!("{} J/kg", u.value(h)),
                        );
                        result_value(
                            ui,
                            format!("Standard formation enthalpy {formation}"),
                            stale,
                        );
                    }
                });
            });
        });
    }
}

/// Connections and duty of an energy stream (#171).
fn energy_stream_properties(
    ui: &mut Ui,
    ed: &mut Editor,
    stream: &Stream,
) -> Option<ProjectAction> {
    let id = stream.id;
    let (from_unit, from) = endpoint(ed, stream.from);
    let (to_unit, to) = endpoint(ed, stream.to);
    egui::Grid::new(("energy_stream", id))
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("From");
            if ui.link(from).clicked() {
                ed.select(Some(Selection::Unit(from_unit)));
            }
            ui.end_row();
            ui.label("To");
            if ui.link(to).clicked() {
                ed.select(Some(Selection::Unit(to_unit)));
            }
            ui.end_row();
        });
    let action = super::energy::utility_field(ui, ed, id);
    let fps = ed.fingerprints();
    let status = ed.stream_status(id, &fps);
    section_heading(ui, "Results");
    let u = ed.display();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let stale = status == Some(ItemStatus::Stale);
        if stale {
            stale_notice(ui, ed);
        }
        let result = ed.stream_presentation(id, &fps);
        if let Some(reason) = result.diagnostic {
            ui.label(reason);
            return;
        }
        let Some(r) = result.energy else {
            ui.label(RichText::new("Not solved — no values.").weak());
            return;
        };
        egui::Grid::new(("energy_stream_results", id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Duty (positive along stream)");
                let text = duty_text(r.duty_w, u);
                if stale {
                    result_value(ui, text, true);
                } else {
                    super::energy::energy_value(
                        ui,
                        &text,
                        super::energy::duty_is_specified(ed, stream),
                    );
                }
                ui.end_row();
            });
    });
    let result = ed.stream_presentation(id, &fps);
    let current_duty = result
        .energy
        .filter(|_| result.diagnostic.is_none() && result.status == Some(ItemStatus::Solved));
    super::energy::utility_results(ui, ed, id, &fps, current_duty);
    super::energy::cooler_sizing::show(ui, ed, id, &fps);
    ui.add_space(12.0);
    action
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
