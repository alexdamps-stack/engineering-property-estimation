use std::ops::ControlFlow;

use flowsheet_core::{
    EnergySourceDuty, PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec, UtilityService,
};
use flowsheet_project::{
    CubicVariantChoice, HeaterSizingBasis, HeaterSizingEstimate, HeaterUtilityMode, Project,
    UtilityProfile, UtilityState, demonstration, solve_project,
};
use thermo_types::CalculationError;

const BASIS: HeaterSizingBasis = HeaterSizingBasis {
    effective_u_w_m2_k: 250.0,
    minimum_approach_k: 15.0,
    duty_margin_fraction: 0.2,
};

fn solved_heater() -> (Project, UnitId, StreamId) {
    let mut project =
        Project::new(demonstration(CubicVariantChoice::PengRobinsonBostonMathias).package);
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let heater = fs.add_unit(UnitKind::Heater);
    let product = fs.add_unit(UnitKind::Product);
    let source = fs.add_unit(UnitKind::EnergySource);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(20.0),
        },
    );
    fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(330.0)),
            pressure_drop_pa: 0.0,
        },
    );
    fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        },
    );
    for (from, out, to, inlet) in [(feed, 0, heater, 0), (heater, 1, product, 0)] {
        fs.connect(PortRef::new(from, out), PortRef::new(to, inlet))
            .unwrap();
    }
    let energy = fs
        .connect(PortRef::new(source, 0), PortRef::new(heater, 2))
        .unwrap();
    project
        .feeds
        .insert(feed, vec![0.88, 0.06, 0.03, 0.02, 0.01]);
    let package = project.package.prepare().unwrap();
    project.results =
        Some(solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap());
    (project, heater, energy)
}

fn size(
    project: &Project,
    heater: UnitId,
    basis: HeaterSizingBasis,
) -> Result<HeaterSizingEstimate, CalculationError> {
    project.results.as_ref().unwrap().size_heater(
        &project.flowsheet,
        &project.utilities,
        &project.fingerprints(),
        heater,
        basis,
    )
}

fn set_profile(
    project: &mut Project,
    stream: StreamId,
    service: UtilityService,
    supply: UtilityState,
    return_state: UtilityState,
) {
    assert!(project.flowsheet.set_stream_utility(stream, Some(service)));
    project
        .utilities
        .save_profile(
            None,
            UtilityProfile {
                name: format!("Test header {}", project.utilities.profiles().count()),
                service,
                supply,
                return_state,
                glycol_mass_fraction: None,
                project_default: true,
            },
        )
        .unwrap();
}

fn water(temperature_k: f64) -> UtilityState {
    UtilityState::TemperaturePressure {
        temperature_k,
        pressure_pa: 500_000.0,
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-10 * expected.abs(),
        "{actual} != {expected}"
    );
}

#[test]
fn version_one_project_still_solves_without_heater_sizing_inputs() {
    let mut project =
        Project::from_json(include_str!("../../../examples/recycle.flowsheet.json")).unwrap();
    let heater = project
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Heater)
        .unwrap()
        .id;
    let package = project.package.prepare().unwrap();
    let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    assert!(results.units[&heater].duty_w > 0.0);
    assert!(results.energy_streams.is_empty());
    project.results = Some(results);
    assert!(
        matches!(size(&project, heater, BASIS), Err(CalculationError::MissingParameter(message))
            if message.contains("port Q"))
    );
}

#[test]
fn liquid_water_equal_approaches_and_profile_edits_preserve_solved_duty() {
    let (project, heater, stream) = solved_heater();
    let legacy = project.to_json().unwrap();
    assert!(!legacy.contains("\"utilities\""));
    let mut project = Project::from_json(&legacy).unwrap();
    let solved = project.results.clone();
    assert!(matches!(
        size(&project, heater, BASIS),
        Err(CalculationError::MissingParameter(_))
    ));
    set_profile(
        &mut project,
        stream,
        UtilityService::Water,
        water(365.0),
        water(335.0),
    );
    let estimate = size(&project, heater, BASIS).unwrap();
    assert_eq!(estimate.mode, HeaterUtilityMode::CountercurrentLiquidWater);
    let duty = solved.as_ref().unwrap().units[&heater].duty_w;
    close(estimate.hot_end_approach_k, 35.0);
    close(estimate.cold_end_approach_k, 35.0);
    close(estimate.lmtd_k, 35.0);
    close(estimate.design_duty_w, 1.2 * duty);
    close(estimate.design_surface_m2, (1.2 * duty) / (250.0 * 35.0));
    assert!(estimate.design_utility_mass_flow_kg_s > 0.0);
    assert_eq!(project.results, solved);
    let round_trip = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(size(&round_trip, heater, BASIS).unwrap(), estimate);
}

#[test]
fn condensing_steam_uses_isothermal_lmtd_and_qualified_rate() {
    let (mut project, heater, stream) = solved_heater();
    let pressure_pa = 200_000.0;
    set_profile(
        &mut project,
        stream,
        UtilityService::SteamLp,
        UtilityState::SaturatedSteam { pressure_pa },
        UtilityState::SaturatedCondensate { pressure_pa },
    );
    let estimate = size(&project, heater, BASIS).unwrap();
    assert_eq!(
        estimate.mode,
        HeaterUtilityMode::IsothermalSteamCondensation
    );
    assert_eq!(estimate.utility_supply_k, estimate.utility_return_k);
    let a = estimate.utility_supply_k - 330.0;
    let b = estimate.utility_supply_k - 300.0;
    close(estimate.lmtd_k, (b - a) / (b / a).ln());
    close(
        estimate.design_surface_m2,
        estimate.design_duty_w / (250.0 * estimate.lmtd_k),
    );
    let profile = project.utilities.profile(estimate.utility_profile).unwrap();
    let utility = flowsheet_project::evaluate_utility(profile).unwrap();
    let enthalpy_drop = utility.supply.enthalpy.value() - utility.return_state.enthalpy.value();
    close(
        estimate.design_utility_mass_flow_kg_s,
        estimate.design_duty_w / enthalpy_drop,
    );
    set_profile(
        &mut project,
        stream,
        UtilityService::SteamLp,
        UtilityState::WetSteam {
            pressure_pa,
            quality_mass_fraction: 0.8,
        },
        UtilityState::SaturatedCondensate { pressure_pa },
    );
    let wet = size(&project, heater, BASIS).unwrap();
    close(wet.design_surface_m2, estimate.design_surface_m2);
    close(
        wet.design_utility_mass_flow_kg_s,
        estimate.design_utility_mass_flow_kg_s / 0.8,
    );
}

#[test]
fn invalid_basis_pinch_unsupported_utility_and_stale_duty_are_diagnosed() {
    let (mut project, heater, stream) = solved_heater();
    set_profile(
        &mut project,
        stream,
        UtilityService::Water,
        water(340.0),
        water(290.0),
    );
    for invalid in [
        HeaterSizingBasis {
            effective_u_w_m2_k: 0.0,
            ..BASIS
        },
        HeaterSizingBasis {
            minimum_approach_k: f64::NAN,
            ..BASIS
        },
        HeaterSizingBasis {
            duty_margin_fraction: -0.01,
            ..BASIS
        },
    ] {
        assert!(matches!(
            size(&project, heater, invalid),
            Err(CalculationError::InvalidInput(_))
        ));
    }
    assert!(matches!(size(&project, heater, BASIS),
        Err(CalculationError::OutsideValidityDomain(message)) if message.contains("cold-end approach -10.000 K")));
    set_profile(
        &mut project,
        stream,
        UtilityService::Water,
        water(340.0),
        water(325.0),
    );
    assert!(matches!(size(&project, heater, BASIS),
        Err(CalculationError::OutsideValidityDomain(message)) if message.contains("hot-end approach 10.000 K")));
    set_profile(
        &mut project,
        stream,
        UtilityService::SteamLp,
        UtilityState::SaturatedSteam {
            pressure_pa: 200_000.0,
        },
        UtilityState::SaturatedCondensate {
            pressure_pa: 150_000.0,
        },
    );
    assert!(matches!(
        size(&project, heater, BASIS),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    project.flowsheet.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(331.0)),
            pressure_drop_pa: 0.0,
        },
    );
    assert!(matches!(size(&project, heater, BASIS),
        Err(CalculationError::UnsupportedCapability(message)) if message.contains("stale")));
}
