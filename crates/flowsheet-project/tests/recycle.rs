use flowsheet_core::{PortRef, RecycleSolver, ThermalSpec, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, Project, demonstration, recycle_demonstration,
    recycle_study_support, solve_project, solve_project_with_recycle_seed,
};
use std::ops::ControlFlow;

fn solve(project: &Project) -> flowsheet_project::ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap()
}

#[test]
fn continuation_uses_the_previous_tear_and_validates_its_dependencies() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let package = project.package.prepare().unwrap();
    let progress = |_| ControlFlow::Continue(());
    let (cold, seed) =
        solve_project_with_recycle_seed(&project, &package, None, progress, 1).unwrap();
    assert_eq!(
        cold,
        solve_project(&project, &package, progress, 1).unwrap()
    );
    let seed = seed.unwrap();
    let (warm, _) =
        solve_project_with_recycle_seed(&project, &package, Some(&seed), progress, 2).unwrap();
    assert!(warm.recycle.unwrap().iterations < cold.recycle.unwrap().iterations);
    let cancelled = solve_project_with_recycle_seed(
        &project,
        &package,
        Some(&seed),
        |_| ControlFlow::Break(()),
        2,
    )
    .unwrap_err();
    assert!(cancelled.cancelled);

    let another_package = recycle_demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let different = another_package.package.prepare().unwrap();
    let failure =
        solve_project_with_recycle_seed(&another_package, &different, Some(&seed), progress, 2)
            .unwrap_err();
    assert!(failure.message.contains("different property package"));

    let mut different_mode = project.clone();
    let heater = different_mode
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Heater)
        .unwrap()
        .id;
    different_mode.flowsheet.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(1_000.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let failure =
        solve_project_with_recycle_seed(&different_mode, &package, Some(&seed), progress, 2)
            .unwrap_err();
    assert!(failure.message.contains("process dependencies"));

    let tear = *project.flowsheet.automatic_tears().first().unwrap();
    let connection = project.flowsheet.disconnect(tear).unwrap();
    let block = project.flowsheet.add_unit(UnitKind::RecycleBlock);
    project
        .flowsheet
        .connect(connection.from, PortRef::new(block, 0))
        .unwrap();
    project
        .flowsheet
        .connect(PortRef::new(block, 1), connection.to)
        .unwrap();
    let failure =
        solve_project_with_recycle_seed(&project, &package, Some(&seed), progress, 2).unwrap_err();
    assert!(failure.message.contains("tear layout"));
}

#[test]
fn continuation_reports_ineligible_project_configurations() {
    let acyclic = demonstration(CubicVariantChoice::PengRobinson);
    assert!(
        recycle_study_support(&acyclic)
            .unwrap_err()
            .contains("material recycle")
    );

    let particles = Project::from_json(include_str!(
        "../../../examples/stress-tests/calcium-looping-explicit-standard.flowsheet.json"
    ))
    .unwrap();
    assert!(
        recycle_study_support(&particles)
            .unwrap_err()
            .contains("particle tear")
    );

    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    project.flowsheet.add_unit(UnitKind::StreamCutter);
    assert!(
        recycle_study_support(&project)
            .unwrap_err()
            .contains("stream cutters")
    );
}

#[test]
fn recycle_method_defaults_for_legacy_projects_and_round_trips() {
    let legacy = include_str!("../../../examples/recycle.flowsheet.json");
    let mut project = Project::from_json(legacy).unwrap();
    assert_eq!(project.recycle_solver, RecycleSolver::Wegstein);
    let baseline = solve(&project);
    project.results = Some(baseline.clone());
    let mut legacy_result: serde_json::Value =
        serde_json::from_str(&project.to_json().unwrap()).unwrap();
    legacy_result["results"]["recycle"]
        .as_object_mut()
        .unwrap()
        .remove("solver");
    let reopened = Project::from_json(&legacy_result.to_string()).unwrap();
    let saved = reopened.results.as_ref().unwrap();
    assert!(saved.recycle.as_ref().unwrap().solver.is_none());
    let fingerprints = reopened.fingerprints();
    assert!(
        saved
            .units
            .keys()
            .all(|id| saved.unit_currency(*id, &fingerprints) == Currency::Current)
    );
    project.results = None;
    for (solver, token) in [
        (RecycleSolver::DirectSubstitution, "direct_substitution"),
        (RecycleSolver::Broyden, "broyden"),
        (RecycleSolver::Wegstein, ""),
    ] {
        project.recycle_solver = solver;
        let saved = project.to_json().unwrap();
        let record: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            record["recycle_solver"].as_str(),
            (!token.is_empty()).then_some(token)
        );
        let mut loaded = Project::from_json(&saved).unwrap();
        assert_eq!(loaded.recycle_solver, solver);
        let fingerprints = loaded.fingerprints();
        assert_eq!(fingerprints, project.fingerprints());
        if solver != RecycleSolver::Wegstein {
            assert!(
                baseline
                    .units
                    .keys()
                    .all(|id| { baseline.unit_currency(*id, &fingerprints) == Currency::Stale })
            );
        }
        let results = solve(&loaded);
        let closure = results.recycle.as_ref().unwrap();
        if solver == RecycleSolver::Wegstein {
            assert_eq!(closure.requested, Some(solver));
            assert!(closure.reduced_start);
            assert_eq!(closure.iterations, 2);
        } else {
            assert_eq!(closure.solver, Some(solver));
            assert!(!closure.reduced_start);
        }
        assert!(closure.max_scaled_residual <= 1e-10);
        loaded.results = Some(results);
        let reopened = Project::from_json(&loaded.to_json().unwrap()).unwrap();
        assert_eq!(reopened.results, loaded.results);
    }
}

#[test]
fn recycle_block_round_trips_with_its_tear_and_can_be_solved_again() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let fs = &mut project.flowsheet;
    let original = fs.streams().find(|s| s.name == "recycle").unwrap().id;
    let original = fs.disconnect(original).unwrap();
    let block = fs.add_unit(UnitKind::RecycleBlock);
    fs.connect(original.from, PortRef::new(block, 0)).unwrap();
    let tear = fs.connect(PortRef::new(block, 1), original.to).unwrap();
    project.layout.insert(block, [340.0, 140.0]);
    project.results = Some(solve(&project));

    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        loaded.flowsheet.unit(block).unwrap().kind,
        UnitKind::RecycleBlock
    );
    assert_eq!(loaded.layout[&block], [340.0, 140.0]);
    assert_eq!(loaded.flowsheet.automatic_tears(), [tear].into());
    let results = loaded.results.take().unwrap();
    assert_eq!(
        results.unit_currency(block, &loaded.fingerprints()),
        Currency::Current
    );
    let converged = results.recycle.unwrap();
    assert_eq!(converged.tears.len(), 1);
    assert_eq!(converged.tears[0].0, tear.0);
    assert!(converged.max_scaled_residual <= 1e-10);
    let recalculated = solve(&loaded);
    assert_eq!(recalculated.recycle.unwrap(), converged);
    assert!((recalculated.streams[&tear].molar_flow_mol_s - 100.0).abs() < 1e-7);
}

#[test]
fn cyclic_results_survive_reload_and_edits_invalidate_the_loop_and_downstream() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    project.results = Some(solve(&project));
    assert_eq!(project.results.as_ref().unwrap().units.len(), 5);
    assert_eq!(project.results.as_ref().unwrap().streams.len(), 5);
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    let fps = loaded.fingerprints();
    let results = loaded.results.as_ref().unwrap();
    assert!(results.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
    for u in loaded.flowsheet.units() {
        assert_eq!(results.unit_currency(u.id, &fps), Currency::Current);
    }
    for s in loaded.flowsheet.streams() {
        assert_eq!(
            results.stream_currency(&loaded.flowsheet, s.id, &fps),
            Currency::Current
        );
    }
    let heater = loaded
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Heater)
        .unwrap()
        .id;
    loaded.flowsheet.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(360.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let fps = loaded.fingerprints();
    for u in loaded.flowsheet.units() {
        assert_eq!(
            results.unit_currency(u.id, &fps),
            if u.kind == UnitKind::Feed {
                Currency::Current
            } else {
                Currency::Stale
            }
        );
    }
    let recalculated = solve(&loaded);
    assert!(
        recalculated
            .units
            .keys()
            .all(|id| recalculated.unit_currency(*id, &fps) == Currency::Current)
    );
    let stream = loaded
        .flowsheet
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap();
    assert!(
        (recalculated.streams[&stream.id]
            .state
            .as_ref()
            .unwrap()
            .temperature_k
            - 360.0)
            .abs()
            < 1e-8
    );
}

#[test]
fn cyclic_fingerprints_cover_feed_composition_connections_and_keep_other_branches_current() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(5e6),
            molar_flow_mol_s: Some(10.0),
        },
    );
    project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    project
        .feeds
        .insert(feed, project.feeds.values().next().unwrap().clone());
    let before = project.fingerprints();
    let first_feed = *project.feeds.keys().next().unwrap();
    project
        .feeds
        .insert(first_feed, vec![0.70, 0.15, 0.13, 0.01, 0.01]);
    let after = project.fingerprints();
    for u in project.flowsheet.units() {
        assert_eq!(
            before.units[&u.id] == after.units[&u.id],
            u.id == feed || u.id == product
        );
    }
    let recycle = project
        .flowsheet
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap()
        .clone();
    let fresh = project
        .flowsheet
        .streams()
        .find(|s| s.name == "fresh")
        .unwrap()
        .clone();
    project.flowsheet.disconnect(recycle.id);
    project.flowsheet.disconnect(fresh.id);
    project.flowsheet.connect(recycle.from, fresh.to).unwrap();
    project.flowsheet.connect(fresh.from, recycle.to).unwrap();
    let changed = project.fingerprints();
    assert_ne!(after.combined(), changed.combined());
    let mixer = project
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Mixer)
        .unwrap()
        .id;
    assert_ne!(after.units[&mixer], changed.units[&mixer]);
    assert_eq!(after.units[&product], changed.units[&product]);
}

#[test]
fn project_cancellation_and_failed_loop_return_no_new_results() {
    let project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let pkg = project.package.prepare().unwrap();
    let error = solve_project(
        &project,
        &pkg,
        |p| {
            if p.iteration >= 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
        0,
    )
    .unwrap_err();
    assert!(error.cancelled);
    let mut project = project;
    project.results = Some(solve(&project));
    let old_results = project.results.clone();
    let splitter = project
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Splitter)
        .unwrap()
        .id;
    project.flowsheet.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(1.0),
        },
    );
    let error = solve_project(&project, &pkg, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert!(!error.cancelled);
    assert!(error.message.contains("did not converge after 500"));
    assert_eq!(project.results, old_results);
    let fps = project.fingerprints();
    assert_eq!(
        project
            .results
            .as_ref()
            .unwrap()
            .unit_currency(splitter, &fps),
        Currency::Stale
    );
}
