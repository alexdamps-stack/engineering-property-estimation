//! Project properties view: file, property package and provenance.

use eframe::egui::{self, RichText, Ui};
use flowsheet_project::{PackageChoice, PackageSelection};

use crate::editor::Editor;
use crate::units::{DisplayUnits, Quantity, format_quantity};

pub(super) fn project_properties(ui: &mut Ui, ed: &mut Editor) -> bool {
    ui.strong("Project");
    ui.label(
        RichText::new(match &ed.path {
            Some(p) => p.display().to_string(),
            None => "Not saved yet.".into(),
        })
        .small()
        .weak(),
    );
    ui.add_space(6.0);
    let Some(package) = ed.package.clone() else {
        ui.label("No property package selected.");
        ui.label(
            RichText::new(
                "Create a project to choose components and a property package, \
                 or load the demonstration.",
            )
            .small()
            .weak(),
        );
        return ui.button("New project…").clicked();
    };
    ui.strong("Property package");
    let mut variant = package.variant;
    ui.horizontal(|ui| {
        let label = ui.label("Model");
        egui::ComboBox::from_id_salt("project_property_model")
            .selected_text(variant.label())
            .show_ui(ui, |ui| {
                for model in PackageChoice::ALL {
                    // Packages that would lose or invalidate inputs (for
                    // example pseudo-components) are refused, with the reason.
                    let refusal = package.model_change_refusal(model);
                    ui.add_enabled_ui(refusal.is_none(), |ui| {
                        let response = ui.selectable_value(&mut variant, model, model.label());
                        if let Some(reason) = refusal {
                            response.on_disabled_hover_text(reason);
                        }
                    });
                }
            })
            .response
            .labelled_by(label.id);
    });
    if variant != package.variant {
        // Refusals are reported in the status line by the editor.
        let _ = ed.change_package_model(variant);
    }
    if !package.pseudo_components.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Petroleum pseudo-components are kept when switching between PR, PR-BM \
                     and SRK. GERG-2008, EOS-CG-2021 and NRTL-IG cannot use them and are \
                     unavailable.",
                )
                .small()
                .weak(),
            )
            .wrap(),
        );
    }
    egui::Grid::new("package")
        .num_columns(2)
        .max_col_width(220.0)
        .show(ui, |ui| {
            ui.label("Components");
            ui.add(egui::Label::new(package.components.join(", ")).wrap());
            ui.end_row();
            ui.label("Interactions");
            ui.label(match package.variant {
                PackageChoice::Gerg2008 => "Embedded GERG-2008 data",
                PackageChoice::EosCg2021 => "EOS-CG-2021 CO₂/H₂ coefficients",
                PackageChoice::NrtlIdealGas => "Embedded methanol–water NRTL data",
                _ => "kij matrix, see below",
            });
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
    false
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
