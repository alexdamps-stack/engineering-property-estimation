use std::ops::ControlFlow;

use flowsheet_core::{PortRef, PressureSpec, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    ControlValveSizingBasis, ControlValveSizingIssueKind, CubicVariantChoice, PackageChoice,
    PackageSelection, Project, ResultSet, solve_project,
};

fn basis() -> ControlValveSizingBasis {
    ControlValveSizingBasis {
        reference: "Synthetic factors for analytical test".into(),
        liquid_pressure_recovery_factor: 0.8,
        incipient_cavitation_ratio: 0.5,
        flow_margin_fraction: 0.2,
        pressure_margin_pa: 1e4,
    }
}

fn valve_line(component: &str, t: f64, p1: f64, p2: f64, flow: f64) -> (Project, UnitId) {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec![component.into()],
        "Pure component test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(t),
            pressure_pa: Some(p1),
            molar_flow_mol_s: Some(flow),
        },
    );
    project.feeds.insert(feed, vec![1.0]);
    let valve = fs.add_unit(UnitKind::Valve);
    fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(p2)),
        },
    );
    let product = fs.add_unit(UnitKind::Product);
    fs.connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
        .unwrap();
    fs.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
        .unwrap();
    (project, valve)
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap()
}

#[test]
fn legacy_project_and_balances_are_unchanged_and_sizing_round_trips() {
    let (project, valve) = valve_line("propane", 280.0, 1e6, 9e5, 50.0);
    let json = project.to_json().unwrap();
    assert!(!json.contains("control_valve_sizing"));
    let legacy = Project::from_json(&json).unwrap();
    let ordinary = solve(&legacy);
    assert!(ordinary.units[&valve].control_valve_sizing.is_none());

    // Enable sizing through the serialized project used by the desktop and API.
    let mut json: serde_json::Value = serde_json::from_str(&json).unwrap();
    json["units"][1]["control_valve_sizing"] = serde_json::to_value(basis()).unwrap();
    let mut project = Project::from_json(&json.to_string()).unwrap();
    let mut sized = solve(&project);
    let report = sized
        .units
        .get_mut(&valve)
        .unwrap()
        .control_valve_sizing
        .take()
        .unwrap();
    assert_eq!(sized, ordinary);
    let estimate = report.outcome.as_ref().unwrap();
    assert_eq!(
        report.basis.as_ref(),
        project.control_valve_sizing.get(&valve)
    );
    assert_eq!(estimate.pressure_drop_pa, 1e5);
    assert!(estimate.inlet_bubble_pressure_pa > 5e5 && estimate.inlet_bubble_pressure_pa < 7e5);
    assert!(estimate.allowable_pressure_drop_pa > estimate.pressure_drop_pa);
    let inlet = project
        .flowsheet
        .stream_at(PortRef::new(valve, 0))
        .unwrap()
        .id;
    let rho = estimate.inlet_density.density_kg_m3.unwrap();
    assert!(
        (estimate.operating_flow_m3_s * rho - sized.streams[&inlet].mass_flow_kg_s).abs() < 1e-10
    );
    // The test case has a 1 bar pressure drop and a 20% flow margin.
    let expected_kv = 4320.0 * estimate.operating_flow_m3_s * (rho / 999.0).sqrt();
    assert!((estimate.design_kv_m3_h - expected_kv).abs() < 1e-12);
    assert!((estimate.design_cv_us_gpm - expected_kv / 0.865).abs() < 1e-12);

    sized.units.get_mut(&valve).unwrap().control_valve_sizing = Some(report);
    project.results = Some(sized);
    let reloaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(project, reloaded);
}

#[test]
fn invalid_or_unsupported_cases_leave_the_pressure_let_down_solved() {
    use ControlValveSizingIssueKind::{InvalidBasis, OutsideDomain};

    let cases = [
        (
            "bad margin",
            280.0,
            1e6,
            9e5,
            50.0,
            -0.01,
            InvalidBasis,
            "margins",
        ),
        (
            "no drop",
            280.0,
            1e6,
            1e6,
            50.0,
            0.0,
            OutsideDomain,
            "positive valve pressure drop",
        ),
        (
            "cavitation limit",
            280.0,
            1e6,
            7e5,
            50.0,
            0.0,
            OutsideDomain,
            "incipient cavitation",
        ),
        (
            "flashing",
            280.0,
            1e6,
            3e5,
            50.0,
            0.0,
            OutsideDomain,
            "outlet must be a single",
        ),
        (
            "vapor inlet",
            330.0,
            2e5,
            1e5,
            50.0,
            0.0,
            OutsideDomain,
            "inlet must be a single",
        ),
        (
            "zero flow",
            280.0,
            1e6,
            9e5,
            0.0,
            0.0,
            OutsideDomain,
            "positive flow",
        ),
    ];
    for (name, t, p1, p2, flow, flow_margin_fraction, kind, message) in cases {
        let (mut project, valve) = valve_line("propane", t, p1, p2, flow);
        project.control_valve_sizing.insert(
            valve,
            ControlValveSizingBasis {
                flow_margin_fraction,
                ..basis()
            },
        );
        let results = solve(&project);
        let issue = results.units[&valve]
            .control_valve_sizing
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap_err();
        assert_eq!(issue.kind, kind, "{name}: {issue:?}");
        assert!(issue.message.contains(message), "{name}: {issue:?}");
        assert_eq!(results.units[&valve].duty_w, 0.0);
    }
}

#[test]
fn lack_of_package_engineering_density_yields_no_coefficient() {
    let (mut project, valve) = valve_line("water", 300.0, 3e5, 2e5, 50.0);
    project.package = PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        vec!["methanol".into(), "water".into()],
        "",
    );
    *project.feeds.values_mut().next().unwrap() = vec![0.5, 0.5];
    project.control_valve_sizing.insert(valve, basis());
    let results = solve(&project);
    let issue = results.units[&valve]
        .control_valve_sizing
        .as_ref()
        .unwrap()
        .outcome
        .as_ref()
        .unwrap_err();
    assert_eq!(issue.kind, ControlValveSizingIssueKind::MissingData);
    assert!(
        issue.message.contains("engineering liquid density"),
        "{issue:?}"
    );
}
