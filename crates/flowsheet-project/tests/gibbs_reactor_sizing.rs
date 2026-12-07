use std::ops::ControlFlow;

use flowsheet_core::{
    EquilibriumOptions, PortRef, SeparatorThermal, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, GibbsReactorSizingBasis, GibbsReactorSizingError, GibbsVolumetricBasis,
    PackageSelection, Project, ResultSet, size_gibbs_reactor, solve_project,
};
use thermo_types::MOLAR_GAS_CONSTANT;

const BASIS: GibbsReactorSizingBasis = GibbsReactorSizingBasis {
    volumetric_basis: GibbsVolumetricBasis::InletVapor,
    residence_time_s: 30.0,
    capacity_margin_fraction: 0.25,
};

fn line(component: &str, pressure_pa: f64) -> (Project, UnitId, StreamId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec![component.into()],
        "Pure-component sizing test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(pressure_pa),
            molar_flow_mol_s: Some(2.0),
        }
    ));
    project.feeds.insert(feed, vec![1.0]);
    let reactor = fs.add_unit(UnitKind::GibbsReactor);
    assert!(fs.set_spec(
        reactor,
        UnitSpec::GibbsReactor {
            inerts: vec![component.into()],
            equilibrium: EquilibriumOptions::default(),
            thermal: SeparatorThermal::OutletTemperature(Some(310.0)),
            pressure_drop_pa: 1.0e3,
        }
    ));
    let product = fs.add_unit(UnitKind::Product);
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(reactor, 0))
        .unwrap();
    fs.connect(PortRef::new(reactor, 1), PortRef::new(product, 0))
        .unwrap();
    (project, reactor, inlet)
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        123,
    )
    .unwrap()
}

#[test]
fn vapor_working_volume_uses_solved_inlet_and_explicit_margin() {
    let (project, reactor, inlet) = line("propane", 1.0e5);
    // Load a format 4 Gibbs reactor through the ordinary migration and solve.
    let mut legacy: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    legacy["format_version"] = 4.into();
    legacy.as_object_mut().unwrap().remove("reaction_library");
    let mut project = Project::from_json(&legacy.to_string()).unwrap();
    let results = solve(&project);
    let report = size_gibbs_reactor(&project, &results, reactor, BASIS).unwrap();
    let state = results.streams[&inlet].state.as_ref().unwrap();
    let expected_flow = 2.0 * state.phases[0].compressibility * MOLAR_GAS_CONSTANT * 300.0 / 1.0e5;
    assert!((report.inlet_volumetric_flow_m3_s - expected_flow).abs() < 1e-12);
    assert!((report.working_volume_m3 - 30.0 * 1.25 * expected_flow).abs() < 1e-12);
    assert_eq!(
        (report.inlet_temperature_k, report.inlet_pressure_pa),
        (300.0, 1.0e5)
    );
    assert_eq!(report.basis, BASIS);
    assert_eq!(report.inlet_property_package, results.provenance);

    // Loading a current solved snapshot also supports post-processing.
    project.results = Some(results);
    let snapshot = project.to_json().unwrap();
    let loaded = Project::from_json(&snapshot).unwrap();
    assert_eq!(
        size_gibbs_reactor(&loaded, loaded.results.as_ref().unwrap(), reactor, BASIS).unwrap(),
        report
    );
    assert_eq!(loaded.to_json().unwrap(), snapshot);
}

#[test]
fn liquid_uses_engineering_density_and_exposes_property_unavailability() {
    let (project, reactor, inlet) = line("water", 2.0e5);
    let results = solve(&project);
    let basis = GibbsReactorSizingBasis {
        volumetric_basis: GibbsVolumetricBasis::InletLiquid,
        capacity_margin_fraction: 0.0,
        ..BASIS
    };
    let report = size_gibbs_reactor(&project, &results, reactor, basis).unwrap();
    let stream = &results.streams[&inlet];
    let phase = &stream.state.as_ref().unwrap().phases[0];
    let engineering = phase.engineering_liquid_density.as_ref().unwrap();
    let expected_volume = 30.0 * stream.mass_flow_kg_s / engineering.density_kg_m3.unwrap();
    assert!((report.working_volume_m3 / expected_volume - 1.0).abs() < 1e-12);
    assert_eq!(report.volumetric_flow_method, engineering.basis);

    // The existing water engineering-density correlation is qualified to 10 MPa.
    let (project, reactor, _) = line("water", 1.2e7);
    let results = solve(&project);
    assert!(matches!(
        size_gibbs_reactor(&project, &results, reactor, basis),
        Err(GibbsReactorSizingError::PropertyUnavailable(reason))
            if reason.contains("outside validity domain") && reason.contains("qualified up to")
    ));
}

#[test]
fn rejects_invalid_requests_wrong_phase_and_stale_or_missing_results() {
    use GibbsReactorSizingError::{InvalidBasis, MissingData, OutsideDomain, StaleResults};

    let (mut project, reactor, inlet) = line("propane", 1.0e5);
    let mut results = solve(&project);
    let screen = |basis| size_gibbs_reactor(&project, &results, reactor, basis);
    for bad_time in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            screen(GibbsReactorSizingBasis {
                residence_time_s: bad_time,
                ..BASIS
            }),
            Err(InvalidBasis {
                field: "residence_time_s",
                ..
            })
        ));
    }
    for bad_margin in [-0.01, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            screen(GibbsReactorSizingBasis {
                capacity_margin_fraction: bad_margin,
                ..BASIS
            }),
            Err(InvalidBasis {
                field: "capacity_margin_fraction",
                ..
            })
        ));
    }
    assert!(matches!(
        screen(GibbsReactorSizingBasis {
            volumetric_basis: GibbsVolumetricBasis::InletLiquid,
            ..BASIS
        }),
        Err(OutsideDomain(_))
    ));
    assert!(matches!(
        screen(GibbsReactorSizingBasis {
            residence_time_s: f64::MAX,
            capacity_margin_fraction: 1.0e6,
            ..BASIS
        }),
        Err(OutsideDomain(_))
    ));

    let feed = project.flowsheet.stream(inlet).unwrap().from.unit;
    assert!(matches!(
        size_gibbs_reactor(&project, &results, feed, BASIS),
        Err(OutsideDomain(_))
    ));
    let state = results
        .streams
        .get_mut(&inlet)
        .unwrap()
        .state
        .as_mut()
        .unwrap();
    state.phases.push(state.phases[0].clone());
    assert!(matches!(
        size_gibbs_reactor(&project, &results, reactor, BASIS),
        Err(OutsideDomain("Sizing requires a single-phase inlet."))
    ));
    assert!(project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(1.0e5),
            molar_flow_mol_s: Some(3.0),
        }
    ));
    assert_eq!(
        size_gibbs_reactor(&project, &results, reactor, BASIS),
        Err(StaleResults)
    );
    results.streams.remove(&inlet);
    assert!(matches!(
        size_gibbs_reactor(&project, &results, reactor, BASIS),
        Err(MissingData(_))
    ));
}
