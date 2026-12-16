//! Solver and persistence checks for the PR/PR-BM package boundary (#175).

use std::ops::ControlFlow;
use std::sync::Arc;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
use flowsheet_core::{PortRef, RecycleSolver, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{Currency, PackageChoice, PackageSelection, Project, solve_project};
use property_packages::{CubicPackage, EquilibriumState, FlowsheetPackage};
use serde::Deserialize;
use thermo_models::CubicVariant;
use thermo_types::{CalculationError, CaloricReference};

#[derive(Deserialize)]
struct Reference {
    cases: Vec<ReferenceCase>,
    tolerances: Tolerances,
}

#[derive(Deserialize)]
struct Tolerances {
    #[serde(rename = "temperature_K")]
    temperature_k: f64,
    #[serde(rename = "enthalpy_J_per_mol")]
    enthalpy_j_mol: f64,
    vapor_fraction: f64,
}

#[derive(Deserialize)]
struct ReferenceCase {
    id: String,
    components: Vec<String>,
    kij: Vec<Vec<f64>>,
    composition: Vec<f64>,
    source: PackageChoice,
    destination: PackageChoice,
    #[serde(rename = "inlet_T")]
    inlet_t: f64,
    p: f64,
    molar_enthalpy: f64,
    #[serde(rename = "outlet_T")]
    outlet_t: f64,
    outlet_phase_count: usize,
    outlet_vapor_fraction: Option<f64>,
    #[serde(rename = "downstream_T")]
    downstream_t: f64,
    downstream_h: f64,
}

fn references() -> Reference {
    serde_json::from_str(include_str!(
        "../../../validation/fixtures/stream-cutter-v1.json"
    ))
    .unwrap()
}

fn spec(destination: CutterDestination) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
        destination: Some(destination),
    }))
}

struct Network {
    project: Project,
    feed: UnitId,
    cutter: UnitId,
    heater: UnitId,
    product: UnitId,
    inlet: StreamId,
    outlet: StreamId,
    downstream: StreamId,
}

fn network(case: &ReferenceCase) -> Network {
    let mut selection = PackageSelection::zero_interactions(
        case.source,
        case.components.clone(),
        "explicit synthetic kij for the Clapeyron stream cutter cases",
    );
    selection.kij.clone_from(&case.kij);
    let mut project = Project::new(selection);
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let cutter = fs.add_unit(UnitKind::StreamCutter);
    let heater = fs.add_unit(UnitKind::Heater);
    let product = fs.add_unit(UnitKind::Product);
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(case.inlet_t),
            pressure_pa: Some(case.p),
            molar_flow_mol_s: Some(10.0),
        }
    ));
    assert!(fs.set_spec(cutter, spec(CutterDestination::Alternate)));
    assert!(fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(case.downstream_t)),
            pressure_drop_pa: 0.0,
        }
    ));
    project.feeds.insert(feed, case.composition.clone());
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(cutter, 1), PortRef::new(heater, 0))
        .unwrap();
    let downstream = fs
        .connect(PortRef::new(heater, 1), PortRef::new(product, 0))
        .unwrap();
    Network {
        project,
        feed,
        cutter,
        heater,
        product,
        inlet,
        outlet,
        downstream,
    }
}

#[test]
fn independent_states_and_package_assignment_round_trip() {
    let reference = references();
    let tol = reference.tolerances;
    for case in reference.cases {
        let Network {
            project,
            cutter,
            heater,
            inlet,
            outlet,
            downstream,
            ..
        } = network(&case);
        let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
        let package = loaded.package.prepare().unwrap();
        let result = solve_project(&loaded, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        let input = &result.streams[&inlet];
        let output = &result.streams[&outlet];
        let state = output.state.as_ref().unwrap();
        let input_state = input.state.as_ref().unwrap();
        let close = |actual: f64, expected: f64, tolerance: f64| {
            assert!(
                (actual - expected).abs() <= tolerance,
                "{}: {actual} vs {expected} (tol {tolerance})",
                case.id
            );
        };
        close(
            input_state.enthalpy_j_mol,
            case.molar_enthalpy,
            tol.enthalpy_j_mol,
        );
        close(
            state.enthalpy_j_mol,
            case.molar_enthalpy,
            tol.enthalpy_j_mol,
        );
        close(state.temperature_k, case.outlet_t, tol.temperature_k);
        assert_eq!(state.pressure_pa, case.p);
        assert_eq!(state.mole_fractions, input_state.mole_fractions);
        assert_eq!(output.molar_flow_mol_s, input.molar_flow_mol_s);
        close(
            output.mass_flow_kg_s,
            input.mass_flow_kg_s,
            1e-8 * input.mass_flow_kg_s,
        );
        assert_eq!(state.phases.len(), case.outlet_phase_count);
        if let Some(beta) = case.outlet_vapor_fraction {
            close(state.vapor_fraction.unwrap(), beta, tol.vapor_fraction);
        }
        assert_eq!(result.units[&cutter].duty_w, 0.0);
        assert!(result.units[&cutter].scaled_energy_residual.unwrap().abs() <= 2e-9);
        let downstream_result = &result.streams[&downstream];
        close(
            downstream_result.state.as_ref().unwrap().enthalpy_j_mol,
            case.downstream_h,
            tol.enthalpy_j_mol,
        );
        let alternate = loaded
            .package
            .with_model(case.destination, "unused for PR / PR-BM")
            .provenance()
            .unwrap();
        assert_eq!(
            downstream_result.provenance.as_ref().unwrap().model,
            alternate.model
        );
        assert_eq!(
            result.units[&heater].provenance.as_ref().unwrap().model,
            alternate.model
        );
        assert_eq!(
            output.provenance.as_ref().unwrap().caloric_reference,
            result.provenance.caloric_reference
        );
        assert!(input.provenance.is_none());
        assert!(result.provenance.caloric_reference.is_some());

        loaded.results = Some(result);
        let text = loaded.to_json().unwrap();
        let mut reopened = Project::from_json(&text).unwrap();
        assert_eq!(reopened.to_json().unwrap(), text);
        let fps = reopened.fingerprints();
        let currency = |p: &Project, stream, fps| {
            p.results
                .as_ref()
                .unwrap()
                .stream_currency(&p.flowsheet, stream, fps)
        };
        assert_eq!(currency(&reopened, downstream, &fps), Currency::Current);
        assert!(
            reopened
                .flowsheet
                .set_spec(cutter, spec(CutterDestination::Project))
        );
        let fps = reopened.fingerprints();
        assert_eq!(currency(&reopened, inlet, &fps), Currency::Current);
        assert_eq!(currency(&reopened, downstream, &fps), Currency::Stale);
        let failure =
            solve_project(&reopened, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
        assert_eq!(failure.unit, Some(cutter));
        assert!(failure.message.contains("already used by the inlet"));
    }
}

#[test]
fn empty_streams_and_legacy_scaffold_records() {
    let case = &references().cases[0];
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        ..
    } = network(case);
    let fs = &mut project.flowsheet;
    assert!(fs.set_spec(cutter, UnitKind::StreamCutter.default_spec()));
    let json = project.to_json().unwrap();
    assert!(!json.contains("destination"));
    let mut loaded = Project::from_json(&json).unwrap();
    let package = loaded.package.prepare().unwrap();
    let failure = solve_project(&loaded, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert!(failure.message.contains("missing destination package"));

    let fs = &mut loaded.flowsheet;
    assert!(fs.set_spec(cutter, spec(CutterDestination::Alternate)));
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(case.inlet_t),
            pressure_pa: Some(case.p),
            molar_flow_mol_s: Some(0.0),
        }
    ));
    fs.remove_unit(heater).unwrap();
    let outlet = fs
        .connect(PortRef::new(cutter, 1), PortRef::new(product, 0))
        .unwrap();
    let result = solve_project(&loaded, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(result.streams[&outlet].provenance.is_some());
    assert_eq!(result.streams[&outlet].molar_flow_mol_s, 0.0);
    assert!(result.streams[&outlet].state.is_none());
}

#[test]
fn maps_component_order_and_rejects_mixed_inlet_packages() {
    let case = &references().cases[0];
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        outlet,
        ..
    } = network(case);
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let mut reversed = project
        .package
        .with_model(case.destination, "unused for PR / PR-BM");
    reversed.components.reverse();
    let calculation = project
        .flowsheet
        .solve_with_stream_cutters(
            package.package(),
            reversed.build().unwrap().as_ref(),
            &feeds,
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    let state = calculation.streams[&outlet].state.as_ref().unwrap();
    assert_eq!(
        state.mole_fractions,
        [case.composition[1], case.composition[0]]
    );

    let fs = &mut project.flowsheet;
    fs.disconnect(outlet).unwrap();
    let mixer = fs.add_unit(UnitKind::Mixer);
    let second = fs.add_unit(UnitKind::Feed);
    assert!(fs.set_spec(second, fs.unit(feed).unwrap().spec.clone()));
    project.feeds.insert(second, case.composition.clone());
    fs.connect(PortRef::new(cutter, 1), PortRef::new(mixer, 0))
        .unwrap();
    fs.connect(PortRef::new(second, 0), PortRef::new(mixer, 1))
        .unwrap();
    fs.connect(PortRef::new(mixer, 2), PortRef::new(heater, 0))
        .unwrap();
    let failure = solve_project(
        &project,
        &package,
        |_| panic!("rejected before calculation"),
        0,
    )
    .unwrap_err();
    assert_eq!(failure.unit, Some(mixer));
    assert!(
        failure
            .message
            .contains("material inlets use different packages")
    );

    project.package = project
        .package
        .with_model(PackageChoice::Gerg2008, "unused for GERG");
    let package = project.package.prepare().unwrap();
    let failure = solve_project(
        &project,
        &package,
        |_| panic!("rejected before calculation"),
        0,
    )
    .unwrap_err();
    assert_eq!(failure.unit, Some(cutter));
    assert!(
        failure
            .message
            .contains("stream cutters require PR or PR-BM")
    );
}

#[test]
fn two_cutters_can_switch_packages_around_a_recycle() {
    let case = &references().cases[0];
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        downstream,
        ..
    } = network(case);
    let fs = &mut project.flowsheet;
    fs.disconnect(downstream).unwrap();
    let returning = fs.add_unit(UnitKind::StreamCutter);
    assert!(fs.set_spec(returning, spec(CutterDestination::Project)));
    fs.connect(PortRef::new(heater, 1), PortRef::new(returning, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(returning, 1), PortRef::new(product, 0))
        .unwrap();
    let package = project.package.prepare().unwrap();
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(result.streams[&outlet].provenance.is_none());
    assert!(result.units[&heater].provenance.is_some());
    assert!(
        result.units[&returning]
            .scaled_energy_residual
            .unwrap()
            .abs()
            <= 2e-9
    );

    let fs = &mut project.flowsheet;
    let inlet = fs.stream_at(PortRef::new(cutter, 0)).unwrap().id;
    fs.disconnect(inlet).unwrap();
    fs.disconnect(outlet).unwrap();
    let mixer = fs.add_unit(UnitKind::Mixer);
    let splitter = fs.add_unit(UnitKind::Splitter);
    assert!(fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25)
        }
    ));
    fs.connect(PortRef::new(feed, 0), PortRef::new(mixer, 0))
        .unwrap();
    fs.connect(PortRef::new(returning, 1), PortRef::new(splitter, 0))
        .unwrap();
    let returned = fs
        .connect(PortRef::new(splitter, 1), PortRef::new(mixer, 1))
        .unwrap();
    fs.connect(PortRef::new(mixer, 2), PortRef::new(cutter, 0))
        .unwrap();
    let export = fs
        .connect(PortRef::new(splitter, 2), PortRef::new(product, 0))
        .unwrap();
    for method in RecycleSolver::ALL {
        project.recycle_solver = method;
        let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        let recycle = result.recycle.unwrap();
        assert_eq!(recycle.requested, Some(method));
        assert_eq!(recycle.tears[0].0, returned.0);
        assert!(recycle.max_scaled_residual <= 1e-10);
        assert!((result.streams[&export].molar_flow_mol_s - 10.0).abs() < 1e-8);
        assert!((result.streams[&returned].molar_flow_mol_s - 10.0 / 3.0).abs() < 1e-8);
        assert!(result.units[&heater].provenance.is_some());
        assert!(result.streams[&returned].provenance.is_none());
    }

    // Without the return cutter, the mixer would join fresh PR and recycled PR-BM.
    let fs = &mut project.flowsheet;
    fs.remove_unit(returning).unwrap();
    fs.connect(PortRef::new(heater, 1), PortRef::new(splitter, 0))
        .unwrap();
    let failure = solve_project(
        &project,
        &package,
        |_| panic!("rejected before calculation"),
        0,
    )
    .unwrap_err();
    assert_eq!(failure.unit, Some(mixer));
    assert!(
        failure
            .message
            .contains("material inlets use different packages")
    );
    assert!(
        failure
            .message
            .contains(CubicVariant::PengRobinsonBostonMathias.identifier())
    );
    assert!(
        failure
            .message
            .contains(case.source.descriptor().display_name)
    );
}

const SCOPE_PACKAGE: flowsheet_project::PackageId = flowsheet_project::PackageId(2);

fn set_scope_package(project: &mut Project, units: Vec<UnitId>) {
    use flowsheet_project::{LibraryPackage, Subflowsheet};

    let selection = project
        .package
        .prepare()
        .unwrap()
        .cutter_alternate()
        .unwrap()
        .selection()
        .clone();
    project.package_library.insert(
        SCOPE_PACKAGE,
        LibraryPackage {
            name: Some("Scope model".into()),
            selection,
        },
    );
    project.subflowsheets.push(Subflowsheet {
        units,
        minimized: false,
        tag: 1,
        name: Some("Cooling".into()),
        parent: None,
        solve_as_block: None,
        package: Some(SCOPE_PACKAGE),
    });
}

#[test]
fn an_inherited_scope_keeps_single_package_results_and_the_legacy_format() {
    let mut project = flowsheet_project::demonstration(PackageChoice::PengRobinson);
    let package = project.package.prepare().unwrap();
    let solve = |project: &Project| {
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let original = solve(&project);
    let units = project
        .flowsheet
        .units()
        .take(2)
        .map(|unit| unit.id)
        .collect();
    project.subflowsheets.push(flowsheet_project::Subflowsheet {
        units,
        minimized: false,
        tag: 1,
        name: None,
        parent: None,
        solve_as_block: None,
        package: None,
    });
    assert_eq!(solve(&project), original);
    assert!(project.to_json().unwrap().contains("\"format_version\": 6"));
    project.subflowsheets[0].package = Some(flowsheet_project::PackageId::DEFAULT);
    let json = project.to_json().unwrap();
    assert!(json.contains("\"format_version\": 7"));
    assert_eq!(
        Project::from_json(&json).unwrap().subflowsheets,
        project.subflowsheets
    );
}

#[test]
fn nested_scope_reflashes_identically_to_both_explicit_cutter_fixtures() {
    for case in references().cases {
        let Network {
            mut project,
            feed,
            cutter,
            heater,
            product,
            outlet,
            downstream,
            ..
        } = network(&case);
        let package = project.package.prepare().unwrap();
        let explicit = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        project.flowsheet.remove_unit(cutter).unwrap();
        let boundary = project
            .flowsheet
            .connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
            .unwrap();
        set_scope_package(&mut project, vec![]);
        project.subflowsheets.push(flowsheet_project::Subflowsheet {
            units: vec![heater, product],
            minimized: false,
            tag: 2,
            name: None,
            parent: Some(1),
            solve_as_block: None,
            package: None,
        });

        let implicit = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        assert_eq!(
            explicit.streams[&outlet].state, implicit.streams[&boundary].state,
            "{}",
            case.id
        );
        assert_eq!(
            explicit.streams[&downstream].state,
            implicit.streams[&downstream].state
        );
        assert_eq!(
            explicit.units[&heater].duty_w,
            implicit.units[&heater].duty_w
        );
        let stream = &implicit.streams[&boundary];
        assert_eq!(
            stream.upstream_package_id,
            Some(flowsheet_project::PackageId::DEFAULT)
        );
        assert_eq!(stream.package_id, Some(SCOPE_PACKAGE));
        assert_eq!(implicit.units[&heater].package_id, Some(SCOPE_PACKAGE));

        project.results = Some(implicit);
        let json = project.to_json().unwrap();
        assert!(json.contains("\"format_version\": 7"));
        let loaded = Project::from_json(&json).unwrap();
        assert_eq!(loaded.subflowsheets, project.subflowsheets);
        assert_eq!(loaded.results, project.results);
        let before = project.fingerprints_prepared(Some(&package));
        project.subflowsheets[0].package = None;
        let after = project.fingerprints_prepared(Some(&package));
        assert_ne!(before.units[&feed], after.units[&feed]);
        assert_ne!(before.units[&heater], after.units[&heater]);
    }
}

#[test]
fn cutter_destination_wins_inside_its_scope() {
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        inlet,
        outlet,
        ..
    } = network(&references().cases[0]);
    set_scope_package(&mut project, vec![feed, cutter, heater, product]);
    assert!(
        project
            .flowsheet
            .set_spec(cutter, spec(CutterDestination::Project))
    );
    let package = project.package.prepare().unwrap();
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert_eq!(result.units[&feed].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(result.streams[&inlet].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(result.streams[&outlet].package_id, None);
    assert_eq!(result.units[&heater].package_id, None);
}

#[test]
fn a_recycle_in_a_nondefault_scope_uses_its_package() {
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        downstream,
        ..
    } = network(&references().cases[0]);
    let fs = &mut project.flowsheet;
    fs.remove_unit(cutter).unwrap();
    fs.disconnect(downstream).unwrap();
    let mixer = fs.add_unit(UnitKind::Mixer);
    let splitter = fs.add_unit(UnitKind::Splitter);
    assert!(fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25)
        }
    ));
    let fresh = fs
        .connect(PortRef::new(feed, 0), PortRef::new(mixer, 0))
        .unwrap();
    fs.connect(PortRef::new(mixer, 2), PortRef::new(heater, 0))
        .unwrap();
    fs.connect(PortRef::new(heater, 1), PortRef::new(splitter, 0))
        .unwrap();
    let returned = fs
        .connect(PortRef::new(splitter, 1), PortRef::new(mixer, 1))
        .unwrap();
    let export = fs
        .connect(PortRef::new(splitter, 2), PortRef::new(product, 0))
        .unwrap();
    set_scope_package(&mut project, vec![mixer, splitter, heater]);
    let package = project.package.prepare().unwrap();
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(result.recycle.unwrap().max_scaled_residual <= 1e-8);
    assert_eq!(result.streams[&fresh].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(result.streams[&returned].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(
        result.streams[&export].upstream_package_id,
        Some(SCOPE_PACKAGE)
    );
    assert!((result.streams[&export].molar_flow_mol_s - 10.0).abs() < 1e-7);
    assert!((result.streams[&returned].molar_flow_mol_s - 10.0 / 3.0).abs() < 1e-7);

    let mut explicit = project.clone();
    explicit.subflowsheets.clear();
    explicit.flowsheet.disconnect(fresh).unwrap();
    let cutter = explicit.flowsheet.add_unit(UnitKind::StreamCutter);
    assert!(
        explicit
            .flowsheet
            .set_spec(cutter, spec(CutterDestination::Package(SCOPE_PACKAGE)))
    );
    explicit
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
        .unwrap();
    explicit
        .flowsheet
        .connect(PortRef::new(cutter, 1), PortRef::new(mixer, 0))
        .unwrap();
    let explicit = solve_project(&explicit, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert_eq!(
        explicit.streams[&returned].state,
        result.streams[&returned].state
    );

    project.subflowsheets[0].solve_as_block =
        Some(flowsheet_project::BlockSolveSettings::default());
    let json = project.to_json().unwrap();
    let mut project = Project::from_json(&json).unwrap();
    assert_eq!(project.subflowsheets[0].package, Some(SCOPE_PACKAGE));
    assert!(project.subflowsheets[0].solve_as_block.is_some());
    let block = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(
        block.block_recycles[&1]
            .tears
            .iter()
            .any(|&(id, _)| id == returned.0)
    );
    assert_eq!(block.streams[&returned].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(
        block.streams[&export].upstream_package_id,
        Some(SCOPE_PACKAGE)
    );
    assert!((block.streams[&export].molar_flow_mol_s - 10.0).abs() < 1e-7);

    project.subflowsheets[0].units.retain(|&id| id != splitter);
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(result.block_recycles[&1].tears.is_empty());
    assert_eq!(result.recycle.unwrap().tears[0].0, returned.0);
    assert_eq!(result.streams[&returned].package_id, Some(SCOPE_PACKAGE));
    assert_eq!(
        result.streams[&returned].upstream_package_id,
        Some(flowsheet_project::PackageId::DEFAULT)
    );
    assert!((result.streams[&returned].molar_flow_mol_s - 10.0 / 3.0).abs() < 1e-8);
}

#[test]
fn scope_boundary_tears_match_single_package_when_the_models_agree() {
    let mut case = references().cases.remove(0);
    // PR and PR-BM use the same alpha function below propane's critical T.
    case.components = vec!["propane".into()];
    case.composition = vec![1.0];
    case.kij = vec![vec![0.0]];
    case.inlet_t = 315.0;
    case.downstream_t = 340.0;
    case.p = 2e5;
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        downstream,
        ..
    } = network(&case);
    let fs = &mut project.flowsheet;
    fs.remove_unit(cutter).unwrap();
    fs.disconnect(downstream).unwrap();
    let mixer = fs.add_unit(UnitKind::Mixer);
    let recycle_block = fs.add_unit(UnitKind::RecycleBlock);
    let splitter = fs.add_unit(UnitKind::Splitter);
    assert!(fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25)
        }
    ));
    let connect = |fs: &mut flowsheet_core::Flowsheet, from, out, to, inlet| {
        fs.connect(PortRef::new(from, out), PortRef::new(to, inlet))
            .unwrap()
    };
    connect(fs, feed, 0, mixer, 0);
    connect(fs, mixer, 2, recycle_block, 0);
    // The logical recycle's outlet forces a tear into the alternate package.
    // Unlike a mixer tear, it starts with a flowing TP state from the feed.
    let entry = connect(fs, recycle_block, 1, heater, 0);
    let heated = connect(fs, heater, 1, splitter, 0);
    let returned = connect(fs, splitter, 1, mixer, 1);
    let export = connect(fs, splitter, 2, product, 0);
    let mut baseline = project.clone();
    set_scope_package(&mut project, vec![heater, splitter]);
    let package = project.package.prepare().unwrap();
    for method in RecycleSolver::ALL {
        baseline.recycle_solver = method;
        project.recycle_solver = method;
        let solve = |project: &Project| {
            solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
        };
        let expected = solve(&baseline);
        for block in [None, Some(flowsheet_project::BlockSolveSettings::default())] {
            project.subflowsheets[0].solve_as_block = block;
            let actual = solve(&project);
            let recycle = actual.recycle.as_ref().unwrap();
            assert_eq!(recycle.requested, Some(method));
            assert!(!recycle.before_acceleration);
            assert_eq!(recycle.tears[0].0, entry.0);
            assert!(recycle.max_scaled_residual <= 1e-10);
            if block.is_some() {
                assert!(actual.block_recycles[&1].tears.is_empty());
            }
            assert_eq!(actual.streams[&entry].package_id, Some(SCOPE_PACKAGE));
            assert_eq!(
                actual.streams[&entry].upstream_package_id,
                Some(flowsheet_project::PackageId::DEFAULT)
            );
            let outlet = &actual.streams[&returned];
            assert_eq!(outlet.package_id, None);
            assert_eq!(outlet.upstream_package_id, Some(SCOPE_PACKAGE));
            for id in [entry, heated, returned, export] {
                let expected = &expected.streams[&id];
                let actual = &actual.streams[&id];
                assert!((actual.molar_flow_mol_s - expected.molar_flow_mol_s).abs() < 1e-8);
                assert!((actual.mass_flow_kg_s - expected.mass_flow_kg_s).abs() < 1e-9);
                let expected = expected.state.as_ref().unwrap();
                let actual = actual.state.as_ref().unwrap();
                assert_eq!(actual.mole_fractions, expected.mole_fractions);
                assert_eq!(actual.pressure_pa, expected.pressure_pa);
                assert!((actual.temperature_k - expected.temperature_k).abs() < 2e-6);
                assert!((actual.enthalpy_j_mol - expected.enthalpy_j_mol).abs() < 2e-5);
            }
        }
    }

    let continue_from = |project: &Project, seed| {
        flowsheet_project::solve_project_with_recycle_seed(
            project,
            &package,
            seed,
            |_| ControlFlow::Continue(()),
            0,
        )
    };
    let (_, seed) = continue_from(&project, None).unwrap();
    let seed = seed.as_ref().expect("converged boundary tear seed");
    let (continued, _) = continue_from(&project, Some(seed)).unwrap();
    assert_eq!(continued.recycle.unwrap().iterations, 1);
    project
        .package_library
        .get_mut(&SCOPE_PACKAGE)
        .unwrap()
        .selection = baseline.package.clone();
    let failure = continue_from(&project, Some(seed)).unwrap_err();
    assert!(
        failure
            .message
            .contains("seed uses a different property package")
    );
}

#[test]
fn unsupported_implicit_pair_names_both_packages_and_the_scope() {
    let Network {
        mut project,
        feed,
        cutter,
        heater,
        product,
        ..
    } = network(&references().cases[0]);
    project.flowsheet.remove_unit(cutter).unwrap();
    project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
        .unwrap();
    set_scope_package(&mut project, vec![heater, product]);
    project
        .package_library
        .get_mut(&SCOPE_PACKAGE)
        .unwrap()
        .selection
        .variant = project.package.variant;
    let package = project.package.prepare().unwrap();
    let error = solve_project(&project, &package, |_| panic!("preflight only"), 0).unwrap_err();
    assert!(error.message.contains("SF-01"));
    assert!(error.message.contains("Scope model"));
    assert!(
        error
            .message
            .contains(project.package.variant.descriptor().display_name)
    );
    assert!(
        error
            .message
            .contains("missing stream cutter compatibility contract")
    );
}

#[derive(Debug)]
struct WrongCaloricBasis(Arc<()>);

impl FlowsheetPackage for WrongCaloricBasis {
    fn identity(&self) -> &Arc<()> {
        &self.0
    }
    fn component_ids(&self) -> Vec<&str> {
        vec!["methane", "propane"]
    }
    fn stream_cutter_basis(&self) -> Option<(CubicVariant, CaloricReference)> {
        Some((
            CubicVariant::PengRobinsonBostonMathias,
            CaloricReference {
                identifier: "test-incompatible-reference".into(),
                definition: "different caloric zero".into(),
            },
        ))
    }
    fn temperature_interval(&self) -> [f64; 2] {
        [200.0, 600.0]
    }
    fn validate_composition(&self, _: &[f64]) -> Result<(), CalculationError> {
        Ok(())
    }
    fn tp(&self, _: &[f64], _: f64, _: f64) -> Result<EquilibriumState, CalculationError> {
        panic!("must reject the package before any flash")
    }
    fn ph(&self, _: &[f64], _: f64, _: f64) -> Result<EquilibriumState, CalculationError> {
        panic!("must reject the package before any flash")
    }
    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        panic!("the cutter uses only the package interface")
    }
}

#[test]
fn incompatible_caloric_references_fail_before_any_flash() {
    let Network {
        project, cutter, ..
    } = network(&references().cases[0]);
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let failure = project
        .flowsheet
        .solve_with_stream_cutters(
            package.package(),
            &WrongCaloricBasis(Arc::new(())),
            &feeds,
            |_| panic!("rejected before calculation"),
        )
        .unwrap_err();
    assert_eq!(failure.unit, Some(cutter));
    assert!(failure.message.contains("incompatible caloric references"));
}
