//! Mixture, default package and read-only project data.

use eframe::egui::{self, Button, Key, Modifiers, RichText, Ui, accesskit::Role, vec2};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::CutterDestination;
use flowsheet_core::{Flowsheet, UnitId, UnitSpec};
use flowsheet_project::{
    LibraryPackage, PackageChoice, PackageId, PackageSelection, PreparedPackage,
    ProjectPackageLibrary, Provenance, cutter_destination, package_is_used,
};
use property_packages::{ComponentRole, InteractionData, LiquidSpeciationDescriptor, RosterRule};
use thermo_data::{ComponentDatabase, LiquidDatabase};

use super::{ProjectAction, accessibility_bounds, finish_row, set_cell_role};
use crate::app::commands::CommandId;
use crate::component_display::{
    ComponentDisplay, component_record, formula_subscripts, species_label,
};
use crate::component_picker::component_database;
use crate::dropdown::dropdown;
use crate::editor::Editor;
use crate::package_display::{name_details, operating_range};
use crate::property_analysis::PropertyAnalysis;
use crate::ui_style::SECTION_SPACE;
use crate::units::{DisplayUnits, DisplayUnitsExt, Quantity, UnitDisplay, format_quantity};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PropertiesSection {
    #[default]
    Components,
    PropertyModel,
    Reactions,
    Utilities,
    ReferenceData,
    PropertyAnalysis,
}

impl PropertiesSection {
    const ALL: [Self; 6] = [
        Self::Components,
        Self::PropertyModel,
        Self::Reactions,
        Self::Utilities,
        Self::ReferenceData,
        Self::PropertyAnalysis,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Components => "Components",
            Self::PropertyModel => "Property package",
            Self::Reactions => "Reactions",
            Self::Utilities => "Utilities",
            Self::ReferenceData => "Reference data",
            Self::PropertyAnalysis => "Property analysis",
        }
    }
}

pub(crate) fn property_sections(ui: &mut Ui, current: &mut PropertiesSection, reveal: bool) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(Role::TabList);
        node.set_label("Property sections");
        node.set_orientation(egui::accesskit::Orientation::Vertical);
    });
    let sections = PropertiesSection::ALL;
    let tabs = sections.map(|section| {
        let selected = section == *current;
        let mut label = RichText::new(section.label());
        if selected {
            label = label.strong();
        }
        ui.add_sized(
            vec2(ui.available_width(), ui.spacing().interact_size.y),
            Button::selectable(selected, label).right_text(()),
        )
    });
    let target = if reveal {
        sections.iter().position(|section| section == current)
    } else if let Some(index) = tabs.iter().position(|tab| tab.has_focus()) {
        let last = tabs.len() - 1;
        ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Some((index + last) % tabs.len())
            } else if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                Some((index + 1) % tabs.len())
            } else {
                None
            }
        })
    } else {
        None
    };
    if let Some(index) = target {
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
        tabs[index].request_focus();
        tabs[index].scroll_to_me(None);
        *current = sections[index];
        ui.request_repaint();
    } else if let Some(index) = tabs.iter().position(|tab| tab.clicked()) {
        *current = sections[index];
        ui.request_repaint();
    }
    for (section, tab) in sections.into_iter().zip(tabs) {
        if tab.gained_focus() {
            tab.scroll_to_me(None);
        }
        ui.ctx().accesskit_node_builder(tab.id, |node| {
            node.set_role(Role::Tab);
            node.clear_toggled();
            node.set_selected(section == *current);
        });
    }
}

pub(crate) fn property_section_picker(ui: &mut Ui, current: &mut PropertiesSection, reveal: bool) {
    const ID: &str = "property_section_picker";
    if let Some(selected) = crate::dropdown::standalone_dropdown(
        ui,
        ID,
        "Property sections",
        *current,
        PropertiesSection::label,
        PropertiesSection::ALL
            .into_iter()
            .map(|section| (section, None)),
    ) {
        *current = selected;
        ui.request_repaint();
    }
    if reveal {
        ui.memory_mut(|mem| mem.request_focus(crate::dropdown::trigger_id(ui, ID)));
        ui.request_repaint();
    }
}

pub(super) fn project_shortcuts(ui: &mut Ui, ed: &Editor) -> Option<ProjectAction> {
    let Some(package) = &ed.package else {
        ui.heading("Project");
        ui.label("Choose a property package for the current drawing, or open a flowsheet file.");
        let opener = ui.button("Set up property package");
        return opener
            .clicked()
            .then_some(ProjectAction::SetupPackage(opener.id));
    };
    ui.label("Select a unit or stream to inspect it.");
    ui.separator();
    let descriptor = package.variant.descriptor();
    ui.strong(format!("Default package · {}", descriptor.display_name));
    if !descriptor.capabilities.flowsheet_solve {
        ui.label(descriptor.limitations);
    }
    let change = CommandId::ChangeModel.command();
    let edit = CommandId::EditComponents.command();
    let change = change.button(ui, change.label, None);
    let edit = edit.button(ui, edit.label, None);
    if change.clicked() {
        Some(ProjectAction::SelectionCommand(
            CommandId::ChangeModel,
            change,
        ))
    } else {
        edit.clicked().then_some(ProjectAction::SelectionCommand(
            CommandId::EditComponents,
            edit,
        ))
    }
}

pub(crate) fn project_properties(
    ui: &mut Ui,
    ed: &mut Editor,
    analysis: &mut PropertyAnalysis,
    utilities: &mut super::UtilityManager,
    reactions: &mut super::ReactionEditor,
    section: PropertiesSection,
    reveal: bool,
) -> Option<ProjectAction> {
    use PropertiesSection::*;

    let package = ed.package.as_ref()?;
    ui.heading(RichText::new(section.label()).strong());
    ui.add_space(SECTION_SPACE);
    match section {
        Components => {
            let command = CommandId::EditComponents.command();
            let edit = command.button(ui, command.label, None);
            reveal_control(&edit, reveal);
            ui.add_space(SECTION_SPACE);
            let units = ed.display();
            let cached = ed.package_cache.get(package);
            let speciation = package.variant.descriptor().liquid_speciation;
            if speciation.is_some() {
                ui.strong("Apparent components");
            }
            component_table(ui, package, cached.built.as_ref().ok(), units);
            if let Some(descriptor) = speciation {
                ui.add_space(SECTION_SPACE);
                true_species_table(ui, descriptor());
            }
            edit.clicked().then_some(ProjectAction::SelectionCommand(
                CommandId::EditComponents,
                edit,
            ))
        }
        PropertyModel => property_model(ui, ed, reveal),
        Reactions => reactions.show(ui, ed, reveal),
        ReferenceData => {
            reference_data(ui, ed);
            None
        }
        PropertyAnalysis => {
            analysis.show(ui, ed);
            None
        }
        Utilities => {
            utilities.show(ui, ed);
            None
        }
    }
}

fn true_species_table(ui: &mut Ui, descriptor: &LiquidSpeciationDescriptor) {
    let title = "True liquid species";
    ui.strong(title);
    egui::Grid::new("true_species")
        .striped(true)
        .show(ui, |ui| {
            let headers =
                ["Species", "Charge"].map(|label| ui.strong(label).accessible_name(label));
            for (col, header) in headers.iter().enumerate() {
                set_cell_role(header, Role::ColumnHeader, 0, col);
            }
            let mut rows = vec![finish_row(ui, 0, &headers)];
            for (index, species) in descriptor.species.iter().enumerate() {
                let label = species_label(species.id);
                let charge = if species.charge == 0 {
                    "0".into()
                } else {
                    format!("{:+}", species.charge)
                };
                let cells = [
                    ui.label(label).accessible_name(label),
                    ui.monospace(&charge).accessible_name(charge),
                ];
                let row = index + 1;
                for (col, cell) in cells.iter().enumerate() {
                    set_cell_role(
                        cell,
                        if col == 0 {
                            Role::RowHeader
                        } else {
                            Role::Cell
                        },
                        row,
                        col,
                    );
                    ui.ctx().accesskit_node_builder(cell.id, |node| {
                        node.set_labelled_by(vec![headers[col].id.accesskit_id()]);
                    });
                }
                rows.push(finish_row(ui, row, &cells));
            }
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::Table);
                node.set_label(title);
                node.set_bounds(accessibility_bounds(ui.min_rect()));
                node.set_row_count(rows.len());
                node.set_column_count(headers.len());
                node.set_children(rows);
            });
        });
}

fn component_table(
    ui: &mut Ui,
    selection: &PackageSelection,
    prepared: Option<&PreparedPackage>,
    units: UnitDisplay,
) {
    let masses = prepared.and_then(|prepared| {
        let package = prepared.package();
        let values = package.component_molar_masses_kg_mol().ok()?;
        Some(
            package
                .component_ids()
                .into_iter()
                .zip(values)
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
    });
    let roles = selection.variant.descriptor().component_roles;
    let headings = [
        "Name",
        "Formula",
        "ID",
        "Source",
        "Molar mass (g/mol)",
        "Role",
    ];
    let column_count = headings.len() - usize::from(roles.is_none());
    let column_width = ((ui.available_width() - 12.0 * (column_count - 1) as f32)
        / column_count as f32)
        .clamp(90.0, 220.0);
    egui::ScrollArea::horizontal()
        .id_salt("components_table")
        .show(ui, |ui| {
            egui::Grid::new("components")
                .num_columns(column_count)
                .spacing([12.0, 6.0])
                .max_col_width(column_width)
                .striped(true)
                .show(ui, |ui| {
                    let headers: Vec<_> = headings[..column_count]
                        .iter()
                        .map(|&title| {
                            ui.add(egui::Label::new(RichText::new(title).strong()).wrap())
                                .accessible_name(title)
                        })
                        .collect();
                    for (column, header) in headers.iter().enumerate() {
                        set_cell_role(header, Role::ColumnHeader, 0, column);
                    }
                    let mut rows = vec![finish_row(ui, 0, &headers)];
                    for (index, id) in selection.components.iter().enumerate() {
                        let component = ComponentDisplay::new(id);
                        let mass = masses
                            .as_ref()
                            .and_then(|values| values.get(id.as_str()).copied())
                            .or_else(|| catalog_molar_mass(id, selection))
                            .map_or_else(
                                || "Unavailable".into(),
                                |mass| units.compact_value(1e3 * mass),
                            );
                        let formula = if component.formula.is_empty() {
                            "—".into()
                        } else {
                            formula_subscripts(component.formula)
                        };
                        let values = [
                            component.name.as_ref(),
                            &formula,
                            id,
                            component.source,
                            &mass,
                            roles
                                .and_then(|roles| roles.role(id))
                                .map_or("—", ComponentRole::label),
                        ];
                        let cells: Vec<_> = values[..column_count]
                            .iter()
                            .enumerate()
                            .map(|(column, &value)| {
                                let text = RichText::new(value);
                                let text = if matches!(column, 1 | 2 | 4) {
                                    text.monospace()
                                } else {
                                    text
                                };
                                ui.add(egui::Label::new(text).wrap()).accessible_name(value)
                            })
                            .collect();
                        let row = index + 1;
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
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                        node.set_role(Role::Table);
                        node.set_label("Project components");
                        node.set_bounds(accessibility_bounds(ui.min_rect()));
                        node.set_row_count(rows.len());
                        node.set_column_count(headers.len());
                        node.set_children(rows);
                    });
                });
        });
}

fn catalog_molar_mass(id: &str, selection: &PackageSelection) -> Option<f64> {
    if let Some(record) = component_record(id) {
        return Some(record.molar_mass().value());
    }
    match id {
        thermo_data::kcl_water::KCL_COMPONENT_ID => {
            Some(thermo_data::kcl_water::KCL_MOLAR_MASS_KG_MOL)
        }
        "monoethanolamine" => thermo_data::aqueous::solvent::mea_chemistry()
            .ok()
            .map(|data| data.solvent_molar_masses_kg_per_mol()[1]),
        _ => selection
            .pseudo_components
            .iter()
            .find(|input| input.id == id)?
            .component()
            .ok()
            .map(|component| component.molar_mass().value()),
    }
}

fn property_model(ui: &mut Ui, ed: &mut Editor, reveal: bool) -> Option<ProjectAction> {
    let package = ed.package.as_ref()?;
    let descriptor = package.variant.descriptor();
    let change = ui
        .horizontal_wrapped(|ui| {
            ui.strong(descriptor.display_name);
            name_details(ui, descriptor);
            let command = CommandId::ChangeModel.command();
            command.button(ui, command.label, None)
        })
        .inner;
    reveal_control(&change, reveal);
    model_scope(ui, package, ed.display());
    let cached = ed.package_cache.get(package);
    let prepared = match &cached.built {
        Ok(prepared) => Some(prepared),
        Err(error) => {
            ui.colored_label(
                crate::symbols::Theme::for_ui(ui).error,
                format!("Package unavailable · {error}"),
            );
            None
        }
    };
    let data_label = match descriptor.interactions {
        InteractionData::None => "Embedded data",
        _ => "Interaction data",
    };
    ui.label(format!("{data_label} · {}", interaction_source(package)));
    let mut cutter = None;
    if ed.fs.units().any(|u| {
        matches!(
            u.spec,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(_))
        )
    }) {
        project_section(ui, "Stream cutter package assignments", |ui| {
            cutter = cutter_assignments(ui, &ed.fs, prepared, package.variant, &ed.package_library);
        });
    }

    package_library(ui, ed);

    if change.clicked() {
        Some(ProjectAction::SelectionCommand(
            CommandId::ChangeModel,
            change,
        ))
    } else {
        cutter.map(ProjectAction::ShowCutter)
    }
}

fn reference_data(ui: &mut Ui, ed: &mut Editor) {
    let units = ed.display();
    let Some(package) = ed.package.as_ref() else {
        return;
    };
    let cached = ed.package_cache.get(package);
    let descriptor = package.variant.descriptor();
    if descriptor.interactions != InteractionData::None {
        project_section(ui, "Binary interactions", |ui| {
            binary_interactions(ui, units, package)
        });
    }
    let identity_label = if descriptor.capabilities.ph {
        "PH bounds, model and data identity"
    } else {
        "Model and data identity"
    };
    project_section(ui, identity_label, |ui| {
        package_identity(ui, units, package, cached.provenance.as_ref());
    });
    project_section(ui, "Pure-component database", |ui| {
        pure_components(ui, package, ed.display())
    });
    if !package.pseudo_components.is_empty() {
        project_section(
            ui,
            &format!("Pseudo-components ({})", package.pseudo_components.len()),
            |ui| {
                pseudo_components(ui, ed.display(), package);
            },
        );
    }
}

pub(crate) fn project_section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    show_project_section(ui, title, false, body);
}

pub(crate) fn show_project_section(
    ui: &mut Ui,
    title: &str,
    reveal: bool,
    body: impl FnOnce(&mut Ui),
) {
    let header = egui::CollapsingHeader::new(title)
        .open(reveal.then_some(true))
        .show(ui, body)
        .header_response;
    reveal_control(&header, reveal);
}

fn reveal_control(response: &egui::Response, reveal: bool) {
    if reveal {
        response.request_focus();
        response.scroll_to_me(Some(egui::Align::Min));
    } else if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

pub(crate) fn units_dropdown(ui: &mut Ui, units: &mut DisplayUnits) {
    if let Some(selected) = dropdown(
        ui,
        "display_units",
        "Units:",
        *units,
        DisplayUnits::label,
        DisplayUnits::ALL.into_iter().map(|units| (units, None)),
    ) {
        *units = selected;
    }
}

fn model_scope(ui: &mut Ui, package: &PackageSelection, units: UnitDisplay) {
    let descriptor = package.variant.descriptor();
    if !matches!(descriptor.roster_rule, RosterRule::Subset(_)) {
        ui.label(descriptor.roster_message);
    }
    if !matches!(descriptor.roster_rule, RosterRule::CubicCatalog)
        && let Ok(ids) = PackageSelection::available_components_for(package.variant)
    {
        ui.label(format!("Accepted roster · {}", ids.join(", ")));
    }
    if descriptor.interactions == InteractionData::EmbeddedNrtlPairs
        && let Ok(db) = LiquidDatabase::embedded()
    {
        let ids: Vec<_> = db.pure_liquids().iter().map(|liquid| liquid.id()).collect();
        ui.label(format!("Pure-liquid records · {}", ids.join(", ")));
    }
    let range = operating_range(descriptor.envelope, units);
    if let Some(analysis) = descriptor.analysis_only {
        ui.label(format!(
            "Operating scope · {range}. {}",
            analysis.operating_basis
        ));
        ui.colored_label(
            crate::symbols::Theme::for_ui(ui).warning,
            descriptor.limitations,
        );
    } else {
        ui.label(format!(
            "Operating scope · {range}. {}",
            descriptor.limitations
        ));
    }
}

pub(crate) fn interaction_source(package: &PackageSelection) -> &str {
    let descriptor = package.variant.descriptor();
    if descriptor.interactions != InteractionData::CubicMatrix {
        descriptor.embedded_data
    } else if package.interaction_source.trim().is_empty() {
        "No cubic interaction source recorded."
    } else {
        &package.interaction_source
    }
}

fn binary_interactions(ui: &mut Ui, units: UnitDisplay, package: &PackageSelection) {
    ui.label(format!("Source · {}", interaction_source(package)));
    if !package.variant.uses_kij() {
        ui.label("This package uses embedded coefficients. A cubic kij matrix is unavailable.");
        if package.variant.descriptor().interactions == InteractionData::EmbeddedNrtlPairs {
            nrtl_sources(ui, &package.components);
        }
        return;
    }
    if package.kij.is_empty() {
        ui.label("No cubic kij matrix is stored.");
        return;
    }
    // Break a wide matrix into column groups so every entry can be
    // inspected by vertical scrolling at larger text scales.
    let columns = ((ui.available_width() / 120.0) as usize)
        .saturating_sub(1)
        .max(1);
    ui.label("Dimensionless kij values in project component order.");
    for (group, components) in package.components.chunks(columns).enumerate() {
        egui::Grid::new(("kij", group))
            .striped(true)
            .max_col_width(110.0)
            .show(ui, |ui| {
                ui.strong("Component");
                for id in components {
                    ui.add(egui::Label::new(RichText::new(id).strong()).wrap());
                }
                ui.end_row();
                for (i, id) in package.components.iter().enumerate() {
                    ui.add(egui::Label::new(RichText::new(id).strong()).wrap());
                    for j in group * columns..group * columns + components.len() {
                        let value = package.kij.get(i).and_then(|row| row.get(j));
                        let label = ui.add(
                            egui::Label::new(value.map_or_else(
                                || "Missing".into(),
                                |value| units.decimal().format(value.to_string()),
                            ))
                            .wrap(),
                        );
                        ui.ctx().accesskit_node_builder(label.id, |node| {
                            node.set_description(format!(
                                "Row {id}, column {}",
                                package.components[j]
                            ));
                        });
                    }
                    ui.end_row();
                }
            });
        ui.add_space(SECTION_SPACE);
    }
}

fn nrtl_sources(ui: &mut Ui, components: &[String]) {
    let Ok(db) = LiquidDatabase::embedded() else {
        ui.label("The NRTL data could not be loaded.");
        return;
    };
    if components.len() < 2 {
        ui.label("A pure component uses no binary interactions.");
    }
    for (i, first) in components.iter().enumerate() {
        for second in &components[i + 1..] {
            let source = db
                .nrtl_binary(first, second)
                .map_or_else(|_| "Missing interaction data".into(), |pair| pair.source);
            ui.label(format!("{first} / {second} · {source}"));
        }
    }
}

fn package_identity(
    ui: &mut Ui,
    units: UnitDisplay,
    package: &PackageSelection,
    provenance: Option<&Provenance>,
) {
    let descriptor = package.variant.descriptor();
    if descriptor.capabilities.ph {
        ui.label(format!(
            "PH temperature search bounds · {} to {}",
            units.value(
                units.si_to_display(Quantity::Temperature, package.ph_minimum_temperature_k)
            ),
            format_quantity(
                units,
                Quantity::Temperature,
                package.ph_maximum_temperature_k
            )
        ));
    }
    if let Some(prov) = provenance {
        ui.label(format!("Model · {} ({})", prov.model, prov.model_version));
        ui.label(format!("Data · {} ({})", prov.data, prov.data_version));
        ui.label(format!("Engine · {}", prov.engine));
        if let Some(reference) = descriptor.reference_details {
            let reference = reference();
            ui.label(format!("Caloric reference · {}", reference.identifier));
            ui.label(reference.definition);
        } else if let Some(reference) = &prov.caloric_reference {
            ui.label(format!("Caloric reference · {reference}"));
        } else {
            ui.label("Caloric reference unavailable.");
        }
    } else {
        ui.label(
            "Model, data and caloric reference are unavailable until the package can be built.",
        );
        ui.label(format!("Engine · {}", flowsheet_project::ENGINE_REVISION));
    }
}

fn pure_components(ui: &mut Ui, package: &PackageSelection, units: UnitDisplay) {
    let (Ok(mut ids), Ok(db)) = (component_database(), ComponentDatabase::simulation()) else {
        ui.label("The component database is unavailable.");
        return;
    };
    ids.sort_unstable();
    let key = ui.scope_id().with("canonical_component");
    let prior = ui.data_mut(|data| data.get_temp::<String>(key));
    let position = |id: &str| ids.iter().position(|candidate| candidate == id);
    let selected = prior
        .as_deref()
        .and_then(position)
        .or_else(|| package.components.iter().find_map(|id| position(id)))
        .unwrap_or(0);
    let choice = ui
        .horizontal_wrapped(|ui| {
            dropdown(
                ui,
                "canonical_component",
                "Canonical ID",
                selected,
                |i| ids[i].as_str(),
                (0..ids.len()).map(|i| (i, None)),
            )
        })
        .inner;
    let id = &ids[choice.unwrap_or(selected)];
    if choice.is_some() {
        ui.data_mut(|data| data.insert_temp(key, id.clone()));
    }
    if id == thermo_data::kcl_water::KCL_COMPONENT_ID {
        ui.label("Formula · KCl    CAS · 7447-40-7");
        ui.label(format!(
            "Molar mass · {} g/mol (apparent KCl formula units)",
            1e3 * thermo_data::kcl_water::KCL_MOLAR_MASS_KG_MOL,
        ));
        return;
    }
    let Ok(component) = db.get(id) else {
        ui.label("No constants or ideal-gas caloric record for this ID in the shared pure-component database. Package-specific coefficients are separate.");
        return;
    };
    ui.label(format!(
        "Formula · {}    CAS · {}",
        component.formula(),
        component.cas()
    ));
    ui.label(format!(
        "Molar mass · {} g/mol",
        units
            .decimal()
            .format((component.molar_mass().value() * 1e3).to_string())
    ));
    ui.label(format!(
        "Critical temperature · {}",
        format_quantity(
            units,
            Quantity::Temperature,
            component.critical_temperature()
        )
    ));
    ui.label(format!(
        "Critical pressure · {}",
        format_quantity(units, Quantity::Pressure, component.critical_pressure())
    ));
    ui.label(format!(
        "Acentric factor · {}",
        units
            .decimal()
            .format(component.acentric_factor().to_string())
    ));
    let metadata = db.metadata_for([id.as_str()]);
    ui.label(format!(
        "Dataset · {} ({})",
        metadata.identifier, metadata.version
    ));
    if let Some(record) = component.terminal_reference() {
        terminal_reference(ui, record);
    } else {
        ui.label(format!("Source · {}", metadata.source));
    }
}

fn terminal_reference(ui: &mut Ui, record: &thermo_data::TerminalComponentReference) {
    ui.label(format!(
        "Terminal extract revision · {}",
        thermo_data::TERMINAL_COMPONENT_DATA_VERSION,
    ));
    ui.strong("Pure-component constants");
    ui.label(record.constants_source().unwrap_or("Unavailable"));
    ui.strong("Ideal-gas heat capacity");
    if let Some(cp) = &record.ideal_gas {
        ui.label(cp.source().unwrap_or("Source unavailable"));
        let [lo, _, hi] = cp.temperature_breaks_k;
        ui.label(format!("{} · simulator range {lo}–{hi} K", cp.correlation));
        if let Some(fit) = &cp.source_correlation {
            let [lo, hi] = fit.temperature_range_k;
            ui.label(format!("{} · source fit {lo}–{hi} K", fit.name));
        }
    } else {
        ui.label("Unavailable");
    }
    ui.strong("Ideal-gas formation data");
    if let Some(formation) = record
        .ideal_gas
        .as_ref()
        .and_then(|cp| cp.formation.as_ref())
    {
        ui.label(formation.source().unwrap_or("Source unavailable"));
        ui.label(format!(
            "Reference state · {} K, {} Pa absolute",
            formation.temperature_k, formation.pressure_pa,
        ));
    } else {
        ui.label("Unavailable");
    }
    ui.label("Liquid and transport correlations · unavailable in this extract");
}

fn package_library(ui: &mut Ui, ed: &mut Editor) {
    project_section(ui, "Package library", |ui| {
        let default = ed.package.as_ref().expect("project has a package");
        let choices =
            PackageChoice::ALL.map(|model| (Some(model), default.model_change_refusal(model)));
        let selected = crate::dropdown::standalone_dropdown(
            ui,
            "add_library_package",
            "Add package",
            None,
            |model| model.map_or("Add package", |model| model.descriptor().display_name),
            choices,
        )
        .flatten();
        if let Some(model) = selected {
            let highest = ed
                .package_library
                .keys()
                .copied()
                .chain(ed.fs.units().filter_map(|unit| {
                    cutter_destination(&unit.spec).map(CutterDestination::package_id)
                }))
                .filter(|id| id.0 <= flowsheet_core::MAX_IDENTIFIER)
                .max()
                .unwrap_or(PackageId::LEGACY_ALTERNATE);
            let id = PackageId(highest.0 + 1);
            let mut selection = default.with_model(
                model,
                "Explicit zero-kij approximation selected in Add package.",
            );
            if default.variant.uses_kij() && model.uses_kij() {
                selection.kij.clone_from(&default.kij);
                selection
                    .interaction_source
                    .clone_from(&default.interaction_source);
            }
            let checked = if id.0 > flowsheet_core::MAX_IDENTIFIER {
                Err("Package IDs are exhausted.".into())
            } else {
                selection.prepare().map_err(|error| error.to_string())
            };
            match checked {
                Ok(_) => ed.edit_infallible("Add package".into(), None, |inputs| {
                    inputs.package_library.insert(
                        id,
                        LibraryPackage {
                            name: None,
                            selection,
                        },
                    );
                }),
                Err(error) => ed.status = Some(error),
            }
        }
        let default = ed.package.as_ref().expect("project has a package");
        let mut rename = None;
        let mut remove = None;
        for (&id, entry) in &ed.package_library {
            ui.push_id(id.0, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let caption = ui.label(format!("Package {} name", id.0));
                    let mut name = entry.name.clone().unwrap_or_default();
                    let field = ui
                        .add(
                            egui::TextEdit::singleline(&mut name)
                                .hint_text(entry.selection.variant.descriptor().display_name),
                        )
                        .labelled_by(caption.id);
                    if field.changed() {
                        rename = Some((id, (!name.trim().is_empty()).then_some(name), field.id));
                    }
                    if entry.name.is_some() {
                        ui.label(entry.selection.variant.descriptor().display_name);
                    }
                    let used = package_is_used(&ed.fs, id)
                        || ed.subflowsheets.iter().any(|w| w.package == Some(id));
                    let button =
                        ui.add_enabled(!used, Button::new(format!("Remove package {}", id.0)));
                    if used {
                        button.on_disabled_hover_text("This package is assigned in the flowsheet.");
                    } else if button.clicked() {
                        remove = Some(id);
                    }
                });
                let status = flowsheet_project::package_compatibility(default, &entry.selection)
                    .map_or_else(
                        |reason| format!("Incompatible with project default · {reason}"),
                        |()| "Compatible with project default".to_owned(),
                    );
                ui.label(status);
            });
        }
        if let Some((id, name, field)) = rename {
            ed.edit_infallible("Rename package".into(), Some(field), |inputs| {
                inputs
                    .package_library
                    .get_mut(&id)
                    .expect("listed package")
                    .name = name;
            });
        }
        if let Some(id) = remove {
            ed.edit_infallible("Remove package".into(), None, |inputs| {
                inputs.package_library.remove(&id);
            });
        }
    });
}

fn cutter_assignments(
    ui: &mut Ui,
    fs: &Flowsheet,
    prepared: Option<&PreparedPackage>,
    variant: PackageChoice,
    library: &ProjectPackageLibrary,
) -> Option<UnitId> {
    let alternate = prepared.and_then(|p| p.cutter_alternate().ok().map(|a| a.selection().variant));
    let mut selected = None;
    for unit in fs.units() {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) = &unit.spec else {
            continue;
        };
        let assignment = match (alternate, spec.destination) {
            (_, Some(CutterDestination::Package(id))) => library.get(&id).map_or_else(
                || format!("Package {} unavailable", id.0),
                |entry| entry.display_name().into(),
            ),
            (None, _) => "Package assignment unavailable".into(),
            (Some(_), None) => "Choose a destination".into(),
            (Some(_), Some(CutterDestination::Project)) => {
                format!("Project ({})", variant.descriptor().short_code)
            }
            (Some(other), Some(CutterDestination::Alternate)) => {
                format!("Alternate ({})", other.descriptor().short_code)
            }
        };
        let link = ui.link(format!("{} · {assignment}", unit.name));
        if link.gained_focus() {
            link.scroll_to_me(None);
        }
        if link.clicked() {
            selected = Some(unit.id);
        }
    }
    selected
}

/// Read-only view of the stored pseudo-component characterisation inputs
/// (#229, #238). Derived constants are recomputed from these when the
/// package is built; editing is not offered yet.
fn pseudo_components(ui: &mut Ui, units: UnitDisplay, package: &PackageSelection) {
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
                ui.label(units.decimal().format(format!("{:.4}", p.specific_gravity)));
                ui.end_row();
                ui.label("Molar mass");
                ui.label(match p.molar_mass_kg_per_mol {
                    Some(m) => format!(
                        "{} g/mol (measured)",
                        units.decimal().format(format!("{:.2}", m * 1e3))
                    ),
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
                                "Tc {}, Pc {}, ω {} (specified)",
                                format_quantity(
                                    units,
                                    Quantity::Temperature,
                                    c.critical_temperature_k
                                ),
                                format_quantity(units, Quantity::Pressure, c.critical_pressure_pa),
                                units.decimal().format(format!("{:.4}", c.acentric_factor))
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
