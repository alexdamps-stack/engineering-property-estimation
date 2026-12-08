use eframe::egui::{DragValue, Ui};
use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, SolidPropertyInput,
};

use super::{note_row, opt_field, optional_field, value_field};
use crate::units::{Quantity, UnitDisplay};

pub(super) fn carrier_fields(ui: &mut Ui, feed: &mut ParticleFeedSpec, u: UnitDisplay) {
    value_field(
        ui,
        "Carrier molar flow",
        &mut feed.carrier_molar_flow_mol_s,
        Quantity::MolarFlow,
        u,
    );
    if feed.carrier_molar_flow_mol_s > 0.0 {
        opt_field(
            ui,
            "Carrier temperature",
            &mut feed.carrier_temperature_k,
            Quantity::Temperature,
            u,
        );
    }
    if feed.carrier_molar_flow_mol_s > 0.0
        || feed
            .populations
            .iter()
            .any(|p| !p.retained_liquid_kg_s.is_empty())
    {
        opt_field(
            ui,
            "Feed pressure",
            &mut feed.pressure_pa,
            Quantity::Pressure,
            u,
        );
    }
}

pub(in crate::panels) fn populations(
    ui: &mut Ui,
    feed: &mut ParticleFeedSpec,
    u: UnitDisplay,
    components: &[String],
) {
    ui.label("Carrier flow excludes retained liquid. Use zero for a particle-only feed.");
    let mut remove = None;
    let multiple = feed.populations.len() > 1;
    for (i, p) in feed.populations.iter_mut().enumerate() {
        ui.separator();
        let delete = ui
            .horizontal(|ui| {
                ui.strong("Particle population");
                multiple && ui.small_button("Remove population").clicked()
            })
            .inner;
        crate::ui_style::inspector_grid(ui, ("particle_population", i))
            .show(ui, |ui| population(ui, p, u, components));
        if delete {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        feed.populations.remove(i);
    }
    if ui.small_button("Add population").clicked() {
        let number = (1..)
            .find(|n| {
                !feed
                    .populations
                    .iter()
                    .any(|p| p.name == format!("Particles {n}"))
            })
            .unwrap();
        feed.populations
            .push(new_population(format!("Particles {number}")));
    }
}

pub(super) fn new_population(name: String) -> ParticlePopulationSpec {
    let mut p = ParticlePopulationSpec::bulk(name);
    p.dry_constituents.push(DryConstituentSpec {
        component: "calcium_oxide".into(),
        class_mass_kg_s: vec![0.0],
        properties: None,
    });
    p
}

fn population(ui: &mut Ui, p: &mut ParticlePopulationSpec, u: UnitDisplay, components: &[String]) {
    text_row(ui, "Population name", &mut p.name);
    value_field(
        ui,
        "Particle temperature",
        &mut p.temperature_k,
        Quantity::Temperature,
        u,
    );
    let bulk = p.mesh_edges_m.is_empty();
    ui.label("Size basis");
    let changed = ui
        .small_button(if bulk {
            "Set mesh"
        } else {
            "Combine bins into bulk"
        })
        .clicked();
    ui.end_row();
    if changed {
        if bulk {
            p.mesh_edges_m = vec![0.0, 0.001];
        } else {
            p.mesh_edges_m.clear();
            for c in &mut p.dry_constituents {
                c.class_mass_kg_s = vec![c.class_mass_kg_s.iter().sum()];
            }
        }
    }
    if p.mesh_edges_m.is_empty() {
        note_row(ui, "Bulk mass with unknown particle size.");
    } else {
        mesh(ui, p, u);
    }
    let bins = p.mesh_edges_m.len().saturating_sub(1).max(1);
    let mut remove = None;
    let multiple = p.dry_constituents.len() > 1;
    for (i, c) in p.dry_constituents.iter_mut().enumerate() {
        if dry_constituent(ui, c, u, p.mesh_edges_m.is_empty(), multiple) {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        p.dry_constituents.remove(i);
    }
    if action_row(ui, "Add dry constituent") {
        p.dry_constituents.push(DryConstituentSpec {
            component: String::new(),
            class_mass_kg_s: vec![0.0; bins],
            properties: None,
        });
    }
    retained_liquid(ui, p, components, u);
}

fn mesh(ui: &mut Ui, p: &mut ParticlePopulationSpec, u: UnitDisplay) {
    for (i, edge) in p.mesh_edges_m.iter_mut().enumerate() {
        value_field(
            ui,
            &format!("Size edge {}", i + 1),
            edge,
            Quantity::Length,
            u,
        );
    }
    if action_row(ui, "Add size bin") {
        let hi = p.mesh_edges_m.last().copied().unwrap_or_default();
        p.mesh_edges_m.push(hi + 0.001);
        for c in &mut p.dry_constituents {
            c.class_mass_kg_s.push(0.0);
        }
    }
    let empty_tail = p.mesh_edges_m.len() > 2
        && p.dry_constituents
            .iter()
            .all(|c| c.class_mass_kg_s.last() == Some(&0.0));
    if empty_tail && action_row(ui, "Remove empty last bin") {
        p.mesh_edges_m.pop();
        for c in &mut p.dry_constituents {
            c.class_mass_kg_s.pop();
        }
    }
}

fn dry_constituent(
    ui: &mut Ui,
    c: &mut DryConstituentSpec,
    u: UnitDisplay,
    bulk: bool,
    multiple: bool,
) -> bool {
    text_row(ui, "Dry constituent ID", &mut c.component);
    for (i, mass) in c.class_mass_kg_s.iter_mut().enumerate() {
        let label = if bulk {
            "Bulk dry mass flow".into()
        } else {
            format!("Bin {} dry mass flow", i + 1)
        };
        value_field(ui, &label, mass, Quantity::MassFlow, u);
    }
    let mut specify = c.properties.is_some();
    ui.label("Solid properties");
    if ui.checkbox(&mut specify, "Specify material data").changed() {
        c.properties = specify.then(|| SolidPropertyInput {
            source: String::new(),
            cp_j_kg_k: 0.0,
            temperature_range_k: [298.15; 2],
            density_kg_m3: None,
            formation_enthalpy_j_kg: None,
        });
    }
    ui.end_row();
    if let Some(p) = &mut c.properties {
        text_row(ui, "Property source", &mut p.source);
        number_row(ui, "Heat capacity (J/kg K)", &mut p.cp_j_kg_k);
        value_field(
            ui,
            "Validity minimum",
            &mut p.temperature_range_k[0],
            Quantity::Temperature,
            u,
        );
        value_field(
            ui,
            "Validity maximum",
            &mut p.temperature_range_k[1],
            Quantity::Temperature,
            u,
        );
        optional_field(
            ui,
            "Solid density",
            &mut p.density_kg_m3,
            Quantity::Density,
            u,
            false,
        );
        ui.label("Formation enthalpy (J/kg)");
        ui.horizontal(|ui| {
            let mut specified = p.formation_enthalpy_j_kg.is_some();
            if ui.checkbox(&mut specified, "").changed() {
                p.formation_enthalpy_j_kg = specified.then_some(0.0);
            }
            if let Some(value) = &mut p.formation_enthalpy_j_kg {
                ui.add(DragValue::new(value));
            }
        });
        ui.end_row();
    } else {
        note_row(ui, "Embedded solid data are available for calcium_oxide.");
    }
    multiple && action_row(ui, "Remove dry constituent")
}

fn retained_liquid(
    ui: &mut Ui,
    p: &mut ParticlePopulationSpec,
    components: &[String],
    u: UnitDisplay,
) {
    let mut remove = None;
    for (id, mass) in &mut p.retained_liquid_kg_s {
        value_field(ui, &format!("Retained {id}"), mass, Quantity::MassFlow, u);
        if action_row(ui, &format!("Remove retained {id}")) {
            remove = Some(id.clone());
        }
    }
    if let Some(id) = remove {
        p.retained_liquid_kg_s.remove(&id);
    }
    if components
        .iter()
        .any(|id| !p.retained_liquid_kg_s.contains_key(id))
    {
        if let Some(Some(id)) = crate::dropdown::dropdown(
            ui,
            "retained_component",
            "Retained liquid",
            None,
            |id| id.unwrap_or("Add component"),
            components
                .iter()
                .filter(|id| !p.retained_liquid_kg_s.contains_key(*id))
                .map(|id| (Some(id.as_str()), None)),
        ) {
            p.retained_liquid_kg_s.insert(id.to_owned(), 0.0);
        }
        ui.end_row();
    }
}

fn action_row(ui: &mut Ui, label: &str) -> bool {
    ui.label("");
    let clicked = ui.small_button(label).clicked();
    ui.end_row();
    clicked
}

fn text_row(ui: &mut Ui, label: &str, text: &mut String) {
    let caption = ui.label(label);
    ui.add(eframe::egui::TextEdit::singleline(text).desired_width(120.0))
        .labelled_by(caption.id);
    ui.end_row();
}

fn number_row(ui: &mut Ui, label: &str, value: &mut f64) {
    ui.label(label);
    ui.add(DragValue::new(value));
    ui.end_row();
}
