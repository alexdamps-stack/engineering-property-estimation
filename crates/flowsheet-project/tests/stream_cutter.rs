//! Solver and persistence checks for the PR/PR-BM package boundary (#175).

use std::ops::ControlFlow;
use std::sync::Arc;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
use flowsheet_core::{PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec};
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
fn rejects_mixed_inlets_packages_and_component_order() {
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
    let error = project
        .flowsheet
        .solve_with_stream_cutters(
            package.package(),
            reversed.build().unwrap().as_ref(),
            &feeds,
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert_eq!(error.unit, Some(cutter));
    assert!(error.message.contains("component identities and order"));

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
fn a_second_cutter_can_return_to_the_default_but_cycles_are_rejected() {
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
    fs.connect(PortRef::new(feed, 0), PortRef::new(mixer, 0))
        .unwrap();
    fs.connect(PortRef::new(returning, 1), PortRef::new(splitter, 0))
        .unwrap();
    fs.connect(PortRef::new(splitter, 1), PortRef::new(mixer, 1))
        .unwrap();
    fs.connect(PortRef::new(mixer, 2), PortRef::new(cutter, 0))
        .unwrap();
    fs.connect(PortRef::new(splitter, 2), PortRef::new(product, 0))
        .unwrap();
    let failure = solve_project(
        &project,
        &package,
        |_| panic!("rejected before calculation"),
        0,
    )
    .unwrap_err();
    assert_eq!(failure.unit, Some(cutter));
    assert!(failure.message.contains("require an acyclic flowsheet"));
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
