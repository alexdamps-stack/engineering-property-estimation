use std::collections::BTreeMap;
use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
use flowsheet_core::{
    EnergySourceDuty, PortRef, PressureRise, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    AftercoolerScreen, CompressorSizingBasis, CompressorSizingError, PackageChoice,
    PackageSelection, Project, solve_project, solve_project_with_compressor_sizing,
};

struct Case {
    project: Project,
    compressor: UnitId,
    inlet: StreamId,
    outlet: StreamId,
    power: StreamId,
}

fn case(flow: f64, discharge_pressure: f64) -> Case {
    let mut project = Project::new(PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "Pure methane compressor sizing test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let compressor = fs.add_unit(UnitKind::Compressor);
    let product = fs.add_unit(UnitKind::Product);
    let supply = fs.add_unit(UnitKind::EnergySource);
    assert!(fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(1e5),
            molar_flow_mol_s: Some(flow),
        }
    ));
    assert!(fs.set_spec(
        compressor,
        UnitSpec::Pressurize {
            pressure: PressureRise::OutletPressure(Some(discharge_pressure)),
            efficiency: 0.75,
        }
    ));
    assert!(fs.set_spec(
        supply,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated
        }
    ));
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(compressor, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(compressor, 1), PortRef::new(product, 0))
        .unwrap();
    let power = fs
        .connect(PortRef::new(supply, 0), PortRef::new(compressor, 2))
        .unwrap();
    project.feeds.insert(feed, vec![1.0]);
    Case {
        project,
        compressor,
        inlet,
        outlet,
        power,
    }
}

fn basis() -> CompressorSizingBasis {
    CompressorSizingBasis {
        capacity_margin_fraction: 0.25,
        driver_margin_fraction: 0.20,
        transmission_efficiency: 0.80,
        max_discharge_temperature_k: Some(320.0),
        aftercooler_target_temperature_k: Some(310.0),
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-10 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[test]
fn sizes_the_final_project_point_and_preserves_ordinary_results() {
    let Case {
        project,
        compressor,
        inlet,
        outlet,
        power,
    } = case(40.0, 2e5);
    let mut json: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    json["format_version"] = 4.into();
    let mut project = Project::from_json(&json.to_string()).unwrap();
    let package = project.package.prepare().unwrap();
    let ordinary = solve_project(&project, &package, |_| ControlFlow::Continue(()), 1).unwrap();
    let (results, screens) = solve_project_with_compressor_sizing(
        &project,
        &package,
        |_| ControlFlow::Continue(()),
        1,
        &BTreeMap::from([(compressor, basis())]),
    )
    .unwrap();
    assert_eq!(ordinary, results);

    let sized = screens[&compressor].as_ref().unwrap();
    let suction = &results.streams[&inlet];
    let discharged = results.streams[&outlet].state.as_ref().unwrap();
    let density = suction.state.as_ref().unwrap().phases[0].density_kg_m3;
    let power = results.energy_streams[&power].duty_w;
    close(sized.pressure_ratio, 2.0);
    close(
        sized.inlet_actual_flow_m3_s,
        suction.mass_flow_kg_s / density,
    );
    close(
        sized.design_inlet_actual_flow_m3_s,
        1.25 * suction.mass_flow_kg_s / density,
    );
    close(sized.design_molar_flow_mol_s, 50.0);
    close(sized.operating_compressor_shaft_power_w, power);
    close(sized.design_compressor_shaft_power_w, 1.25 * power);
    close(sized.design_driver_shaft_load_w, 1.5625 * power);
    close(sized.minimum_driver_nameplate_shaft_power_w, 1.875 * power);
    close(sized.discharge_temperature_k, discharged.temperature_k);
    close(
        sized.discharge_temperature_headroom_k.unwrap(),
        320.0 - discharged.temperature_k,
    );
    assert!(sized.discharge_temperature_headroom_k.unwrap() < 0.0);
    assert!(
        sized
            .diagnostics
            .iter()
            .any(|message| message.contains("exceeds"))
    );

    let cooled = package.package().tp(&[1.0], 310.0, 2e5).unwrap();
    let AftercoolerScreen::Estimated { heat_removed_w } = sized.aftercooler else {
        panic!(
            "expected an aftercooler duty estimate, got {:?}",
            sized.aftercooler
        );
    };
    close(
        heat_removed_w,
        50.0 * (discharged.enthalpy_j_mol - cooled.enthalpy()),
    );
    assert!(heat_removed_w > 0.0);

    project.results = Some(results);
    let saved = project.to_json().unwrap();
    assert!(!saved.contains("capacity_margin_fraction"));
    assert_eq!(Project::from_json(&saved).unwrap().results, project.results);
}

#[test]
fn invalid_basis_fields_are_reported_without_failing_the_simulation() {
    let Case {
        project,
        compressor,
        ..
    } = case(40.0, 2e5);
    let package = project.package.prepare().unwrap();
    let cases = [
        (
            "capacity_margin_fraction",
            CompressorSizingBasis {
                capacity_margin_fraction: -0.10,
                ..basis()
            },
        ),
        (
            "driver_margin_fraction",
            CompressorSizingBasis {
                driver_margin_fraction: f64::NAN,
                ..basis()
            },
        ),
        (
            "transmission_efficiency",
            CompressorSizingBasis {
                transmission_efficiency: 0.0,
                ..basis()
            },
        ),
        (
            "transmission_efficiency",
            CompressorSizingBasis {
                transmission_efficiency: 1.01,
                ..basis()
            },
        ),
        (
            "max_discharge_temperature_k",
            CompressorSizingBasis {
                max_discharge_temperature_k: Some(0.0),
                ..basis()
            },
        ),
        (
            "aftercooler_target_temperature_k",
            CompressorSizingBasis {
                aftercooler_target_temperature_k: Some(f64::INFINITY),
                ..basis()
            },
        ),
    ];
    for (field, invalid) in cases {
        let (_, screens) = solve_project_with_compressor_sizing(
            &project,
            &package,
            |_| ControlFlow::Continue(()),
            1,
            &BTreeMap::from([(compressor, invalid)]),
        )
        .unwrap();
        assert!(
            matches!(screens[&compressor], Err(CompressorSizingError::InvalidBasis { field: actual, .. }) if actual == field)
        );
    }
}

#[test]
fn zero_flow_and_unit_pressure_ratio_have_no_applicable_machine_point() {
    for (flow, pressure, message) in [(0.0, 2e5, "inlet flow"), (40.0, 1e5, "pressure ratio")] {
        let Case {
            project,
            compressor,
            ..
        } = case(flow, pressure);
        let package = project.package.prepare().unwrap();
        let (_, screens) = solve_project_with_compressor_sizing(
            &project,
            &package,
            |_| ControlFlow::Continue(()),
            1,
            &BTreeMap::from([(compressor, basis())]),
        )
        .unwrap();
        assert!(
            matches!(screens[&compressor], Err(CompressorSizingError::OutsideDomain(detail)) if detail.contains(message))
        );
    }
}

#[test]
fn missing_thermal_inputs_and_unusable_aftercooler_targets_are_explicit() {
    let Case {
        mut project,
        compressor,
        ..
    } = case(40.0, 2e5);
    project.package.components[0] = "propane".into();
    project.package.interaction_source = "Pure propane aftercooler test".into();
    let package = project.package.prepare().unwrap();
    for (target, reason) in [
        (None, None),
        (Some(500.0), Some("requires heating")),
        (Some(220.0), Some("single vapor or supercritical")),
        (Some(180.0), Some("outside package search interval")),
    ] {
        let basis = CompressorSizingBasis {
            max_discharge_temperature_k: None,
            aftercooler_target_temperature_k: target,
            ..basis()
        };
        let (_, screens) = solve_project_with_compressor_sizing(
            &project,
            &package,
            |_| ControlFlow::Continue(()),
            1,
            &BTreeMap::from([(compressor, basis)]),
        )
        .unwrap();
        let sized = screens[&compressor].as_ref().unwrap();
        assert!(sized.minimum_driver_nameplate_shaft_power_w > 0.0);
        assert!(sized.discharge_temperature_headroom_k.is_none());
        assert!(
            sized
                .diagnostics
                .iter()
                .any(|message| message.contains("No maximum"))
        );
        match (&sized.aftercooler, reason) {
            (AftercoolerScreen::NotSpecified, None) => {}
            (AftercoolerScreen::Unavailable { reason }, Some(expected)) => {
                assert!(reason.contains(expected), "{reason}");
            }
            other => panic!("unexpected cooling assessment: {other:?}"),
        }
    }
}

#[test]
fn aftercooler_uses_the_package_on_the_compressor_side_of_a_stream_cutter() {
    let Case {
        mut project,
        compressor,
        inlet,
        outlet,
        ..
    } = case(40.0, 2e5);
    let fs = &mut project.flowsheet;
    let original = fs.disconnect(inlet).unwrap();
    let cutter = fs.add_unit(UnitKind::StreamCutter);
    assert!(fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Alternate)
        },))
    ));
    fs.connect(original.from, PortRef::new(cutter, 0)).unwrap();
    fs.connect(PortRef::new(cutter, 1), original.to).unwrap();
    let package = project.package.prepare().unwrap();
    let (results, screens) = solve_project_with_compressor_sizing(
        &project,
        &package,
        |_| ControlFlow::Continue(()),
        1,
        &BTreeMap::from([(compressor, basis())]),
    )
    .unwrap();
    let sized = screens[&compressor].as_ref().unwrap();
    let discharge = results.streams[&outlet].state.as_ref().unwrap();
    let alternate = package.cutter_alternate().unwrap();
    let cooled = alternate.package().tp(&[1.0], 310.0, 2e5).unwrap();
    let AftercoolerScreen::Estimated { heat_removed_w } = sized.aftercooler else {
        panic!(
            "expected an aftercooler duty estimate, got {:?}",
            sized.aftercooler
        );
    };
    close(
        heat_removed_w,
        50.0 * (discharge.enthalpy_j_mol - cooled.enthalpy()),
    );
}
