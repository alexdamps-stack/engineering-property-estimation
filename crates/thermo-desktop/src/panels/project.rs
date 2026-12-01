//! Project properties view: file, property package and provenance.

use eframe::egui::{self, RichText, Ui};
use flowsheet_project::PackageSelection;

use super::ProjectAction;
use crate::editor::Editor;
use crate::model_edit::embedded_interactions;
use crate::ui_style::{SECTION_SPACE, section_heading};
use crate::units::{DisplayUnits, Quantity, format_quantity};

pub(crate) fn project_properties(ui: &mut Ui, ed: &mut Editor) -> Option<ProjectAction> {
    ui.heading(RichText::new("Project").strong());
    ui.label(
        RichText::new(match &ed.path {
            Some(p) => p.display().to_string(),
            None => "Not saved yet.".into(),
        })
        .small()
        .weak(),
    );
    let Some(package) = ed.package.clone() else {
        ui.add_space(SECTION_SPACE);
        ui.label("No property package selected.");
        ui.label(
            RichText::new(
                "Choose components and a property package in New project, \
                 or use Open to load a flowsheet file.",
            )
            .small()
            .weak(),
        );
        return ui
            .button("New project…")
            .clicked()
            .then_some(ProjectAction::New);
    };
    section_heading(ui, "Property package");
    let mut action = None;
    egui::Grid::new("package")
        .num_columns(2)
        .max_col_width(220.0)
        .show(ui, |ui| {
            ui.label("Current model");
            ui.vertical(|ui| {
                ui.strong(package.variant.label());
                let change = ui.button("Change model");
                if change.clicked() {
                    action = Some(ProjectAction::ChangeModel(change.id));
                }
            });
            ui.end_row();
            ui.label("Components");
            ui.vertical(|ui| {
                ui.add(egui::Label::new(package.components.join(", ")).wrap());
                let edit = ui.button("Edit components");
                if edit.clicked() {
                    action = Some(ProjectAction::EditComponents(edit.id));
                }
            });
            ui.end_row();
            ui.label("Interactions");
            ui.label(embedded_interactions(package.variant).unwrap_or("kij matrix, see below"));
            ui.end_row();
            ui.label("PH interval");
            ui.label(format!(
                "{} – {} K",
                package.ph_minimum_temperature_k, package.ph_maximum_temperature_k
            ));
            ui.end_row();
            if let Some(prov) = ed.package_cache.get(&package).provenance.clone() {
                ui.label("Implementation");
                ui.add(egui::Label::new(format!("{} ({})", prov.model, prov.model_version)).wrap());
                ui.end_row();
                ui.label("Data");
                ui.add(egui::Label::new(format!("{} ({})", prov.data, prov.data_version)).wrap());
                ui.end_row();
                ui.label("Engine");
                ui.add(egui::Label::new(prov.engine).wrap());
                ui.end_row();
                if let Some(reference) = prov.caloric_reference {
                    ui.label("Caloric reference");
                    ui.add(egui::Label::new(reference).wrap());
                    ui.end_row();
                }
            }
        });
    if package.variant.uses_kij() {
        ui.add(egui::Label::new(RichText::new(&package.interaction_source).small()).wrap());
    }
    if !package.pseudo_components.is_empty() {
        pseudo_components(ui, ed.units, &package);
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Select a unit or stream to edit it.").weak());
    action
}

/// Read-only view of the stored pseudo-component characterisation inputs
/// (#229, #238). Derived constants are recomputed from these when the
/// package is built; editing is not offered yet.
fn pseudo_components(ui: &mut Ui, units: DisplayUnits, package: &PackageSelection) {
    ui.add_space(6.0);
    ui.strong(format!(
        "Pseudo-components ({})",
        package.pseudo_components.len()
    ));
    ui.label(
        RichText::new("Characterisation inputs stored with the project (read-only).")
            .small()
            .weak(),
    );
    for (index, p) in package.pseudo_components.iter().enumerate() {
        ui.add_space(4.0);
        ui.label(RichText::new(&p.id).monospace());
        egui::Grid::new(("pseudo_component", index))
            .num_columns(2)
            .max_col_width(220.0)
            .show(ui, |ui| {
                ui.label("Normal boiling point");
                ui.label(format_quantity(
                    units,
                    Quantity::Temperature,
                    p.normal_boiling_point_k,
                ));
                ui.end_row();
                ui.label("Specific gravity 60/60 °F");
                ui.label(format!("{:.4}", p.specific_gravity));
                ui.end_row();
                ui.label("Molar mass");
                ui.label(match p.molar_mass_kg_per_mol {
                    Some(m) => format!("{:.2} g/mol (measured)", m * 1e3),
                    None => "Riazi–Daubert (1987) correlation".into(),
                });
                ui.end_row();
                ui.label("Critical constants");
                match &p.specified_constants {
                    None => {
                        ui.label("Kesler–Lee (1976) correlations");
                    }
                    Some(c) => {
                        ui.add(
                            egui::Label::new(format!(
                                "Tc {}, Pc {}, ω {:.4} (specified)",
                                format_quantity(
                                    units,
                                    Quantity::Temperature,
                                    c.critical_temperature_k
                                ),
                                format_quantity(units, Quantity::Pressure, c.critical_pressure_pa),
                                c.acentric_factor
                            ))
                            .wrap(),
                        );
                        ui.end_row();
                        ui.label("Source");
                        ui.add(egui::Label::new(&c.source).wrap());
                    }
                }
                ui.end_row();
            });
    }
}
