use eframe::egui::{Grid, Response, Stroke, StrokeKind, TextEdit, Ui};
use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticleField, ParticlePopulationIssue,
    ParticlePopulationSpec, SolidPropertyInput, SpecProblem,
};

use super::{
    FieldLookup, named_value_field, note_row, opt_field, optional_field_impl, quantity_input,
    value_field,
};
use crate::panels::{messages::MessageTarget, presentation::dry_mass_share};
use crate::symbols::Theme;
use crate::ui_style::inspector_grid;
use crate::units::{Quantity, UnitDisplay, particle_bounds};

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
    super::super::inspector::wrapped_note(
        ui,
        "Carrier flow excludes retained liquid. Use zero for a particle-only feed.",
    );
    let issues: Vec<_> = feed
        .issues()
        .into_iter()
        .filter_map(|issue| match issue.problem {
            SpecProblem::ParticlePopulation(issue) => Some(issue),
            _ => None,
        })
        .collect();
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
        ui.push_id(("particle_population", i), |ui| {
            population(
                ui,
                p,
                u,
                components,
                PopulationFields {
                    index: i,
                    issues: &issues,
                },
            );
        });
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

#[derive(Clone, Copy)]
struct PopulationFields<'a> {
    index: usize,
    issues: &'a [ParticlePopulationIssue],
}

impl PopulationFields<'_> {
    fn record(self, ui: &mut Ui, field: ParticleField, response: &Response) {
        FieldLookup::record_target(
            ui,
            MessageTarget::ParticlePopulation(self.index, field),
            response,
        );
        if let Some(issue) = self
            .issues
            .iter()
            .find(|issue| issue.population == self.index && issue.field == field)
        {
            let error = Theme::for_ui(ui).error;
            ui.painter().rect_stroke(
                response.rect,
                2,
                Stroke::new(1.0, error),
                StrokeKind::Inside,
            );
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_description(issue.reason));
            ui.colored_label(error, issue.reason);
        }
    }

    fn quantity(
        self,
        ui: &mut Ui,
        field: ParticleField,
        label: &str,
        value: &mut f64,
        q: Quantity,
        u: UnitDisplay,
    ) {
        let caption = ui.label(label);
        ui.vertical(|ui| {
            let response = quantity_input(ui, caption.id, value, q, u)
                .accessible_name(format!("{label}, population {}", self.index + 1));
            self.record(ui, field, &response);
        });
        ui.end_row();
    }
}

fn population(
    ui: &mut Ui,
    p: &mut ParticlePopulationSpec,
    u: UnitDisplay,
    components: &[String],
    fields: PopulationFields<'_>,
) {
    inspector_grid(ui, "population").show(ui, |ui| {
        let caption = ui.label("Population name");
        ui.vertical(|ui| {
            let response = ui
                .add(TextEdit::singleline(&mut p.name).desired_width(120.0))
                .labelled_by(caption.id)
                .accessible_name(format!("Population {} name", fields.index + 1));
            fields.record(ui, ParticleField::Name, &response);
        });
        ui.end_row();
        fields.quantity(
            ui,
            ParticleField::Temperature,
            "Particle temperature",
            &mut p.temperature_k,
            Quantity::Temperature,
            u,
        );
        if p.mesh_edges_m.is_empty() {
            bulk_mesh(ui, p, u);
        } else if action_row(ui, "Combine bins into bulk") {
            p.mesh_edges_m.clear();
            for c in &mut p.dry_constituents {
                c.class_mass_kg_s = vec![c.class_mass_kg_s.iter().sum()];
            }
        } else {
            mesh(ui, p, u, fields);
        }
    });
    distribution(ui, p, u, fields);
    let bins = p.mesh_edges_m.len().saturating_sub(1).max(1);
    let mut remove = None;
    let multiple = p.dry_constituents.len() > 1;
    for (i, c) in p.dry_constituents.iter_mut().enumerate() {
        if inspector_grid(ui, ("constituent", i))
            .show(ui, |ui| dry_constituent(ui, c, u, multiple, fields, i))
            .inner
        {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        p.dry_constituents.remove(i);
    }
    let add = ui.small_button("Add dry constituent");
    fields.record(ui, ParticleField::AddConstituent, &add);
    if add.clicked() {
        p.dry_constituents.push(DryConstituentSpec {
            component: String::new(),
            class_mass_kg_s: vec![0.0; bins],
            properties: None,
        });
    }
    inspector_grid(ui, "retained_liquid")
        .show(ui, |ui| retained_liquid(ui, p, components, u, fields));
}

fn bulk_mesh(ui: &mut Ui, p: &mut ParticlePopulationSpec, u: UnitDisplay) {
    note_row(ui, "Bulk mass with unknown particle size.");
    let id = ui.make_persistent_id("bulk mesh bounds");
    let pending = ui.data_mut(|data| data.remove_temp::<[f64; 2]>(id));
    if let Some(mut bounds) = pending {
        note_row(
            ui,
            "Choose bounds for the bin that will receive all bulk dry mass.",
        );
        value_field(
            ui,
            "First bin lower bound",
            &mut bounds[0],
            Quantity::ParticleDiameter,
            u,
        );
        value_field(
            ui,
            "First bin upper bound",
            &mut bounds[1],
            Quantity::ParticleDiameter,
            u,
        );
        let valid = bounds[0] >= 0.0 && bounds[0] < bounds[1] && bounds[1].is_finite();
        ui.label("Assign bulk mass");
        let choice = ui
            .horizontal_wrapped(|ui| {
                let confirm = ui.add_enabled(valid, eframe::egui::Button::new("Confirm range"));
                let cancel = ui.small_button("Cancel mesh");
                (confirm.clicked(), cancel.clicked())
            })
            .inner;
        ui.end_row();
        if choice.0 {
            p.mesh_edges_m = bounds.into();
        } else if !choice.1 {
            ui.data_mut(|data| data.insert_temp(id, bounds));
            if !valid {
                note_row(ui, "The upper bound must be larger than the lower bound.");
            }
        }
    } else if action_row(ui, "Set mesh") {
        ui.data_mut(|data| data.insert_temp(id, [0.0, 0.001]));
        ui.request_repaint();
    }
}

fn mesh(ui: &mut Ui, p: &mut ParticlePopulationSpec, u: UnitDisplay, fields: PopulationFields<'_>) {
    for (i, edge) in p.mesh_edges_m.iter_mut().enumerate() {
        fields.quantity(
            ui,
            ParticleField::Edge(i),
            &format!("Size edge {}", i + 1),
            edge,
            Quantity::ParticleDiameter,
            u,
        );
    }
    ui.label("");
    let add = ui
        .vertical(|ui| {
            let response = ui.small_button("Add size bin");
            fields.record(ui, ParticleField::AddBin, &response);
            response.clicked()
        })
        .inner;
    ui.end_row();
    if add {
        let old_bins = p.mesh_edges_m.len().saturating_sub(1).max(1);
        let hi = p.mesh_edges_m.last().copied().unwrap_or_default();
        p.mesh_edges_m.push(hi + 0.001);
        let bins = p.mesh_edges_m.len() - 1;
        for c in &mut p.dry_constituents {
            if c.class_mass_kg_s.len() == old_bins {
                c.class_mass_kg_s.resize(bins, 0.0);
            }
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
    multiple: bool,
    fields: PopulationFields<'_>,
    index: usize,
) -> bool {
    let caption = ui.label("Dry constituent ID");
    ui.vertical(|ui| {
        let response = ui
            .add(TextEdit::singleline(&mut c.component).desired_width(120.0))
            .labelled_by(caption.id)
            .accessible_name(format!(
                "Dry constituent {} ID, population {}",
                index + 1,
                fields.index + 1
            ));
        fields.record(ui, ParticleField::Constituent(index), &response);
    });
    ui.end_row();
    let owner = constituent_owner(c, index, fields.index);
    let name = |label| format!("{label} for {owner}");
    let mut specify = c.properties.is_some();
    ui.label("Solid properties");
    if ui
        .checkbox(&mut specify, "Specify material data")
        .accessible_name(name("Specify material data"))
        .changed()
    {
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
        let caption = ui.label("Property source");
        ui.add(TextEdit::singleline(&mut p.source).desired_width(120.0))
            .labelled_by(caption.id)
            .accessible_name(name("Property source"));
        ui.end_row();
        named_value_field(
            ui,
            "Heat capacity",
            &name("Heat capacity"),
            &mut p.cp_j_kg_k,
            Quantity::SpecificHeatCapacity,
            u,
        );
        named_value_field(
            ui,
            "Validity minimum",
            &name("Validity minimum"),
            &mut p.temperature_range_k[0],
            Quantity::Temperature,
            u,
        );
        named_value_field(
            ui,
            "Validity maximum",
            &name("Validity maximum"),
            &mut p.temperature_range_k[1],
            Quantity::Temperature,
            u,
        );
        for (label, value, quantity) in [
            ("Solid density", &mut p.density_kg_m3, Quantity::Density),
            (
                "Formation enthalpy",
                &mut p.formation_enthalpy_j_kg,
                Quantity::SpecificEnthalpy,
            ),
        ] {
            optional_field_impl(
                ui,
                label,
                value,
                quantity,
                u,
                (false, None),
                Some(&name(label)),
            );
        }
    } else {
        note_row(ui, "Embedded solid data are available for calcium_oxide.");
    }
    if !multiple {
        return false;
    }
    ui.label("");
    let remove = ui
        .small_button("Remove dry constituent")
        .accessible_name(format!("Remove {owner}"));
    ui.end_row();
    remove.clicked()
}

fn constituent_owner(c: &DryConstituentSpec, index: usize, population: usize) -> String {
    let id = if c.component.trim().is_empty() {
        "unnamed"
    } else {
        c.component.trim()
    };
    format!(
        "{id}, constituent {} in population {}",
        index + 1,
        population + 1
    )
}

fn distribution(
    ui: &mut Ui,
    p: &mut ParticlePopulationSpec,
    u: UnitDisplay,
    fields: PopulationFields<'_>,
) {
    let edges = &p.mesh_edges_m;
    let bins = edges.len().saturating_sub(1).max(1);
    let total = dry_total(&p.dry_constituents, bins);
    let width = (ui.available_width() - 115.0).clamp(50.0, 100.0);
    Grid::new("dry size distribution")
        .num_columns(3)
        .max_col_width(width)
        .show(ui, |ui| {
            ui.strong("Size range");
            ui.strong("Dry mass flow");
            ui.strong("Share of population dry mass");
            ui.end_row();
            for bin in 0..bins {
                let flow = bin_total(&p.dry_constituents, bin);
                let (bounds, mass_label) = match edges.get(bin..=bin + 1) {
                    Some(pair) => (
                        particle_bounds(u, pair[0], pair[1]),
                        format!("Bin {} dry mass flow", bin + 1),
                    ),
                    None if edges.is_empty() => ("Bulk".into(), "Bulk dry mass flow".into()),
                    None => (
                        "Incomplete range".into(),
                        format!("Bin {} dry mass flow", bin + 1),
                    ),
                };
                ui.label(bounds);
                ui.vertical(|ui| {
                    for (constituent, c) in p.dry_constituents.iter_mut().enumerate() {
                        let owner = constituent_owner(c, constituent, fields.index);
                        let field = ParticleField::DryMass { constituent, bin };
                        ui.push_id((bin, constituent), |ui| {
                            let caption = ui.label(if c.component.trim().is_empty() {
                                format!("Constituent {}", constituent + 1)
                            } else {
                                c.component.clone()
                            });
                            let name = format!("{mass_label} for {owner}");
                            let response = if let Some(mass) = c.class_mass_kg_s.get_mut(bin) {
                                let before = *mass;
                                let response =
                                    quantity_input(ui, caption.id, mass, Quantity::MassFlow, u)
                                        .accessible_name(name);
                                if before.to_bits() != mass.to_bits() {
                                    ui.request_repaint();
                                }
                                response
                            } else {
                                let response = ui
                                    .small_button("Add missing flow")
                                    .accessible_name(format!("Add missing {name}"));
                                if response.clicked() {
                                    c.class_mass_kg_s.resize(bin + 1, 0.0);
                                    ui.request_repaint();
                                }
                                response
                            };
                            fields.record(ui, field, &response);
                        });
                    }
                    ui.label(format!("Bin total {}", mass_flow(u, flow)));
                });
                let share = total
                    .filter(|&total| total > 0.0)
                    .and_then(|total| flow.map(|flow| flow / total));
                ui.label(share.map_or_else(|| "—".into(), |share| dry_mass_share(share, u)));
                ui.end_row();
            }
            ui.strong("Total dry mass flow");
            ui.label(mass_flow(u, total));
            ui.label("");
            ui.end_row();
        });
    for (constituent, c) in p.dry_constituents.iter_mut().enumerate() {
        for bin in bins..c.class_mass_kg_s.len() {
            let owner = constituent_owner(c, constituent, fields.index);
            let response = ui.small_button(format!("Remove extra bin {} for {owner}", bin + 1));
            fields.record(ui, ParticleField::DryMass { constituent, bin }, &response);
            if response.clicked() {
                c.class_mass_kg_s.remove(bin);
                break;
            }
        }
    }
}

fn bin_total(constituents: &[DryConstituentSpec], bin: usize) -> Option<f64> {
    let flow = constituents.iter().try_fold(0.0, |sum, c| {
        let value = *c.class_mass_kg_s.get(bin)?;
        (value >= 0.0).then_some(sum + value)
    })?;
    flow.is_finite().then_some(flow)
}

fn dry_total(constituents: &[DryConstituentSpec], bins: usize) -> Option<f64> {
    if constituents.is_empty() || constituents.iter().any(|c| c.class_mass_kg_s.len() != bins) {
        return None;
    }
    let total = (0..bins).try_fold(0.0, |sum, bin| Some(sum + bin_total(constituents, bin)?))?;
    total.is_finite().then_some(total)
}

fn mass_flow(u: UnitDisplay, flow: Option<f64>) -> String {
    let quantity = Quantity::MassFlow;
    flow.map_or_else(
        || "—".into(),
        |value| {
            format!(
                "{} {}",
                u.compact_value(u.si_to_display(quantity, value)),
                u.symbol(quantity)
            )
        },
    )
}

fn retained_liquid(
    ui: &mut Ui,
    p: &mut ParticlePopulationSpec,
    components: &[String],
    u: UnitDisplay,
    fields: PopulationFields<'_>,
) {
    let mut remove = None;
    for (i, (id, mass)) in p.retained_liquid_kg_s.iter_mut().enumerate() {
        let field = ParticleField::RetainedMass(i);
        let label = if id.trim().is_empty() {
            "Retained liquid without component ID".into()
        } else {
            fields.quantity(
                ui,
                field,
                &format!("Retained {id}"),
                mass,
                Quantity::MassFlow,
                u,
            );
            format!("Remove retained {id}")
        };
        ui.label("");
        let clicked = ui
            .vertical(|ui| {
                let response = ui.small_button(label);
                if id.trim().is_empty() {
                    fields.record(ui, field, &response);
                }
                response.clicked()
            })
            .inner;
        ui.end_row();
        if clicked {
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
