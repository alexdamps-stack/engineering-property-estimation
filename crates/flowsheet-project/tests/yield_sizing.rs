use std::ops::ControlFlow;

use flowsheet_core::units::reactors::yield_sizing::{
    YieldReactorSizing, YieldReactorSizingResult, YieldReactorVolumeBasis,
};
use flowsheet_core::{PortRef, SeparatorThermal, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, solve_project,
};
use thermo_types::MOLAR_GAS_CONSTANT;

fn pure_component_line(
    component: &str,
    inlet_k: f64,
    outlet_k: f64,
) -> (Project, UnitId, StreamId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec![component.into()],
        "Pure component for the yield reactor sizing test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(inlet_k),
            pressure_pa: Some(1.0e5),
            molar_flow_mol_s: Some(2.0),
        },
    );
    let reactor = fs.add_unit(UnitKind::YieldReactor);
    fs.set_spec(
        reactor,
        UnitSpec::YieldReactor {
            mass_yields: vec![(component.into(), 1.0)],
            inerts: vec![],
            thermal: SeparatorThermal::OutletTemperature(Some(outlet_k)),
            pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    let product = fs.add_unit(UnitKind::Product);
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(reactor, 0))
        .unwrap();
    fs.connect(PortRef::new(reactor, 1), PortRef::new(product, 0))
        .unwrap();
    project.feeds.insert(feed, vec![1.0]);
    (project, reactor, inlet)
}

fn size(project: &mut Project, reactor: UnitId, time: Option<f64>, fill: Option<f64>) {
    let mut spec = project.flowsheet.unit(reactor).unwrap().spec.clone();
    let UnitSpec::YieldReactor { sizing, .. } = &mut spec else {
        unreachable!();
    };
    *sizing = Some(YieldReactorSizing {
        residence_time_s: time,
        fill_fraction: fill,
    });
    assert!(project.flowsheet.set_spec(reactor, spec));
}

fn solve(project: &Project) -> ResultSet {
    let package = project.package.prepare().unwrap();
    solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.0).abs() < 1e-12,
        "{actual} != {expected}"
    );
}

#[test]
fn liquid_volume_uses_engineering_density_and_applies_fill_to_gross_volume() {
    let (mut project, reactor, inlet) = pure_component_line("water", 300.0, 320.0);
    size(&mut project, reactor, Some(90.0), Some(0.75));
    let results = solve(&project);
    let Some(YieldReactorSizingResult::Estimated(v)) =
        &results.units[&reactor].yield_reactor_sizing
    else {
        panic!("{:?}", results.units[&reactor].yield_reactor_sizing);
    };
    assert_eq!(v.basis, YieldReactorVolumeBasis::LiquidEngineeringDensity);
    let feed = &results.streams[&inlet];
    let density = feed.state.as_ref().unwrap().phases[0]
        .engineering_liquid_density
        .as_ref()
        .unwrap()
        .density_kg_m3
        .unwrap();
    let flow = feed.mass_flow_kg_s / density;
    close(v.inlet_volume_flow_m3_s, flow);
    close(v.working_volume_m3, flow * 90.0);
    close(v.gross_volume_m3.unwrap(), flow * 120.0);
    close(v.inlet_temperature_k, 300.0);
    close(v.inlet_pressure_pa, 1.0e5);

    project.results = Some(results);
    let reopened = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(reopened.fingerprints(), project.fingerprints());
    assert_eq!(reopened.results, project.results);
}

#[test]
fn vapor_working_volume_is_post_solve_and_legacy_results_remain_current() {
    let (mut project, reactor, inlet) = pure_component_line("water", 450.0, 500.0);
    let baseline = solve(&project);
    assert_eq!(baseline.units[&reactor].yield_reactor_sizing, None);
    project.results = Some(baseline.clone());
    let mut legacy: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    assert!(legacy["units"][1]["spec"].get("sizing").is_none());
    assert!(
        legacy["results"]["units"][reactor.0.to_string()]
            .get("yield_reactor_sizing")
            .is_none()
    );
    legacy["format_version"] = 4.into();
    legacy.as_object_mut().unwrap().remove("reaction_library");
    let reopened = Project::from_json(&legacy.to_string()).unwrap();
    assert_eq!(
        reopened
            .results
            .as_ref()
            .unwrap()
            .unit_currency(reactor, &reopened.fingerprints()),
        Currency::Current
    );
    assert_eq!(solve(&reopened), baseline);

    size(&mut project, reactor, Some(120.0), None);
    assert_eq!(
        baseline.unit_currency(reactor, &project.fingerprints()),
        Currency::Stale
    );
    let mut results = solve(&project);
    let result = results.units.get_mut(&reactor).unwrap();
    let Some(YieldReactorSizingResult::Estimated(v)) = result.yield_reactor_sizing.take() else {
        panic!("Expected a vapor estimate.");
    };
    assert_eq!(v.basis, YieldReactorVolumeBasis::VaporPackageVolume);
    let feed = &results.streams[&inlet];
    let state = feed.state.as_ref().unwrap();
    let flow = feed.molar_flow_mol_s
        * state.phases[0].compressibility
        * MOLAR_GAS_CONSTANT
        * state.temperature_k
        / state.pressure_pa;
    close(v.inlet_volume_flow_m3_s, flow);
    close(v.working_volume_m3, flow * 120.0);
    assert_eq!(v.gross_volume_m3, None);
    result.fingerprint = baseline.units[&reactor].fingerprint;
    assert_eq!(*result, baseline.units[&reactor]);
    for (id, mut stream) in results.streams {
        stream.fingerprint = baseline.streams[&id].fingerprint;
        assert_eq!(stream, baseline.streams[&id]);
    }
}

#[test]
fn unavailable_sizing_reports_bad_inputs_and_phase_change_without_failing_the_solve() {
    let (mut project, reactor, _) = pure_component_line("water", 450.0, 500.0);
    for (time, fill, reason) in [
        (None, None, "Enter an independent residence time"),
        (Some(0.0), None, "greater than zero"),
        (Some(-1.0), None, "greater than zero"),
        (Some(f64::INFINITY), None, "must be finite"),
        (Some(120.0), Some(0.0), "in (0, 1]"),
        (Some(120.0), Some(1.01), "in (0, 1]"),
        (
            Some(120.0),
            Some(0.75),
            "requires a liquid inlet and outlet",
        ),
    ] {
        size(&mut project, reactor, time, fill);
        assert_unavailable(&project, reactor, reason);
    }

    let (mut project, reactor, _) = pure_component_line("water", 300.0, 450.0);
    size(&mut project, reactor, Some(120.0), None);
    assert_unavailable(&project, reactor, "Different inlet and outlet phase labels");
}

#[test]
fn unavailable_liquid_volume_and_overflow_have_sizing_diagnostics() {
    let (mut project, reactor, _) = pure_component_line("1-butanol", 300.0, 320.0);
    size(&mut project, reactor, Some(120.0), Some(0.75));
    assert_unavailable(
        &project,
        reactor,
        "Inlet engineering liquid volume unavailable",
    );

    let (mut project, reactor, _) = pure_component_line("water", 300.0, 320.0);
    size(&mut project, reactor, Some(1.0e15), Some(f64::MIN_POSITIVE));
    assert_unavailable(&project, reactor, "positive finite numerical range");
}

fn assert_unavailable(project: &Project, reactor: UnitId, reason: &str) {
    let results = solve(project);
    let unit = &results.units[&reactor];
    assert!(unit.duty_w.is_finite());
    assert!(unit.reaction.is_some());
    let Some(YieldReactorSizingResult::Unavailable { diagnostic }) = &unit.yield_reactor_sizing
    else {
        panic!("{:?}", unit.yield_reactor_sizing);
    };
    assert!(diagnostic.contains(reason), "{diagnostic}");
}
