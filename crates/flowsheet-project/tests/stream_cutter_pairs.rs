//! Independent Clapeyron fixtures for additional boundary contracts (#754).

use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    ComponentSplitterSpec, CutterDestination, MultiplierSpec, StreamCutterSpec,
};
use flowsheet_core::{PortRef, UnitKind, UnitSpec};
use flowsheet_project::{
    BlockSolveSettings, LibraryPackage, PackageChoice, PackageId, PackageSelection, Project,
    StateResult, Subflowsheet, package_compatibility, solve_project,
};
use serde::Deserialize;

const DESTINATION: PackageId = PackageId(2);

#[derive(Deserialize)]
struct Fixture {
    schema: String,
    julia: String,
    clapeyron: String,
    cases: Vec<Case>,
    tolerances: Tolerances,
}

#[derive(Deserialize)]
struct Tolerances {
    temperature: [f64; 2],
    h: [f64; 2],
    fraction: [f64; 2],
    composition: [f64; 2],
}

#[derive(Deserialize)]
struct Case {
    id: String,
    source: PackageChoice,
    destination: PackageChoice,
    source_ids: Vec<String>,
    target_ids: Vec<String>,
    source_kij: Vec<Vec<f64>>,
    target_kij: Vec<Vec<f64>>,
    p: f64,
    z: Vec<f64>,
    inlet: State,
    outlet: State,
}

#[derive(Deserialize)]
struct State {
    #[serde(rename = "T")]
    temperature: f64,
    h: f64,
    phases: Vec<Phase>,
}

#[derive(Deserialize)]
struct Phase {
    phase: String,
    fraction: f64,
    composition: Vec<f64>,
    h: f64,
}

fn fixture() -> Fixture {
    let json = std::env::var("THERMO_CUTTER_PAIRS_REFERENCE")
        .ok()
        .map_or_else(
            || include_str!("../../../validation/fixtures/stream-cutter-pairs-v1.json").to_owned(),
            |path| std::fs::read_to_string(path).unwrap(),
        );
    let fixture: Fixture = serde_json::from_str(&json).unwrap();
    assert_eq!(fixture.schema, "stream-cutter-pairs-v1");
    assert_eq!(fixture.julia, "1.11.7");
    assert_eq!(fixture.clapeyron, "0.6.30");
    assert_eq!(fixture.cases.len(), 21);
    fixture
}

fn selection(model: PackageChoice, ids: &[String], kij: &[Vec<f64>]) -> PackageSelection {
    let mut selection =
        PackageSelection::default_for(model, ids.to_vec(), "Clapeyron boundary reference cases");
    if model.uses_kij() {
        selection.kij = kij.to_vec();
    }
    selection
}

fn compare(case: &str, actual: &StateResult, expected: &State, tolerance: &Tolerances) {
    let close = |actual: f64, expected: f64, [atol, rtol]: [f64; 2]| {
        assert!(
            (actual - expected).abs() <= atol + rtol * expected.abs(),
            "{case}: got {actual}, expected {expected} ± {atol} (absolute), {rtol} (relative)"
        );
    };
    close(
        actual.temperature_k,
        expected.temperature,
        tolerance.temperature,
    );
    close(actual.enthalpy_j_mol, expected.h, tolerance.h);
    let phases: Vec<_> = actual
        .phases
        .iter()
        .filter(|phase| phase.fraction > 0.0)
        .collect();
    assert_eq!(phases.len(), expected.phases.len(), "{case}");
    for phase in &expected.phases {
        let actual = phases
            .iter()
            .find(|candidate| candidate.label == phase.phase)
            .or_else(|| {
                (phases.len() == 1 && phase.phase == "vapor" && phases[0].label == "supercritical")
                    .then_some(&phases[0])
            })
            .unwrap_or_else(|| panic!("{case}: expected {} phase in {phases:?}", phase.phase));
        close(actual.fraction, phase.fraction, tolerance.fraction);
        close(actual.enthalpy_j_mol, phase.h, tolerance.h);
        assert_eq!(
            actual.mole_fractions.len(),
            phase.composition.len(),
            "{case}"
        );
        for (&actual, &expected) in actual.mole_fractions.iter().zip(&phase.composition) {
            close(actual, expected, tolerance.composition);
        }
    }
}

fn project(case: &Case) -> (Project, flowsheet_core::UnitId) {
    let mut project = Project::new(selection(case.source, &case.source_ids, &case.source_kij));
    project.package_library.insert(
        DESTINATION,
        LibraryPackage {
            name: Some("Receiver package".into()),
            selection: selection(case.destination, &case.target_ids, &case.target_kij),
        },
    );
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(case.inlet.temperature),
            pressure_pa: Some(case.p),
            molar_flow_mol_s: Some(10.0),
        },
    );
    project.feeds.insert(feed, case.z.clone());
    (project, feed)
}

fn receiver_scope(
    project: &mut Project,
    feed: flowsheet_core::UnitId,
    product: flowsheet_core::UnitId,
) -> (flowsheet_core::StreamId, flowsheet_core::UnitId) {
    let fs = &mut project.flowsheet;
    let multiplier = fs.add_unit(UnitKind::Multiplier);
    fs.set_spec(
        multiplier,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(1.0),
        })),
    );
    let boundary = fs
        .connect(PortRef::new(feed, 0), PortRef::new(multiplier, 0))
        .unwrap();
    fs.connect(PortRef::new(multiplier, 1), PortRef::new(product, 0))
        .unwrap();
    project.subflowsheets.push(Subflowsheet {
        units: vec![multiplier, product],
        minimized: false,
        tag: 1,
        name: None,
        parent: None,
        solve_as_block: None,
        package: Some(DESTINATION),
    });
    (boundary, multiplier)
}

#[test]
fn independent_cutter_and_scope_states() {
    let fixture = fixture();
    for case in fixture.cases {
        for explicit in [true, false] {
            let (mut project, feed) = project(&case);
            let fs = &mut project.flowsheet;
            let product = fs.add_unit(UnitKind::Product);
            let (boundary, inlet) = if explicit {
                let cutter = fs.add_unit(UnitKind::StreamCutter);
                fs.set_spec(
                    cutter,
                    UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
                        destination: Some(CutterDestination::Package(DESTINATION)),
                    })),
                );
                let inlet = fs
                    .connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
                    .unwrap();
                let boundary = fs
                    .connect(PortRef::new(cutter, 1), PortRef::new(product, 0))
                    .unwrap();
                (boundary, Some((inlet, cutter)))
            } else {
                (receiver_scope(&mut project, feed, product).0, None)
            };
            let prepared = project.package.prepare().unwrap();
            let result = solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0)
                .unwrap_or_else(|error| panic!("{} (explicit={explicit}): {error:?}", case.id));
            let output = &result.streams[&boundary];
            assert_eq!(output.package_id, Some(DESTINATION));
            assert_eq!(output.molar_flow_mol_s, 10.0);
            let state = output.state.as_ref().unwrap();
            assert_eq!(state.pressure_pa, case.p);
            for (id, x) in case.target_ids.iter().zip(&state.mole_fractions) {
                let source = case.source_ids.iter().position(|source| source == id);
                assert!((*x - source.map_or(0.0, |source| case.z[source])).abs() < 1e-14);
            }
            compare(&case.id, state, &case.outlet, &fixture.tolerances);
            if let Some((inlet, cutter)) = inlet {
                compare(
                    &case.id,
                    result.streams[&inlet].state.as_ref().unwrap(),
                    &case.inlet,
                    &fixture.tolerances,
                );
                assert_eq!(result.units[&cutter].duty_w, 0.0);
                assert!(result.units[&cutter].scaled_energy_residual.unwrap().abs() <= 2e-9);
            }
            project.results = Some(result);
            Project::from_json(&project.to_json().unwrap()).unwrap();
        }
    }
}

#[test]
fn missing_component_flow_and_destination_split_specs() {
    let case = fixture()
        .cases
        .into_iter()
        .find(|case| case.id == "zero-source-component")
        .unwrap();
    let (mut project, feed) = project(&case);
    let fs = &mut project.flowsheet;
    let cutter = fs.add_unit(UnitKind::StreamCutter);
    fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Package(DESTINATION)),
        })),
    );
    let splitter = fs.add_unit(UnitKind::ComponentSplitter);
    let split_spec = |third_component| {
        let mut overhead_recovery = case
            .target_ids
            .iter()
            .map(|id| (id.clone(), 0.5))
            .collect::<std::collections::BTreeMap<_, _>>();
        if third_component {
            overhead_recovery.insert("ethane".into(), 0.0);
        }
        UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(
            ComponentSplitterSpec { overhead_recovery },
        ))
    };
    fs.set_spec(splitter, split_spec(false));
    fs.connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
        .unwrap();
    fs.connect(PortRef::new(cutter, 1), PortRef::new(splitter, 0))
        .unwrap();
    for port in [1, 2] {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(splitter, port), PortRef::new(product, 0))
            .unwrap();
    }
    let prepared = project.package.prepare().unwrap();
    let solve =
        |project: &Project| solve_project(project, &prepared, |_| ControlFlow::Continue(()), 0);
    assert!(project.input_issues().is_empty());
    solve(&project).unwrap();
    project.flowsheet.set_spec(splitter, split_spec(true));
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(splitter));
    assert!(
        error
            .message
            .contains("ethane is outside the property package")
    );
    project.flowsheet.set_spec(splitter, split_spec(false));
    project.feeds.insert(feed, vec![0.01, 0.05, 0.94]);
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(cutter));
    assert!(
        error
            .message
            .contains("flowing component ethane is missing")
    );
}

#[test]
fn activity_boundary_requires_the_qualified_pair_and_pressure() {
    let case = fixture()
        .cases
        .into_iter()
        .find(|case| case.id == "PR-to-NRTL-IG-vapor")
        .unwrap();
    let (mut project, feed) = project(&case);
    let activity = &project.package_library[&DESTINATION].selection;
    let bm = project
        .package
        .with_model(PackageChoice::PengRobinsonBostonMathias, "");
    assert!(
        package_compatibility(&bm, activity)
            .unwrap_err()
            .contains("missing stream cutter compatibility contract")
    );
    let mut different_kij = project.package.clone();
    different_kij.kij[0][1] = 0.01;
    different_kij.kij[1][0] = 0.01;
    assert!(
        package_compatibility(&different_kij, activity)
            .unwrap_err()
            .contains("require zero PR binary interactions")
    );

    let product = project.flowsheet.add_unit(UnitKind::Product);
    let (_, receiver) = receiver_scope(&mut project, feed, product);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(case.inlet.temperature),
            pressure_pa: Some(110_000.0),
            molar_flow_mol_s: Some(10.0),
        },
    );
    let prepared = project.package.prepare().unwrap();
    let error = solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert_eq!(error.unit, Some(receiver));
    assert!(error.message.contains("requires 1 bar"));
}

#[test]
fn recycle_tear_and_cutter_close_on_the_receiving_rosters() {
    let case = fixture()
        .cases
        .into_iter()
        .find(|case| case.id == "zero-source-component")
        .unwrap();
    let (mut project, feed) = project(&case);
    let bm = PackageId(3);
    // The PR feed carries an inactive ethane slot. SRK omits it and reverses
    // the two active species. PR-BM adds it back in a different position.
    project.feeds.insert(feed, vec![0.0, 0.65, 0.35]);
    project
        .package_library
        .get_mut(&DESTINATION)
        .unwrap()
        .selection
        .components
        .reverse();
    let mut selection = project
        .package
        .with_model(PackageChoice::PengRobinsonBostonMathias, "");
    selection.components.swap(0, 1);
    project.package_library.insert(
        bm,
        LibraryPackage {
            name: None,
            selection,
        },
    );
    let fs = &mut project.flowsheet;
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(410.0),
            pressure_pa: Some(3e6),
            molar_flow_mol_s: Some(10.0),
        },
    );
    let mixer = fs.add_unit(UnitKind::Mixer);
    let recycle = fs.add_unit(UnitKind::RecycleBlock);
    let multiplier = fs.add_unit(UnitKind::Multiplier);
    fs.set_spec(
        multiplier,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(1.0),
        })),
    );
    let cutter = fs.add_unit(UnitKind::StreamCutter);
    fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Package(bm)),
        })),
    );
    let splitter = fs.add_unit(UnitKind::Splitter);
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    let product = fs.add_unit(UnitKind::Product);
    fs.connect(PortRef::new(feed, 0), PortRef::new(mixer, 0))
        .unwrap();
    fs.connect(PortRef::new(mixer, 2), PortRef::new(recycle, 0))
        .unwrap();
    let tear = fs
        .connect(PortRef::new(recycle, 1), PortRef::new(multiplier, 0))
        .unwrap();
    fs.connect(PortRef::new(multiplier, 1), PortRef::new(cutter, 0))
        .unwrap();
    let cutter_out = fs
        .connect(PortRef::new(cutter, 1), PortRef::new(splitter, 0))
        .unwrap();
    let returned = fs
        .connect(PortRef::new(splitter, 1), PortRef::new(mixer, 1))
        .unwrap();
    let exported = fs
        .connect(PortRef::new(splitter, 2), PortRef::new(product, 0))
        .unwrap();
    project.subflowsheets.push(Subflowsheet {
        units: vec![multiplier, cutter, splitter, product],
        minimized: false,
        tag: 1,
        name: None,
        parent: None,
        solve_as_block: None,
        package: Some(DESTINATION),
    });

    let prepared = project.package.prepare().unwrap();
    for mode in [None, Some(BlockSolveSettings::default())] {
        project.subflowsheets[0].solve_as_block = mode;
        let result = solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap();
        let recycle = result.recycle.as_ref().unwrap();
        assert_eq!(recycle.tears[0].0, tear.0);
        assert!(recycle.max_scaled_residual <= 1e-10);
        let received = &result.streams[&tear];
        assert_eq!(received.upstream_package_id, Some(PackageId::DEFAULT));
        assert_eq!(received.package_id, Some(DESTINATION));
        let returned = &result.streams[&returned];
        assert_eq!(returned.upstream_package_id, Some(bm));
        assert_eq!(returned.package_id, None);
        let cut = &result.streams[&cutter_out];
        assert_eq!(cut.package_id, Some(bm));
        for (stream, expected) in [
            (received, &[0.35, 0.65][..]),
            (cut, &[0.65, 0.0, 0.35][..]),
            (returned, &[0.0, 0.65, 0.35][..]),
        ] {
            let state = stream.state.as_ref().unwrap();
            assert_eq!(state.mole_fractions.len(), expected.len());
            for (&actual, &expected) in state.mole_fractions.iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        assert!((returned.molar_flow_mol_s - 10.0 / 3.0).abs() < 1e-8);
        assert!((result.streams[&exported].molar_flow_mol_s - 10.0).abs() < 1e-8);
        let cutter = &result.units[&cutter];
        assert_eq!(cutter.duty_w, 0.0);
        assert!(cutter.max_scaled_component_residual.unwrap() <= 1e-8);
        assert!(cutter.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }
}
