use std::ops::ControlFlow;

use flowsheet_core::{PortRef, StreamId, ThermalSpec, UnitKind, UnitSpec, UtilityService};
use flowsheet_project::{
    CubicVariantChoice, Currency, Project, ProjectError, UtilityAssignment, UtilityProfile,
    UtilityState, demonstration, require_utility_evaluator, solve_project,
};
use serde_json::{Value, json};
use thermo_types::CalculationError;

fn project_with_duty() -> (Project, StreamId) {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let fs = &mut project.flowsheet;
    let cooler = fs.units().find(|u| u.kind == UnitKind::Cooler).unwrap().id;
    let sink = fs.add_unit(UnitKind::EnergySink);
    let id = fs
        .connect(PortRef::new(cooler, 2), PortRef::new(sink, 0))
        .unwrap();
    assert!(fs.set_stream_utility(id, Some(UtilityService::Water)));
    let prepared = project.package.prepare().unwrap();
    project.results =
        Some(solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap());
    (project, id)
}

fn tp(temperature_k: f64, pressure_pa: f64) -> UtilityState {
    UtilityState::TemperaturePressure {
        temperature_k,
        pressure_pa,
    }
}

fn water(name: &str, project_default: bool) -> UtilityProfile {
    UtilityProfile {
        name: name.into(),
        service: UtilityService::Water,
        supply: tp(290.0, 250_000.0),
        return_state: tp(315.0, 180_000.0),
        glycol_mass_fraction: None,
        project_default,
    }
}

#[test]
fn older_project_with_a_planning_label_has_no_implicit_header() {
    let version_one = include_str!("../../../examples/recycle.flowsheet.json");
    let migrated = Project::from_json(version_one).unwrap();
    assert!(migrated.utilities.profiles().next().is_none());
    assert!(!migrated.to_json().unwrap().contains("\"utilities\""));

    let (project, id) = project_with_duty();
    let text = project.to_json().unwrap();
    assert!(!text.contains("\"utilities\""));
    let project = Project::from_json(&text).unwrap();
    assert_eq!(
        project.flowsheet.stream(id).unwrap().utility,
        Some(UtilityService::Water)
    );
    assert!(project.utilities.profiles().next().is_none());
    assert_eq!(
        project.utilities.effective_profile(&project.flowsheet, id),
        None
    );
    assert_eq!(project.to_json().unwrap(), text);
}

#[test]
fn all_services_round_trip_and_require_a_qualified_evaluator() {
    let (mut project, id) = project_with_duty();
    let dry_air = tp(297.15, 101_325.0);
    let humid_air = UtilityState::HumidAir {
        temperature_k: 299.0,
        pressure_pa: 101_325.0,
        humidity_ratio_kg_kg_dry_air: 0.01,
    };
    let condensate = UtilityState::SaturatedCondensate {
        pressure_pa: 110_000.0,
    };
    let cases = [
        (
            UtilityService::SteamLp,
            UtilityState::SaturatedSteam {
                pressure_pa: 300_000.0,
            },
            condensate,
            None,
        ),
        (
            UtilityService::SteamMp,
            UtilityState::WetSteam {
                pressure_pa: 800_000.0,
                quality_mass_fraction: 0.9,
            },
            condensate,
            None,
        ),
        (
            UtilityService::SteamHp,
            UtilityState::SuperheatedSteam {
                pressure_pa: 2_000_000.0,
                temperature_k: 520.0,
            },
            tp(345.0, 190_000.0),
            None,
        ),
        (
            UtilityService::Water,
            tp(290.0, 250_000.0),
            tp(315.0, 180_000.0),
            None,
        ),
        (
            UtilityService::EthyleneGlycol,
            tp(258.0, 250_000.0),
            tp(270.0, 180_000.0),
            Some(0.35),
        ),
        (
            UtilityService::PropyleneGlycol,
            tp(259.0, 200_000.0),
            tp(270.0, 150_000.0),
            Some(0.4),
        ),
        (UtilityService::DryAir, dry_air, tp(315.0, 101_000.0), None),
        (UtilityService::HumidAir, humid_air, humid_air, None),
    ];
    for (service, supply, return_state, glycol_mass_fraction) in cases {
        let profile = UtilityProfile {
            name: service.label().into(),
            service,
            supply,
            return_state,
            glycol_mass_fraction,
            project_default: true,
        };
        project.utilities.save_profile(None, profile).unwrap();
        assert!(matches!(
            require_utility_evaluator(service),
            Err(CalculationError::UnsupportedCapability(_))
        ));
    }
    let water = project
        .utilities
        .default_for(UtilityService::Water)
        .unwrap();
    project
        .utilities
        .set_assignment(&project.flowsheet, id, UtilityAssignment::Profile(water))
        .unwrap();
    let text = project.to_json().unwrap();
    let loaded = Project::from_json(&text).unwrap();
    assert_eq!(loaded.utilities, project.utilities);
    assert_eq!(
        loaded.utilities.effective_profile(&loaded.flowsheet, id),
        Some(water)
    );
    assert_eq!(loaded.to_json().unwrap(), text);
}

#[test]
fn defaults_and_overrides_preserve_duty_currency_and_protect_references() {
    let (mut project, id) = project_with_duty();
    let fingerprints = project.fingerprints();
    let first = project
        .utilities
        .save_profile(None, water("Cooling loop A", true))
        .unwrap();
    assert_eq!(
        project.utilities.effective_profile(&project.flowsheet, id),
        Some(first)
    );
    assert!(
        project
            .utilities
            .remove_profile(&project.flowsheet, first)
            .is_err()
    );
    let second = project
        .utilities
        .save_profile(None, water("Cooling loop B", true))
        .unwrap();
    assert_eq!(
        project.utilities.effective_profile(&project.flowsheet, id),
        Some(second)
    );
    project
        .utilities
        .set_assignment(&project.flowsheet, id, UtilityAssignment::Profile(first))
        .unwrap();
    assert!(
        project
            .utilities
            .remove_profile(&project.flowsheet, first)
            .is_err()
    );
    assert!(
        project
            .utilities
            .set_service(&mut project.flowsheet, id, Some(UtilityService::DryAir))
            .is_err()
    );
    assert_eq!(
        project.utilities.effective_profile(&project.flowsheet, id),
        Some(first)
    );
    let mut edited = water("Renamed cooling loop", false);
    edited.supply = tp(285.0, 330_000.0);
    project.utilities.save_profile(Some(first), edited).unwrap();
    assert_eq!(project.fingerprints(), fingerprints);
    let prepared = project.package.prepare().unwrap();
    let recalculated =
        solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap();
    assert_eq!(
        recalculated.energy_streams[&id],
        project.results.as_ref().unwrap().energy_streams[&id]
    );
    assert_eq!(
        project.results.as_ref().unwrap().stream_currency(
            &project.flowsheet,
            id,
            &project.fingerprints()
        ),
        Currency::Current
    );
    project
        .utilities
        .set_assignment(&project.flowsheet, id, UtilityAssignment::NoProfile)
        .unwrap();
    assert_eq!(
        project.utilities.effective_profile(&project.flowsheet, id),
        None
    );
    project
        .utilities
        .remove_profile(&project.flowsheet, first)
        .unwrap();
    let project = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        project.utilities.assignment(id),
        UtilityAssignment::NoProfile
    );
    let mut edited = project.clone();
    let cooler = edited.flowsheet.stream(id).unwrap().from.unit;
    assert!(edited.flowsheet.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(250.0)),
            pressure_drop_pa: 0.0,
        }
    ));
    assert_eq!(
        project.results.as_ref().unwrap().stream_currency(
            &edited.flowsheet,
            id,
            &edited.fingerprints()
        ),
        Currency::Stale
    );
    edited.flowsheet.disconnect(id).unwrap();
    let without_stream = Project::from_json(&edited.to_json().unwrap()).unwrap();
    assert_eq!(
        without_stream.utilities.assignment(id),
        UtilityAssignment::ProjectDefault
    );
}

#[test]
fn invalid_utility_inputs_and_references_are_rejected() {
    let (mut project, id) = project_with_duty();
    let mut bad = water("Invalid", false);
    for state in [
        tp(f64::NAN, 1.0),
        tp(300.0, f64::INFINITY),
        tp(0.0, 100_000.0),
        tp(300.0, -1.0),
        UtilityState::SaturatedSteam {
            pressure_pa: 300_000.0,
        },
    ] {
        bad.supply = state;
        assert!(project.utilities.save_profile(None, bad.clone()).is_err());
    }
    bad.service = UtilityService::SteamLp;
    for (pressure_pa, quality_mass_fraction) in [
        (0.0, 0.5),
        (22_064_000.0, 0.5),
        (300_000.0, 0.0),
        (300_000.0, 1.0),
    ] {
        bad.supply = UtilityState::WetSteam {
            pressure_pa,
            quality_mass_fraction,
        };
        assert!(bad.validate().is_err());
    }
    bad.service = UtilityService::PropyleneGlycol;
    bad.supply = tp(280.0, 200_000.0);
    assert!(bad.validate().is_err());
    bad.glycol_mass_fraction = Some(1.0);
    assert!(bad.validate().is_err());
    bad.glycol_mass_fraction = None;
    bad.service = UtilityService::HumidAir;
    bad.return_state = UtilityState::HumidAir {
        temperature_k: 300.0,
        pressure_pa: 101_325.0,
        humidity_ratio_kg_kg_dry_air: 0.01,
    };
    bad.supply = UtilityState::HumidAir {
        temperature_k: 300.0,
        pressure_pa: 101_325.0,
        humidity_ratio_kg_kg_dry_air: -0.01,
    };
    assert!(bad.validate().is_err());
    assert!(project.utilities.profiles().next().is_none());

    let profile = project
        .utilities
        .save_profile(None, water("Cooling loop", false))
        .unwrap();
    let material = project.flowsheet.material_streams().next().unwrap().id;
    assert!(
        project
            .utilities
            .set_assignment(
                &project.flowsheet,
                material,
                UtilityAssignment::Profile(profile)
            )
            .is_err()
    );
    project
        .utilities
        .set_assignment(&project.flowsheet, id, UtilityAssignment::Profile(profile))
        .unwrap();
    let value: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    for (key, bad_value) in [
        (
            "supply",
            json!({"condition": "temperature_pressure", "pressure_pa": 200000}),
        ),
        (
            "return",
            json!({"condition": "temperature_pressure", "pressure_pa": 200000, "temperature_k": null}),
        ),
    ] {
        let mut malformed = value.clone();
        malformed["utilities"]["profiles"]["1"][key] = bad_value;
        assert!(matches!(
            Project::from_json(&malformed.to_string()),
            Err(ProjectError::Format(_))
        ));
    }
    let mut dangling = value;
    dangling["utilities"]["profiles"] = json!({});
    assert!(matches!(
        Project::from_json(&dangling.to_string()),
        Err(ProjectError::Invalid(_))
    ));
}
