//! Set links through the engine and the project solve and persistence APIs.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    MultiplierSpec, SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField,
};
use flowsheet_core::{
    DiagnosticKind, PortRef, RecycleOptions, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec,
    UnitStatus,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};

fn project() -> Project {
    Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "pure methane Set reference cases",
    ))
}

fn feed_spec(t: Option<f64>, flow: f64) -> UnitSpec {
    UnitSpec::Feed {
        temperature_k: t,
        pressure_pa: Some(500_000.0),
        molar_flow_mol_s: Some(flow),
    }
}

fn feed(project: &mut Project, t: Option<f64>, flow: f64) -> UnitId {
    let unit = project.flowsheet.add_unit(UnitKind::Feed);
    assert!(project.flowsheet.set_spec(unit, feed_spec(t, flow)));
    project.feeds.insert(unit, vec![1.0]);
    unit
}

fn connect(project: &mut Project, from: UnitId, outlet: usize, to: UnitId) -> StreamId {
    project
        .flowsheet
        .connect(PortRef::new(from, outlet), PortRef::new(to, 0))
        .unwrap()
}

fn to_product(project: &mut Project, from: UnitId, outlet: usize) -> StreamId {
    let product = project.flowsheet.add_unit(UnitKind::Product);
    connect(project, from, outlet, product)
}

fn set(
    project: &mut Project,
    owner: UnitId,
    source: SetSource,
    unit: UnitId,
    field: SetTargetField,
) {
    assert!(project.flowsheet.set_spec(
        owner,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
            source: Some(source),
            target: Some(SetTarget { unit, field }),
        })),
    ));
}

fn temperature(stream: StreamId) -> SetSource {
    SetSource::MaterialStream {
        stream,
        property: SetStreamProperty::Temperature,
    }
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

#[test]
fn linked_feeds_follow_dependency_order_and_make_results_stale() {
    let mut p = project();
    let last = feed(&mut p, None, 3.0);
    let last_stream = to_product(&mut p, last, 0);
    let second_link = p.flowsheet.add_unit(UnitKind::Set);
    let middle = feed(&mut p, None, 2.0);
    let middle_stream = to_product(&mut p, middle, 0);
    let first_link = p.flowsheet.add_unit(UnitKind::Set);
    let first = feed(&mut p, Some(344.0), 1.0);
    let first_stream = to_product(&mut p, first, 0);
    let spare = feed(&mut p, Some(300.0), 1.0);
    let spare_stream = to_product(&mut p, spare, 0);
    set(
        &mut p,
        first_link,
        temperature(first_stream),
        middle,
        SetTargetField::Temperature,
    );
    set(
        &mut p,
        second_link,
        temperature(middle_stream),
        last,
        SetTargetField::Temperature,
    );

    let order = p.flowsheet.calculation_order().unwrap();
    let position = |id| order.iter().position(|&item| item == id).unwrap();
    for pair in [first, first_link, middle, second_link, last].windows(2) {
        assert!(position(pair[0]) < position(pair[1]));
    }
    assert_eq!(p.flowsheet.unit_status(last), Some(UnitStatus::Ready));
    p.results = Some(solve(&p).unwrap());
    let mut loaded = Project::from_json(&p.to_json().unwrap()).unwrap();
    assert!(p.flowsheet.same_calculation_inputs(&loaded.flowsheet));
    assert_eq!(p.results, loaded.results);
    assert_eq!(
        loaded.flowsheet.unit(last).unwrap().spec,
        feed_spec(None, 3.0)
    );
    let result = loaded.results.as_ref().unwrap();
    for (id, flow) in [
        (first_stream, 1.0),
        (middle_stream, 2.0),
        (last_stream, 3.0),
    ] {
        assert_eq!(
            result.streams[&id].state.as_ref().unwrap().temperature_k,
            344.0
        );
        assert_eq!(result.streams[&id].molar_flow_mol_s, flow);
    }
    assert_eq!(result.units[&first_link].duty_w, 0.0);
    assert_eq!(
        result.units[&first_link].max_scaled_component_residual,
        Some(0.0)
    );
    assert_eq!(result.units[&first_link].scaled_energy_residual, Some(0.0));

    assert!(
        loaded
            .flowsheet
            .set_spec(first, feed_spec(Some(360.0), 1.0))
    );
    let fp = loaded.fingerprints();
    assert_eq!(
        result.stream_currency(&loaded.flowsheet, last_stream, &fp),
        Currency::Stale
    );
    assert_eq!(
        result.stream_currency(&loaded.flowsheet, spare_stream, &fp),
        Currency::Current
    );
    assert_eq!(
        solve(&loaded).unwrap().streams[&last_stream]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        360.0
    );
}

fn heaters(source_kind: UnitKind) -> (Project, UnitId, UnitId, UnitId, StreamId) {
    let mut p = project();
    let set_link = p.flowsheet.add_unit(UnitKind::Set);
    let target = p.flowsheet.add_unit(UnitKind::Heater);
    let source = p.flowsheet.add_unit(source_kind);
    let fixed = if source_kind == UnitKind::Heater {
        500.0
    } else {
        -500.0
    };
    for (id, duty) in [(source, Some(fixed)), (target, None)] {
        p.flowsheet.set_spec(
            id,
            UnitSpec::HeatExchange {
                thermal: ThermalSpec::Duty(duty),
                pressure_drop_pa: 0.0,
            },
        );
        let f = feed(&mut p, Some(320.0), 2.0);
        connect(&mut p, f, 0, id);
    }
    let out = to_product(&mut p, target, 1);
    to_product(&mut p, source, 1);
    set(
        &mut p,
        set_link,
        SetSource::UnitDuty(source),
        target,
        SetTargetField::Duty,
    );
    (p, set_link, source, target, out)
}

#[test]
fn copies_duty_and_runs_the_target_energy_balance() {
    let (p, _, source, target, out) = heaters(UnitKind::Heater);
    let loaded = Project::from_json(&p.to_json().unwrap()).unwrap();
    let result = solve(&loaded).unwrap();
    assert_eq!(result.units[&source].duty_w, 500.0);
    assert_eq!(result.units[&target].duty_w, 500.0);
    assert_eq!(
        result.units[&target].max_scaled_component_residual,
        Some(0.0)
    );
    assert!(result.units[&target].scaled_energy_residual.unwrap().abs() < 1e-8);
    assert_eq!(result.streams[&out].molar_flow_mol_s, 2.0);
}

#[test]
fn rejects_a_linked_duty_that_contradicts_the_target_kind() {
    let (p, link, _, _, _) = heaters(UnitKind::Cooler);
    let error = solve(&p).unwrap_err();
    assert_eq!(error.unit, Some(link));
    assert!(error.message.contains("linked duty"), "{}", error.message);
}

#[test]
fn rejects_incompatible_fixed_duplicate_and_inactive_targets() {
    let mut p = project();
    let source_feed = feed(&mut p, Some(344.0), 1.0);
    let source = to_product(&mut p, source_feed, 0);
    let target = feed(&mut p, None, 2.0);
    to_product(&mut p, target, 0);
    let writer = p.flowsheet.add_unit(UnitKind::Set);
    let invalid = |project: &Project, owner, text: &str| {
        assert!(project.flowsheet.diagnostics().iter().any(|d| {
            d.kind == DiagnosticKind::InvalidSetLink(owner) && d.message.contains(text)
        }));
        assert!(solve(project).unwrap_err().message.contains(text));
    };

    for (input, field, text) in [
        (None, SetTargetField::OutletTemperature, "unavailable"),
        (Some(330.0), SetTargetField::Temperature, "fixed"),
    ] {
        p.flowsheet.set_spec(target, feed_spec(input, 2.0));
        set(&mut p, writer, temperature(source), target, field);
        invalid(&p, writer, text);
    }
    p.flowsheet.set_spec(target, feed_spec(None, 2.0));
    set(
        &mut p,
        writer,
        SetSource::MaterialStream {
            stream: source,
            property: SetStreamProperty::Pressure,
        },
        target,
        SetTargetField::Temperature,
    );
    invalid(&p, writer, "incompatible");

    set(
        &mut p,
        writer,
        temperature(source),
        target,
        SetTargetField::Temperature,
    );
    let duplicate = p.flowsheet.add_unit(UnitKind::Set);
    set(
        &mut p,
        duplicate,
        temperature(source),
        target,
        SetTargetField::Temperature,
    );
    invalid(&p, duplicate, "already has a Set writer");
}

#[test]
fn rejects_pure_and_material_link_cycles_even_with_explicit_tears() {
    let mut p = project();
    let a = feed(&mut p, None, 2.0);
    let a_stream = to_product(&mut p, a, 0);
    let b = feed(&mut p, None, 3.0);
    let b_stream = to_product(&mut p, b, 0);
    let to_a = p.flowsheet.add_unit(UnitKind::Set);
    let to_b = p.flowsheet.add_unit(UnitKind::Set);
    set(
        &mut p,
        to_a,
        temperature(b_stream),
        a,
        SetTargetField::Temperature,
    );
    set(
        &mut p,
        to_b,
        temperature(a_stream),
        b,
        SetTargetField::Temperature,
    );
    assert!(p.flowsheet.diagnostics().iter().any(|d| {
        matches!(&d.kind, DiagnosticKind::SetCycle(set) if set.len() == 4 && set.contains(&to_a) && set.contains(&to_b))
    }));
    assert!(
        solve(&p)
            .unwrap_err()
            .message
            .contains("Set dependency cycle")
    );

    p.flowsheet.remove_unit(to_b);
    p.flowsheet.set_spec(b, feed_spec(Some(300.0), 3.0));
    let old_product = p.flowsheet.stream(a_stream).unwrap().to.unit;
    p.flowsheet.remove_unit(old_product);
    let heater = p.flowsheet.add_unit(UnitKind::Heater);
    p.flowsheet.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(500.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let upstream = connect(&mut p, a, 0, heater);
    let downstream = to_product(&mut p, heater, 1);
    set(
        &mut p,
        to_a,
        temperature(downstream),
        a,
        SetTargetField::Temperature,
    );

    let pkg = p.package.prepare().unwrap();
    let feeds = p.feed_compositions().unwrap();
    let error = p
        .flowsheet
        .solve_recycles(
            pkg.package(),
            &feeds,
            &[(
                upstream,
                flowsheet_core::MaterialStream {
                    particles: Vec::new(),
                    molar_flow_mol_s: 0.0,
                    state: None,
                },
            )]
            .into(),
            RecycleOptions::default(),
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, DiagnosticKind::SetCycle(_)))
    );
}

#[test]
fn acyclic_set_link_can_supply_an_independent_material_recycle() {
    let mut p = flowsheet_project::recycle_demonstration(CubicVariantChoice::PengRobinson);
    let heater = p
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Heater)
        .unwrap()
        .id;
    let output = p
        .flowsheet
        .streams()
        .find(|s| s.name == "heated")
        .unwrap()
        .id;
    let composition = p.feeds.values().next().unwrap().clone();
    let reference = feed(&mut p, Some(350.0), 1.0);
    p.feeds.insert(reference, composition);
    let source = to_product(&mut p, reference, 0);
    let writer = p.flowsheet.add_unit(UnitKind::Set);
    p.flowsheet.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(None),
            pressure_drop_pa: 0.0,
        },
    );
    set(
        &mut p,
        writer,
        temperature(source),
        heater,
        SetTargetField::OutletTemperature,
    );
    assert!(p.flowsheet.recycle_diagnostics().is_empty());
    let result = solve(&p).unwrap();
    assert!(result.recycle.is_some());
    assert_eq!(
        result.streams[&output]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        350.0
    );
}

#[test]
fn normal_project_solve_seeds_a_non_mixer_recycle_from_a_linked_feed() {
    let mut p = flowsheet_project::recycle_demonstration(CubicVariantChoice::PengRobinson);
    let fs = &mut p.flowsheet;
    let circulation = fs.streams().find(|s| s.name == "circulation").unwrap().id;
    let circulation = fs.disconnect(circulation).unwrap();
    assert_eq!(fs.unit(circulation.to.unit).unwrap().kind, UnitKind::Heater);
    let block = fs.add_unit(UnitKind::RecycleBlock);
    fs.connect(circulation.from, PortRef::new(block, 0))
        .unwrap();
    let tear = fs.connect(PortRef::new(block, 1), circulation.to).unwrap();
    let fresh = fs.units().find(|u| u.kind == UnitKind::Feed).unwrap().id;
    let fixed = solve(&p).unwrap();

    let reference = p.flowsheet.add_unit(UnitKind::Feed);
    let reference_spec = p.flowsheet.unit(fresh).unwrap().spec.clone();
    p.flowsheet.set_spec(reference, reference_spec);
    p.feeds.insert(reference, p.feeds[&fresh].clone());
    let source = to_product(&mut p, reference, 0);
    p.flowsheet.set_spec(
        fresh,
        UnitSpec::Feed {
            temperature_k: None,
            pressure_pa: None,
            molar_flow_mol_s: None,
        },
    );
    for (property, field) in [
        (SetStreamProperty::Temperature, SetTargetField::Temperature),
        (SetStreamProperty::Pressure, SetTargetField::Pressure),
        (SetStreamProperty::MolarFlow, SetTargetField::MolarFlow),
    ] {
        let writer = p.flowsheet.add_unit(UnitKind::Set);
        set(
            &mut p,
            writer,
            SetSource::MaterialStream {
                stream: source,
                property,
            },
            fresh,
            field,
        );
    }

    let p = Project::from_json(&p.to_json().unwrap()).unwrap();
    assert!(p.flowsheet.recycle_diagnostics().is_empty());
    assert_eq!(p.flowsheet.automatic_tears(), [tear].into());
    let linked = solve(&p).unwrap();
    assert_eq!(linked.recycle, fixed.recycle);
    let linked_stream = &linked.streams[&tear];
    let fixed_stream = &fixed.streams[&tear];
    assert_eq!(linked_stream.state, fixed_stream.state);
    assert_eq!(
        linked_stream.molar_flow_mol_s,
        fixed_stream.molar_flow_mol_s
    );
    assert_ne!(linked_stream.fingerprint, fixed_stream.fingerprint);
    assert_eq!(linked.recycle.unwrap().tears[0].0, tear.0);
}

#[test]
fn bulk_status_tracks_set_writers_across_reload_and_removal() {
    let mut p = project();
    let target = feed(&mut p, None, 2.0);
    to_product(&mut p, target, 0);
    let source = feed(&mut p, Some(330.0), 1.0);
    let stream = to_product(&mut p, source, 0);
    let writer = p.flowsheet.add_unit(UnitKind::Set);
    set(
        &mut p,
        writer,
        temperature(stream),
        target,
        SetTargetField::Temperature,
    );
    let mut p = Project::from_json(&p.to_json().unwrap()).unwrap();
    let status = |p: &Project, id| {
        p.flowsheet
            .unit_statuses()
            .find(|(unit, _)| unit.id == id)
            .unwrap()
            .1
    };
    assert_eq!(status(&p, target), UnitStatus::Ready);
    p.flowsheet.set_spec(target, feed_spec(Some(330.0), 2.0));
    assert_eq!(status(&p, writer), UnitStatus::Underspecified);
    p.flowsheet.set_spec(target, feed_spec(None, 2.0));
    p.flowsheet.remove_unit(writer).unwrap();
    assert_eq!(status(&p, target), UnitStatus::Underspecified);
    assert!(
        p.flowsheet
            .unit_statuses()
            .all(|(unit, status)| { Some(status) == p.flowsheet.unit_status(unit.id) })
    );
}

fn append_demo_with_heater_tear(
    project: &mut Project,
    demo: &Project,
) -> (UnitId, StreamId, StreamId) {
    let fs = &mut project.flowsheet;
    let mut units = BTreeMap::new();
    for unit in demo.flowsheet.units() {
        let id = fs.add_unit(unit.kind);
        fs.set_spec(id, unit.spec.clone());
        units.insert(unit.id, id);
    }
    let (&fresh, fractions) = demo.feeds.iter().next().unwrap();
    let fresh = units[&fresh];
    project.feeds.insert(fresh, fractions.clone());
    let mut streams = BTreeMap::new();
    for stream in demo.flowsheet.streams() {
        let from = PortRef::new(units[&stream.from.unit], stream.from.port);
        let to = PortRef::new(units[&stream.to.unit], stream.to.port);
        streams.insert(stream.name.as_str(), fs.connect(from, to).unwrap());
    }
    let circulation = fs.disconnect(streams["circulation"]).unwrap();
    let block = fs.add_unit(UnitKind::RecycleBlock);
    fs.connect(circulation.from, PortRef::new(block, 0))
        .unwrap();
    let tear = fs.connect(PortRef::new(block, 1), circulation.to).unwrap();
    (fresh, streams["heated"], tear)
}

#[test]
fn mixed_loop_set_links_use_mixer_and_newly_initialized_tear_guesses() {
    let demo = flowsheet_project::recycle_demonstration(CubicVariantChoice::PengRobinson);
    let mut project = demo.clone();
    let stream = |name: &str| {
        demo.flowsheet
            .streams()
            .find(|s| s.name == name)
            .unwrap()
            .id
    };
    let mixer_tear = stream("recycle");
    let mixer_heated = stream("heated");
    // Add the dependent loop before the loops that supply its linked inputs.
    let (last_feed, _, last_tear) = append_demo_with_heater_tear(&mut project, &demo);
    let (middle_feed, middle_heated, middle_tear) =
        append_demo_with_heater_tear(&mut project, &demo);
    let (_, fixed_heated, fixed_tear) = append_demo_with_heater_tear(&mut project, &demo);
    for (feed, source, pressure) in [
        (middle_feed, mixer_heated, Some(5e6)),
        (last_feed, middle_heated, None),
    ] {
        project.flowsheet.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: None,
                pressure_pa: pressure,
                molar_flow_mol_s: Some(100.0),
            },
        );
        let writer = project.flowsheet.add_unit(UnitKind::Set);
        set(
            &mut project,
            writer,
            temperature(source),
            feed,
            SetTargetField::Temperature,
        );
    }
    let writer = project.flowsheet.add_unit(UnitKind::Set);
    set(
        &mut project,
        writer,
        SetSource::MaterialStream {
            stream: fixed_heated,
            property: SetStreamProperty::Pressure,
        },
        last_feed,
        SetTargetField::Pressure,
    );

    let project = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(project.flowsheet.recycle_diagnostics().is_empty());
    let tears = [mixer_tear, last_tear, middle_tear, fixed_tear];
    assert_eq!(project.flowsheet.automatic_tears(), tears.into());
    let result = solve(&project).unwrap();
    let closure = result.recycle.unwrap();
    assert_eq!(
        closure
            .tears
            .iter()
            .map(|(id, _)| StreamId(*id))
            .collect::<Vec<_>>(),
        tears
    );
    assert!(closure.max_scaled_residual <= 1e-10);
    assert!((result.streams[&mixer_tear].molar_flow_mol_s - 100.0).abs() < 1e-7);
    for tear in [middle_tear, last_tear] {
        let stream = &result.streams[&tear];
        assert!((stream.molar_flow_mol_s - 200.0).abs() < 1e-7);
        let state = stream.state.as_ref().unwrap();
        assert!((state.temperature_k - 350.0).abs() < 1e-7);
        assert_eq!(state.pressure_pa, 5e6);
    }
}

#[test]
fn absent_stream_state_allows_linking_zero_flow_only() {
    let mut p = project();
    let source_feed = feed(&mut p, Some(344.0), 1.0);
    let multiplier = p.flowsheet.add_unit(UnitKind::Multiplier);
    p.flowsheet.set_spec(
        multiplier,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(0.0),
        })),
    );
    connect(&mut p, source_feed, 0, multiplier);
    let zero_stream = to_product(&mut p, multiplier, 1);
    let target = feed(&mut p, None, 2.0);
    let output = to_product(&mut p, target, 0);
    let writer = p.flowsheet.add_unit(UnitKind::Set);
    set(
        &mut p,
        writer,
        temperature(zero_stream),
        target,
        SetTargetField::Temperature,
    );
    let error = solve(&p).unwrap_err();
    assert_eq!(error.unit, Some(writer));
    assert!(error.message.contains("no thermodynamic state"));

    p.flowsheet.set_spec(
        target,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: None,
        },
    );
    set(
        &mut p,
        writer,
        SetSource::MaterialStream {
            stream: zero_stream,
            property: SetStreamProperty::MolarFlow,
        },
        target,
        SetTargetField::MolarFlow,
    );
    assert_eq!(solve(&p).unwrap().streams[&output].molar_flow_mol_s, 0.0);
}

#[test]
fn upgrades_empty_set_records_and_keeps_deleted_references_dangling() {
    let mut p = project();
    let writer = p.flowsheet.add_unit(UnitKind::Set);
    let f = feed(&mut p, Some(344.0), 1.0);
    let source = to_product(&mut p, f, 0);
    let target = feed(&mut p, None, 2.0);
    let json = p.to_json().unwrap();
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        file["units"][0]["spec"],
        serde_json::json!({"type": "simple_logical", "unit": {"kind": "set"}})
    );
    let old = Project::from_json(&json).unwrap();
    assert_eq!(
        SetSpec::of(&old.flowsheet.unit(writer).unwrap().spec),
        Some(&SetSpec::default())
    );

    set(
        &mut p,
        writer,
        temperature(source),
        target,
        SetTargetField::Temperature,
    );
    p.flowsheet.remove_unit(target);
    p.flowsheet.disconnect(source);
    let mut reloaded = Project::from_json(&p.to_json().unwrap()).unwrap();
    assert!(
        reloaded
            .flowsheet
            .diagnostics()
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidSetLink(writer))
    );
    let new_target = feed(&mut reloaded, None, 2.0);
    let new_stream = to_product(&mut reloaded, f, 0);
    assert!(new_target.0 > target.0);
    assert!(new_stream.0 > source.0);
}
