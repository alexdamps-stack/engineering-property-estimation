//! Bounded outer solves through the engine and project APIs.

use std::{collections::BTreeMap, ops::ControlFlow};

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AdjustSpec, SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField,
};
use flowsheet_core::{
    DiagnosticKind, MaterialStream, PortRef, RecycleOptions, StreamId, UnitId, UnitKind, UnitSpec,
    UnitStatus,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure,
    recycle_demonstration, solve_project,
};

fn flow(stream: StreamId) -> SetSource {
    SetSource::MaterialStream {
        stream,
        property: SetStreamProperty::MolarFlow,
    }
}

fn adjust(project: &mut Project, id: UnitId, spec: AdjustSpec) {
    assert!(
        project
            .flowsheet
            .set_spec(id, UnitSpec::SimpleLogical(SimpleLogicalSpec::Adjust(spec)),)
    );
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

struct SplitCase {
    project: Project,
    adjust: UnitId,
    inlet: StreamId,
    first: StreamId,
    second: StreamId,
    spec: AdjustSpec,
}

fn splitter(flow_mol_s: f64, desired_mol_s: f64) -> SplitCase {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "pure methane analytical splitter case",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(flow_mol_s),
        },
    );
    project.feeds.insert(feed, vec![1.0]);
    let splitter = fs.add_unit(UnitKind::Splitter);
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: None,
        },
    );
    let one = fs.add_unit(UnitKind::Product);
    let two = fs.add_unit(UnitKind::Product);
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(splitter, 0))
        .unwrap();
    let first = fs
        .connect(PortRef::new(splitter, 1), PortRef::new(one, 0))
        .unwrap();
    let second = fs
        .connect(PortRef::new(splitter, 2), PortRef::new(two, 0))
        .unwrap();
    let id = fs.add_unit(UnitKind::Adjust);
    let spec = AdjustSpec {
        measurement: Some(flow(second)),
        adjustable: Some(SetTarget {
            unit: splitter,
            field: SetTargetField::SplitFraction,
        }),
        lower_bound: Some(0.0),
        upper_bound: Some(1.0),
        setpoint: Some(desired_mol_s),
        tolerance: Some(1e-9),
    };
    adjust(&mut project, id, spec.clone());
    SplitCase {
        project,
        adjust: id,
        inlet,
        first,
        second,
        spec,
    }
}

#[test]
fn cross_quantity_split_solve_is_balanced_atomic_and_round_trips() {
    let SplitCase {
        mut project,
        adjust: id,
        inlet,
        first,
        second,
        mut spec,
    } = splitter(10.0, 7.0);
    let target = spec.adjustable.unwrap().unit;
    assert_eq!(
        project.flowsheet.unit_status(target),
        Some(UnitStatus::Ready)
    );
    assert!(project.flowsheet.unit(id).unwrap().ports().is_empty());
    let original = project.to_json().unwrap();
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let acyclic = project.flowsheet.solve(package.package(), &feeds).unwrap();
    assert!(acyclic.is_current(&project.flowsheet, &feeds, package.package()));
    assert_eq!(acyclic.order.last(), Some(&id));
    let result = solve(&project).unwrap();
    let adjusted = result.units[&id].adjust.unwrap();
    assert!((adjusted.input - 0.3).abs() < 1e-10);
    assert!((adjusted.measured - 7.0).abs() <= 1e-9);
    assert_eq!(adjusted.residual, adjusted.measured - 7.0);
    assert_eq!(
        acyclic.units[&id].adjust.unwrap().evaluations,
        adjusted.evaluations
    );
    assert!((result.streams[&first].molar_flow_mol_s - 3.0).abs() <= 1e-9);
    assert!((result.streams[&second].molar_flow_mol_s - 7.0).abs() <= 1e-9);
    assert!(result.units[&target].max_scaled_component_residual.unwrap() < 1e-12);
    assert!(result.units[&target].scaled_energy_residual.unwrap().abs() < 1e-12);
    assert_eq!(project.to_json().unwrap(), original);
    assert_eq!(solve(&project).unwrap().units[&id].adjust, Some(adjusted));

    project.results = Some(result);
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert_eq!(
        loaded.results.as_ref().unwrap().units[&id].adjust,
        Some(adjusted)
    );
    assert_eq!(
        loaded
            .results
            .as_ref()
            .unwrap()
            .unit_currency(id, &loaded.fingerprints()),
        Currency::Current
    );
    spec.setpoint = Some(0.0);
    adjust(&mut loaded, id, spec);
    let old = loaded.results.as_ref().unwrap();
    let fingerprints = loaded.fingerprints();
    assert_eq!(old.unit_currency(id, &fingerprints), Currency::Stale);
    assert_eq!(
        old.stream_currency(&loaded.flowsheet, second, &fingerprints),
        Currency::Stale
    );
    assert_eq!(
        old.stream_currency(&loaded.flowsheet, inlet, &fingerprints),
        Currency::Current
    );
    let endpoint = solve(&loaded).unwrap().units[&id].adjust.unwrap();
    assert_eq!(endpoint.input, 1.0);
    assert_eq!(endpoint.measured, 0.0);
    assert_eq!(endpoint.evaluations, 2);
}

#[test]
fn infeasible_bracket_and_cancellation_keep_earlier_results_and_inputs() {
    let SplitCase {
        mut project,
        adjust: id,
        mut spec,
        ..
    } = splitter(10.0, 7.0);
    project.results = Some(solve(&project).unwrap());
    spec.lower_bound = Some(0.5);
    adjust(&mut project, id, spec);
    let original = project.flowsheet.clone();
    let previous = project.results.clone();
    let failure = solve(&project).unwrap_err();
    assert_eq!(failure.unit, Some(id));
    assert!(failure.message.contains("endpoint measurements"));
    assert!(failure.message.contains("do not bracket setpoint"));
    let mut trials = 0;
    let failure = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |p| {
            if p.unit == id && p.completed == 0 {
                trials += 1;
                if trials == 2 {
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        },
        0,
    )
    .unwrap_err();
    assert!(failure.cancelled);
    assert_eq!(trials, 2);
    assert_eq!(project.flowsheet, original);
    assert_eq!(project.results, previous);
}

#[test]
fn precision_exhaustion_does_not_accept_an_out_of_tolerance_result() {
    let SplitCase {
        mut project,
        adjust: id,
        first,
        mut spec,
        ..
    } = splitter(3.0, 1.5_f64.next_up());
    spec.measurement = Some(flow(first));
    spec.lower_bound = Some(0.5);
    spec.upper_bound = Some(0.5_f64.next_up());
    spec.tolerance = Some(1e-18);
    adjust(&mut project, id, spec);
    let failure = solve(&project).unwrap_err();
    assert_eq!(failure.unit, Some(id));
    assert!(failure.message.contains("precision"));
}

#[test]
fn link_and_bound_diagnostics_identify_adjust_and_conflicting_writer() {
    let SplitCase {
        mut project,
        adjust: id,
        first,
        spec,
        ..
    } = splitter(10.0, 7.0);
    let target = spec.adjustable.unwrap();
    let linked = |p: &Project, message: &str| {
        assert!(p.flowsheet.diagnostics().iter().any(|d| d.kind
            == DiagnosticKind::InvalidAdjustLink(id)
            && d.message.contains(message)));
        assert_eq!(
            p.flowsheet.unit_status(id),
            Some(UnitStatus::Underspecified)
        );
    };
    adjust(
        &mut project,
        id,
        AdjustSpec {
            measurement: Some(flow(StreamId(90))),
            ..spec.clone()
        },
    );
    linked(&project, "measurement is missing or unsupported");
    adjust(
        &mut project,
        id,
        AdjustSpec {
            adjustable: Some(SetTarget {
                field: SetTargetField::Duty,
                ..target
            }),
            ..spec.clone()
        },
    );
    linked(&project, "target field is unavailable");
    adjust(
        &mut project,
        id,
        AdjustSpec {
            lower_bound: Some(-0.01),
            ..spec.clone()
        },
    );
    linked(&project, "lower bound");
    adjust(
        &mut project,
        id,
        AdjustSpec {
            lower_bound: Some(1.0),
            ..spec.clone()
        },
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("must exceed lower bound")
    );
    adjust(
        &mut project,
        id,
        AdjustSpec {
            tolerance: Some(f64::NAN),
            ..spec.clone()
        },
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("absolute tolerance")
    );
    assert!(project.to_json().is_err());

    adjust(&mut project, id, spec);
    project.flowsheet.set_spec(
        target.unit,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.3),
        },
    );
    linked(&project, "clear the fixed split fraction");
    project.flowsheet.set_spec(
        target.unit,
        UnitSpec::Splitter {
            fraction_to_first: None,
        },
    );
    let writer = project.flowsheet.add_unit(UnitKind::Set);
    project.flowsheet.set_spec(
        writer,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
            source: Some(SetSource::MaterialStream {
                stream: first,
                property: SetStreamProperty::VaporFraction,
            }),
            target: Some(target),
        })),
    );
    linked(&project, "already has a Set writer");
    project.flowsheet.remove_unit(writer);
    project.flowsheet.add_unit(UnitKind::Adjust);
    linked(&project, "only one Adjust");
}

#[test]
fn old_placeholder_loads_and_missing_references_stay_dangling() {
    let SplitCase {
        mut project,
        adjust: id,
        first,
        second,
        spec,
        ..
    } = splitter(10.0, 7.0);
    adjust(&mut project, id, AdjustSpec::default());
    let original = project.to_json().unwrap();
    let json: serde_json::Value = serde_json::from_str(&original).unwrap();
    assert_eq!(
        json["units"][4]["spec"],
        serde_json::json!({"type": "simple_logical", "unit": {"kind": "adjust"}})
    );
    let legacy = Project::from_json(&original).unwrap();
    assert_eq!(
        legacy.flowsheet.unit_status(id),
        Some(UnitStatus::Underspecified)
    );
    adjust(&mut project, id, spec);
    let old_stream = project.flowsheet.disconnect(second).unwrap();
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    let replacement = loaded
        .flowsheet
        .connect(old_stream.from, old_stream.to)
        .unwrap();
    assert!(replacement > second);
    assert!(loaded.flowsheet.stream(first).is_some());
    assert!(
        solve(&loaded)
            .unwrap_err()
            .message
            .contains("measurement is missing")
    );
}

#[test]
fn recycle_trial_requires_inner_closure_and_recovers_analytical_split() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let recycle = project
        .flowsheet
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap()
        .id;
    let product = project
        .flowsheet
        .streams()
        .find(|s| s.name == "product")
        .unwrap()
        .id;
    let splitter = project.flowsheet.stream(recycle).unwrap().from.unit;
    project.flowsheet.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: None,
        },
    );
    let id = project.flowsheet.add_unit(UnitKind::Adjust);
    adjust(
        &mut project,
        id,
        AdjustSpec {
            measurement: Some(flow(recycle)),
            adjustable: Some(SetTarget {
                unit: splitter,
                field: SetTargetField::SplitFraction,
            }),
            lower_bound: Some(0.35),
            upper_bound: Some(0.65),
            setpoint: Some(125.0),
            tolerance: Some(1e-6),
        },
    );
    let result = solve(&project).unwrap();
    // R = f(F + R), with F = 100 mol/s. Product equals fresh flow.
    let expected_fraction = 125.0 / 225.0;
    assert!((result.units[&id].adjust.unwrap().input - expected_fraction).abs() < 1e-8);
    assert!((result.streams[&recycle].molar_flow_mol_s - 125.0).abs() <= 1e-6);
    assert!((result.streams[&product].molar_flow_mol_s - 100.0).abs() < 1e-7);
    assert!(
        result.units[&splitter]
            .scaled_energy_residual
            .unwrap()
            .abs()
            <= 1e-10
    );
    assert!(result.recycle.unwrap().max_scaled_residual <= 1e-10);

    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let guesses = BTreeMap::from([(
        recycle,
        MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: 0.0,
            state: None,
        },
    )]);
    let failure = project
        .flowsheet
        .solve_recycles(
            package.package(),
            &feeds,
            &guesses,
            RecycleOptions {
                maximum_iterations: 1,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert_eq!(failure.unit, Some(id));
    assert!(failure.message.contains("trial 1, split fraction"));
    assert!(failure.message.contains("Recycle did not converge"));
    let failure = project
        .flowsheet
        .solve_network_with_progress(package.package(), &feeds, |p| {
            if p.iteration != 0 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_err();
    assert!(failure.cancelled);
    let explicit = project
        .flowsheet
        .solve_recycles(
            package.package(),
            &feeds,
            &guesses,
            RecycleOptions::default(),
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    assert_eq!(
        explicit.units[&id].adjust.unwrap().input,
        result.units[&id].adjust.unwrap().input
    );
}
