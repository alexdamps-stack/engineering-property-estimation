use std::ops::ControlFlow;

use flowsheet_core::{
    NamedReaction, PortRef, ReactionDefinition, ReactionKind, RecycleSolver, UnitKind, UnitSpec,
};
use flowsheet_project::revision_diff::{RevisionChange, compare_projects};
use flowsheet_project::revisions::RevisionStore;
use flowsheet_project::{DisplayUnitSet, PackageChoice, Project, demonstration, solve_project};

fn reaction() -> NamedReaction {
    NamedReaction {
        name: "Conversion".into(),
        source: None,
        definition: ReactionDefinition::Conversion(vec![
            ("methane".into(), -1.0),
            ("ethane".into(), 1.0),
        ]),
    }
}

#[test]
fn deleted_object_ids_stay_reserved_after_save_and_historical_restore() {
    let mut original = Project::new(demonstration(PackageChoice::PengRobinson).package);
    let feed = original.flowsheet.add_unit(UnitKind::Feed);
    let mut edited = original.clone();
    let fs = &mut edited.flowsheet;
    let deleted_unit = fs.add_unit(UnitKind::Product);
    let deleted_stream = fs
        .connect(PortRef::new(feed, 0), PortRef::new(deleted_unit, 0))
        .unwrap();
    let mut reactions = fs.reactions().clone();
    let deleted_reaction = reactions.add_reaction(reaction()).unwrap();
    let deleted_set = reactions
        .add_set("Set".into(), ReactionKind::Conversion)
        .unwrap();
    assert!(reactions.include(deleted_set, deleted_reaction));
    fs.set_reactions(reactions.clone());
    reactions.remove_set(deleted_set);
    reactions.remove_reaction(deleted_reaction);
    fs.set_reactions(reactions);
    fs.remove_unit(deleted_unit).unwrap();
    assert!(fs.stream(deleted_stream).is_none());
    assert!(compare_projects(&original, &edited).is_empty());

    let reloaded = Project::from_json(&edited.to_json().unwrap()).unwrap();
    assert!(compare_projects(&original, &reloaded).is_empty());
    original.preserve_allocations_from(&reloaded);
    let restored = Project::from_json(&original.to_json().unwrap()).unwrap();

    for mut project in [reloaded, restored] {
        let fs = &mut project.flowsheet;
        let product = fs.add_unit(UnitKind::Product);
        assert_eq!(product.0, deleted_unit.0 + 1);
        let stream = fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        assert_eq!(stream.0, deleted_stream.0 + 1);
        let mut reactions = fs.reactions().clone();
        assert_eq!(
            reactions.add_reaction(reaction()).unwrap().0,
            deleted_reaction.0 + 1
        );
        assert_eq!(
            reactions
                .add_set("New".into(), ReactionKind::Conversion)
                .unwrap()
                .0,
            deleted_set.0 + 1
        );
    }
}

#[test]
fn comparison_reports_renames_and_display_changes_without_result_or_spec_noise() {
    let before = demonstration(PackageChoice::PengRobinson);
    let mut after = before.clone();
    let feed = before
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Feed)
        .unwrap();
    let stream = before
        .flowsheet
        .streams()
        .find(|s| s.from.unit == feed.id)
        .unwrap();
    after.results = Some(
        solve_project(
            &after,
            &after.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
        .unwrap(),
    );
    assert!(compare_projects(&before, &after).is_empty());

    after.flowsheet.rename_unit(feed.id, "Fresh feed");
    after.flowsheet.rename_stream(stream.id, "Fresh stream");
    after.display_units = DisplayUnitSet::Si;
    after.layout.insert(feed.id, [50.0, 100.0]);

    assert_eq!(
        compare_projects(&before, &after)
            .iter()
            .map(display)
            .collect::<Vec<_>>(),
        [
            change("Project", "Display units", "process_metric", "si"),
            change(
                &format!("Unit {} (Fresh feed)", feed.id.0),
                "Name",
                &feed.name,
                "Fresh feed"
            ),
            change(
                &format!("Unit {} (Fresh feed)", feed.id.0),
                "Canvas position",
                "(-100, 0)",
                "(50, 100)"
            ),
            change(
                &format!("Stream {} (Fresh stream)", stream.id.0),
                "Name",
                &stream.name,
                "Fresh stream"
            ),
        ]
    );
}

#[test]
fn comparison_reports_canonical_specs_topology_and_reaction_set_order() {
    let mut before = Project::new(demonstration(PackageChoice::PengRobinson).package);
    let fs = &mut before.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let product = fs.add_unit(UnitKind::Product);
    let alternate = fs.add_unit(UnitKind::Product);
    let stream = fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(100_000.0),
            molar_flow_mol_s: Some(1.0),
        },
    );
    let mut reactions = fs.reactions().clone();
    let first = reactions.add_reaction(reaction()).unwrap();
    let second = reactions.add_reaction(reaction()).unwrap();
    let set = reactions
        .add_set("Set".into(), ReactionKind::Conversion)
        .unwrap();
    assert!(reactions.include(set, first));
    assert!(reactions.include(set, second));
    fs.set_reactions(reactions);

    let mut text: serde_json::Value = serde_json::from_str(&before.to_json().unwrap()).unwrap();
    text["streams"][0]["to"]["unit"] = alternate.0.into();
    text["units"][0]["spec"]["pressure_pa"] = 200_000.0.into();
    let mut after = Project::from_json(&text.to_string()).unwrap();
    let mut reactions = after.flowsheet.reactions().clone();
    reactions.reaction_mut(first).unwrap().name = "First reaction".into();
    reactions.rename_set(set, "Ordered reactions".into());
    reactions.exclude(set, first);
    assert!(reactions.include(set, first));
    after.flowsheet.set_reactions(reactions);

    let changes = compare_projects(&before, &after);
    assert_eq!(changes.len(), 5);
    let displayed: Vec<_> = changes.iter().map(display).collect();
    assert!(displayed.contains(&change(
        &format!(
            "Unit {} ({})",
            feed.0,
            after.flowsheet.unit(feed).unwrap().name
        ),
        "Specification.pressure_pa",
        "100000.0",
        "200000.0"
    )));
    assert!(changes.iter().any(|change| {
        change.object
            == format!(
                "Stream {} ({})",
                stream.0,
                after.flowsheet.stream(stream).unwrap().name
            )
            && change.field == "To"
            && change.before.contains(&format!("unit {}", product.0))
            && change.after.contains(&format!("unit {}", alternate.0))
    }));
    assert!(displayed.contains(&change(
        &format!("Reaction {} (First reaction)", first.0),
        "name",
        "Conversion",
        "First reaction"
    )));
    assert!(displayed.contains(&change(
        &format!("Reaction set {} (Ordered reactions)", set.0),
        "name",
        "Set",
        "Ordered reactions"
    )));
    assert!(displayed.contains(&change(
        &format!("Reaction set {} (Ordered reactions)", set.0),
        "reactions",
        "[1,2]",
        "[2,1]"
    )));
}

#[test]
fn revision_snapshot_preserves_the_recycle_solver_and_input_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("draft.flowsheet.json");
    let mut project = demonstration(PackageChoice::PengRobinson);
    project.recycle_solver = RecycleSolver::Broyden;
    project.save(&path).unwrap();

    let store = RevisionStore::for_project(&path).unwrap();
    let record = store
        .save_revision(None, &project, "Engineer", "Selected recycle method", None)
        .unwrap();
    let restored = store.load_revision(record.number).unwrap();
    assert_eq!(restored.recycle_solver, project.recycle_solver);
    assert_eq!(
        restored.fingerprints().combined(),
        project.fingerprints().combined()
    );
}

fn display(item: &RevisionChange) -> [String; 4] {
    change(&item.object, &item.field, &item.before, &item.after)
}

fn change(object: &str, field: &str, before: &str, after: &str) -> [String; 4] {
    [object.into(), field.into(), before.into(), after.into()]
}
