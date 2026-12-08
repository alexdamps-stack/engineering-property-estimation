use std::f64::consts::PI;
use std::ops::ControlFlow;

use flowsheet_core::units::separator_sizing::{
    SeparatorSizingScope, SeparatorSizingSpec, SizingIssue, VaporVelocityBasis,
};
use flowsheet_core::{PortRef, SeparatorThermal, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, Fingerprints, PackageChoice, PackageSelection, Project,
    ResultSet, solve_project,
};

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap()
}

fn basis(vapor_velocity: VaporVelocityBasis) -> SeparatorSizingSpec {
    SeparatorSizingSpec {
        vapor_velocity,
        liquid_holdup_s: Some(120.0),
        liquid_operating_fraction: Some(0.4),
    }
}

fn set_sizing(project: &mut Project, separator: UnitId, basis: SeparatorSizingSpec) {
    assert!(project.flowsheet.set_spec(
        separator,
        UnitSpec::Separator {
            thermal: SeparatorThermal::Adiabatic,
            pressure_drop_pa: 0.0,
            sizing: Some(basis),
        },
    ));
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.0).abs() < 1e-12,
        "{actual} != {expected}"
    );
}

#[test]
fn legacy_and_sized_projects_use_the_same_flash_and_balances() {
    let mut project = Project::from_json(include_str!(
        "../../../examples/demonstration.flowsheet.json"
    ))
    .unwrap();
    let fs = &project.flowsheet;
    let separator = fs
        .units()
        .find(|u| u.kind == UnitKind::Separator)
        .unwrap()
        .id;
    let vapor = fs.stream_at(PortRef::new(separator, 1)).unwrap().id;
    let liquid = fs.stream_at(PortRef::new(separator, 2)).unwrap().id;
    let legacy = solve(&project);
    assert!(legacy.units[&separator].separator_sizing.is_none());
    assert!(!project.to_json().unwrap().contains("\"sizing\""));

    for vapor_velocity in [
        VaporVelocityBasis::AllowableVelocityMps(Some(1.0)),
        VaporVelocityBasis::SoudersBrownKMps(Some(0.08)),
    ] {
        set_sizing(&mut project, separator, basis(vapor_velocity));
        let results = solve(&project);
        let sized = &results.units[&separator];
        let old = &legacy.units[&separator];
        assert_eq!(sized.duty_w, old.duty_w);
        assert_eq!(sized.scaled_energy_residual, old.scaled_energy_residual);
        assert_eq!(
            sized.max_scaled_component_residual,
            old.max_scaled_component_residual
        );

        for id in [vapor, liquid] {
            assert_eq!(
                results.streams[&id].molar_flow_mol_s,
                legacy.streams[&id].molar_flow_mol_s
            );
            assert_eq!(results.streams[&id].state, legacy.streams[&id].state);
        }
        let vapor_result = &results.streams[&vapor];
        let liquid_result = &results.streams[&liquid];
        let vapor_rho = vapor_result.state.as_ref().unwrap().phases[0].density_kg_m3;
        let liquid_rho = liquid_result.state.as_ref().unwrap().phases[0]
            .engineering_liquid_density
            .as_ref()
            .unwrap()
            .density_kg_m3
            .unwrap();
        let q_v = vapor_result.mass_flow_kg_s / vapor_rho;
        let q_l = liquid_result.mass_flow_kg_s / liquid_rho;
        let velocity = match vapor_velocity {
            VaporVelocityBasis::SoudersBrownKMps(Some(k)) => {
                k * ((liquid_rho - vapor_rho) / vapor_rho).sqrt()
            }
            _ => 1.0,
        };
        let screen = sized.separator_sizing.as_ref().unwrap();
        assert_eq!(screen.scope, SeparatorSizingScope::VerticalGravityFel);
        let vapor_screen = screen.vapor.as_ref().unwrap();
        near(vapor_screen.flow_m3_s, q_v);
        near(vapor_screen.allowable_velocity_mps, velocity);
        near(vapor_screen.minimum_free_area_m2, q_v / velocity);
        near(
            vapor_screen.equivalent_diameter_m,
            (4.0 * q_v / (PI * velocity)).sqrt(),
        );
        let liquid_screen = screen.liquid.as_ref().unwrap();
        near(liquid_screen.flow_m3_s, q_l);
        near(liquid_screen.working_volume_m3, q_l * 120.0);
        near(liquid_screen.minimum_gross_volume_m3, q_l * 120.0 / 0.4);

        project.results = Some(results);
        let reloaded = Project::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(
            reloaded.flowsheet.unit(separator).unwrap().spec,
            project.flowsheet.unit(separator).unwrap().spec
        );
        assert_eq!(reloaded.results, project.results);
    }

    let mut invalid = basis(VaporVelocityBasis::AllowableVelocityMps(Some(-1.0)));
    invalid.liquid_operating_fraction = Some(1.0);
    set_sizing(&mut project, separator, invalid);
    let results = project.results.as_ref().unwrap();
    let current = Fingerprints::compute(&project.flowsheet, &project.feeds, &project.package);
    assert_eq!(results.unit_currency(separator, &current), Currency::Stale);
    let solved = solve(&project);
    let sizing = solved.units[&separator].separator_sizing.as_ref().unwrap();
    assert!(matches!(sizing.vapor, Err(SizingIssue::InvalidBasis(_))));
    assert!(matches!(sizing.liquid, Err(SizingIssue::InvalidBasis(_))));
    assert_eq!(
        solved.units[&separator].duty_w,
        legacy.units[&separator].duty_w
    );
}

fn single_phase(components: &[&str], temperature_k: f64, pressure_pa: f64) -> (Project, UnitId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        components.iter().map(|name| name.to_string()).collect(),
        "Pure component separator sizing test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let separator = fs.add_unit(UnitKind::Separator);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(temperature_k),
            pressure_pa: Some(pressure_pa),
            molar_flow_mol_s: Some(10.0),
        },
    );
    project.feeds.insert(feed, vec![1.0]);
    fs.connect(PortRef::new(feed, 0), PortRef::new(separator, 0))
        .unwrap();
    for port in [1, 2] {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(separator, port), PortRef::new(product, 0))
            .unwrap();
    }
    (project, separator)
}

#[test]
fn absent_phase_and_density_domain_are_reported_independently() {
    let (mut project, separator) = single_phase(&["propane"], 300.0, 1e5);
    set_sizing(
        &mut project,
        separator,
        basis(VaporVelocityBasis::AllowableVelocityMps(Some(1.0))),
    );
    let results = solve(&project);
    let sizing = results.units[&separator].separator_sizing.as_ref().unwrap();
    assert!(sizing.vapor.is_ok());
    assert!(matches!(sizing.liquid, Err(SizingIssue::AbsentPhase(_))));

    set_sizing(
        &mut project,
        separator,
        basis(VaporVelocityBasis::SoudersBrownKMps(Some(0.08))),
    );
    let results = solve(&project);
    let sizing = results.units[&separator].separator_sizing.as_ref().unwrap();
    assert!(matches!(sizing.vapor, Err(SizingIssue::AbsentPhase(_))));

    let (mut project, separator) = single_phase(&["water"], 300.0, 12e6);
    set_sizing(
        &mut project,
        separator,
        basis(VaporVelocityBasis::AllowableVelocityMps(Some(1.0))),
    );
    let results = solve(&project);
    let sizing = results.units[&separator].separator_sizing.as_ref().unwrap();
    assert!(matches!(sizing.vapor, Err(SizingIssue::AbsentPhase(_))));
    assert!(matches!(sizing.liquid, Err(SizingIssue::OutsideDomain(_))));

    let (mut project, separator) = single_phase(&["water"], 300.0, 1e5);
    project.package =
        PackageSelection::default_for(PackageChoice::NrtlIdealGas, vec!["water".into()], "");
    set_sizing(
        &mut project,
        separator,
        basis(VaporVelocityBasis::AllowableVelocityMps(Some(1.0))),
    );
    let results = solve(&project);
    let sizing = results.units[&separator].separator_sizing.as_ref().unwrap();
    assert!(matches!(sizing.liquid, Err(SizingIssue::MissingData(_))));
}
