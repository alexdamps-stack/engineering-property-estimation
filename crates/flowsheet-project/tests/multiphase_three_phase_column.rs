//! Three-phase distillation column (#188) through the project solve entry
//! point: independent reference, save/reload with results, legacy record.

use std::ops::ControlFlow;

use flowsheet_core::units::MultiphaseSpec;
use flowsheet_core::units::columns::ColumnInternals;
use flowsheet_core::units::multiphase::three_phase_column::sizing::{
    ThreePhaseColumnSizing, ThreePhaseColumnSizingBasis,
};
use flowsheet_core::units::multiphase::{DecanterReflux, PhaseReflux, ThreePhaseColumnSpec};
use flowsheet_core::{EnergySourceDuty, PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{PackageChoice, PackageSelection, Project, solve_project};
use property_packages::RootSelection;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("../../../validation/multiphase/three-phase-column-v1.json");

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

/// Project of the first reference case: light-liquid total reflux.
fn project(case: &Value, components: &Value) -> (Project, UnitId, [StreamId; 3], StreamId) {
    let ids = components
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut project = Project::new(PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        ids,
        "",
    ));
    assert_eq!(case["reflux"]["kind"], "light_total");
    let fs = &mut project.flowsheet;
    let unit = fs.add_unit(UnitKind::ThreePhaseColumn);
    fs.set_spec(
        unit,
        UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(ThreePhaseColumnSpec {
            internals: ColumnInternals::Trays(case["internal_stages"].as_u64().unwrap() as u16),
            feed_stage: case["feed_stage"].as_u64().unwrap() as u16,
            pressure_pa: case["pressure_Pa"].as_f64(),
            decanter_temperature_k: case["decanter_temperature_K"].as_f64(),
            reflux: DecanterReflux::Light(PhaseReflux::Total),
            bottoms_fraction: case["bottoms_fraction"].as_f64(),
            sizing: None,
        })),
    );
    let feed = &case["feed"];
    let source = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        source,
        UnitSpec::Feed {
            temperature_k: feed["temperature_K"].as_f64(),
            pressure_pa: feed["pressure_Pa"].as_f64(),
            molar_flow_mol_s: feed["molar_flow_mol_s"].as_f64(),
        },
    );
    project.feeds.insert(source, numbers(&feed["z"]));
    fs.connect(PortRef::new(source, 0), PortRef::new(unit, 0))
        .unwrap();
    let outlets = [1, 2, 3].map(|port| {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(unit, port), PortRef::new(product, 0))
            .unwrap()
    });
    let duty = fs.add_unit(UnitKind::EnergySource);
    fs.set_spec(
        duty,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        },
    );
    let reboiler = fs
        .connect(PortRef::new(duty, 0), PortRef::new(unit, 5))
        .unwrap();
    (project, unit, outlets, reboiler)
}

#[test]
fn three_phase_column_solves_saves_and_reloads() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let case = &fixture["cases"][0];
    let (mut project, unit, outlets, reboiler) = project(case, &fixture["components"]);
    let result = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    let saved_unit = &result.units[&unit];
    assert!(saved_unit.max_scaled_component_residual.unwrap() < 1e-8);
    assert!(saved_unit.scaled_energy_residual.unwrap().abs() < 2e-9);
    let profile = saved_unit.three_phase_column.as_ref().unwrap();
    assert!(profile.sizing.is_none());
    let tol = &fixture["tolerances"];
    let qr = case["reboiler_duty_W"].as_f64().unwrap();
    let [atol, rtol] = [
        tol["duty_W"][0].as_f64().unwrap(),
        tol["duty_W"][1].as_f64().unwrap(),
    ];
    assert!((profile.reboiler_duty_w - qr).abs() <= atol + rtol * qr);
    assert!((result.energy_streams[&reboiler].duty_w - qr).abs() <= atol + rtol * qr);
    for (stream, name) in outlets.iter().zip(["distillate", "decant", "bottoms"]) {
        let product = &case["products"][name];
        let s = &result.streams[stream];
        assert!((s.molar_flow_mol_s - product["molar_flow_mol_s"].as_f64().unwrap()).abs() <= 1e-8);
        for (a, b) in s
            .state
            .as_ref()
            .unwrap()
            .mole_fractions
            .iter()
            .zip(numbers(&product["x"]))
        {
            assert!(
                (a - b).abs() <= tol["composition"][0].as_f64().unwrap(),
                "{name}"
            );
        }
    }
    project.results = Some(result);
    let saved = project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert_eq!(
        reopened.results.as_ref().unwrap().units[&unit].three_phase_column,
        project.results.as_ref().unwrap().units[&unit].three_phase_column
    );
    assert_eq!(
        reopened.flowsheet.unit(unit).unwrap().spec,
        project.flowsheet.unit(unit).unwrap().spec
    );
}

#[test]
fn three_phase_stage_results_save_and_older_results_still_open() {
    // Most of both liquids refluxed: two liquids on the upper trays.
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let case = &fixture["cases"][0];
    let (mut project, unit, _, _) = project(case, &fixture["components"]);
    let UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(mut spec)) =
        project.flowsheet.unit(unit).unwrap().spec.clone()
    else {
        panic!("three-phase column spec");
    };
    spec.reflux = DecanterReflux::Fractions {
        light: Some(0.95),
        heavy: Some(0.9),
    };
    let basis = ThreePhaseColumnSizingBasis {
        vapor_velocity_limit_m_s: Some(1.5),
        velocity_fraction: Some(0.8),
        vapor_load_factor: Some(1.2),
    };
    spec.sizing = Some(basis);
    project.flowsheet.set_spec(
        unit,
        UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(spec.clone())),
    );
    let package = project.package.prepare().unwrap();
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0)
        .unwrap_or_else(|e| panic!("{}", e.message));
    let profile = result.units[&unit].three_phase_column.clone().unwrap();
    assert_eq!(profile.stage_phase_counts, [2, 3, 3, 3, 3, 3, 2, 2]);
    assert!(profile.stage_liquid_splits[1].is_some());
    assert!(profile.stage_liquid_splits[7].is_none());
    let Some(ThreePhaseColumnSizing::Screened(screen)) = &profile.sizing else {
        panic!(
            "FEL sizing should run on the solved column: {:?}",
            profile.sizing
        );
    };
    assert_eq!(screen.stage_loads.len(), 7);
    assert_eq!(screen.stage_loads.last().unwrap().stage, 8);
    let pressure = spec.pressure_pa.unwrap();
    for (j, load) in (1..profile.stage_temperatures_k.len()).zip(&screen.stage_loads) {
        assert_eq!(load.stage, j + 1);
        let temperature = profile.stage_temperatures_k[j];
        let expected_vapor =
            profile.vapor_flows_mol_s[j] * thermo_types::MOLAR_GAS_CONSTANT * temperature
                / pressure;
        assert!((load.vapor_m3_s - expected_vapor).abs() < 1e-12);
        if let Some(split) = &profile.stage_liquid_splits[j] {
            let liquid = |mol_s, composition: &[f64]| {
                mol_s
                    * package
                        .package()
                        .homogeneous(
                            composition,
                            temperature,
                            pressure,
                            RootSelection::SmallestVolume,
                        )
                        .unwrap()
                        .molar_volume
            };
            assert!(
                (load.liquid_m3_s - liquid(split.light_mol_s, &split.light_composition)).abs()
                    < 1e-12
            );
            assert!(
                (load.heavy_liquid_m3_s.unwrap()
                    - liquid(split.heavy_mol_s, &split.heavy_composition))
                .abs()
                    < 1e-12
            );
        } else {
            assert!(load.heavy_liquid_m3_s.is_none());
        }
    }
    let max_vapor = screen
        .stage_loads
        .iter()
        .map(|load| load.vapor_m3_s)
        .fold(0.0, f64::max);
    assert_eq!(
        screen.stage_loads[screen.controlling_stage - 2].vapor_m3_s,
        max_vapor
    );
    assert!(screen.decanter_light_m3_s > 0.0 && screen.decanter_heavy_m3_s > 0.0);
    assert!((screen.gross_shell_area_m2 - max_vapor).abs() < 1e-12);

    // An invalid screen basis still yields the same physical results.
    let mut invalid = project.clone();
    spec.sizing = Some(ThreePhaseColumnSizingBasis {
        velocity_fraction: Some(1.1),
        ..basis
    });
    invalid.flowsheet.set_spec(
        unit,
        UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(spec)),
    );
    let invalid_result =
        solve_project(&invalid, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    for (id, stream) in &invalid_result.streams {
        let mut original = result.streams[id].clone();
        original.fingerprint = stream.fingerprint;
        assert_eq!(*stream, original);
    }
    for (id, stream) in &invalid_result.energy_streams {
        assert_eq!(stream.duty_w, result.energy_streams[id].duty_w);
    }
    assert_ne!(
        invalid_result.units[&unit].fingerprint,
        result.units[&unit].fingerprint
    );
    assert_eq!(
        invalid_result.units[&unit].audit_residuals,
        result.units[&unit].audit_residuals
    );
    let mut invalid_profile = invalid_result.units[&unit]
        .three_phase_column
        .clone()
        .unwrap();
    assert!(matches!(invalid_profile.sizing.take(),
        Some(ThreePhaseColumnSizing::Unavailable { message }) if message.contains("Velocity fraction")
    ));
    let mut unchanged = profile.clone();
    unchanged.sizing = None;
    assert_eq!(invalid_profile, unchanged);

    project.results = Some(result);
    let saved = project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert_eq!(
        reopened.results.as_ref().unwrap().units[&unit].three_phase_column,
        Some(profile)
    );
    // Older projects have no sizing basis or sizing outcome.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    let units = old["results"]["units"].as_object_mut().unwrap();
    let column = units
        .values_mut()
        .find_map(|u| u.get_mut("three_phase_column").filter(|c| !c.is_null()))
        .unwrap()
        .as_object_mut()
        .unwrap();
    column.remove("stage_phase_counts");
    column.remove("stage_liquid_splits");
    column.remove("sizing");
    let record = old["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "three_phase_column")
        .unwrap();
    record["spec"]["unit"]
        .as_object_mut()
        .unwrap()
        .remove("sizing");
    let reopened = Project::from_json(&old.to_string()).unwrap();
    let profile = reopened.results.as_ref().unwrap().units[&unit]
        .three_phase_column
        .clone()
        .unwrap();
    assert!(profile.stage_phase_counts.is_empty() && profile.stage_liquid_splits.is_empty());
    assert!(profile.sizing.is_none());
    let UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(spec)) =
        &reopened.flowsheet.unit(unit).unwrap().spec
    else {
        panic!("three-phase column spec");
    };
    assert!(spec.sizing.is_none());
}

#[test]
fn drawn_only_three_phase_column_record_opens_with_its_connections() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let (project, unit, _, _) = project(&fixture["cases"][0], &fixture["components"]);
    let mut old: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    let record = old["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "three_phase_column")
        .unwrap();
    record["spec"]["unit"] = json!({"kind": "three_phase_column"});
    let reopened = Project::from_json(&old.to_string()).unwrap();
    let column = reopened.flowsheet.unit(unit).unwrap();
    assert_eq!(
        column.spec,
        UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseColumn(Default::default()))
    );
    for stream in project.flowsheet.streams() {
        assert_eq!(reopened.flowsheet.stream(stream.id).unwrap(), stream);
    }
    assert!(
        column
            .issues()
            .iter()
            .any(|issue| issue.field == "decanter temperature")
    );
}
