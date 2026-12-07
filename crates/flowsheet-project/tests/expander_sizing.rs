//! Expander FEL sizing through the normal project solver and saved results.

use std::ops::ControlFlow;

use flowsheet_core::units::rotating::ExpanderSizingSpec;
use flowsheet_core::{PortRef, PressureSpec, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, ExpanderSizingResult, PackageChoice, PackageSelection, Project, ResultSet,
};

fn line(
    component: &str,
    temperature_k: f64,
    pressure_pa: f64,
    molar_flow: f64,
) -> (Project, UnitId, StreamId, StreamId, StreamId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec![component.into()],
        "pure component",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let expander = fs.add_unit(UnitKind::Expander);
    let product = fs.add_unit(UnitKind::Product);
    let sink = fs.add_unit(UnitKind::EnergySink);
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(temperature_k),
            pressure_pa: Some(pressure_pa),
            molar_flow_mol_s: Some(molar_flow),
        }
    ));
    project.feeds.insert(feed, vec![1.0]);
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(expander, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(expander, 1), PortRef::new(product, 0))
        .unwrap();
    let power = fs
        .connect(PortRef::new(expander, 2), PortRef::new(sink, 0))
        .unwrap();
    (project, expander, inlet, outlet, power)
}

fn design_basis() -> ExpanderSizingSpec {
    ExpanderSizingSpec {
        design_molar_flow_mol_s: Some(12.0),
        flow_margin_factor: Some(1.25),
        shaft_margin_factor: Some(1.2),
        generator_efficiency: Some(0.9),
    }
}

fn set_spec(
    project: &mut Project,
    expander: UnitId,
    outlet_pressure_pa: f64,
    sizing: Option<ExpanderSizingSpec>,
) {
    assert!(project.flowsheet.set_spec(
        expander,
        UnitSpec::Expand {
            pressure: PressureSpec::OutletPressure(Some(outlet_pressure_pa)),
            efficiency: 0.8,
            sizing,
        }
    ));
}

fn solve(project: &Project) -> ResultSet {
    flowsheet_project::solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap()
}

#[test]
fn design_point_scales_actual_volume_and_specific_work_without_changing_the_balance() {
    let (mut project, expander, inlet, outlet, power) = line("nitrogen", 400.0, 1e6, 10.0);
    set_spec(&mut project, expander, 5e5, None);
    project.results = Some(solve(&project));
    let legacy_json = project.to_json().unwrap();
    assert!(!legacy_json.contains("\"sizing\"") && !legacy_json.contains("\"expander_sizing\""));
    let mut project = Project::from_json(&legacy_json).unwrap();
    assert_eq!(project.to_json().unwrap(), legacy_json);
    let legacy = solve(&project);
    assert!(
        legacy.units[&expander]
            .rotating
            .as_ref()
            .unwrap()
            .expander_sizing
            .is_none()
    );

    set_spec(&mut project, expander, 5e5, Some(design_basis()));
    let sized = solve(&project);
    let rotating = sized.units[&expander].rotating.as_ref().unwrap();
    let Some(ExpanderSizingResult::Calculated {
        inlet_temperature_k,
        inlet_pressure_pa,
        inlet_capacity_m3_s,
        shaft_rating_w,
        generator_rating_w,
        property_domain_unassessed,
    }) = &rotating.expander_sizing
    else {
        panic!("expected sizing, got {:?}", rotating.expander_sizing);
    };
    let inlet_state = sized.streams[&inlet].state.as_ref().unwrap();
    let outlet_state = sized.streams[&outlet].state.as_ref().unwrap();
    let close = |actual: f64, expected: f64| {
        assert!(
            (actual - expected).abs() <= 1e-10 * expected.abs(),
            "{actual} != {expected}"
        );
    };
    assert_eq!((*inlet_temperature_k, *inlet_pressure_pa), (400.0, 1e6));
    // At 12 mol/s plus 25%, Q = 15 ZRT/p. Including the 20% shaft margin
    // gives a shaft rating of 18 times the solved molar enthalpy drop.
    close(
        *inlet_capacity_m3_s,
        15.0 * inlet_state.phases[0].compressibility * thermo_types::MOLAR_GAS_CONSTANT * 400.0
            / 1e6,
    );
    let drop = inlet_state.enthalpy_j_mol - outlet_state.enthalpy_j_mol;
    close(*shaft_rating_w, 18.0 * drop);
    close(*generator_rating_w, 16.2 * drop);
    assert!(*property_domain_unassessed);
    assert_eq!(sized.streams[&outlet].state, legacy.streams[&outlet].state);
    assert_eq!(sized.streams[&outlet].molar_flow_mol_s, 10.0);
    assert_eq!(
        sized.units[&expander].duty_w,
        legacy.units[&expander].duty_w
    );
    assert_eq!(
        sized.energy_streams[&power].duty_w,
        legacy.energy_streams[&power].duty_w
    );
    close(sized.energy_streams[&power].duty_w, 10.0 * drop);

    project.results = Some(sized);
    let json = project.to_json().unwrap();
    let loaded = Project::from_json(&json).unwrap();
    assert_eq!(loaded.to_json().unwrap(), json);
    assert_eq!(
        solve(&loaded).units[&expander].rotating,
        project.results.unwrap().units[&expander].rotating
    );
}

#[test]
fn partial_invalid_or_unrepresentable_sizing_inputs_leave_a_solved_expander() {
    let (mut project, expander, _, _, _) = line("nitrogen", 400.0, 1e6, 10.0);
    let valid = design_basis();
    for (spec, reason) in [
        (
            ExpanderSizingSpec {
                design_molar_flow_mol_s: None,
                ..valid
            },
            "Enter the design",
        ),
        (
            ExpanderSizingSpec {
                design_molar_flow_mol_s: Some(9.0),
                ..valid
            },
            "at least the solved flow",
        ),
        (
            ExpanderSizingSpec {
                flow_margin_factor: Some(0.9),
                ..valid
            },
            "at least 1",
        ),
        (
            ExpanderSizingSpec {
                shaft_margin_factor: Some(f64::NAN),
                ..valid
            },
            "at least 1",
        ),
        (
            ExpanderSizingSpec {
                generator_efficiency: Some(0.0),
                ..valid
            },
            "Generator efficiency",
        ),
        (
            ExpanderSizingSpec {
                generator_efficiency: Some(1.1),
                ..valid
            },
            "Generator efficiency",
        ),
        (
            ExpanderSizingSpec {
                flow_margin_factor: Some(f64::MAX),
                ..valid
            },
            "numerical range",
        ),
    ] {
        set_spec(&mut project, expander, 5e5, Some(spec));
        let result = solve(&project);
        assert!(result.units[&expander].duty_w < 0.0);
        assert_unavailable(&result, expander, reason);
    }
}

#[test]
fn wet_expansion_and_zero_work_or_flow_do_not_produce_ratings() {
    // Liquid-to-two-phase PR case from validation/rotating/ps-v1.json.
    let (mut wet, expander, _, outlet, _) = line("propane", 320.0, 1_923_858.605_388_689_3, 2.0);
    set_spec(
        &mut wet,
        expander,
        429_302.867_620_789_8,
        Some(design_basis()),
    );
    let result = solve(&wet);
    assert_eq!(
        result.streams[&outlet].state.as_ref().unwrap().phases.len(),
        2
    );
    assert!(result.units[&expander].duty_w < 0.0);
    assert_unavailable(&result, expander, "inlet");

    let (mut wet, expander, inlet, outlet, _) = line("water", 420.0, 300_000.0, 2.0);
    wet.package =
        PackageSelection::default_for(PackageChoice::NrtlIdealGas, vec!["water".into()], "");
    set_spec(&mut wet, expander, 101_325.0, Some(design_basis()));
    let result = solve(&wet);
    let inlet = result.streams[&inlet].state.as_ref().unwrap();
    assert_eq!(inlet.phases.len(), 1);
    assert_eq!(inlet.phases[0].label, "vapor");
    assert_eq!(
        result.streams[&outlet].state.as_ref().unwrap().phases.len(),
        2
    );
    assert_unavailable(&result, expander, "outlet is multiphase");

    for (flow, pressure, reason) in [
        (0.0, 5e5, "positive solved inlet flow"),
        (10.0, 1e6, "positive recovered shaft power"),
    ] {
        let (mut project, expander, _, _, _) = line("nitrogen", 400.0, 1e6, flow);
        set_spec(&mut project, expander, pressure, Some(design_basis()));
        let result = solve(&project);
        assert_eq!(result.units[&expander].duty_w, 0.0);
        assert_unavailable(&result, expander, reason);
    }
}

fn assert_unavailable(result: &ResultSet, expander: UnitId, expected: &str) {
    let sizing = &result.units[&expander]
        .rotating
        .as_ref()
        .unwrap()
        .expander_sizing;
    assert!(
        matches!(sizing, Some(ExpanderSizingResult::Unavailable { reason }) if reason.contains(expected)),
        "expected {expected:?}, got {sizing:?}"
    );
}
