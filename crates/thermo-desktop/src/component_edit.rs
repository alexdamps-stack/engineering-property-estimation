//! Preview and apply a component roster change without moving inputs between species.

use std::collections::{BTreeMap, BTreeSet};

use flowsheet_core::units::columns::{
    BottomSpecification, FractionatorBottom, FractionatorTop, TopSpecification,
};
use flowsheet_core::units::{ColumnSpec, SimpleLogicalSpec};
use flowsheet_core::{
    Flowsheet, RateLaw, ReactionDefinition, ReactionExtent, ReactionLibrary, UnitKind, UnitSpec,
};
use flowsheet_project::{FeedFractions, PackageSelection};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::editor::Editor;

pub(crate) struct ComponentEdit {
    package: PackageSelection,
    feeds: FeedFractions,
    flowsheet: Option<Flowsheet>,
    pub(crate) notes: Vec<String>,
    pub(crate) discards_values: bool,
}

impl ComponentEdit {
    pub(crate) fn preview(ed: &Editor, components: Vec<String>) -> Result<Self, String> {
        let previous = ed
            .package
            .as_ref()
            .ok_or("Choose a property package first.")?;
        let old_index: BTreeMap<_, _> = previous
            .components
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let indices: Vec<_> = components
            .iter()
            .map(|id| old_index.get(id.as_str()).copied())
            .collect();
        let added: Vec<_> = components
            .iter()
            .zip(&indices)
            .filter_map(|(id, index)| index.is_none().then_some(id.as_str()))
            .collect();
        let retained: BTreeSet<_> = components.iter().map(String::as_str).collect();
        let component_names: Vec<_> = components.iter().map(String::as_str).collect();
        let removed = |id: &str| old_index.contains_key(id) && !retained.contains(id);
        let removed_ids: Vec<_> = previous
            .components
            .iter()
            .filter(|id| removed(id))
            .map(String::as_str)
            .collect();

        let mut package = previous.clone();
        package.components.clone_from(&components);
        package.pseudo_components.retain(|p| !removed(&p.id));
        let mut notes = Vec::new();
        if !added.is_empty() {
            notes.push(format!("Add {}.", added.join(", ")));
        }
        if !removed_ids.is_empty() {
            notes.push(format!("Remove {}.", removed_ids.join(", ")));
        }
        let mut discards_values = false;
        if package.pseudo_components.len() != previous.pseudo_components.len() {
            discards_values = true;
            notes.push(
                "Characterisation inputs for removed pseudo-components will be discarded.".into(),
            );
        }
        if package.variant.uses_kij() {
            let n = previous.components.len();
            if previous.kij.len() != n || previous.kij.iter().any(|row| row.len() != n) {
                return Err("The existing binary interaction matrix has the wrong size.".into());
            }
            package.kij = indices
                .iter()
                .map(|&i| {
                    indices
                        .iter()
                        .map(|&j| i.zip(j).map_or(0.0, |(i, j)| previous.kij[i][j]))
                        .collect()
                })
                .collect();
            if n > 1 && !removed_ids.is_empty() {
                discards_values = true;
                notes.push(
                    "Binary interaction values involving removed components will be discarded."
                        .into(),
                );
            }
            if !added.is_empty() && components.len() > 1 {
                const APPROXIMATION: &str =
                    "New component pairs use an explicit zero-kij approximation (Edit components).";
                if !package.interaction_source.contains(APPROXIMATION) {
                    package.interaction_source.push(' ');
                    package.interaction_source.push_str(APPROXIMATION);
                }
                notes.push("New component pairs use the zero-kij approximation. Retained pairs keep their values.".into());
            }
        }
        // Uses the same package validation as New project, including fixed
        // package data, pseudo-component constraints and the PH interval.
        package.build().map_err(|error| error.to_string())?;
        // Scope and cutter assignments do not change in this edit. Only the
        // default and its implicit alternate follow the new roster.
        let assignments = flowsheet_project::SubflowsheetTree::new(&ed.subflowsheets)
            .package_assignments(previous, &ed.package_library);
        let assigned = ed.fs.preview_unit_packages(&assignments);
        let mut feeds = ed.feeds.clone();
        let mut flowsheet = None;
        for unit in ed.fs.units() {
            if ed.package_library.contains_key(&assigned[&unit.id]) {
                continue;
            }
            let mut effects = Vec::new();
            if unit.kind == UnitKind::Feed {
                if let Some(old) = ed.feeds.get(&unit.id) {
                    if old.len() != previous.components.len() {
                        return Err(format!(
                            "{}: fix the existing composition before editing components.",
                            unit.name
                        ));
                    }
                    let mut fractions: Vec<_> =
                        indices.iter().map(|i| i.map_or(0.0, |i| old[i])).collect();
                    for id in &removed_ids {
                        discards_values = true;
                        effects.push(format!("Discard {id} mole fraction {}", old[old_index[id]]));
                    }
                    if !added.is_empty() {
                        effects.push(format!(
                            "Set new mole fractions to zero for {}",
                            added.join(", ")
                        ));
                    }
                    let sum: f64 = fractions.iter().sum();
                    if (sum - 1.0).abs() > COMPOSITION_SUM_TOLERANCE
                        && valid_composition(old)
                        && sum > 0.0
                    {
                        let mut changes = Vec::new();
                        for (id, x) in components.iter().zip(&mut fractions) {
                            let before = *x;
                            *x /= sum;
                            if *x != before {
                                changes.push(format!("{id} from {before} to {x}"));
                            }
                        }
                        effects.push(format!(
                            "Normalize remaining mole fractions ({})",
                            changes.join(", ")
                        ));
                    }
                    if valid_composition(old) && sum == 0.0 {
                        effects.push("Remaining mole fractions total zero. Enter a new composition before solving".into());
                    } else if !valid_composition(&fractions) {
                        effects.push("Review composition before solving".into());
                    }
                    feeds.insert(unit.id, fractions);
                } else {
                    effects.push("Enter the missing composition before solving".into());
                }
            }
            let mut spec = unit.spec.clone();
            match &mut spec {
                UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(s)) => {
                    for id in &removed_ids {
                        if let Some(value) = s.overhead_recovery.remove(*id) {
                            discards_values = true;
                            effects.push(format!("Discard {id} overhead recovery {value}"));
                        }
                    }
                    if let Err(issue) = s.check_components(&component_names) {
                        effects.push(format!("Review overhead recoveries ({issue})"));
                    }
                }
                UnitSpec::Columns(ColumnSpec::Shortcut(s)) => {
                    clear_target(
                        "light key",
                        &mut s.light_key,
                        &mut s.light_key_recovery,
                        removed,
                        &mut effects,
                        &mut discards_values,
                    );
                    clear_target(
                        "heavy key",
                        &mut s.heavy_key,
                        &mut s.heavy_key_recovery,
                        removed,
                        &mut effects,
                        &mut discards_values,
                    );
                }
                UnitSpec::Columns(ColumnSpec::Distillation(s)) => clear_column_targets(
                    Some(&mut s.top),
                    Some(&mut s.bottom),
                    removed,
                    &mut effects,
                    &mut discards_values,
                ),
                UnitSpec::Columns(ColumnSpec::PetroleumFractionator(s)) => {
                    let top = match &mut s.top {
                        FractionatorTop::Column(top) => Some(top),
                        FractionatorTop::DistillateCutPoint(_) => None,
                    };
                    let bottom = match &mut s.bottom {
                        FractionatorBottom::Reboiler(bottom) => Some(bottom),
                        FractionatorBottom::ReboilerCutPoint(_)
                        | FractionatorBottom::StrippingSteam => None,
                    };
                    clear_column_targets(top, bottom, removed, &mut effects, &mut discards_values);
                }
                _ => {
                    let references: Vec<_> = removed_ids
                        .iter()
                        .copied()
                        .filter(|id| reactor_references(&spec, ed.fs.reactions(), id))
                        .collect();
                    if !references.is_empty() {
                        effects.push(format!(
                            "Review reactor inputs referencing {} before solving. Those inputs are kept for editing",
                            references.join(", ")
                        ));
                    }
                }
            }
            if spec != unit.spec {
                // Prepare the changed specifications together. If any change
                // is rejected, the live project is untouched.
                flowsheet
                    .get_or_insert_with(|| ed.fs.clone())
                    .try_set_spec(unit.id, spec)
                    .map_err(|error| error.to_string())?;
            }
            if !effects.is_empty() {
                notes.push(format!(
                    "{} ({}). {}.",
                    unit.name,
                    unit.kind.label(),
                    effects.join(". ")
                ));
            }
        }
        Ok(Self {
            package,
            feeds,
            flowsheet,
            notes,
            discards_values,
        })
    }

    pub(crate) fn apply(self, ed: &mut Editor) {
        ed.cancel_solve();
        ed.edit_infallible("edit project components".into(), None, |inputs| {
            inputs.package = Some(self.package);
            inputs.feeds = self.feeds;
            if let Some(flowsheet) = self.flowsheet {
                inputs.flowsheet = flowsheet;
            }
        });
        ed.failure = None;
        ed.status = Some("Project components updated.".into());
    }
}

fn valid_composition(x: &[f64]) -> bool {
    x.iter().all(|v| v.is_finite() && *v >= 0.0)
        && (x.iter().sum::<f64>() - 1.0).abs() <= COMPOSITION_SUM_TOLERANCE
}

fn clear_column_targets(
    top: Option<&mut TopSpecification>,
    bottom: Option<&mut BottomSpecification>,
    removed: impl Fn(&str) -> bool,
    effects: &mut Vec<String>,
    discards_values: &mut bool,
) {
    let top = match top {
        Some(TopSpecification::DistillatePurity(target)) => Some(("distillate purity", target)),
        Some(TopSpecification::DistillateRecovery(target)) => Some(("distillate recovery", target)),
        _ => None,
    };
    let bottom = match bottom {
        Some(BottomSpecification::BottomsPurity(target)) => Some(("bottoms purity", target)),
        Some(BottomSpecification::BottomsRecovery(target)) => Some(("bottoms recovery", target)),
        _ => None,
    };
    for (field, target) in [top, bottom].into_iter().flatten() {
        clear_target(
            field,
            &mut target.component,
            &mut target.value,
            &removed,
            effects,
            discards_values,
        );
    }
}

fn clear_target(
    field: &str,
    component: &mut Option<String>,
    value: &mut Option<f64>,
    removed: impl Fn(&str) -> bool,
    effects: &mut Vec<String>,
    discards_values: &mut bool,
) {
    if let Some(id) = component.as_deref().filter(|id| removed(id)) {
        let number = value
            .take()
            .map_or_else(String::new, |v| format!(" and value {v}"));
        effects.push(format!(
            "Clear {field} ({id}{number}). Choose a new specification"
        ));
        *component = None;
        *discards_values = true;
    }
}

/// Chemistry is already keyed by name, and the reactor forms expose unknown
/// names for repair. Keep whole reactions rather than rewriting the chemistry.
fn reactor_references(spec: &UnitSpec, library: &ReactionLibrary, id: &str) -> bool {
    let names = |entries: &[(String, f64)]| entries.iter().any(|(name, _)| name == id);
    let selected = spec
        .reaction_set()
        .and_then(|(_, set)| library.sets().get(&set?));
    if let Some(set) = selected {
        for rid in &set.reactions {
            if let Some(reaction) = library.reactions().get(rid) {
                if names(reaction.definition.coefficients()) {
                    return true;
                }
                if let ReactionDefinition::Kinetic(r) = &reaction.definition {
                    let references_rate = match &r.rate {
                        RateLaw::PowerLaw { forward, reverse } => {
                            !r.orders_from_stoichiometry
                                && (names(&forward.orders)
                                    || reverse.as_ref().is_some_and(|r| names(&r.orders)))
                        }
                        RateLaw::Lhhw {
                            driving_forward,
                            driving_reverse,
                            adsorption,
                            ..
                        } => {
                            (!r.orders_from_stoichiometry
                                && (names(&driving_forward.orders)
                                    || driving_reverse.as_ref().is_some_and(|r| names(&r.orders))))
                                || adsorption.iter().any(|a| names(&a.orders))
                        }
                    };
                    if references_rate {
                        return true;
                    }
                }
            }
        }
    }
    match spec {
        UnitSpec::ConversionReactor { extents, .. } => selected.is_some_and(|set| {
            set.reactions.iter().any(|rid| matches!(extents.get(rid), Some(ReactionExtent::Conversion { key, .. }) if key.as_deref() == Some(id)))
        }),
        UnitSpec::YieldReactor { mass_yields, inerts, .. } => names(mass_yields) || inerts.iter().any(|name| name == id),
        UnitSpec::GibbsReactor { inerts, .. } => inerts.iter().any(|name| name == id),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;
    use flowsheet_core::units::columns::{
        ComponentTarget, DistillationColumnSpec, PetroleumFractionatorSpec, ShortcutColumnSpec,
    };
    use flowsheet_core::units::simple_logical::ComponentSplitterSpec;
    use flowsheet_core::{
        KineticReaction, LhhwTerm, NamedReaction, ReactionKind, SeparatorThermal,
    };
    use flowsheet_project::{PackageChoice, Project, PseudoComponentInput};

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).into()).collect()
    }

    #[test]
    fn scoped_mixture_preserves_local_inputs() {
        let (mut ed, local, global) = crate::editor::scoped_mixture(&["methane", "ethane"]);
        let local = ed.fs.stream(local).unwrap().from.unit;
        let global = ed.fs.stream(global).unwrap().from.unit;
        let splitter = ed.add_unit_at(UnitKind::ComponentSplitter, Pos2::ZERO);
        ed.subflowsheets[0].units.push(splitter);
        let spec = UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(
            ComponentSplitterSpec {
                overhead_recovery: BTreeMap::from([("ethane".into(), 0.6)]),
            },
        ));
        ed.fs.set_spec(splitter, spec.clone());
        let initial = ed.feeds.clone();
        let change = ComponentEdit::preview(&ed, ids(&["ethane", "methane", "propane"])).unwrap();
        assert!(
            !change
                .notes
                .iter()
                .any(|note| note.contains(&ed.fs.unit(local).unwrap().name))
        );
        change.apply(&mut ed);
        assert_eq!(ed.feeds[&local], [0.8, 0.2]);
        assert_eq!(ed.feeds[&global], [0.2, 0.8, 0.0]);
        assert!(ed.undo());
        assert_eq!(ed.feeds, initial);
        assert!(ed.redo());
        let project = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
        assert_eq!(project.feeds[&local], [0.8, 0.2]);
        assert_eq!(project.feeds[&global], [0.2, 0.8, 0.0]);
        ComponentEdit::preview(&ed, ids(&["methane", "propane"]))
            .unwrap()
            .apply(&mut ed);
        assert_eq!(ed.feeds[&local], [0.8, 0.2]);
        assert_eq!(ed.fs.unit(splitter).unwrap().spec, spec);
    }

    #[test]
    fn component_edit_reorders_positional_inputs_and_keeps_drafts() {
        let mut ed = Editor::default();
        let mut package = PackageSelection::zero_interactions(
            PackageChoice::PengRobinsonBostonMathias,
            ids(&["propane", "methane", "ethane"]),
            "existing interactions",
        );
        package.kij = vec![
            vec![0.0, 0.02, 0.03],
            vec![0.02, 0.0, 0.04],
            vec![0.03, 0.04, 0.0],
        ];
        ed.new_project(package);
        let mixed = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        let pure = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        let draft = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        let unset = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        ed.feeds.insert(mixed, vec![0.5, 0.125, 0.375]);
        ed.feeds.insert(pure, vec![1.0, 0.0, 0.0]);
        ed.feeds.insert(draft, vec![0.25, 0.25, 0.25]);
        let unchanged = ed.to_project().unwrap();
        assert!(ComponentEdit::preview(&ed, ids(&["ethane", "invalid-id"])).is_err());
        assert_eq!(ed.to_project().unwrap(), unchanged);
        let edit = ComponentEdit::preview(&ed, ids(&["ethane", "nitrogen", "methane"])).unwrap();
        assert_eq!(ed.to_project().unwrap(), unchanged);
        assert!(edit.discards_values);
        assert!(
            edit.notes
                .iter()
                .any(|note| note.contains("Remaining mole fractions total zero"))
        );
        edit.apply(&mut ed);
        let project = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
        assert_eq!(project.feeds[&mixed], [0.75, 0.0, 0.25]);
        assert_eq!(project.feeds[&pure], [0.0, 0.0, 0.0]);
        assert_eq!(project.feeds[&draft], [0.25, 0.0, 0.25]);
        assert!(!project.feeds.contains_key(&unset));
        assert_eq!(
            project.package.kij,
            [[0.0, 0.0, 0.04], [0.0, 0.0, 0.0], [0.04, 0.0, 0.0],]
        );
        assert!(
            project
                .package
                .interaction_source
                .contains("existing interactions")
        );
        assert_eq!(
            project
                .input_issues()
                .iter()
                .map(|issue| issue.unit)
                .collect::<Vec<_>>(),
            [pure, draft, unset]
        );
    }

    #[test]
    fn component_edit_reviews_splitter_and_columns_and_keeps_named_chemistry() {
        let mut ed = Editor::default();
        ed.new_project(PackageSelection::zero_interactions(
            PackageChoice::PengRobinsonBostonMathias,
            ids(&["methane", "ethane"]),
            "zero interactions for test",
        ));
        let splitter = ed.add_unit_at(UnitKind::ComponentSplitter, Pos2::ZERO);
        let shortcut = ed.add_unit_at(UnitKind::ShortcutColumn, Pos2::ZERO);
        let column = ed.add_unit_at(UnitKind::DistillationColumn, Pos2::ZERO);
        let reactor = ed.add_unit_at(UnitKind::Cstr, Pos2::ZERO);
        let yield_reactor = ed.add_unit_at(UnitKind::YieldReactor, Pos2::ZERO);
        ed.fs.set_spec(
            splitter,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(
                ComponentSplitterSpec {
                    overhead_recovery: BTreeMap::from([
                        ("methane".into(), 0.2),
                        ("ethane".into(), 0.8),
                    ]),
                },
            )),
        );
        ed.fs.set_spec(
            shortcut,
            UnitSpec::Columns(ColumnSpec::Shortcut(ShortcutColumnSpec {
                light_key: Some("methane".into()),
                light_key_recovery: Some(0.9),
                heavy_key: Some("ethane".into()),
                heavy_key_recovery: Some(0.8),
                pressure_pa: Some(2.0e5),
                ..Default::default()
            })),
        );
        ed.fs.set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
                top: TopSpecification::DistillatePurity(ComponentTarget {
                    component: Some("methane".into()),
                    value: Some(0.7),
                }),
                bottom: BottomSpecification::BottomsRecovery(ComponentTarget {
                    component: Some("ethane".into()),
                    value: Some(0.6),
                }),
                ..Default::default()
            })),
        );
        let mut kinetic_spec = ed.fs.unit(reactor).unwrap().spec.clone();
        let mut library = ReactionLibrary::default();
        let set = library
            .add_set("Kinetic set".into(), ReactionKind::Kinetic)
            .unwrap();
        let reaction = library
            .add_reaction(NamedReaction {
                source: None,
                name: "Reaction 1".into(),
                definition: ReactionDefinition::Kinetic(KineticReaction {
                    orders_from_stoichiometry: false,
                    coefficients: vec![("methane".into(), -1.0)],
                    phase: Default::default(),
                    basis: Default::default(),
                    rate_basis: Default::default(),
                    rate: RateLaw::Lhhw {
                        kinetic: Default::default(),
                        driving_forward: Default::default(),
                        driving_reverse: None,
                        adsorption: vec![LhhwTerm {
                            orders: vec![("ethane".into(), 1.0)],
                            ..Default::default()
                        }],
                        exponent: 1.0,
                    },
                }),
            })
            .unwrap();
        library.include(set, reaction);
        ed.fs.set_reactions(library);
        kinetic_spec.set_reaction_set(Some(set));
        ed.fs.set_spec(reactor, kinetic_spec.clone());
        let yield_spec = UnitSpec::YieldReactor {
            mass_yields: vec![("methane".into(), 1.0)],
            inerts: ids(&["ethane"]),
            thermal: SeparatorThermal::Adiabatic,
            pressure_drop_pa: 0.0,
            sizing: None,
        };
        ed.fs.set_spec(yield_reactor, yield_spec.clone());

        let edit = ComponentEdit::preview(&ed, ids(&["methane", "propane"])).unwrap();
        assert!(edit.discards_values);
        for expected in [
            "Discard ethane overhead recovery 0.8",
            "missing overhead recovery for propane",
            "Clear heavy key (ethane and value 0.8)",
            "Clear bottoms recovery (ethane and value 0.6)",
            "CSTR). Review reactor inputs referencing ethane",
            "Yield reactor). Review reactor inputs referencing ethane",
        ] {
            assert!(
                edit.notes.iter().any(|n| n.contains(expected)),
                "{expected}: {:?}",
                edit.notes
            );
        }
        edit.apply(&mut ed);
        let project = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(s)) =
            &project.flowsheet.unit(splitter).unwrap().spec
        else {
            panic!("splitter expected");
        };
        assert_eq!(
            s.overhead_recovery,
            BTreeMap::from([("methane".into(), 0.2)])
        );
        let UnitSpec::Columns(ColumnSpec::Shortcut(s)) =
            &project.flowsheet.unit(shortcut).unwrap().spec
        else {
            panic!("shortcut column expected");
        };
        assert_eq!(s.heavy_key, None);
        assert_eq!(s.heavy_key_recovery, None);
        assert_eq!(s.light_key.as_deref(), Some("methane"));
        assert_eq!(s.light_key_recovery, Some(0.9));
        assert_eq!(s.pressure_pa, Some(2.0e5));
        let UnitSpec::Columns(ColumnSpec::Distillation(s)) =
            &project.flowsheet.unit(column).unwrap().spec
        else {
            panic!("distillation column expected");
        };
        assert_eq!(
            s.bottom,
            BottomSpecification::BottomsRecovery(ComponentTarget::default())
        );
        assert_eq!(
            s.top,
            TopSpecification::DistillatePurity(ComponentTarget {
                component: Some("methane".into()),
                value: Some(0.7),
            })
        );
        assert_eq!(project.flowsheet.unit(reactor).unwrap().spec, kinetic_spec);
        assert_eq!(
            project.flowsheet.unit(yield_reactor).unwrap().spec,
            yield_spec
        );
    }

    #[test]
    fn component_edit_preserves_retained_fractionator_targets() {
        let mut ed = Editor::default();
        ed.new_project(PackageSelection::zero_interactions(
            PackageChoice::PengRobinsonBostonMathias,
            ids(&["methane", "ethane"]),
            "zero interactions for test",
        ));
        let target = |component: &str, value| ComponentTarget {
            component: Some(component.into()),
            value: Some(value),
        };
        let fractionator = |top, bottom| {
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(
                PetroleumFractionatorSpec {
                    top: FractionatorTop::Column(TopSpecification::DistillateRecovery(top)),
                    bottom: FractionatorBottom::Reboiler(BottomSpecification::BottomsPurity(
                        bottom,
                    )),
                    ..Default::default()
                },
            ))
        };
        let top = ed.add_unit_at(UnitKind::PetroleumFractionator, Pos2::ZERO);
        let bottom = ed.add_unit_at(UnitKind::PetroleumFractionator, Pos2::ZERO);
        let retained_top = target("methane", 0.9);
        let retained_bottom = target("methane", 0.5);
        assert!(ed.fs.set_spec(
            top,
            fractionator(target("ethane", 0.2), retained_bottom.clone())
        ));
        assert!(ed.fs.set_spec(
            bottom,
            fractionator(retained_top.clone(), target("ethane", 0.8))
        ));

        let edit = ComponentEdit::preview(&ed, ids(&["methane", "propane"])).unwrap();
        for expected in [
            "Clear distillate recovery (ethane and value 0.2)",
            "Clear bottoms purity (ethane and value 0.8)",
        ] {
            assert!(edit.notes.iter().any(|note| note.contains(expected)));
        }
        assert!(edit.discards_values);
        edit.apply(&mut ed);
        let project = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
        assert_eq!(
            project.flowsheet.unit(top).unwrap().spec,
            fractionator(ComponentTarget::default(), retained_bottom),
        );
        assert_eq!(
            project.flowsheet.unit(bottom).unwrap().spec,
            fractionator(retained_top, ComponentTarget::default()),
        );
    }

    #[test]
    fn component_edit_keeps_retained_pseudo_component_inputs_and_ph_interval() {
        let mut ed = Editor::default();
        let cut = |id: &str, temperature| PseudoComponentInput {
            id: id.into(),
            normal_boiling_point_k: temperature,
            specific_gravity: 0.8,
            molar_mass_kg_per_mol: None,
            specified_constants: None,
        };
        let light = cut("pseudo:light", 450.0);
        let heavy = cut("pseudo:heavy", 500.0);
        let mut package = PackageSelection::with_pseudo_components(
            PackageChoice::PengRobinsonBostonMathias,
            ids(&["methane"]),
            vec![light, heavy.clone()],
            vec![vec![0.0; 3]; 3],
            "zero interactions for test",
        );
        package.ph_minimum_temperature_k += 10.0;
        let minimum = package.ph_minimum_temperature_k;
        ed.new_project(package);
        let edit =
            ComponentEdit::preview(&ed, ids(&["methane", "pseudo:heavy", "ethane"])).unwrap();
        assert!(edit.discards_values);
        edit.apply(&mut ed);
        let package = ed.package.unwrap();
        assert_eq!(package.pseudo_components, [heavy]);
        assert_eq!(package.ph_minimum_temperature_k, minimum);
    }
}
