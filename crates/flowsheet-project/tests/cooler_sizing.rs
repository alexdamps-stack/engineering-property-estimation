use std::ops::ControlFlow;

use flowsheet_core::{PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec, UtilityService};
use flowsheet_project::{
    CoolerProcessRegime, CoolerSizingBasis, CubicVariantChoice, PackageSelection, Project,
    UtilityMassBasis, UtilityProfile, UtilityState, size_cooler, solve_project,
};
use property_packages::SaturationKind;
use thermo_types::CalculationError as Error;

const BASIS: CoolerSizingBasis = CoolerSizingBasis {
    effective_u_w_m2_k: 400.0,
    minimum_approach_k: 10.0,
    duty_margin_fraction: 0.2,
};

fn cooler_spec(outlet_k: f64) -> UnitSpec {
    UnitSpec::HeatExchange {
        thermal: ThermalSpec::OutletTemperature(Some(outlet_k)),
        pressure_drop_pa: 0.0,
    }
}

fn propane_project(outlet_k: f64, pressure_pa: f64) -> (Project, UnitId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["propane".into()],
        "Pure fluid",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let cooler = fs.add_unit(UnitKind::Cooler);
    let product = fs.add_unit(UnitKind::Product);
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(360.0),
            pressure_pa: Some(pressure_pa),
            molar_flow_mol_s: Some(10.0),
        }
    ));
    assert!(fs.set_spec(cooler, cooler_spec(outlet_k)));
    fs.connect(PortRef::new(feed, 0), PortRef::new(cooler, 0))
        .unwrap();
    fs.connect(PortRef::new(cooler, 1), PortRef::new(product, 0))
        .unwrap();
    project.feeds.insert(feed, vec![1.0]);
    (project, cooler)
}

fn energy_stream(project: &mut Project, cooler: UnitId, service: UtilityService) -> StreamId {
    let fs = &mut project.flowsheet;
    let sink = fs.add_unit(UnitKind::EnergySink);
    let id = fs
        .connect(PortRef::new(cooler, 2), PortRef::new(sink, 0))
        .unwrap();
    assert!(fs.set_stream_utility(id, Some(service)));
    id
}

fn profile(service: UtilityService, supply_k: f64, return_k: f64) -> UtilityProfile {
    let tp = |temperature_k| UtilityState::TemperaturePressure {
        temperature_k,
        pressure_pa: 200_000.0,
    };
    UtilityProfile {
        name: "Cooling loop".into(),
        service,
        supply: tp(supply_k),
        return_state: tp(return_k),
        glycol_mass_fraction: None,
        project_default: true,
    }
}

fn solve(project: &mut Project) {
    let package = project.package.prepare().unwrap();
    project.results =
        Some(solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap());
}

#[test]
fn current_solve_and_effective_water_profile_produce_analytical_area() {
    let (mut project, cooler) = propane_project(330.0, 200_000.0);
    let energy = energy_stream(&mut project, cooler, UtilityService::Water);
    solve(&mut project);
    let saved = project.to_json().unwrap();
    assert!(!saved.contains("cooler_sizing"));
    let mut project = Project::from_json(&saved).unwrap();
    let screen = |project: &Project| {
        size_cooler(
            &project.flowsheet,
            &project.utilities,
            project.results.as_ref().unwrap(),
            &project.fingerprints(),
            energy,
            BASIS,
        )
    };
    assert!(
        matches!(screen(&project), Err(Error::MissingParameter(reason)) if reason.contains("profile"))
    );
    let profile_id = project
        .utilities
        .save_profile(None, profile(UtilityService::Water, 290.0, 310.0))
        .unwrap();
    let before_sizing = project.to_json().unwrap();
    let result = screen(&project).unwrap();
    assert_eq!(
        result.process_duty_w,
        project.results.as_ref().unwrap().units[&cooler].duty_w
    );
    assert!(result.process_duty_w < 0.0);
    assert_eq!(result.design_heat_removal_w, -1.2 * result.process_duty_w);
    assert!(result.operating_utility_rates.utility.value() > 0.0);
    assert_eq!(result.utility_mass_basis, UtilityMassBasis::TotalFluid);
    assert_eq!(
        (result.hot_end_approach_k, result.cold_end_approach_k),
        (50.0, 40.0)
    );
    let surface = result.surface.unwrap();
    let expected_lmtd = 10.0 / 1.25_f64.ln();
    assert_eq!(surface.process_regime, CoolerProcessRegime::Sensible);
    assert!((surface.lmtd_k - expected_lmtd).abs() < 1e-12);
    assert!(
        (surface.design_area_m2 - result.design_heat_removal_w / (400.0 * expected_lmtd)).abs()
            < 1e-12
    );
    assert_eq!(project.to_json().unwrap(), before_sizing);
    project
        .utilities
        .save_profile(
            Some(profile_id),
            profile(UtilityService::Water, 325.0, 330.0),
        )
        .unwrap();
    let pinched = screen(&project).unwrap();
    assert!(
        matches!(pinched.surface, Err(Error::OutsideValidityDomain(reason)) if reason.contains("approaches"))
    );
    project
        .utilities
        .save_profile(
            Some(profile_id),
            profile(UtilityService::Water, 310.0, 290.0),
        )
        .unwrap();
    assert!(
        matches!(screen(&project), Err(Error::OutsideValidityDomain(reason)) if reason.contains("direction"))
    );
    assert!(project.flowsheet.set_spec(cooler, cooler_spec(335.0)));
    assert!(
        matches!(screen(&project), Err(Error::MissingParameter(reason)) if reason.contains("solve"))
    );
}

#[test]
fn mixed_sensible_and_latent_cooling_keeps_equivalent_duty_and_rate() {
    let (mut project, cooler) = propane_project(300.0, 1_200_000.0);
    let energy = energy_stream(&mut project, cooler, UtilityService::DryAir);
    project
        .utilities
        .save_profile(None, profile(UtilityService::DryAir, 280.0, 310.0))
        .unwrap();
    solve(&mut project);
    let sizing = size_cooler(
        &project.flowsheet,
        &project.utilities,
        project.results.as_ref().unwrap(),
        &project.fingerprints(),
        energy,
        BASIS,
    )
    .unwrap();
    assert!(sizing.design_heat_removal_w > 0.0);
    assert!(sizing.operating_utility_rates.utility.value() > 0.0);
    assert_eq!(sizing.utility_mass_basis, UtilityMassBasis::DryAir);
    assert!(
        matches!(sizing.surface, Err(Error::OutsideValidityDomain(reason)) if reason.contains("zoning"))
    );
}

#[test]
fn latent_only_pure_fluid_cooling_uses_the_saturation_temperature() {
    let pressure = 1_200_000.0;
    let (mut project, cooler) = propane_project(300.0, pressure);
    let prepared = project.package.prepare().unwrap();
    let saturation = prepared
        .package()
        .saturation_temperature(&[1.0], pressure, SaturationKind::Dew)
        .unwrap()
        .temperature_k;
    let feed = project
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap()
        .id;
    assert!(project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(saturation + 0.5e-6),
            pressure_pa: Some(pressure),
            molar_flow_mol_s: Some(10.0),
        },
    ));
    assert!(project.flowsheet.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(-50_000.0)),
            pressure_drop_pa: 0.0,
        },
    ));
    let energy = energy_stream(&mut project, cooler, UtilityService::Water);
    project
        .utilities
        .save_profile(None, profile(UtilityService::Water, 280.0, 290.0))
        .unwrap();
    solve(&mut project);
    let sizing = size_cooler(
        &project.flowsheet,
        &project.utilities,
        project.results.as_ref().unwrap(),
        &project.fingerprints(),
        energy,
        BASIS,
    )
    .unwrap();
    let surface = sizing.surface.unwrap();
    assert_eq!(
        surface.process_regime,
        CoolerProcessRegime::IsothermalCondensation
    );
    let expected_lmtd = 10.0 / ((saturation - 280.0) / (saturation - 290.0)).ln();
    assert!((surface.design_area_m2 - 60_000.0 / (400.0 * expected_lmtd)).abs() < 1e-6);
}

#[test]
fn zero_and_reverse_process_duties_leave_normal_solve_intact() {
    for outlet in [360.0, 370.0] {
        let (mut project, cooler) = propane_project(outlet, 200_000.0);
        let energy = energy_stream(&mut project, cooler, UtilityService::Water);
        solve(&mut project);
        assert!(matches!(
            size_cooler(
                &project.flowsheet,
                &project.utilities,
                project.results.as_ref().unwrap(),
                &project.fingerprints(),
                energy,
                BASIS,
            ),
            Err(Error::OutsideValidityDomain(reason)) if reason.contains("heat load out")
        ));
    }
}
