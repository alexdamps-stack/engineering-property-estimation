//! Unit properties view: tag, specification, feed composition, connections
//! and results.

mod heater_sizing;

use eframe::egui::{
    self, Response, RichText, Ui, UiBuilder,
    accesskit::{Live, Role},
    style::ScrollAnimation,
};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::units::columns::DistillationSizingResult;
use flowsheet_core::units::columns::ShortcutTraySizing;
use flowsheet_core::units::heat_transport::{
    AirCoolerThermal, ExchangerPassDirection, ExchangerPassThermal, HeatExchangerSizingEstimate,
    HeatExchangerSizingIssue,
};
use flowsheet_core::units::multiphase::DecanterSizingResult;
use flowsheet_core::units::multiphase::three_phase_column::sizing::ThreePhaseColumnSizing;
use flowsheet_core::units::reactors::conversion_sizing::ConversionReactorEstimate;
use flowsheet_core::units::reactors::yield_sizing::{
    YieldReactorSizingResult, YieldReactorVolumeBasis,
};
use flowsheet_core::units::rotating::CompressorSizingResult;
use flowsheet_core::units::separator_sizing::SeparatorSizingResult;
use flowsheet_core::units::simple_logical::{
    AdjustSpec, BalanceSpec, CalculatorSpec, SetSpec, SpreadsheetSpec, TankSizing,
};
use flowsheet_core::units::{HeatTransportSpec, SimpleLogicalSpec};
use flowsheet_core::{
    ExchangerSpec, PortDirection, PortMedium, PortRef, RateBasis, ReactionDefinition, SpecProblem,
    Unit, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{Currency, Fingerprints, ReactionResult};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use super::inspector::{Section, Sections, handoff_button};
use super::messages::{Message, MessageTarget};
use super::presentation::{ReactorTable, ReactorTables, material_readout};
use super::reaction::{Chemistry, extent_form, inerts_form, set_picker, yields_form};
use super::spec::{
    DefaultFields, FieldLookup, adjustable_quantity, columns, difference_quantity,
    measurement_quantity, opt_field, port_counts, quantity_edit, spec_form, spreadsheet, user_unit,
    vessel_sizing,
};
use super::{
    ProjectAction, numeric_readout, result_value, result_warning, stale_notice, status_style,
};
use crate::app::commands::CommandId;
use crate::editor::{Editor, ItemStatus, Selection, edit_field};
use crate::symbols::Theme;
use crate::ui_style::{self, inspector_grid, section_heading};
use crate::units::{Quantity, UnitDisplay, format_quantity, format_residual};

mod equilibrium_reactor_sizing;

const SPECIFICATIONS: Section = Section::new("specifications", "Specifications");
const CONNECTIONS: Section = Section::new("connections", "Connections");
const RESULTS: Section = Section::new("results", "Results");
const REACTIONS: Section = Section::new("reactions", "Reactions");
const YIELDS: Section = Section::new("yields", "Mass yields");
const INERTS: Section = Section::new("inerts", "Inert components");

fn reactor_sections(spec: &UnitSpec) -> Vec<Section> {
    match spec {
        UnitSpec::YieldReactor { .. } => vec![REACTIONS, YIELDS],
        UnitSpec::GibbsReactor { .. } => vec![REACTIONS, INERTS],
        _ if spec.reaction_set().is_some() => vec![REACTIONS],
        _ => Vec::new(),
    }
}

pub(super) fn section_list(spec: &UnitSpec) -> Vec<Section> {
    let extra: Vec<_> = match spec {
        UnitSpec::Columns(spec) => columns::section_list(spec).to_vec(),
        _ => reactor_sections(spec),
    };
    if extra.is_empty() && !matches!(spec, UnitSpec::Columns(_)) {
        return extra;
    }
    let mut sections = vec![SPECIFICATIONS];
    sections.extend(extra);
    sections.extend([CONNECTIONS, RESULTS]);
    sections
}

pub(super) struct UnitInspector {
    pub(super) unit: Unit,
    pub(super) status: ItemStatus,
    pub(super) fingerprints: Fingerprints,
    pub(super) sections: Sections,
}

pub(super) fn unit_properties(
    ui: &mut Ui,
    ed: &mut Editor,
    inspector: &UnitInspector,
    activated: Option<&Message>,
    notice: &mut Option<Message>,
) -> Option<ProjectAction> {
    let UnitInspector {
        unit,
        status,
        fingerprints,
        sections,
    } = inspector;
    let id = unit.id;
    let theme = Theme::for_ui(ui);

    if unit.kind == UnitKind::Spreadsheet {
        section_heading(ui, "Worksheet");
        diagnostic_notice(ui, activated, notice);
        if ui.is_enabled() {
            ui.push_id(("spreadsheet", id), |ui| spreadsheet::panel(ui, ed, id));
        } else if let Some(spec) = SpreadsheetSpec::of(&unit.spec) {
            // The editable worksheet window keeps its open state in the shared context.
            spreadsheet::show_values(ui, ed, id, spec);
        }
        return None;
    }
    let mut spec = unit.spec.clone();
    DefaultFields::begin(ui, unit);
    let mut selected_link = None;
    let mut action = None;
    let u = ed.display();
    port_counts::begin(ui, ed, unit);
    let pending = ui.make_persistent_id(("inspector_diagnostic_target", id));
    let follow_up = ui
        .data_mut(|data| data.remove_temp::<Option<Message>>(pending))
        .flatten();
    let probe = activated.is_some();
    let activated = activated.or(follow_up.as_ref());
    let activated_target = activated.and_then(|message| message.target);
    let focus_composition = activated_target == Some(MessageTarget::FeedComposition);
    let field = match activated_target {
        Some(MessageTarget::Specification(field)) => Some(field),
        _ => None,
    };
    if let Some(field) = field
        && !ed.fs.units().any(|writer| {
            SetSpec::writes(writer)
                .any(|(_, target)| target.unit == id && target.field.label() == field)
        })
    {
        FieldLookup::begin(ui, MessageTarget::Specification(field), probe);
    } else if let Some(target @ MessageTarget::ParticlePopulation(..)) = activated_target {
        FieldLookup::begin(ui, target, probe);
    }
    if !matches!(spec, UnitSpec::Product | UnitSpec::EnergySink) {
        sections.show(ui, SPECIFICATIONS, true, |ui| {
            if let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(spec)) = &mut spec {
                ui.push_id(("user_unit", id), |ui| {
                    let command = CommandId::OpenModelBuilder.command();
                    let reason = crate::model_builder::ModelBuilder::mode_reason(spec);
                    let response =
                        ui.add_enabled(reason.is_none(), egui::Button::new(command.label));
                    theme.focus_outline(ui, &response, -1.0);
                    if let Some(reason) = reason {
                        ui.ctx().accesskit_node_builder(response.id, |node| {
                            node.set_description(reason)
                        });
                        response.clone().on_disabled_hover_text(reason);
                    }
                    if response.clicked() {
                        action = Some(ProjectAction::OpenModelBuilder(id, response.id, None));
                    }
                    if let Some((target, trigger)) = user_unit::form(ui, spec, &ed.fs, u) {
                        action = Some(ProjectAction::OpenModelBuilder(id, trigger, Some(target)));
                    }
                });
            } else {
                let grid_id = ("spec", ed.project_generation, id);
                let grid = if ui.clip_rect().width() < ui_style::NARROW_INSPECTOR_WIDTH {
                    inspector_grid(ui, grid_id)
                } else {
                    egui::Grid::new(grid_id).num_columns(2)
                };
                grid.show(ui, |ui| {
                    if let UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) =
                        &mut spec
                    {
                        super::spec::cutter_form(ui, spec, ed, id);
                    } else {
                        spec_form(ui, unit.kind, &mut spec, u, ed.package_for_unit(id), &ed.fs);
                    }
                    for writer in ed.fs.units() {
                        for (_, target) in
                            SetSpec::writes(writer).filter(|(_, target)| target.unit == id)
                        {
                            ui.label(format!("Linked {}", target.field.label()));
                            if ui.link(&writer.name).clicked() {
                                selected_link = Some(Selection::Unit(writer.id));
                            }
                            ui.end_row();
                        }
                    }
                });
                if let UnitSpec::ParticleFeed(feed) = &mut spec {
                    let components = ed
                        .package_for_unit(id)
                        .map_or(&[][..], |p| p.components.as_slice());
                    ui.push_id(("particle_feed", ed.project_generation, id), |ui| {
                        super::spec::particles::populations(ui, feed, u, components);
                    });
                }
            }
        });
    }
    if !reactor_sections(&spec).is_empty() {
        sections.show(ui, REACTIONS, true, |ui| {
            action = reactor_reactions(ui, ed, id, &mut spec, u);
        });
    }
    let components = ed
        .package_for_unit(id)
        .map_or(&[][..], |p| p.components.as_slice());
    match &mut spec {
        UnitSpec::YieldReactor {
            mass_yields,
            inerts,
            ..
        } => {
            sections.show(ui, YIELDS, true, |ui| {
                yields_form(ui, mass_yields, inerts, components)
            });
        }
        UnitSpec::GibbsReactor { inerts, .. } => {
            sections.show(ui, INERTS, true, |ui| inerts_form(ui, inerts, components));
        }
        UnitSpec::Columns(spec) => columns::extra_form(ui, sections, id, spec, u, components),
        _ => {}
    }
    let lookup = FieldLookup::finish(ui);
    let target = lookup.as_ref().and_then(FieldLookup::target);
    if lookup.is_some_and(|lookup| lookup.probed || lookup.sizing) {
        // A collapsed section or a new grid may render only for measurement.
        // Open the target section and look up its live control in the next pass.
        if let Some((_, _, section)) = target {
            if let Some(section) = section {
                Section::open(ui, section);
            }
            if let Some(message) = activated {
                ui.data_mut(|data| data.insert_temp(pending, Some(message.clone())));
            }
        } else {
            diagnostic_notice(ui, activated, notice);
        }
        ui.ctx()
            .request_discard("Lay out inspector after finding diagnostic field");
        ui.request_repaint();
    } else if let Some((field, rect, _)) = target {
        ui.scroll_to_rect_animation(rect, None, ScrollAnimation::none());
        // The key that activated the message must never reach the new editor.
        ui.memory_mut(|mem| mem.request_focus(field));
        ui.request_repaint();
    } else if !focus_composition {
        diagnostic_notice(ui, activated, notice);
    }
    if let Some(s) = BalanceSpec::of(&spec).filter(|s| !matches!(s, BalanceSpec::Legacy))
        && let Some(message) = s.reference_error(&ed.fs)
    {
        ui.colored_label(theme.error, message);
    }
    let defaults = DefaultFields::finish(ui);
    let result = if ui.is_enabled() {
        ed.set_inspector_spec(id, spec, edit_field(ui.ctx()), Some(&defaults))
    } else {
        Ok(())
    };
    if let Some(stream) = port_counts::finish(ui, ed, unit, result) {
        selected_link = Some(Selection::Stream(stream));
    }
    if let Err(e) = result {
        ed.status = Some(format!("Specification not changed: {e}."));
    }
    let updated = ed.fs.unit(id).unwrap_or(unit);
    for issue in ed.fs.spec_issues(updated) {
        if !matches!(
            issue.problem,
            SpecProblem::Missing | SpecProblem::ParticlePopulation(_)
        ) {
            ui.colored_label(
                theme.warning,
                format!("! {} {}", issue.field, issue.problem),
            );
        }
    }
    let composition = ed
        .fs
        .unit(id)
        .is_some_and(|unit| unit.spec.requires_carrier_composition())
        .then(|| feed_composition(ui, ed, id))
        .flatten();
    if focus_composition {
        if let Some(response) = composition {
            if response.enabled() {
                response.scroll_to_me_animation(None, ScrollAnimation::none());
                response.request_focus();
                ui.request_repaint();
            } else if probe && let Some(message) = activated {
                ui.data_mut(|data| data.insert_temp(pending, Some(message.clone())));
                ui.request_repaint();
            } else {
                diagnostic_notice(ui, activated, notice);
            }
        } else {
            diagnostic_notice(ui, activated, notice);
        }
    }

    let updated = ed.fs.unit(id).unwrap_or(unit);
    let ports = updated.ports();
    if !ports.is_empty() && !matches!(unit.kind, UnitKind::Set | UnitKind::Adjust) {
        sections.show(ui, CONNECTIONS, false, |ui| {
            inspector_grid(ui, ("ports", id)).show(ui, |ui| {
                for (i, port) in ports.iter().enumerate() {
                    let label = match port.medium {
                        PortMedium::Material => port.label(),
                        PortMedium::Energy => format!("{port} (energy)"),
                    };
                    ui.label(label);
                    let endpoint = PortRef::new(id, i);
                    match (ed.fs.stream_at(endpoint), port.unavailable_reason) {
                        (Some(s), _) => {
                            let sid = s.id;
                            if ui
                                .link(crate::canvas::stream_full_label(&ed.fs, s))
                                .clicked()
                            {
                                selected_link = Some(Selection::Stream(sid));
                            }
                        }
                        (None, Some(reason)) => {
                            ui.label(format!("Unavailable. {reason}."));
                        }
                        (None, None) if port.medium == PortMedium::Energy => {
                            let label = if updated.spec.requires_connection(port) {
                                "Required · connect energy…"
                            } else {
                                "Optional · connect energy…"
                            };
                            let response =
                                ui.link(label).accessible_name(format!("{port}: {label}"));
                            theme.focus_outline(ui, &response, -1.0);
                            if response.clicked() {
                                action = Some(ProjectAction::ConnectEnergy(
                                    response.id,
                                    endpoint,
                                    port.direction,
                                ));
                            }
                        }
                        (None, None) if port.optional => {
                            ui.label(RichText::new("optional, not connected").weak());
                        }
                        (None, None) => {
                            ui.label(RichText::new("not connected").color(theme.warning));
                        }
                    }
                    ui.end_row();
                }
            });
        });
    }

    if let Some(calculator) = CalculatorSpec::of(&unit.spec) {
        spreadsheet::show_values(ui, ed, id, &calculator.sheet);
    } else {
        sections.show(ui, RESULTS, false, |ui| {
            unit_results(ui, ed, id, *status, fingerprints);
            if unit.kind == UnitKind::Product
                && let Some(inlet) = ed.fs.stream_at(PortRef::new(id, 0))
                && let Some((status, result)) = {
                    let presentation = ed.stream_presentation(inlet.id, fingerprints);
                    presentation.status.zip(presentation.material)
                }
                && !result.particle_populations.is_empty()
            {
                let stale = status == ItemStatus::Stale;
                let u = ed.display();
                ui.label("Product mass flow");
                result_value(
                    ui,
                    format_quantity(u, Quantity::MassFlow, result.mass_flow_kg_s),
                    stale,
                );
                super::stream::particle_results(ui, result, u, stale);
            }
            if unit.kind == UnitKind::EquilibriumReactor {
                equilibrium_reactor_sizing::show(ui, ed, id);
            }
        });
    }
    ui.add_space(12.0);
    if let Some(item) = selected_link {
        ed.select(Some(item));
    }
    action
}

fn reactor_reactions(
    ui: &mut Ui,
    ed: &mut Editor,
    reactor: UnitId,
    spec: &mut UnitSpec,
    u: UnitDisplay,
) -> Option<ProjectAction> {
    let command = CommandId::EditReactions;
    let button = handoff_button(ui, command.command().label, None);
    if button.clicked() {
        return Some(ProjectAction::SelectionCommand(command, button));
    }
    let Some((kind, mut selected)) = spec.reaction_set() else {
        match spec {
            UnitSpec::YieldReactor { .. } => {
                ui.label("Uses mass yields and does not use a reaction set.")
            }
            UnitSpec::GibbsReactor { .. } => {
                ui.label("Uses candidate components and does not use a reaction set.");
                let button = ui.button("Edit components");
                if button.clicked() {
                    return Some(ProjectAction::EditComponents(button.id));
                }
                button
            }
            _ => unreachable!("expected a reactor"),
        };
        return None;
    };
    let library = ed.fs.reactions();
    let kind_name = kind.to_string().to_lowercase();
    let has_sets = library.sets().values().any(|set| set.kind == kind);
    let has_ready_sets = library
        .sets()
        .keys()
        .any(|&id| library.resolve_set(kind, Some(id)).is_ok());
    let unselected = if has_ready_sets {
        format!("Choose a {kind_name} set")
    } else if has_sets {
        format!("No complete {kind_name} sets")
    } else {
        format!("No {kind_name} sets")
    };
    let picker = set_picker(ui, library, &mut selected, Some(kind), &unselected);
    super::spec::FieldLookup::record(ui, "reaction set", &picker);
    if picker.changed() {
        spec.set_reaction_set(selected);
    }
    let set = match library.resolve_set(kind, selected) {
        Ok(set) => set,
        Err(issue) => {
            ui.label(format!(
                "This reactor needs a {kind_name} reaction set with at least one reaction."
            ));
            if issue.field == "reaction in set" {
                ui.label(format!(
                    "{} {}. Open Reactions to review the assigned set.",
                    issue.field, issue.problem
                ));
            } else if selected
                .and_then(|id| library.sets().get(&id))
                .is_some_and(|set| set.kind == kind && set.reactions.is_empty())
            {
                ui.label("The assigned set is empty. Open Reactions and use Add reaction.");
            } else if has_ready_sets {
                ui.label("Choose a set here or open Reactions to create one.");
            } else if has_sets {
                ui.label("Open Reactions to add a reaction to a set, then choose the set here.");
            } else {
                ui.label(format!(
                    "Open Reactions and use New reaction set to create a {kind_name} set."
                ));
            }
            return None;
        }
    };
    let set_id = selected.expect("resolved set");
    let prepared = ed.package.as_ref().and_then(|default| {
        let assignments = flowsheet_project::SubflowsheetTree::new(&ed.subflowsheets)
            .package_assignments(default, &ed.package_library);
        let id = ed.fs.preview_unit_packages(&assignments)[&reactor];
        let selection = ed
            .package_library
            .get(&id)
            .map_or(default, |entry| &entry.selection);
        let package = ed.package_cache.get(selection).built.as_ref().ok()?;
        if id == flowsheet_core::PackageId::LEGACY_ALTERNATE {
            package.cutter_alternate().ok()
        } else {
            Some(package)
        }
    });
    let chemistry = Chemistry::new(prepared.map_or(&[], |p| p.selection().components.as_slice()));
    for (index, id) in set.reactions.iter().copied().enumerate() {
        let reaction = &library.reactions()[&id];
        let definition = &reaction.definition;
        let link = ui.push_id(id, |ui| ui.link(&reaction.name)).inner;
        if link.clicked() {
            return Some(ProjectAction::OpenReaction(set_id, id));
        }
        let (formula, names) = chemistry.summary(definition);
        ui.monospace(formula)
            .on_hover_text(RichText::new(names).monospace());
        if let Some(issue) = definition.issues().first() {
            ui.label(format!("{} {}.", issue.field, issue.problem));
        } else if let Some(prepared) = prepared {
            match definition.check_package(prepared.package(), index + 1) {
                Ok(()) => ui.label("Ready"),
                Err(error) => ui.label(error),
            };
        } else {
            ui.label("Package unavailable");
        }
        if let UnitSpec::ConversionReactor { extents, .. } = spec {
            let mut extent = extents.get(&id).cloned().unwrap_or_default();
            let before = extent.clone();
            let draft = ui.make_persistent_id((
                "reaction_extent_draft",
                ed.project_generation,
                reactor,
                set_id,
                id,
            ));
            inspector_grid(ui, ("reaction_extent", id)).show(ui, |ui| {
                extent_form(ui, &mut extent, draft, definition.coefficients(), u);
            });
            if extent != before {
                extents.insert(id, extent);
            }
        }
    }
    if let UnitSpec::Cstr { kinetics, .. }
    | UnitSpec::PlugFlow { kinetics, .. }
    | UnitSpec::Batch { kinetics, .. } = spec
        && set.reactions.iter().any(|id| {
            matches!(&library.reactions()[id].definition,
                ReactionDefinition::Kinetic(r) if r.rate_basis == RateBasis::CatalystMass)
        })
    {
        inspector_grid(ui, "catalyst_loading").show(ui, |ui| {
            opt_field(
                ui,
                "Catalyst bulk density",
                &mut kinetics.catalyst_bulk_density_kg_m3,
                Quantity::Density,
                u,
            );
        });
    }
    None
}

fn diagnostic_notice(ui: &mut Ui, activated: Option<&Message>, notice: &mut Option<Message>) {
    if let Some(message) = activated {
        *notice = Some(message.clone());
    }
    if let Some(message) = notice {
        let theme = Theme::for_ui(ui);
        let (_, _, color) = status_style(message.display_status(), &theme);
        let response = ui
            .push_id("diagnostic_notice", |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&message.text).color(color))
                        .wrap()
                        .sense(egui::Sense::focusable_noninteractive()),
                )
            })
            .inner;
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
        if activated.is_some() {
            response.request_focus();
            response.scroll_to_me_animation(None, ScrollAnimation::none());
        }
        theme.focus_outline(ui, &response, -1.0);
    }
}

fn feed_composition(ui: &mut Ui, ed: &mut Editor, id: UnitId) -> Option<egui::Response> {
    let units = ed.display();
    section_heading(
        ui,
        format!("Composition ({})", units.mole_fraction_symbol()),
    );
    let Some(package) = ed.package_for_unit(id).cloned() else {
        ui.label(
            RichText::new("Choose components and a property package in Properties.")
                .small()
                .weak(),
        );
        return None;
    };
    let theme = Theme::for_ui(ui);
    let n = package.components.len();
    if n == 0 {
        ui.colored_label(
            theme.warning,
            "! The property package has no components; create a project with at least one component.",
        );
        return None;
    }
    let solvent = match ed.fs.unit(id).map(|unit| &unit.spec) {
        Some(UnitSpec::Feed {
            molar_flow_mol_s, ..
        }) => property_packages::reactive_analysis::SolventBasis::for_roster(
            package.variant.descriptor(),
            &package.components,
            None,
        )
        .map(|basis| (basis, *molar_flow_mol_s)),
        _ => None,
    };
    if let Some((basis, molar_flow_mol_s)) = solvent {
        let before = ed.feeds.get(&id).map(Vec::as_slice);
        let edit = ui
            .push_id(("feed_solvent", ed.project_generation, id), |ui| {
                crate::solvent_input::show(
                    ui,
                    units,
                    basis,
                    before,
                    molar_flow_mol_s,
                    before.into_iter().flatten().copied(),
                )
            })
            .inner;
        if let Some((fractions, flow)) = edit
            && let Err(error) = ed.set_solvent_feed(id, fractions, flow)
        {
            ui.colored_label(
                theme.error,
                format!("Solvent composition could not be applied. {error}"),
            );
        }
    }
    let Some(mut x) = ed.feeds.get(&id).cloned() else {
        return Some(
            ui.horizontal(|ui| {
                let enter = engineering_desktop_style::fields::empty_field(
                    ui,
                    engineering_desktop_style::theme::ValueRole::Required,
                    ui_style::NUMBER_WIDTH,
                    "Enter composition",
                )
                .accessible_name("Enter composition")
                .on_hover_text("Start from equal mole fractions");
                if enter.clicked() {
                    ed.set_feed(id, equal_fractions(n), None, true);
                }
                enter
            })
            .inner,
        );
    };
    let mut seeded = ed.fs.unit(id).is_some_and(|unit| {
        unit.default_spec_fields
            .contains(&flowsheet_core::DefaultSpecField::FeedComposition)
    });
    let role = if seeded {
        ValueRole::Default
    } else {
        ValueRole::Specified
    };
    let relevant = x.iter().position(|v| !(0.0..=1.0).contains(v)).unwrap_or(0);
    let editor = ui_style::inspector_grid(ui, ("composition", ed.project_generation, id))
        .show(ui, |ui| {
            let mut editor = None;
            for (index, (id, value)) in package.components.iter().zip(&mut x).enumerate() {
                let component = crate::component_display::ComponentDisplay::new(id);
                let label = ui.add(egui::Label::new(component.label()).wrap());
                let response = quantity_edit::mole_fraction(
                    ui,
                    label.id,
                    value,
                    units,
                    role,
                    solvent.is_some(),
                )
                .accessible_name(component.name.as_ref());
                if response.changed() && seeded {
                    seeded = false;
                    ui.request_repaint();
                }
                if index == relevant {
                    editor = Some(response);
                }
                ui.end_row();
            }
            editor
        })
        .inner;
    let sum: f64 = x.iter().sum();
    ui.horizontal(|ui| {
        let off = !sum.is_finite() || (sum - 1.0).abs() > COMPOSITION_SUM_TOLERANCE;
        let text = format!(
            "Sum {}",
            units.mole_fraction_value(sum.is_finite().then_some(sum))
        );
        if off {
            ui.colored_label(theme.warning, format!("! {text}"));
            if sum.is_finite()
                && sum > 0.0
                && x.iter().all(|v| v.is_finite() && *v >= 0.0)
                && ui
                    .small_button("Normalize")
                    .accessible_name(format!(
                        "Normalize composition to {}",
                        units.mole_fraction_value(Some(1.0))
                    ))
                    .on_hover_text(format!(
                        "Normalize to {}",
                        units.mole_fraction_value(Some(1.0))
                    ))
                    .clicked()
            {
                for v in x.iter_mut() {
                    *v /= sum;
                }
                seeded = false;
            }
        } else {
            ui.label(RichText::new(text).weak());
        }
    });
    if ui.is_enabled() {
        ed.set_feed(id, x, edit_field(ui.ctx()), seeded);
    }
    editor
}

fn quantity_readout(
    ui: &mut Ui,
    units: UnitDisplay,
    q: Quantity,
    si: f64,
    stale: bool,
) -> Response {
    quantity_readout_with(ui, units, q, si, stale, UnitDisplay::value)
}

fn quantity_readout_with(
    ui: &mut Ui,
    units: UnitDisplay,
    q: Quantity,
    si: f64,
    stale: bool,
    format: fn(UnitDisplay, f64) -> String,
) -> Response {
    let value = units.si_to_display(q, si);
    let symbol = units.symbol(q);
    let response = numeric_readout(ui, format(units, value), symbol, stale);
    if value.is_finite() {
        let full = format!("{} {symbol}", units.decimal().format(format!("{value:?}")));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            if stale {
                node.set_description(format!("Stale. {full}"));
            } else {
                node.set_description(format!("Calculated. {full}"));
            }
        });
        response.on_hover_text(full)
    } else {
        response
    }
}

fn exchanger_sizing_results(
    ui: &mut Ui,
    sizing: &Result<HeatExchangerSizingEstimate, HeatExchangerSizingIssue>,
    units: UnitDisplay,
    stale: bool,
) {
    let estimate = match sizing {
        Ok(estimate) => estimate,
        Err(issue) => {
            ui.label("FEL sizing unavailable");
            result_warning(ui, issue.message(), stale);
            ui.end_row();
            return;
        }
    };
    use Quantity::{Area, Fraction, TemperatureDifference, ThermalConductance};
    for (label, quantity, value) in [
        (
            "Hot-end approach",
            TemperatureDifference,
            estimate.hot_end_approach_k,
        ),
        (
            "Cold-end approach",
            TemperatureDifference,
            estimate.cold_end_approach_k,
        ),
        (
            "Minimum sampled approach",
            TemperatureDifference,
            estimate.minimum_sampled_approach_k,
        ),
        (
            "Pinch location (duty from cold end)",
            Fraction,
            estimate.minimum_approach_duty_fraction,
        ),
        (
            "Maximum sampled profile deviation",
            TemperatureDifference,
            estimate.maximum_sampled_profile_deviation_k,
        ),
        (
            "Counterflow LMTD",
            TemperatureDifference,
            estimate.counterflow_lmtd_k,
        ),
        (
            "Corrected LMTD",
            TemperatureDifference,
            estimate.corrected_lmtd_k,
        ),
        (
            "Effective UA (F × U × A)",
            ThermalConductance,
            estimate.effective_ua_w_k,
        ),
        (
            "Required UA (U × A)",
            ThermalConductance,
            estimate.required_ua_w_k,
        ),
        ("Calculated FEL area", Area, estimate.calculated_area_m2),
        ("FEL area with margin", Area, estimate.area_with_margin_m2),
    ] {
        ui.label(label);
        quantity_readout(ui, units, quantity, value, stale);
        ui.end_row();
    }
}

fn unit_results(ui: &mut Ui, ed: &mut Editor, id: UnitId, status: ItemStatus, fps: &Fingerprints) {
    let theme = Theme::for_ui(ui);
    let u = ed.display();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if status == ItemStatus::Failed
            && let Some(f) = ed.unit_failure(id, fps)
        {
            ui.colored_label(theme.error, format!("✖ {}", f.message));
            ui.label(
                RichText::new("No values are shown for a failed calculation.")
                    .small()
                    .weak(),
            );
            return;
        }
        let stale = status == ItemStatus::Stale;
        if stale
            || ed.results.as_ref().is_some_and(|results| {
                results.unit_currency(id, fps) == Currency::Stale
                    || (matches!(status, ItemStatus::Solved | ItemStatus::Warning)
                        && ed.fs.unit(id).is_some_and(|unit| {
                            unit.ports().iter().enumerate().any(|(i, port)| {
                                (port.medium == PortMedium::Energy || port.direction == PortDirection::Outlet)
                                    && ed.fs.stream_at(PortRef::new(id, i)).is_some_and(|stream| {
                                        ed.stream_status(stream.id, fps) == Some(ItemStatus::Stale)
                                    })
                            })
                        }))
            })
        {
            stale_notice(ui, ed);
        }
        let unit = ed.fs.unit(id);
        let kind = unit.map(|x| x.kind);
        let sizing_ready = unit.is_some_and(|unit| vessel_sizing::missing_fields(&unit.spec).is_empty());
        let Some(r) = ed.unit_result_values(id, status) else {
            if status == ItemStatus::Stale {
                ui.label("Solve again to calculate values for the updated components.");
            } else {
                ui.label(RichText::new("Not solved — no values.").weak());
            }
            return;
        };
        let result_package = ed.package_selection(r.package_id.unwrap_or(flowsheet_core::PackageId::DEFAULT));
        if let Some(p) = &r.provenance {
            result_value(ui, format!("Model {} ({})", p.model, p.model_version), stale);
        }
        if let Some(kind) = kind {
            super::solids_method::show(ui, kind);
        }
        if let Some(looping) = r.calcium_looping {
            inspector_grid(ui, ("calcium_looping_results", id)).show(ui, |ui| {
                for (label, value, quantity) in [
                    ("Carbonation extent", looping.carbonation_mol_s, Quantity::MolarFlow),
                    ("Calcination extent", looping.regeneration_mol_s, Quantity::MolarFlow),
                    ("Sulfation extent", looping.sulfation_mol_s, Quantity::MolarFlow),
                    ("Fresh CaO", looping.makeup_cao_mol_s, Quantity::MolarFlow),
                    ("Recycle CaO", looping.recycle_mol_s[0], Quantity::MolarFlow),
                    ("Recycle CaCO₃", looping.recycle_mol_s[1], Quantity::MolarFlow),
                    ("Recycle CaSO₄", looping.recycle_mol_s[2], Quantity::MolarFlow),
                    ("Purge CaO", looping.purge_mol_s[0], Quantity::MolarFlow),
                    ("Purge CaCO₃", looping.purge_mol_s[1], Quantity::MolarFlow),
                    ("Purge CaSO₄", looping.purge_mol_s[2], Quantity::MolarFlow),
                    ("Carbonator duty", looping.carbonator_duty_w, Quantity::Duty),
                    ("Calciner duty", looping.calciner_duty_w, Quantity::Duty),
                    ("Gas cooling duty", looping.gas_cooling_duty_w, Quantity::Duty),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, quantity, value, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(separation) = &r.solids_separation {
            let wet = separation.wet_collection.as_ref();
            if let Some(collection) = wet.map(|r| &r.gas).or(separation.dry_collection.as_ref()) {
                ui.strong(if wet.is_some() { "Wet gas collection" } else { "Dry gas collection" });
                inspector_grid(ui, ("dry_collection", id)).show(ui, |ui| {
                    for (label, value, quantity) in [
                        ("Gas pressure drop", Some(collection.pressure_drop_pa), Quantity::PressureDrop),
                        ("Inlet gas velocity", collection.inlet_velocity_m_s, Quantity::Velocity),
                        ("Inlet dust concentration", Some(collection.inlet_dust_kg_m3), Quantity::DustConcentration),
                        ("Outlet fines flow", Some(collection.outlet_fines_kg_s), Quantity::MassFlow),
                        ("Outlet fines concentration", Some(collection.outlet_fines_kg_m3), Quantity::DustConcentration),
                    ] {
                        if let Some(value) = value {
                            ui.label(label);
                            quantity_readout(ui, u, quantity, value, stale);
                            ui.end_row();
                        }
                    }
                    if let Some(wet) = wet {
                        for (label, flow) in [
                            ("Water evaporated", wet.water_evaporated_kg_s),
                            ("Stack liquor mist", wet.liquor_mist_kg_s),
                            ("Slurry liquor", wet.slurry_liquor_kg_s),
                        ] {
                            ui.label(label);
                            quantity_readout(ui, u, Quantity::MassFlow, flow, stale);
                            ui.end_row();
                        }
                    }
                    for (population, by_constituent) in &collection.capture_by_bin {
                        for (constituent, grades) in by_constituent {
                            for (bin, &fraction) in grades.iter().enumerate() {
                                ui.label(format!("{population} · {constituent} · bin {} capture", bin + 1));
                                quantity_readout(ui, u, Quantity::Fraction, fraction, stale);
                                ui.end_row();
                            }
                        }
                    }
                });
            }
            let recovered = match kind {
                Some(UnitKind::Screen) => "oversize",
                Some(UnitKind::Hydrocyclone) => "underflow",
                Some(UnitKind::RotaryFilter) => "cake",
                Some(UnitKind::VenturiScrubber) => "slurry",
                _ => "solids outlet",
            };
            ui.label(format!("Dry mass recovery to {recovered}"));
            inspector_grid(ui, ("solids_recovery", id)).show(ui, |ui| {
                for (label, fraction) in [("Overall", separation.dry_recovery_fraction)]
                    .into_iter()
                    .chain(
                        separation
                            .constituent_recovery_fractions
                            .iter()
                            .map(|(name, fraction)| (name.as_str(), *fraction)),
                    )
                {
                    ui.label(label);
                    if let Some(fraction) = fraction {
                        quantity_readout(ui, u, Quantity::Fraction, fraction, stale);
                    } else {
                        result_value(ui, "Undefined at zero feed dry mass", stale);
                    }
                    ui.end_row();
                }
            });
            let labels: &[(usize, &str)] = match kind {
                Some(UnitKind::Screen) => &[(0, "Feed"), (1, "Oversize"), (2, "Undersize")],
                Some(UnitKind::Hydrocyclone) => &[(0, "Feed"), (1, "Overflow"), (2, "Underflow")],
                Some(UnitKind::RotaryFilter) => &[(0, "Feed"), (1, "Filtrate"), (2, "Cake")],
                Some(UnitKind::Centrifuge) => &[(0, "Feed"), (1, "Centrate"), (2, "Solids outlet")],
                Some(UnitKind::VenturiScrubber) => &[(0, "Gas inlet"), (2, "Gas outlet"), (3, "Slurry")],
                _ if separation.dry_collection.is_some() => &[(0, "Feed"), (1, "Gas outlet"), (2, "Solids outlet")],
                _ => &[(0, "Feed"), (1, "Fluid outlet"), (2, "Solids outlet")],
            };
            for &(port, label) in labels {
                if let Some(stream) = ed.fs.stream_at(PortRef::new(id, port))
                    && let Some(result) = ed.result_values().and_then(|r| r.streams.get(&stream.id))
                {
                    ui.push_id(("solids_distribution", port), |ui| {
                        ui.strong(label);
                        if result.particle_populations.is_empty() {
                            result_value(ui, "No particle populations", stale);
                        } else {
                            super::stream::particle_results(ui, result, u, stale);
                        }
                    });
                }
            }
        }
        if let Some(stage) = r.calcium_stage {
            inspector_grid(ui, ("calcium_stage_results", id)).show(ui, |ui| {
                if kind == Some(UnitKind::Carbonator) {
                    for (label, value) in [
                        ("Carbonation extent", stage.carbonation_mol_s),
                        ("Sulfation extent", stage.sulfation_mol_s),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::MolarFlow, value, stale);
                        ui.end_row();
                    }
                } else {
                    ui.label("Calcination extent");
                    quantity_readout(ui, u, Quantity::MolarFlow, stage.regeneration_mol_s, stale);
                    ui.end_row();
                }
                for (label, value) in [
                    ("Vessel duty", stage.vessel_duty_w),
                    ("Gas conditioning duty", stage.gas_conditioning_duty_w),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, Quantity::Duty, value, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(values) = &r.equation_values {
            ui.collapsing("Equation values (SI)", |ui| {
                inspector_grid(ui, ("equation_values", id)).show(ui, |ui| {
                    for (name, value) in values {
                        ui.label(name);
                        numeric_readout(ui, format!("{value:.8e}"), "", stale);
                        ui.end_row();
                    }
                });
            });
        }
        if let Some(solution) = r.balance_solve {
            inspector_grid(ui, ("balance_solve_results", id)).show(ui, |ui| {
                for (label, value) in [
                    ("Solved feed molar flow", solution.input_mol_s),
                    ("Total molar flow residual", solution.residual_mol_s),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, Quantity::MolarFlow, value, stale);
                    ui.end_row();
                }
                ui.label("Flowsheet trials");
                numeric_readout(ui, solution.evaluations.to_string(), "", stale);
                ui.end_row();
            });
            return;
        }
        if let Some(adjust) = r.adjust {
            let spec = unit.and_then(|unit| AdjustSpec::of(&unit.spec)).filter(|_| !stale);
            let input = spec.and_then(|s| s.adjustable).map(|t| adjustable_quantity(t.field));
            let measurement = spec.and_then(|s| s.measurement).and_then(measurement_quantity);
            inspector_grid(ui, ("adjust_results", id)).show(ui, |ui| {
                for (label, value, q) in [
                    ("Adjusted input", adjust.input, input),
                    ("Measured value", adjust.measured, measurement),
                    ("Setpoint residual", adjust.residual, measurement.map(difference_quantity)),
                ] {
                    ui.label(label);
                    if let Some(q) = q {
                        quantity_readout(ui, u, q, value, stale);
                    } else {
                        numeric_readout(ui, format!("{value:.8e}"), "SI", stale);
                    }
                    ui.end_row();
                }
                ui.label("Flowsheet trials");
                numeric_readout(ui, adjust.evaluations.to_string(), "", stale);
                ui.end_row();
            });
            return;
        }
        inspector_grid(ui, ("unit_results", id)).show(ui, |ui| {
                let stream = |port| {
                    let connected = ed.fs.stream_at(PortRef::new(id, port))?;
                    ed.result_values()?.streams.get(&connected.id)
                };
                let temperature = |port| Some(stream(port)?.state.as_ref()?.temperature_k);
                if kind == Some(UnitKind::PipeSegment)
                    && let (Some(inlet), Some(outlet)) = (stream(0), stream(1))
                    && let (Some(inlet), Some(outlet)) = (&inlet.state, &outlet.state)
                {
                    ui.label("Net pressure drop (inlet − outlet)");
                    quantity_readout(ui, u, Quantity::PressureDrop, inlet.pressure_pa - outlet.pressure_pa, stale);
                    ui.end_row();
                }
                if matches!(
                    kind,
                    Some(
                        UnitKind::Heater
                            | UnitKind::Cooler
                            | UnitKind::Separator
                            | UnitKind::ConversionReactor
                            | UnitKind::YieldReactor
                            | UnitKind::EquilibriumReactor
                            | UnitKind::GibbsReactor
                            | UnitKind::Cstr
                            | UnitKind::PlugFlowReactor
                            | UnitKind::BatchReactor
                            | UnitKind::Tank
                            | UnitKind::AirCooler
                            | UnitKind::FiredHeater
                            | UnitKind::CalciumLooping
                            | UnitKind::Carbonator
                            | UnitKind::Calciner
                            | UnitKind::Dryer
                    )
                ) {
                    ui.label(if kind == Some(UnitKind::AirCooler) {
                        "Process duty (+ into fluid)"
                    } else {
                        "Duty (+ into unit)"
                    });
                    quantity_readout(ui, u, Quantity::Duty, r.duty_w, stale);
                    ui.end_row();
                }
                if let Some(reaction) = &r.reaction {
                    // Formation basis at 298.15 K: negative when exothermic.
                    ui.label("Standard heat of reaction")
                        .on_hover_text("Sum of generation × ideal-gas formation enthalpy at 298.15 K; negative when exothermic");
                    quantity_readout(ui, u, Quantity::Duty, reaction.standard_reaction_enthalpy_w, stale);
                    ui.end_row();
                }
                if sizing_ready && let Some(sizing) = &r.yield_reactor_sizing {
                    match sizing {
                        YieldReactorSizingResult::Estimated(v) => {
                            let basis = match v.basis {
                                YieldReactorVolumeBasis::LiquidEngineeringDensity => "Engineering liquid density",
                                YieldReactorVolumeBasis::VaporPackageVolume => "Package vapor volume",
                                YieldReactorVolumeBasis::SupercriticalPackageVolume => "Package supercritical volume",
                            };
                            ui.label("Actual inlet volume basis");
                            result_value(ui, RichText::new(basis), stale);
                            ui.end_row();
                            for (label, quantity, value) in [
                                ("Inlet volume flow", Quantity::VolumeFlow, v.inlet_volume_flow_m3_s),
                                ("FEL working volume", Quantity::Volume, v.working_volume_m3),
                            ] {
                                ui.label(label);
                                quantity_readout(ui, u, quantity, value, stale);
                                ui.end_row();
                            }
                            if let Some(volume) = v.gross_volume_m3 {
                                ui.label("FEL gross internal volume");
                                quantity_readout(ui, u, Quantity::Volume, volume, stale);
                                ui.end_row();
                            }
                            if v.inlet_volume_domain_unassessed {
                                ui.label("Inlet volume validity");
                                result_warning(ui, "Property domain unassessed", stale);
                                ui.end_row();
                            }
                        }
                        YieldReactorSizingResult::Unavailable { diagnostic } => {
                            ui.label("FEL sizing unavailable");
                            result_warning(ui, diagnostic, stale);
                            ui.end_row();
                        }
                    }
                }
                if let Some(m) = &r.rotating {
                    rotating_rows(ui, u, stale, m);
                }
                if sizing_ready && let Some(sizing) = &r.decanter_sizing {
                    decanter_sizing_rows(ui, u, stale, sizing);
                }
                if sizing_ready && let Some(sizing) = &r.tank_sizing {
                    tank_sizing_rows(ui, u, stale, sizing);
                }
                if let Some(sizing) = &r.control_valve_sizing {
                    let stale = stale || sizing.basis.as_ref() != ed.control_valve_sizing.get(&id);
                    match &sizing.outcome {
                        Ok(estimate) => {
                            ui.label("FEL liquid control valve Kᵥ")
                                .on_hover_text("Design flow coefficient for the current case, including flow margin.");
                            numeric_readout(ui, format!("{:.6e}", estimate.design_kv_m3_h), "m³/h at 1 bar", stale);
                            ui.end_row();
                            ui.label("FEL liquid control valve Cᵥ");
                            numeric_readout(ui, format!("{:.6e}", estimate.design_cv_us_gpm), "US gal/min at 1 psi", stale);
                            ui.end_row();
                        }
                        Err(issue) => {
                            ui.label("FEL liquid control valve sizing");
                            ui.label(if stale { "Stale" } else { "Unavailable" }).on_hover_text(&issue.message);
                            ui.end_row();
                        }
                    }
                }
                if let Some(relief) = &r.relief_valve {
                    ui.label(if relief.subcritical {
                        "Ideal subcritical throat area"
                    } else {
                        "Ideal sonic throat area"
                    });
                    numeric_readout(ui, format!("{:.6e}", relief.ideal_throat_area_m2), "m²", stale);
                    ui.end_row();
                    ui.label("Ideal choking limit (back pressure)");
                    quantity_readout(ui, u, Quantity::Pressure, relief.critical_back_pressure_pa, stale);
                    ui.end_row();
                }
                if sizing_ready && let Some(sizing) = &r.separator_sizing {
                    separator_sizing_rows(ui, u, stale, sizing);
                }
                if let Some(sizing) = &r.fired_heater_sizing {
                    for (label, quantity, value) in [
                        ("FEL design absorbed duty", Quantity::Duty, sizing.design_absorbed_duty_w),
                        ("FEL effective exposed surface", Quantity::Area, sizing.exposed_surface_m2),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, quantity, value, stale);
                        ui.end_row();
                    }
                    ui.label(format!("FEL fired input ({})", sizing.efficiency_basis.label()));
                    quantity_readout(ui, u, Quantity::Duty, sizing.fired_input_w, stale);
                    ui.end_row();
                    if let Some(flow) = sizing.fuel_mass_flow_kg_s {
                        ui.label("FEL fuel mass flow");
                        quantity_readout(ui, u, Quantity::MassFlow, flow, stale);
                        ui.end_row();
                    }
                }
                // These quantities combine the solved duty with the current specification.
                if !stale
                    && let Some(UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(s))) =
                        unit.map(|x| &x.spec)
                    && let Ok(air) = s.air_operating_point()
                    && let Some(t) = air.air_outlet_temperature_k(r.duty_w)
                {
                    ui.label("Air discharge temperature");
                    quantity_readout(ui, u, Quantity::Temperature, t, false);
                    ui.end_row();
                    if matches!(
                        s.thermal,
                        AirCoolerThermal::HotEndApproach(_)
                            | AirCoolerThermal::ColdEndApproach(_)
                            | AirCoolerThermal::Ua(_)
                    )
                        && let Some(pre_fan) = air.pre_fan_air_outlet_temperature_k(r.duty_w)
                    {
                        ui.label("Pre-fan air outlet temperature");
                        quantity_readout(ui, u, Quantity::Temperature, pre_fan, false);
                        ui.end_row();
                        if matches!(s.thermal, AirCoolerThermal::Ua(_)) {
                            let hot_gap = temperature(0).map(|t| t - pre_fan);
                            let cold_gap = temperature(1)
                                .zip(s.ambient_temperature_k)
                                .map(|(hot, cold)| hot - cold);
                            for (label, delta) in [
                                ("Achieved hot-end approach", hot_gap),
                                ("Achieved cold-end approach", cold_gap),
                            ] {
                                if let Some(delta) = delta {
                                    ui.label(label);
                                    quantity_readout(ui, u, Quantity::TemperatureDifference, delta, false);
                                    ui.end_row();
                                }
                            }
                        }
                    }
                    if let (Some(volume_flow), Some(total_pressure)) =
                        (air.volume_flow_m3_s, air.fan_total_pressure_pa)
                    {
                        for (label, quantity, value) in [
                            ("Rated air volume flow", Quantity::VolumeFlow, volume_flow),
                            ("Rated dry-air mass flow", Quantity::MassFlow, air.air_mass_flow_kg_s),
                            ("Fan total pressure rise", Quantity::PressureDrop, total_pressure),
                            ("Fan shaft power", Quantity::Duty, air.fan_power_w),
                        ] {
                            ui.label(label);
                            quantity_readout(ui, u, quantity, value, false);
                            ui.end_row();
                        }
                    } else {
                    ui.label("Fan power");
                    quantity_readout(ui, u, Quantity::Duty, air.fan_power_w, false);
                    ui.end_row();
                    }
                }
                if matches!(kind, Some(UnitKind::HeatExchanger | UnitKind::MultiStreamExchanger)) {
                    // An exchanger reports internal transfer and has zero external duty.
                    ui.label("Transferred duty (hot to cold)");
                    if let Some(q) = r.transferred_duty_w {
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                    } else {
                        ui.label(RichText::new("not stored — recalculate").weak());
                    }
                    ui.end_row();
                }
                if let Some(sizing) = &r.heat_exchanger_sizing {
                    exchanger_sizing_results(ui, sizing, u, stale);
                }
                if !stale {
                    let approach = match unit.map(|x| &x.spec) {
                        Some(UnitSpec::HeatExchanger { thermal: ExchangerSpec::HotEndApproach(_), .. }) => {
                            temperature(0).zip(temperature(3)).map(|(hot, cold)| ("Achieved hot-end approach", hot - cold))
                        }
                        Some(UnitSpec::HeatExchanger { thermal: ExchangerSpec::ColdEndApproach(_), .. }) => {
                            temperature(2).zip(temperature(1)).map(|(hot, cold)| ("Achieved cold-end approach", hot - cold))
                        }
                        Some(UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(s))) => match s.thermal {
                            AirCoolerThermal::HotEndApproach(_) => temperature(0)
                                .zip(s.pre_fan_air_outlet_temperature_k(r.duty_w))
                                .map(|(hot, cold)| ("Achieved hot-end approach", hot - cold)),
                            AirCoolerThermal::ColdEndApproach(_) => temperature(1)
                                .zip(s.ambient_temperature_k)
                                .map(|(hot, cold)| ("Achieved cold-end approach", hot - cold)),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some((label, delta)) = approach {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::TemperatureDifference, delta, false);
                        ui.end_row();
                    }
                }
                if !stale
                    && let Some(UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(s))) =
                        unit.map(|x| &x.spec)
                {
                    if s.uses_internal_zones() {
                        ui.label("Minimum zone approach");
                        if let Some(pinch) = r.exchanger_zone_pinch {
                            quantity_readout(ui, u,
                                    Quantity::TemperatureDifference,
                                    pinch.temperature_difference_k, false);
                            ui.end_row();
                            ui.label("Zone pinch location");
                            ui.label(format!(
                                "Hot pass {}, cold pass {} at {:.2}% duty from the cold end",
                                pinch.hot_pass,
                                pinch.cold_pass,
                                100.0 * pinch.duty_fraction,
                            ));
                        } else {
                            ui.label(RichText::new("No flowing hot/cold pair").weak());
                        }
                        ui.end_row();
                    }
                    for (i, pass) in s.passes.iter().enumerate() {
                        let (Some(inlet), Some(outlet)) = (stream(i * 2), stream(i * 2 + 1)) else {
                            continue;
                        };
                        let q = match (&inlet.state, &outlet.state) {
                            (Some(a), Some(b)) => {
                                inlet.molar_flow_mol_s * (b.enthalpy_j_mol - a.enthalpy_j_mol)
                            }
                            _ => 0.0,
                        };
                        ui.label(format!("Pass {} duty (+ into fluid)", i + 1));
                        quantity_readout(ui, u, Quantity::Duty, q, false);
                        ui.end_row();
                        if let ExchangerPassThermal::TerminalApproach { reference_pass, .. } =
                            pass.thermal
                            && let Some(index) = reference_pass.checked_sub(1)
                            && let Some(reference) =
                                stream(usize::from(index) * 2).and_then(|s| s.state.as_ref())
                            && let Some(out) = &outlet.state
                        {
                            let approach = match pass.direction {
                                ExchangerPassDirection::Hot => out.temperature_k - reference.temperature_k,
                                ExchangerPassDirection::Cold => reference.temperature_k - out.temperature_k,
                            };
                            ui.label(format!("Pass {} terminal approach", i + 1));
                            quantity_readout(ui, u, Quantity::TemperatureDifference, approach, false);
                            ui.end_row();
                        }
                    }
                }
                if let Some(c) = &r.shortcut_column {
                    for (label, value) in [
                        ("Minimum stages (Fenske)", c.minimum_stages),
                        ("Minimum reflux ratio (Underwood)", c.minimum_reflux_ratio),
                        ("Reflux ratio L/D", c.reflux_ratio),
                        ("Theoretical stages (Gilliland)", c.theoretical_stages),
                        ("Feed stage from top (Kirkbride)", c.rectifying_stages + 1.0),
                        ("Key relative volatility", c.relative_volatility),
                        ("Feed condition q", c.feed_condition_q),
                        ("Gilliland X", c.gilliland_x),
                    ] {
                        ui.label(label);
                        numeric_readout(ui, u.table_scalar(value), "", stale);
                        ui.end_row();
                    }
                    for (label, q, value) in [
                        ("Condenser duty (+ removed)", Quantity::Duty, c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", Quantity::Duty, c.reboiler_duty_w),
                        ("Overhead vapour dew point", Quantity::Temperature, c.top_vapor_temperature_k),
                    ] {
                        ui.label(label);
                        quantity_readout_with(ui, u, q, value, stale, UnitDisplay::table_scalar);
                        ui.end_row();
                    }
                    // Key and non-key distribution (Fenske, total reflux).
                    if let Some(package) = result_package {
                        for (name, recovery) in package.components.iter().zip(&c.distillate_recoveries) {
                            if let Some(recovery) = recovery {
                                ui.label(format!("{name} to distillate"));
                                quantity_readout_with(
                                    ui, u, Quantity::Fraction, *recovery, stale, UnitDisplay::table_scalar,
                                );
                                ui.end_row();
                            }
                        }
                    }
                    if let Some(ShortcutTraySizing::Estimated(sizing)) = &c.tray_sizing {
                        ui.label("Estimated actual trays");
                        numeric_readout(ui, sizing.actual_trays.to_string(), "", stale);
                        ui.end_row();
                        ui.label("Estimated tangent-to-tangent");
                        quantity_readout_with(
                            ui, u, Quantity::Length, sizing.tangent_to_tangent_m, stale, UnitDisplay::table_scalar,
                        );
                        ui.end_row();
                    }
                }
                if let Some(c) = &r.distillation_column {
                    for (label, q) in [
                        ("Condenser duty (+ removed)", c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", c.reboiler_duty_w),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                        ui.end_row();
                    }
                    for (label, q) in [
                        ("Distillate", c.distillate_mol_s),
                        ("Reflux", c.reflux_mol_s),
                        ("Bottoms", c.bottoms_mol_s),
                        ("Boilup", c.boilup_mol_s),
                    ] {
                        if let Some(q) = q {
                            ui.label(label);
                            quantity_readout(ui, u, Quantity::MolarFlow, q, stale);
                            ui.end_row();
                        }
                    }
                    if let (Some(top), Some(bottom)) =
                        (c.stage_pressures_pa.first(), c.stage_pressures_pa.last())
                        && top != bottom
                    {
                        ui.label("Condenser / reboiler pressure");
                        result_value(ui,
                            format!(
                                "{} / {}",
                                format_quantity(u, Quantity::Pressure, *top),
                                format_quantity(u, Quantity::Pressure, *bottom)
                            ),
                            stale,
                        );
                        ui.end_row();
                    }
                    if let Some(sizing) = &c.sizing {
                        distillation_sizing_rows(ui, u, stale, sizing);
                    }
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    product_curve_rows(ui, u, stale, &c.product_curves);
                }
                if let Some(c) = &r.absorber {
                    match &c.rate_based {
                        None => {
                            stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m)
                        }
                        Some(rate) => rate_based_rows(ui, u, stale, c.packed_height_m, rate),
                    }
                }
                if let Some(c) = &r.liquid_extractor {
                    ui.label("Feed enters");
                    result_value(ui,
                        if c.feed_is_heavy { "top (heavy feed)" } else { "bottom (light feed)" }
                            .to_owned(),
                        stale,
                    );
                    ui.end_row();
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    if let Some(sizing) = &c.sizing {
                        for (label, quantity, value) in [
                            (
                                "Preliminary cross-section",
                                Quantity::Area,
                                Some(sizing.required_cross_section_m2),
                            ),
                            (
                                "Equivalent inside diameter",
                                Quantity::Length,
                                Some(sizing.equivalent_inside_diameter_m),
                            ),
                            (
                                "Gross packed section volume",
                                Quantity::Volume,
                                sizing.packed_section_volume_m3,
                            ),
                        ] {
                            if let Some(value) = value {
                                ui.label(label);
                                quantity_readout(ui, u, quantity, value, stale);
                                ui.end_row();
                            }
                        }
                        ui.label("Controlling stage (from feed)");
                        result_value(ui, sizing.controlling_stage.to_string(), stale);
                        ui.end_row();
                        if let Some(load) = sizing
                            .controlling_stage
                            .checked_sub(1)
                            .and_then(|stage| sizing.stage_loads.get(stage))
                        {
                            ui.label("Stage outlet load (extract / raffinate)");
                            result_value(
                                ui,
                                format!(
                                    "{} / {}",
                                    format_quantity(u, Quantity::VolumeFlow, load.extract_m3_s),
                                    format_quantity(u, Quantity::VolumeFlow, load.raffinate_m3_s),
                                ),
                                stale,
                            );
                            ui.end_row();
                        }
                    }
                    for (j, (e, f)) in c
                        .extract_flows_mol_s
                        .iter()
                        .zip(&c.raffinate_flows_mol_s)
                        .enumerate()
                    {
                        ui.label(format!("Stage {} extract / raffinate", j + 1));
                        result_value(ui,
                            format!(
                                "{} / {}",
                                format_quantity(u, Quantity::MolarFlow, *e),
                                format_quantity(u, Quantity::MolarFlow, *f)
                            ),
                            stale,
                        );
                        ui.end_row();
                    }
                }
                if let Some(c) = &r.three_phase_column {
                    for (label, q) in [
                        ("Condenser duty (+ removed)", c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", c.reboiler_duty_w),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                        ui.end_row();
                    }
                    for (label, q) in [
                        ("Decanter light liquid", c.light_liquid_mol_s),
                        ("Decanter heavy liquid", c.heavy_liquid_mol_s),
                        ("Reflux", c.liquid_flows_mol_s.first().copied().unwrap_or(0.0)),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::MolarFlow, q, stale);
                        ui.end_row();
                    }
                    ui.label("Reflux liquid");
                    result_value(ui,
                        if c.light_refluxed { "light" } else { "heavy" }.to_owned(),
                        stale,
                    );
                    ui.end_row();
                    if let Some(sizing) = &c.sizing {
                        three_phase_sizing_rows(ui, u, stale, sizing);
                    }
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    three_phase_stage_rows(ui, u, stale, c);
                }
                if let Some(x) = &r.material_exchange {
                    ui.label("External material (+ into unit)");
                    quantity_readout(ui, u, Quantity::MolarFlow, x.molar_flow_mol_s, stale);
                    ui.end_row();
                    if !stale && let Some(package) = result_package {
                        for (id, &flow) in package.components.iter().zip(&x.component_flows_mol_s) {
                            ui.label(id);
                            quantity_readout(ui, u, Quantity::MolarFlow, flow, false);
                            ui.end_row();
                        }
                    }
                    ui.label("Enthalpy carried by material");
                    quantity_readout(ui, u, Quantity::Duty, x.enthalpy_flow_w, stale);
                    ui.end_row();
                }
                // Energy streams at the unit (#171), positive in the stream
                // direction.
                let ports = ed.fs.unit(id).map(|x| x.ports()).unwrap_or_default();
                for (i, port) in ports.iter().enumerate() {
                    if port.medium != PortMedium::Energy {
                        continue;
                    }
                    let Some(s) = ed.fs.stream_at(PortRef::new(id, i)) else {
                        continue;
                    };
                    let label = crate::canvas::stream_full_label(&ed.fs, s);
                    let result = ed.stream_presentation(s.id, fps);
                    let Some(e) = result.energy else {
                        if let Some(reason) = result.diagnostic {
                            ui.label(format!("{port} ({label})"));
                            ui.label(format!("Failed. {reason}"));
                            ui.end_row();
                        }
                        continue;
                    };
                    let st = result.status == Some(ItemStatus::Stale) || stale;
                    let arrow = match port.direction {
                        PortDirection::Inlet => "in",
                        PortDirection::Outlet => "out",
                    };
                    ui.label(format!("{port} ({label}, {arrow})"));
                    quantity_readout(ui, u, Quantity::Duty, e.duty_w, st);
                    ui.end_row();
                }
                if let Some(audit) = &r.audit_residuals {
                    ui.label("Audit residuals");
                    ui.label("Out minus In");
                    ui.end_row();
                    if !stale && let Some(package) = result_package {
                        for (id, flow) in package.components.iter().zip(&audit.component_flows_mol_s) {
                            ui.label(format!("{id} residual"));
                            quantity_readout(ui, u, Quantity::MolarFlow, *flow, false);
                            ui.end_row();
                        }
                    }
                    ui.label("Energy residual");
                    quantity_readout(ui, u, Quantity::Duty, audit.energy_w, stale);
                    ui.end_row();
                }
                if let (Some(c), Some(e)) =
                    (r.max_scaled_component_residual, r.scaled_energy_residual)
                {
                    ui.label("Balance residuals");
                    result_value(
                        ui,
                        RichText::new(format!(
                            "components {}, energy {}",
                            u.decimal().format(format_residual(c)),
                            u.decimal().format(format_residual(e))
                        ))
                        .small(),
                        stale,
                    );
                    ui.end_row();
                }
                if let Some(balance) = &r.particle_balance {
                    ui.label("Scaled particle balance residual");
                    result_value(
                        ui,
                        RichText::new(u.decimal().format(format_residual(balance.max_scaled_residual))).small(),
                        stale,
                    );
                    ui.end_row();
                    if r.audit_residuals.is_some() && !stale {
                        for population in &balance.populations {
                            ui.label(&population.name);
                            ui.label("Mass residuals (out minus in)");
                            ui.end_row();
                            for (id, masses) in &population.dry_kg_s {
                                for (index, &mass) in masses.iter().enumerate() {
                                    let label = if population.mesh_edges_m.is_empty() {
                                        format!("{id} dry bulk")
                                    } else {
                                        format!("{id} dry class {}", index + 1)
                                    };
                                    ui.label(label);
                                    quantity_readout(ui, u, Quantity::MassFlow, mass, false);
                                    ui.end_row();
                                }
                            }
                            for (id, &mass) in &population.retained_liquid_kg_s {
                                ui.label(format!("{id} retained liquid"));
                                quantity_readout(ui, u, Quantity::MassFlow, mass, false);
                                ui.end_row();
                            }
                        }
                    }
                }
            });
        if let Some(c) = r.crystallization {
            egui::Grid::new("crystallization_performance").show(ui, |ui| {
                ui.label("New dry KCl crystals");
                quantity_readout(ui, u, Quantity::MassFlow, c.new_crystals_kg_s, stale);
                ui.end_row();
                ui.label("Dry KCl seed feed");
                quantity_readout(ui, u, Quantity::MassFlow, c.dry_seed_feed_kg_s, stale);
                ui.end_row();
                if let Some(w) = c.mother_liquor_kcl_mass_fraction {
                    ui.label("Mother liquor KCl mass fraction");
                    quantity_readout(ui, u, Quantity::Fraction, w, stale);
                    ui.end_row();
                }
                if let Some(d) = c.seed_diameter_growth_m {
                    ui.label("Seed diameter increase");
                    quantity_readout(ui, u, Quantity::ParticleDiameter, d, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(granulation) = r.granulation {
            egui::Grid::new("granulation_performance").show(ui, |ui| {
                ui.label("Rated granulation residence time");
                quantity_readout(ui, u, Quantity::Time, granulation.residence_s, stale);
                ui.end_row();
                ui.label("Outlet/inlet particle count");
                quantity_readout(ui, u, Quantity::Fraction, granulation.count_ratio, stale);
                ui.end_row();
            });
        }
        if let Some(unit) = unit {
            material_outlet_results(ui, ed, unit, fps);
        }
        if sizing_ready && let Some(sizing) = &r.conversion_reactor_sizing {
            ui.collapsing("FEL volume estimate", |ui| match sizing {
                Ok(estimate) => conversion_sizing_results(ui, id, u, estimate, stale),
                Err(message) => result_warning(ui, message, stale),
            });
        }
        if let Some(reaction) = &r.reaction {
            let library = ed.fs.reactions();
            let set = ed.fs.unit(id)
                .filter(|_| !stale)
                .and_then(|unit| unit.spec.reaction_set())
                .and_then(|(kind, set)| library.resolve_set(kind, set).ok());
            let mut names = Vec::new();
            let mut equations = Vec::new();
            if let Some(set) = set {
                let chemistry = Chemistry::new(result_package.map_or(&[], |p| p.components.as_slice()));
                for id in &set.reactions {
                    let reaction = &library.reactions()[id];
                    names.push(reaction.name.clone());
                    let (formula, names) = chemistry.summary(&reaction.definition);
                    equations.push(format!("{formula}\n{names}"));
                }
            }
            reactor_tables(ui, reaction, u, status, &names, &equations);
        }
        for w in &r.warnings {
            result_warning(ui, w, stale);
        }
        if let Some(ShortcutTraySizing::Unavailable(issues)) =
            r.shortcut_column.as_ref().and_then(|c| c.tray_sizing.as_ref())
        {
            for issue in issues {
                result_warning(ui, &format!("FEL tray sizing unavailable. {issue}"), stale);
            }
        }
        if kind == Some(UnitKind::Heater) && matches!(status, ItemStatus::Solved | ItemStatus::Warning) {
            heater_sizing::show(ui, ed, id, fps);
        }
        if kind == Some(UnitKind::Pump) {
            super::pump_sizing::panel(ui, ed, id, status, fps);
        }
    });
}

fn material_outlet_results(ui: &mut Ui, ed: &Editor, unit: &Unit, fps: &Fingerprints) {
    let units = ed.display();
    for (i, port) in unit.ports().iter().enumerate() {
        if port.direction != PortDirection::Outlet || port.medium != PortMedium::Material {
            continue;
        }
        let Some(stream) = ed.fs.stream_at(PortRef::new(unit.id, i)) else {
            continue;
        };
        let result = ed.stream_presentation(stream.id, fps);
        let Some(status) = result.status else {
            continue;
        };
        let stale = status == ItemStatus::Stale;
        let label = crate::canvas::stream_full_label(&ed.fs, stream);
        ui.scope_builder(
            UiBuilder::new()
                .id_salt(("outlet results", stream.id))
                .accessibility_role(Role::Group)
                .accessibility_label(label.clone()),
            |ui| {
                result_value(
                    ui,
                    RichText::new(format!("{label} · {}", port.label())).strong(),
                    stale,
                );
                if let Some(readout) = material_readout(&result) {
                    inspector_grid(ui, "properties").show(ui, |ui| {
                        for &property in readout.properties {
                            if let Some(value) = property.si_value(readout.material) {
                                let caption = ui.label(readout.label(property));
                                quantity_readout(ui, units, property.quantity(), value, stale)
                                    .labelled_by(caption.id);
                                ui.end_row();
                            }
                        }
                    });
                    if let Some(detail) = readout.detail {
                        result_value(ui, RichText::new(detail).weak(), stale);
                    }
                } else {
                    let (_, label, color) = status_style(status, &Theme::for_ui(ui));
                    ui.colored_label(color, label);
                    if let Some(reason) = result.diagnostic {
                        ui.label(reason);
                    }
                }
            },
        );
    }
}

fn conversion_sizing_results(
    ui: &mut Ui,
    id: UnitId,
    units: UnitDisplay,
    estimate: &ConversionReactorEstimate,
    stale: bool,
) {
    result_value(
        ui,
        format!(
            "{} · {}",
            estimate.reference.label(),
            estimate.reference_phase
        ),
        stale,
    );
    result_value(
        ui,
        format!("{} · {}", estimate.volume_basis, estimate.volume_validity),
        stale,
    );
    inspector_grid(ui, ("conversion_reactor_sizing", id)).show(ui, |ui| {
        for (label, quantity, value) in [
            (
                "Reference temperature",
                Quantity::Temperature,
                Some(estimate.reference_temperature_k),
            ),
            (
                "Reference pressure",
                Quantity::Pressure,
                Some(estimate.reference_pressure_pa),
            ),
            (
                "Reference flow",
                Quantity::VolumeFlow,
                Some(estimate.reference_volume_flow_m3_s),
            ),
            (
                "Nominal residence time",
                Quantity::Time,
                Some(estimate.residence_time_s),
            ),
            ("Fill fraction", Quantity::Fraction, estimate.fill_fraction),
            (
                "Working volume",
                Quantity::Volume,
                Some(estimate.working_volume_m3),
            ),
            (
                "Gross vessel volume",
                Quantity::Volume,
                estimate.gross_volume_m3,
            ),
        ] {
            if let Some(value) = value {
                ui.label(label);
                quantity_readout(ui, units, quantity, value, stale);
                ui.end_row();
            }
        }
    });
    result_value(ui, &estimate.scope, stale);
}

fn reactor_tables(
    ui: &mut Ui,
    reaction: &ReactionResult,
    u: UnitDisplay,
    status: ItemStatus,
    names: &[String],
    equations: &[String],
) {
    let tables = ReactorTables::new(reaction, u, names);
    let stale = status == ItemStatus::Stale;
    let theme = Theme::for_ui(ui);
    if !tables.reactions.names.is_empty() || !tables.components.names.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let copy = ui.button("Copy reactor results");
            theme.focus_outline(ui, &copy, -1.0);
            if copy.clicked() {
                ui.ctx()
                    .copy_text(tables.tsv(status_style(status, &theme).1));
            }
        });
    }
    for (table, equations) in [(&tables.reactions, equations), (&tables.components, &[])] {
        if !table.names.is_empty() {
            section_heading(ui, table.title);
            reactor_table(ui, table, stale, equations);
        }
    }
    if let Some(residual) = &tables.element_residual {
        ui.horizontal_wrapped(|ui| {
            ui.label("Element balance residual")
                .on_hover_text("Largest relative difference between inlet and outlet atom flows");
            result_value(ui, RichText::new(residual).monospace(), stale);
        });
    } else {
        ui.label("Solve again to calculate the full reactor results.");
    }
}

fn reactor_table(ui: &mut Ui, table: &ReactorTable, stale: bool, equations: &[String]) {
    let text_width = |text| {
        let job = egui::WidgetText::from(text).into_layout_job(
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        ui.fonts_mut(|fonts| {
            fonts
                .layout_job(std::sync::Arc::unwrap_or_clone(job))
                .size()
                .x
                .ceil()
        })
    };
    let small_size = egui::TextStyle::Small.resolve(ui.style()).size;
    let heading = |ui: &Ui, text| engineering_desktop_style::semibold(ui, text).size(small_size);
    let unit_text = |text| RichText::new(text).small().weak();
    let number_text = |ui: &Ui, value: &str| {
        ui_style::calculated_cell_text(ui, value, stale).size(small_size.max(13.0))
    };
    let name_width = table
        .names
        .iter()
        .map(|name| text_width(RichText::new(name)))
        .fold(text_width(heading(ui, table.name_header)), f32::max)
        .min(90.0);
    let widths = table
        .columns
        .iter()
        .map(|column| {
            let width =
                text_width(heading(ui, column.heading)).max(text_width(unit_text(column.unit)));
            let key_width = column
                .keys
                .iter()
                .flatten()
                .flat_map(|key| key.split(['-', ' ']))
                .map(|word| text_width(RichText::new(word).small()) + 2.0)
                .fold(0.0, f32::max)
                .min(56.0);
            let width = width.max(key_width);
            column
                .values
                .iter()
                .map(|v| text_width(number_text(ui, v)))
                .fold(width, f32::max)
        })
        .collect::<Vec<_>>();
    let name_width = name_width.min(
        (ui.clip_rect().right()
            - ui.cursor().left()
            - widths.iter().sum::<f32>()
            - 3.5 * widths.len() as f32
            - 14.0)
            .max(text_width(heading(ui, table.name_header))),
    );
    ui.push_id(table.title, |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let header_height = ui.text_style_height(&egui::TextStyle::Small) * 2.0
                + ui.spacing().item_spacing.y;
            let line_height = ui.text_style_height(&egui::TextStyle::Body);
            egui::Grid::new("table")
                .num_columns(widths.len() + 1)
                .min_col_width(0.0)
                .spacing([3.5, 3.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(name_width, header_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(name_width);
                            ui.add(egui::Label::new(heading(ui, table.name_header)).extend());
                        },
                    );
                    for (column, &width) in table.columns.iter().zip(&widths) {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, header_height),
                            egui::Layout::top_down(egui::Align::Max),
                            |ui| {
                                ui.set_min_width(width);
                                let help = match column.export_heading {
                                    "ΔH° per extent" => "Standard heat per mole of extent at 298.15 K and 1 bar",
                                    "ΔH° total" => "Standard heat of reaction multiplied by the extent",
                                    "Key conversion" => "Conversion based on the named reactant entering the step (conversion reactor) or the reactor (kinetic reactors)",
                                    _ => column.heading,
                                };
                                ui.add(egui::Label::new(heading(ui, column.heading)).extend())
                                    .accessible_name(column.export_heading)
                                    .on_hover_text(help);
                                ui.add(egui::Label::new(unit_text(column.unit)).extend());
                            },
                        );
                    }
                    ui.end_row();
                    for (i, name) in table.names.iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(name_width, line_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_width(name_width);
                                let label = ui.add(egui::Label::new(name).wrap());
                                if let Some(equation) = equations.get(i) {
                                    ui.ctx().accesskit_node_builder(label.id, |node| node.set_description(equation));
                                    label.on_hover_text(RichText::new(equation).monospace());
                                }
                            },
                        );
                        for (column, &width) in table.columns.iter().zip(&widths) {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, line_height),
                                egui::Layout::top_down(egui::Align::Max),
                                |ui| {
                                    ui.set_min_width(width);
                                    let value = &column.values[i];
                                    let response = ui.add(egui::Label::new(number_text(ui, value)).extend()).accessible_name(format!(
                                        "{name}, {}, {value} {}",
                                        column.export_heading, column.unit,
                                    ));
                                    if stale {
                                        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description("Stale"));
                                    }
                                    if let Some(key) = column.keys.as_ref().map(|keys| &keys[i]).filter(|key| !key.is_empty()) {
                                        ui.add(egui::Label::new(RichText::new(key).small()).wrap())
                                            .accessible_name(format!("Key reactant, {key}"));
                                    }
                                },
                            );
                        }
                        ui.end_row();
                    }
                });
        });
    });
}

/// TBP and ASTM D86 points of petroleum fractionator products (#190), one
/// row per product and curve: "T5 / T10 / T30 / T50 / T70 / T90 / T95".
fn product_curve_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    curves: &[flowsheet_project::ProductCurveEstimate],
) {
    for curve in curves {
        let tbp = if curve.light_end_liquid_equivalent {
            "TBP (light-end liquid equivalent)"
        } else {
            "TBP"
        };
        for (name, points) in [(tbp, &curve.tbp_k), ("D86", &curve.d86_k)] {
            if points.is_empty() {
                continue;
            }
            let percents: Vec<String> = points.iter().map(|p| format!("{}", p[0])).collect();
            ui.label(format!(
                "{} {name} {} vol%",
                curve.product,
                percents.join("/")
            ));
            let values: Vec<String> = points
                .iter()
                .map(|p| format_quantity(units, Quantity::Temperature, p[1]))
                .collect();
            result_value(ui, values.join(" / "), stale);
            ui.end_row();
        }
        if curve.light_end_liquid_equivalent {
            ui.label(format!("{} D86", curve.product));
            result_value(ui, "Unavailable on the light-end basis".to_owned(), stale);
            ui.end_row();
        }
        if curve.excluded_mole_fraction > 0.0 {
            ui.label(format!("{} left out of the curves", curve.product));
            result_value(
                ui,
                format!(
                    "{} (non-pseudo-components)",
                    format_quantity(units, Quantity::Fraction, curve.excluded_mole_fraction)
                ),
                stale,
            );
            ui.end_row();
        }
    }
}

fn distillation_sizing_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    result: &DistillationSizingResult,
) {
    let estimate = match result {
        DistillationSizingResult::Estimated { estimate } => estimate,
        DistillationSizingResult::MissingData { message }
        | DistillationSizingResult::InvalidBasis { message }
        | DistillationSizingResult::OutsideValidityDomain { message }
        | DistillationSizingResult::Unavailable { message } => {
            ui.label("Preliminary shell sizing");
            result_warning(ui, message, stale);
            ui.end_row();
            return;
        }
    };
    for (label, quantity, value) in [
        (
            "FEL shell inside diameter",
            Quantity::Length,
            estimate.shell_inside_diameter_m,
        ),
        (
            "FEL straight shell height",
            Quantity::Length,
            estimate.shell_straight_height_m,
        ),
        (
            "Contacting height",
            Quantity::Length,
            estimate.contacting_height_m,
        ),
        (
            "Design vapour velocity",
            Quantity::Velocity,
            estimate.design_vapor_velocity_m_s,
        ),
        (
            "Controlling vapour load",
            Quantity::VolumeFlow,
            estimate.controlling_vapor_m3_s,
        ),
    ] {
        ui.label(label);
        quantity_readout(ui, units, quantity, value, stale);
        ui.end_row();
    }
    ui.label("Controlling vapour stage");
    numeric_readout(ui, estimate.controlling_stage.to_string(), "", stale);
    ui.end_row();
    if let Some(trays) = estimate.actual_trays {
        ui.label("Physical tray count");
        numeric_readout(ui, trays.to_string(), "", stale);
        ui.end_row();
    }
}

fn stage_profile(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    stages: &[f64],
    height: Option<f64>,
) {
    if let Some(height) = height {
        ui.label("Packed height");
        quantity_readout(ui, units, Quantity::Length, height, stale);
        ui.end_row();
    }
    for (j, &t) in stages.iter().enumerate() {
        ui.label(format!("Stage {} temperature", j + 1));
        quantity_readout(ui, units, Quantity::Temperature, t, stale);
        ui.end_row();
    }
}

/// Hydraulics and segment profiles of a rate-based packed section (#241),
/// segments from the top.
fn rate_based_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    height: Option<f64>,
    rate: &flowsheet_project::RateBasedSegmentsProfile,
) {
    let mut row = |label: String, text: String| {
        ui.label(label);
        result_value(ui, text, stale);
        ui.end_row();
    };
    if let Some(height) = height {
        row(
            "Packed height".into(),
            format_quantity(units, Quantity::Length, height),
        );
    }
    let (contact, column) = if rate.sieve_trays {
        ("Tray", "Column")
    } else {
        ("Segment", "Bed")
    };
    let internals_label = if rate.sieve_trays {
        "Internals"
    } else {
        "Packing"
    };
    row(internals_label.into(), rate.packing.clone());
    row(
        "Column diameter".into(),
        format_quantity(units, Quantity::Length, rate.diameter_m),
    );
    let (drop_label, pressure_label) = if rate.pressure_drop_coupled {
        ("Pressure drop (coupled)", "pressure")
    } else {
        ("Pressure drop (reported)", "estimated pressure")
    };
    row(
        drop_label.into(),
        format_quantity(units, Quantity::PressureDrop, rate.pressure_drop_pa),
    );
    row(
        "Max. fraction of flood".into(),
        format_quantity(units, Quantity::Fraction, rate.max_flooding_fraction),
    );
    for (label, values, margin, quantity) in [
        (
            "Pressure-drop margin",
            &rate.pressure_drops_pa_m,
            rate.pressure_drop_margin_pa_m,
            Quantity::PressureGradient,
        ),
        (
            "Flood fraction margin",
            &rate.flooding_fractions,
            rate.flooding_margin,
            Quantity::Fraction,
        ),
    ] {
        if let Some(margin) = margin
            && let Some((j, _)) = values.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
        {
            row(
                format!("{label} ({} {})", contact.to_lowercase(), j + 1),
                format_quantity(units, quantity, margin),
            );
        }
    }
    if rate.max_neglected_transport_fraction > 0.0 {
        row(
            "Largest neglected transport fraction".into(),
            format!("{:.2e}", rate.max_neglected_transport_fraction),
        );
    }
    let boundary_pressures = &rate.estimated_boundary_pressures_pa;
    if let Some(&top) = boundary_pressures.first() {
        row(
            format!("{column} top {pressure_label}"),
            format_quantity(units, Quantity::Pressure, top),
        );
        row(
            format!("{column} drop / top pressure"),
            format_quantity(units, Quantity::Fraction, rate.pressure_drop_pa / top),
        );
    }
    for (j, t) in rate.liquid_temperatures_k.iter().enumerate() {
        let temperature = |t: f64| format_quantity(units, Quantity::Temperature, t);
        row(
            format!("{contact} {} T vapor / interface / liquid", j + 1),
            format!(
                "{} / {} / {}",
                temperature(rate.vapor_temperatures_k[j]),
                temperature(rate.interface_temperatures_k[j]),
                temperature(*t)
            ),
        );
        if let Some(&pressure) = boundary_pressures.get(j + 1) {
            row(
                format!("{contact} {} bottom {pressure_label}", j + 1),
                format_quantity(units, Quantity::Pressure, pressure),
            );
        }
        if rate.sieve_trays {
            let tray_volume =
                std::f64::consts::PI * rate.diameter_m.powi(2) / 4.0 * rate.segment_height_m;
            row(
                format!("Tray {} flood / pressure drop / effective area", j + 1),
                format!(
                    "{} / {} / {}",
                    format_quantity(units, Quantity::Fraction, rate.flooding_fractions[j]),
                    format_quantity(
                        units,
                        Quantity::PressureDrop,
                        rate.pressure_drops_pa_m[j] * rate.segment_height_m
                    ),
                    format_quantity(
                        units,
                        Quantity::Area,
                        rate.interfacial_area_m2_m3[j] * tray_volume
                    ),
                ),
            );
        } else {
            row(
                format!("Segment {} flood / ΔP per m / a_e", j + 1),
                format!(
                    "{} / {} / {:.1} m²/m³",
                    format_quantity(units, Quantity::Fraction, rate.flooding_fractions[j]),
                    format_quantity(
                        units,
                        Quantity::PressureGradient,
                        rate.pressure_drops_pa_m[j]
                    ),
                    rate.interfacial_area_m2_m3[j]
                ),
            );
        }
        if let Some(&holdup) = rate.liquid_holdup_fractions.get(j) {
            row(
                format!("{contact} {} liquid holdup", j + 1),
                format_quantity(units, Quantity::Fraction, holdup),
            );
        }
        row(
            format!("{contact} {} transfer to liquid", j + 1),
            rate.fluxes_mol_s[j]
                .iter()
                .map(|n| format_quantity(units, Quantity::MolarFlow, *n))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
}

fn three_phase_sizing_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    sizing: &ThreePhaseColumnSizing,
) {
    let ThreePhaseColumnSizing::Screened(screen) = sizing else {
        if let ThreePhaseColumnSizing::Unavailable { message } = sizing {
            ui.label("FEL shell sizing unavailable");
            result_value(ui, message.clone(), stale);
            ui.end_row();
        }
        return;
    };
    ui.label("Controlling vapor stage");
    result_value(ui, screen.controlling_stage.to_string(), stale);
    ui.end_row();
    if !screen.extrapolated_stages.is_empty() {
        let stages = screen
            .extrapolated_stages
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        ui.label("Extrapolated phase states");
        result_value(ui, format!("Stages {stages}"), stale);
        ui.end_row();
    }
    for (label, quantity, value) in [
        (
            "FEL shell inside diameter",
            Quantity::Length,
            screen.shell_inside_diameter_m,
        ),
        (
            "FEL gross shell area",
            Quantity::Area,
            screen.gross_shell_area_m2,
        ),
        (
            "Design vapor load",
            Quantity::VolumeFlow,
            screen.design_vapor_m3_s,
        ),
        (
            "Allowable vapor velocity",
            Quantity::Velocity,
            screen.allowable_vapor_velocity_m_s,
        ),
        (
            "Decanter light throughput",
            Quantity::VolumeFlow,
            screen.decanter_light_m3_s,
        ),
        (
            "Decanter heavy throughput",
            Quantity::VolumeFlow,
            screen.decanter_heavy_m3_s,
        ),
    ] {
        ui.label(label);
        quantity_readout(ui, units, quantity, value, stale);
        ui.end_row();
    }
    for load in &screen.stage_loads {
        let mut values = vec![load.vapor_m3_s, load.liquid_m3_s];
        let phases = if let Some(heavy) = load.heavy_liquid_m3_s {
            values.push(heavy);
            "vapor / light / heavy"
        } else {
            "vapor / liquid"
        };
        ui.label(format!("Stage {} {phases}", load.stage));
        result_value(
            ui,
            values
                .into_iter()
                .map(|value| format_quantity(units, Quantity::VolumeFlow, value))
                .collect::<Vec<_>>()
                .join(" / "),
            stale,
        );
        ui.end_row();
    }
}

/// Phase counts and both liquids of every two-liquid stage of a three-phase
/// column (#188); stage 1 is the decanter.
fn three_phase_stage_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    c: &flowsheet_project::ThreePhaseColumnProfile,
) {
    if !c.stage_phase_counts.is_empty() {
        ui.label("Phases per stage");
        result_value(
            ui,
            c.stage_phase_counts
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            stale,
        );
        ui.end_row();
    }
    let basis = units.mole_fraction_symbol();
    for (j, split) in c.stage_liquid_splits.iter().enumerate().skip(1) {
        let Some(s) = split else { continue };
        ui.label(format!("Stage {} light / heavy liquid", j + 1));
        result_value(
            ui,
            format!(
                "{} / {}",
                format_quantity(units, Quantity::MolarFlow, s.light_mol_s),
                format_quantity(units, Quantity::MolarFlow, s.heavy_mol_s)
            ),
            stale,
        );
        ui.end_row();
        for (liquid, composition) in [
            ("light", &s.light_composition),
            ("heavy", &s.heavy_composition),
        ] {
            ui.label(format!(
                "Stage {} {liquid} liquid mole fraction ({basis})",
                j + 1
            ));
            result_value(
                ui,
                super::presentation::mole_fraction_list(units, composition),
                stale,
            );
            ui.end_row();
        }
    }
}

fn tank_sizing_rows(ui: &mut Ui, units: UnitDisplay, stale: bool, sizing: &TankSizing) {
    let values = match sizing {
        TankSizing::Calculated(values) => values,
        TankSizing::Unavailable { reason } => {
            ui.label("FEL tank sizing");
            result_warning(ui, reason, stale);
            ui.end_row();
            return;
        }
    };
    for (label, quantity, value) in [
        (
            "Sizing liquid flow at outlet",
            Quantity::VolumeFlow,
            values.outlet_liquid_flow_m3_s,
        ),
        (
            "Working storage volume",
            Quantity::Volume,
            values.working_volume_m3,
        ),
        (
            "Total internal volume",
            Quantity::Volume,
            values.total_volume_m3,
        ),
        (
            "Storage / hold-up interval",
            Quantity::Time,
            values.interval_s,
        ),
        (
            "Working fill fraction",
            Quantity::Fraction,
            values.working_fill_fraction,
        ),
    ] {
        ui.label(label);
        quantity_readout(ui, units, quantity, value, stale);
        ui.end_row();
    }
    if let Some(d) = values.vertical_flat_end_cylinder {
        ui.label("Inside diameter (prescribed)");
        quantity_readout(ui, units, Quantity::Length, d.inside_diameter_m, stale);
        ui.end_row();
        ui.label("Inside height (flat-ended cylinder)");
        quantity_readout(ui, units, Quantity::Length, d.inside_height_m, stale);
        ui.end_row();
    }
    ui.label("Engineering liquid density basis");
    result_value(
        ui,
        format!("{} · {}", values.density_basis, values.density_validity),
        stale,
    );
    ui.end_row();
}

/// Shaft power, isentropic states and intercooling of a rotating machine.
fn separator_sizing_rows(ui: &mut Ui, u: UnitDisplay, stale: bool, sizing: &SeparatorSizingResult) {
    use Quantity::{Area, Length, Velocity, Volume, VolumeFlow};
    ui.label("FEL sizing");
    ui.label("Vertical gravity separator");
    ui.end_row();
    match &sizing.vapor {
        Ok(vapor) => {
            for (label, quantity, value) in [
                ("Vapor flow at outlet", VolumeFlow, vapor.flow_m3_s),
                (
                    "Allowable vapor velocity",
                    Velocity,
                    vapor.allowable_velocity_mps,
                ),
                ("Minimum free vapor area", Area, vapor.minimum_free_area_m2),
                (
                    "Equivalent free-area diameter",
                    Length,
                    vapor.equivalent_diameter_m,
                ),
            ] {
                ui.label(label);
                quantity_readout(ui, u, quantity, value, stale);
                ui.end_row();
            }
            if !vapor.vapor_domain_assessed {
                ui.label("Vapor properties applicability");
                ui.label("Unassessed by the property package.");
                ui.end_row();
            }
            if vapor
                .density_basis
                .as_ref()
                .is_some_and(|d| !d.liquid_domain_assessed)
            {
                ui.label("Liquid density applicability for K");
                ui.label("Unassessed by the property package.");
                ui.end_row();
            }
        }
        Err(issue) => {
            ui.label("Vapor disengagement");
            ui.label(issue.message());
            ui.end_row();
        }
    }
    match &sizing.liquid {
        Ok(liquid) => {
            for (label, quantity, value) in [
                ("Liquid flow at outlet", VolumeFlow, liquid.flow_m3_s),
                ("Liquid working volume", Volume, liquid.working_volume_m3),
                (
                    "Minimum gross internal volume",
                    Volume,
                    liquid.minimum_gross_volume_m3,
                ),
            ] {
                ui.label(label);
                quantity_readout(ui, u, quantity, value, stale);
                ui.end_row();
            }
            ui.label("Engineering liquid density basis");
            ui.label(&liquid.density_model);
            ui.end_row();
            if !liquid.density_domain_assessed {
                ui.label("Liquid density applicability");
                ui.label("Unassessed by the property package.");
                ui.end_row();
            }
        }
        Err(issue) => {
            ui.label("Liquid holdup");
            ui.label(issue.message());
            ui.end_row();
        }
    }
}

fn decanter_sizing_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    result: &DecanterSizingResult,
) {
    ui.label("Decanter FEL sizing");
    let estimate = match result {
        Ok(estimate) => {
            ui.label(&estimate.method);
            ui.end_row();
            estimate
        }
        Err(issue) => {
            ui.label(issue.to_string());
            ui.end_row();
            return;
        }
    };
    ui.label("Continuous / dispersed");
    ui.label(format!(
        "{} / {}",
        estimate.continuous_phase.label(),
        estimate.dispersed_phase.label()
    ));
    ui.end_row();
    for (label, quantity, value) in [
        (
            "Design settling or rising speed",
            Quantity::Velocity,
            estimate.settling_velocity_m_s,
        ),
        (
            "Required interface area",
            Quantity::Area,
            estimate.required_interface_area_m2,
        ),
        (
            "Total working holdup",
            Quantity::Volume,
            estimate.total_working_holdup_m3,
        ),
    ] {
        ui.label(label);
        quantity_readout(ui, units, quantity, value, stale);
        ui.end_row();
    }
    for (name, load) in [
        ("Light liquid", &estimate.light),
        ("Heavy liquid", &estimate.heavy),
    ] {
        ui.label(format!("{name} design flow"));
        quantity_readout(
            ui,
            units,
            Quantity::VolumeFlow,
            load.design_volumetric_flow_m3_s,
            stale,
        );
        ui.end_row();
        ui.label(format!("{name} working holdup"));
        quantity_readout(ui, units, Quantity::Volume, load.working_holdup_m3, stale);
        ui.end_row();
        ui.label(format!("{name} sizing density"));
        ui.horizontal(|ui| {
            quantity_readout(ui, units, Quantity::Density, load.density_kg_m3, stale);
            ui.label(&load.density_basis);
        });
        ui.end_row();
    }
}

fn rotating_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    m: &flowsheet_project::RotatingPerformance,
) {
    let row = |ui: &mut Ui, label: String, q: Quantity, v: f64| {
        ui.label(label);
        quantity_readout(ui, units, q, v, stale);
        ui.end_row();
    };
    row(
        ui,
        "Shaft power (+ into fluid)".into(),
        Quantity::Duty,
        m.power_w(),
    );
    let multistage = m.stages.len() > 1;
    for (k, s) in m.stages.iter().enumerate() {
        let prefix = if multistage {
            format!("Stage {} ", k + 1)
        } else {
            String::new()
        };
        if multistage {
            row(
                ui,
                format!("{prefix}discharge pressure"),
                Quantity::Pressure,
                s.outlet_pressure_pa,
            );
            row(ui, format!("{prefix}power"), Quantity::Duty, s.power_w);
        }
        row(
            ui,
            format!("{prefix}isentropic power"),
            Quantity::Duty,
            s.isentropic_power_w,
        );
        row(
            ui,
            format!("{prefix}isentropic outlet T"),
            Quantity::Temperature,
            s.isentropic_outlet_temperature_k,
        );
        if multistage {
            row(
                ui,
                format!("{prefix}discharge T"),
                Quantity::Temperature,
                s.outlet_temperature_k,
            );
        }
    }
    if multistage {
        row(
            ui,
            "Intercooler duty (+ removed)".into(),
            Quantity::Duty,
            m.intercooler_duty_w,
        );
    }
    use flowsheet_project::ExpanderSizingResult;
    match &m.expander_sizing {
        Some(ExpanderSizingResult::Calculated {
            inlet_temperature_k,
            inlet_pressure_pa,
            inlet_capacity_m3_s,
            shaft_rating_w,
            generator_rating_w,
            property_domain_unassessed,
        }) => {
            for (label, quantity, value) in [
                (
                    "Sizing inlet temperature",
                    Quantity::Temperature,
                    *inlet_temperature_k,
                ),
                (
                    "Sizing inlet pressure",
                    Quantity::Pressure,
                    *inlet_pressure_pa,
                ),
                (
                    "FEL actual inlet capacity",
                    Quantity::VolumeFlow,
                    *inlet_capacity_m3_s,
                ),
                ("FEL shaft rating", Quantity::Duty, *shaft_rating_w),
                (
                    "FEL generator rating (real power)",
                    Quantity::Duty,
                    *generator_rating_w,
                ),
            ] {
                row(ui, label.into(), quantity, value);
            }
            if *property_domain_unassessed {
                ui.label("FEL sizing basis");
                result_value(
                    ui,
                    "Property domain unassessed or based on an inferred interval.",
                    stale,
                );
                ui.end_row();
            }
        }
        Some(ExpanderSizingResult::Unavailable { reason }) => {
            ui.label("FEL sizing unavailable");
            result_value(ui, reason.as_str(), stale);
            ui.end_row();
        }
        None => {}
    }
    let report = match &m.compressor_sizing {
        Some(CompressorSizingResult::Calculated(report)) => report,
        Some(CompressorSizingResult::Unavailable(diagnostic)) => {
            ui.label("FEL sizing");
            result_warning(ui, &diagnostic.to_string(), stale);
            ui.end_row();
            return;
        }
        None => return,
    };
    ui.label("FEL capacity control");
    result_value(
        ui,
        RichText::new(format!("Stage {}", report.controlling_capacity_stage)),
        stale,
    );
    ui.end_row();
    if let Some(flow) = report.basis.design_molar_flow_mol_s {
        row(
            ui,
            "FEL design molar flow".into(),
            Quantity::MolarFlow,
            flow,
        );
    }
    row(
        ui,
        "FEL driver shaft power with margin".into(),
        Quantity::Duty,
        report.driver_shaft_basis_w,
    );
    row(
        ui,
        "FEL train cooling duty with margin".into(),
        Quantity::Duty,
        report.train_intercooler_duty_basis_w,
    );
    for stage in &report.stages {
        let k = stage.stage;
        for (label, quantity, value) in [
            (
                "inlet pressure",
                Quantity::Pressure,
                stage.inlet_pressure_pa,
            ),
            (
                "inlet temperature",
                Quantity::Temperature,
                stage.inlet_temperature_k,
            ),
            (
                "actual inlet capacity with margin",
                Quantity::VolumeFlow,
                stage.inlet_capacity_basis_m3_s,
            ),
        ] {
            row(ui, format!("FEL stage {k} {label}"), quantity, value);
        }
        if let Some(duty) = stage.intercooler_duty_basis_w {
            row(
                ui,
                format!("FEL intercooler {k} duty with margin"),
                Quantity::Duty,
                duty,
            );
        }
    }
    if report.property_domain_unassessed {
        ui.label("FEL property basis");
        result_warning(
            ui,
            "The package has unassessed stage property validity.",
            stale,
        );
        ui.end_row();
    }
}

/// Equal mole fractions for `n > 0` components, summing to exactly one.
fn equal_fractions(n: usize) -> Vec<f64> {
    let mut equal = vec![1.0 / n as f64; n];
    if let Some((last, rest)) = equal.split_last_mut() {
        *last = 1.0 - rest.iter().sum::<f64>();
    }
    equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_phase_stage_compositions_show_the_selected_mole_basis() {
        use egui_kittest::kittest::{NodeT, Queryable};
        use flowsheet_project::{StageLiquidSplitProfile, ThreePhaseColumnProfile};

        use crate::units::{DecimalPreference, DisplayUnits};

        let profile = ThreePhaseColumnProfile {
            stage_temperatures_k: vec![],
            liquid_flows_mol_s: vec![],
            vapor_flows_mol_s: vec![],
            liquid_compositions: vec![],
            vapor_compositions: vec![],
            light_liquid_mol_s: 0.0,
            light_liquid_composition: vec![],
            heavy_liquid_mol_s: 0.0,
            heavy_liquid_composition: vec![],
            light_refluxed: true,
            condenser_duty_w: 0.0,
            reboiler_duty_w: 0.0,
            packed_height_m: None,
            iterations: 0,
            stage_phase_counts: vec![2, 3],
            stage_liquid_splits: vec![
                None,
                Some(StageLiquidSplitProfile {
                    light_mol_s: 1.0,
                    light_composition: vec![0.87654321, 0.12345679],
                    heavy_mol_s: 2.0,
                    heavy_composition: vec![0.25, 0.75],
                }),
            ],
            sizing: None,
        };
        for (set, basis, light, heavy) in [
            (DisplayUnits::Si, "mol/mol", "0,877; 0,123", "0,250; 0,750"),
            (
                DisplayUnits::ProcessMetric,
                "mol%",
                "87,7; 12,3",
                "25,0; 75,0",
            ),
        ] {
            let mut units = UnitDisplay::from(set);
            units.options.decimal = DecimalPreference::Comma.resolve();
            units.options.table_figures = 3;
            let h = egui_kittest::Harness::builder().build_ui(|ui| {
                egui::Grid::new("stage results").show(ui, |ui| {
                    three_phase_stage_rows(ui, units, true, &profile);
                });
            });
            h.get_by_label(&format!("Stage 2 light liquid mole fraction ({basis})"));
            h.get_by_label(&format!("Stage 2 heavy liquid mole fraction ({basis})"));
            for reading in [light, heavy] {
                assert_eq!(
                    h.get_by_label(reading)
                        .accesskit_node()
                        .data()
                        .description(),
                    Some("Stale")
                );
            }
        }
    }

    #[test]
    fn equal_fractions_sum_to_one_and_handle_zero_components() {
        assert!(equal_fractions(0).is_empty());
        assert_eq!(equal_fractions(1), vec![1.0]);
        let x = equal_fractions(3);
        assert_eq!(x.len(), 3);
        assert_eq!(x.iter().sum::<f64>(), 1.0);
    }
}
