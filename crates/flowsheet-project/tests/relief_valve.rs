//! Prescribed ideal-gas relief through the flowsheet solver and v4 projects.

use std::ops::ControlFlow;

use flowsheet_core::units::HeatTransportSpec;
use flowsheet_core::units::heat_transport::ReliefValveSpec;
use flowsheet_core::{
    DiagnosticKind, PortRef, PressureSpec, SpecIssue, SpecProblem, StreamId, UnitId, UnitKind,
    UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Reference {
    inlet_pressure_pa: f64,
    inlet_temperature_k: f64,
    molar_flow_mol_s: f64,
    back_pressure_pa: f64,
    heat_capacity_ratio: f64,
    ideal_throat_area_m2: f64,
    critical_back_pressure_pa: f64,
}

fn reference() -> Reference {
    serde_json::from_str(include_str!(
        "../../../validation/relief-valve/ideal_choked_nitrogen.json"
    ))
    .unwrap()
}

fn line(
    kind: UnitKind,
    component: &str,
    temperature: f64,
    pressure: f64,
    flow: f64,
) -> (Project, UnitId, StreamId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec![component.into()],
        "single-component relief basis test",
    ));
    let fs = &mut project.flowsheet;
    let inlet = fs.add_unit(UnitKind::Feed);
    let unit = fs.add_unit(kind);
    let sink = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        inlet,
        UnitSpec::Feed {
            temperature_k: Some(temperature),
            pressure_pa: Some(pressure),
            molar_flow_mol_s: Some(flow),
        },
    );
    project.feeds.insert(inlet, vec![1.0]);
    fs.connect(PortRef::new(inlet, 0), PortRef::new(unit, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(unit, 1), PortRef::new(sink, 0))
        .unwrap();
    (project, unit, outlet)
}

fn set_sizing(project: &mut Project, unit: UnitId, back_pressure: f64, gamma: f64) {
    project.flowsheet.set_spec(
        unit,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::ChokedIdealGas {
                back_pressure_pa: Some(back_pressure),
                heat_capacity_ratio: Some(gamma),
            },
        )),
    );
}

fn set_subcritical(
    project: &mut Project,
    unit: UnitId,
    back_pressure_pa: Option<f64>,
    heat_capacity_ratio: Option<f64>,
) {
    project.flowsheet.set_spec(
        unit,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::SubcriticalIdealGas {
                back_pressure_pa,
                heat_capacity_ratio,
            },
        )),
    );
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    flowsheet_project::solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

#[test]
fn nitrogen_reference_preserves_the_prescribed_load_and_balances_after_reload() {
    let r = reference();
    let (mut project, unit, outlet) = line(
        UnitKind::ReliefValve,
        "nitrogen",
        r.inlet_temperature_k,
        r.inlet_pressure_pa,
        r.molar_flow_mol_s,
    );
    set_sizing(
        &mut project,
        unit,
        r.back_pressure_pa,
        r.heat_capacity_ratio,
    );
    let inputs = project.to_json().unwrap();
    let mut project = Project::from_json(&inputs).unwrap();
    assert_eq!(project.to_json().unwrap(), inputs);

    let result = solve(&project).unwrap();
    let unit_result = &result.units[&unit];
    let estimate = unit_result.relief_valve.unwrap();
    assert!(!estimate.subcritical);
    assert!((estimate.ideal_throat_area_m2 / r.ideal_throat_area_m2 - 1.0).abs() < 1e-10);
    assert!((estimate.critical_back_pressure_pa - r.critical_back_pressure_pa).abs() < 1e-8);
    assert_eq!(unit_result.duty_w, 0.0);
    assert!(unit_result.max_scaled_component_residual.unwrap() <= 1e-8);
    assert!(unit_result.scaled_energy_residual.unwrap().abs() <= 2e-9);
    let stream = &result.streams[&outlet];
    assert_eq!(stream.molar_flow_mol_s, r.molar_flow_mol_s);
    let state = stream.state.as_ref().unwrap();
    assert_eq!(state.pressure_pa, r.back_pressure_pa);
    assert_eq!(state.mole_fractions, [1.0]);
    project.results = Some(result);
    let saved = project.to_json().unwrap();
    assert!(!saved.contains("\"subcritical\""));
    let reloaded = Project::from_json(&saved).unwrap();
    assert_eq!(reloaded.to_json().unwrap(), saved);
    assert_eq!(
        reloaded.results.unwrap().units[&unit].relief_valve,
        Some(estimate)
    );

    // The choked area is independent of back pressure, including at the limit.
    set_sizing(
        &mut project,
        unit,
        estimate.critical_back_pressure_pa,
        r.heat_capacity_ratio,
    );
    assert_eq!(
        project
            .results
            .as_ref()
            .unwrap()
            .unit_currency(unit, &project.fingerprints()),
        Currency::Stale,
    );
    assert_eq!(
        solve(&project).unwrap().units[&unit].relief_valve,
        Some(estimate)
    );
    set_sizing(
        &mut project,
        unit,
        estimate.critical_back_pressure_pa + 1.0,
        r.heat_capacity_ratio,
    );
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(unit));
    assert_eq!(error.field, Some("absolute back pressure"));
    assert!(error.message.contains("subcritical relief flow"));
}

#[test]
fn subcritical_nitrogen_matches_the_independent_nozzle_reference() {
    let r: Reference = serde_json::from_str(include_str!(
        "../../../validation/relief-valve/ideal_subcritical_nitrogen.json"
    ))
    .unwrap();
    let (mut project, unit, outlet) = line(
        UnitKind::ReliefValve,
        "nitrogen",
        r.inlet_temperature_k,
        r.inlet_pressure_pa,
        r.molar_flow_mol_s,
    );
    set_subcritical(
        &mut project,
        unit,
        Some(r.back_pressure_pa),
        Some(r.heat_capacity_ratio),
    );
    let inputs = project.to_json().unwrap();
    assert!(inputs.contains("\"subcritical_ideal_gas\""));
    let mut project = Project::from_json(&inputs).unwrap();
    assert_eq!(project.to_json().unwrap(), inputs);

    let result = solve(&project).unwrap();
    let unit_result = &result.units[&unit];
    let estimate = unit_result.relief_valve.unwrap();
    assert!(estimate.subcritical);
    assert!((estimate.ideal_throat_area_m2 / r.ideal_throat_area_m2 - 1.0).abs() < 1e-10);
    assert!((estimate.critical_back_pressure_pa - r.critical_back_pressure_pa).abs() < 1e-8);
    assert_eq!(unit_result.duty_w, 0.0);
    assert!(unit_result.max_scaled_component_residual.unwrap() <= 1e-8);
    assert!(unit_result.scaled_energy_residual.unwrap().abs() <= 2e-9);
    let stream = &result.streams[&outlet];
    assert_eq!(stream.molar_flow_mol_s, r.molar_flow_mol_s);
    let state = stream.state.as_ref().unwrap();
    assert_eq!(state.pressure_pa, r.back_pressure_pa);
    assert_eq!(state.mole_fractions, [1.0]);

    project.results = Some(result);
    let saved = project.to_json().unwrap();
    let reloaded = Project::from_json(&saved).unwrap();
    assert_eq!(reloaded.to_json().unwrap(), saved);
    assert_eq!(
        reloaded.results.unwrap().units[&unit].relief_valve,
        Some(estimate)
    );

    // At 1 Pa above the sonic limit the area approaches the independent
    // choked reference. Exactly at the limit the choked basis owns the case.
    set_subcritical(
        &mut project,
        unit,
        Some(r.critical_back_pressure_pa + 1.0),
        Some(r.heat_capacity_ratio),
    );
    let near_sonic = solve(&project).unwrap().units[&unit].relief_valve.unwrap();
    let sonic_area = reference().ideal_throat_area_m2;
    assert!((near_sonic.ideal_throat_area_m2 / sonic_area - 1.0).abs() < 1e-10);

    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    for (back_pressure, message) in [
        (
            estimate.critical_back_pressure_pa - 1.0,
            "above the ideal choking limit",
        ),
        (
            estimate.critical_back_pressure_pa,
            "above the ideal choking limit",
        ),
        (r.inlet_pressure_pa, "below the absolute inlet pressure"),
        (
            r.inlet_pressure_pa + 1.0,
            "below the absolute inlet pressure",
        ),
    ] {
        set_subcritical(
            &mut project,
            unit,
            Some(back_pressure),
            Some(r.heat_capacity_ratio),
        );
        let error = project
            .flowsheet
            .solve_network_with_progress(package.package(), &feeds, |_| ControlFlow::Continue(()))
            .unwrap_err();
        assert_eq!(error.unit, Some(unit));
        assert!(error.diagnostics.iter().any(|diagnostic| {
            diagnostic.kind
                == DiagnosticKind::InvalidSpecification(
                    unit,
                    SpecIssue {
                        field: "absolute back pressure",
                        problem: SpecProblem::OutOfRange,
                    },
                )
        }));
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn subcritical_nozzle_rejects_an_exit_outside_the_package_temperature_domain() {
    let (mut project, unit, _) = line(UnitKind::ReliefValve, "nitrogen", 220.0, 300_000.0, 1.0);
    set_subcritical(&mut project, unit, Some(160_000.0), Some(1.4));
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(unit));
    assert!(
        error.message.contains("ideal throat TP flash"),
        "{}",
        error.message
    );
}

#[test]
fn invalid_subcritical_specs_keep_typed_preflight_diagnostics() {
    let (mut project, unit, _) = line(UnitKind::ReliefValve, "nitrogen", 300.0, 300_000.0, 1.0);
    let pressure = Some(235_000.0);
    let gamma = Some(1.4);
    for (back_pressure, heat_capacity_ratio, field, problem) in [
        (None, gamma, "absolute back pressure", SpecProblem::Missing),
        (
            Some(0.0),
            gamma,
            "absolute back pressure",
            SpecProblem::NotPositive,
        ),
        (
            Some(f64::INFINITY),
            gamma,
            "absolute back pressure",
            SpecProblem::NotFinite,
        ),
        (
            pressure,
            None,
            "ideal-gas heat capacity ratio",
            SpecProblem::Missing,
        ),
        (
            pressure,
            Some(1.0),
            "ideal-gas heat capacity ratio",
            SpecProblem::OutOfRange,
        ),
        (
            pressure,
            Some(1.7),
            "ideal-gas heat capacity ratio",
            SpecProblem::OutOfRange,
        ),
        (
            pressure,
            Some(f64::NAN),
            "ideal-gas heat capacity ratio",
            SpecProblem::NotFinite,
        ),
    ] {
        set_subcritical(&mut project, unit, back_pressure, heat_capacity_ratio);
        let issues = project.flowsheet.unit(unit).unwrap().issues();
        let [issue] = issues.as_slice() else {
            panic!("expected one specification issue, got {issues:?}");
        };
        assert_eq!(issue.problem, problem);
        assert!(issue.field.starts_with(field), "{}", issue.field);
        assert!(solve(&project).is_err());
        if problem == SpecProblem::NotFinite {
            assert!(project.to_json().is_err());
        }
    }
}

#[test]
fn unsupported_cases_have_no_sizing_result() {
    for (component, t, p, n, back, gamma, message) in [
        (
            "nitrogen",
            300.0,
            300_000.0,
            0.0,
            101_325.0,
            1.4,
            "positive prescribed inlet relief load",
        ),
        (
            "nitrogen",
            300.0,
            300_000.0,
            1.0,
            300_000.0,
            1.4,
            "below the absolute inlet pressure",
        ),
        (
            "nitrogen",
            220.0,
            300_000.0,
            1.0,
            101_325.0,
            1.4,
            "ideal throat TP flash",
        ),
        (
            "propane",
            250.0,
            300_000.0,
            1.0,
            101_325.0,
            1.4,
            "single-phase vapor",
        ),
        (
            "methane",
            300.0,
            3_000_000.0,
            1.0,
            101_325.0,
            1.4,
            "gas compressibility",
        ),
    ] {
        let (mut project, unit, _) = line(UnitKind::ReliefValve, component, t, p, n);
        set_sizing(&mut project, unit, back, gamma);
        let error = solve(&project).unwrap_err();
        assert_eq!(error.unit, Some(unit), "{}", error.message);
        assert!(error.message.contains(message), "{}", error.message);
    }

    let (mut project, unit, _) = line(UnitKind::ReliefValve, "nitrogen", 300.0, 300_000.0, 1.0);
    for (back, gamma, message) in [
        (0.0, 1.4, "absolute back pressure"),
        (101_325.0, 1.0, "heat capacity ratio"),
        (101_325.0, 1.7, "heat capacity ratio"),
    ] {
        set_sizing(&mut project, unit, back, gamma);
        assert!(solve(&project).unwrap_err().message.contains(message));
    }
    for (back, gamma) in [(101_325.0, f64::NAN), (f64::INFINITY, 1.4)] {
        set_sizing(&mut project, unit, back, gamma);
        assert!(project.to_json().is_err());
    }
}

#[test]
fn empty_v4_relief_record_remains_a_drawing_and_ordinary_valve_remains_a_throttle() {
    let (project, unit, _) = line(UnitKind::ReliefValve, "nitrogen", 300.0, 300_000.0, 1.0);
    let saved = project.to_json().unwrap();
    let document: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        document["units"][1]["spec"]["unit"],
        serde_json::json!({"kind": "relief_valve"})
    );
    let reloaded = Project::from_json(&saved).unwrap();
    assert_eq!(reloaded.to_json().unwrap(), saved);
    let error = solve(&reloaded).unwrap_err();
    assert_eq!(
        reloaded.flowsheet.unit(unit).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(ReliefValveSpec::DrawingOnly))
    );
    assert!(error.message.contains("relief sizing basis"));

    let (mut project, valve, outlet) = line(UnitKind::Valve, "nitrogen", 300.0, 300_000.0, 1.0);
    project.flowsheet.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(250_000.0)),
        },
    );
    let result = solve(&project).unwrap();
    assert!(result.units[&valve].relief_valve.is_none());
    assert_eq!(
        result.streams[&outlet].state.as_ref().unwrap().pressure_pa,
        250_000.0
    );
    project.flowsheet.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(300_001.0)),
        },
    );
    let failure = solve(&project).unwrap_err();
    assert_eq!(failure.unit, Some(valve));
    assert!(
        failure
            .message
            .contains("valve outlet pressure exceeds inlet pressure")
    );
}
