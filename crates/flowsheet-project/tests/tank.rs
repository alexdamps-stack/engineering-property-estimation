//! #178 steady-state tank through project persistence and the normal solver.
use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{TankGeometry, TankSizing, TankSizingSpec, TankSpec};
use flowsheet_core::{PortRef, SeparatorThermal, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, PackageChoice, PackageSelection, Project, ResultSet, SolveFailure,
    solve_project,
};
use serde_json::Value;

struct TankLine {
    project: Project,
    tank: UnitId,
    inlet: StreamId,
    outlet: StreamId,
    energy: StreamId,
}

fn line(package: PackageSelection, z: Vec<f64>, t: f64, p: f64, n: f64) -> TankLine {
    let mut project = Project::new(package);
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(t),
            pressure_pa: Some(p),
            molar_flow_mol_s: Some(n),
        },
    );
    project.feeds.insert(feed, z);
    let tank = fs.add_unit(UnitKind::Tank);
    let product = fs.add_unit(UnitKind::Product);
    let source = fs.add_unit(UnitKind::EnergySource);
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(tank, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(tank, 1), PortRef::new(product, 0))
        .unwrap();
    let energy = fs
        .connect(PortRef::new(source, 0), PortRef::new(tank, 2))
        .unwrap();
    TankLine {
        project,
        tank,
        inlet,
        outlet,
        energy,
    }
}

fn binary_line(n: f64) -> TankLine {
    line(
        PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into(), "propane".into()],
            "explicit zero-interaction approximation for the binary tank test",
        ),
        vec![0.5, 0.5],
        250.0,
        3e6,
        n,
    )
}

impl TankLine {
    fn set(&mut self, thermal: SeparatorThermal, pressure_drop_pa: f64) {
        self.project.flowsheet.set_spec(
            self.tank,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(TankSpec {
                thermal,
                pressure_drop_pa,
                sizing: None,
            })),
        );
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }

    fn size(&mut self, sizing: TankSizingSpec) {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(mut spec)) =
            self.project.flowsheet.unit(self.tank).unwrap().spec.clone()
        else {
            unreachable!()
        };
        spec.sizing = Some(sizing);
        self.project.flowsheet.set_spec(
            self.tank,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(spec)),
        );
    }

    fn check_balances(&self, r: &ResultSet) {
        let inlet = &r.streams[&self.inlet];
        let outlet = &r.streams[&self.outlet];
        assert_eq!(outlet.molar_flow_mol_s, inlet.molar_flow_mol_s);
        if inlet.molar_flow_mol_s > 0.0 {
            assert_eq!(
                outlet.state.as_ref().map(|s| &s.mole_fractions),
                inlet.state.as_ref().map(|s| &s.mole_fractions)
            );
        } else {
            assert!(outlet.state.is_none());
        }
        let u = &r.units[&self.tank];
        assert_eq!(r.energy_streams[&self.energy].duty_w, u.duty_w);
        assert!(u.max_scaled_component_residual.unwrap() <= 1e-8);
        assert!(u.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn adiabatic_tank_with_pressure_drop_matches_independent_isenthalpic_outlet() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../validation/fixtures/process-v1.json")).unwrap();
    for c in fixture["cases"].as_array().unwrap() {
        // The reference valve and adiabatic tank use the same balances for
        // a single outlet and assigned pressure loss.
        let streams = c["streams"].as_array().unwrap();
        let inlet = streams.iter().find(|s| s["id"] == "cool").unwrap();
        let outlet = streams.iter().find(|s| s["id"] == "expand").unwrap();
        let variant = if c["variant"] == "PR" {
            CubicVariantChoice::PengRobinson
        } else {
            CubicVariantChoice::PengRobinsonBostonMathias
        };
        let package = PackageSelection::zero_interactions(
            variant,
            inlet["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_str().unwrap().into())
                .collect(),
            "matched zero-interaction approximation from the independent process fixture",
        );
        let mut tank = line(
            package,
            inlet["z"].as_array().unwrap().iter().map(number).collect(),
            number(&inlet["T"]),
            number(&inlet["p"]),
            number(&inlet["flow_mol_per_s"]),
        );
        tank.set(
            SeparatorThermal::Adiabatic,
            number(&inlet["p"]) - number(&outlet["p"]),
        );
        let r = tank.solve().unwrap();
        tank.check_balances(&r);
        assert_eq!(r.units[&tank.tank].duty_w, 0.0);
        let state = r.streams[&tank.outlet].state.as_ref().unwrap();
        let close = |key: &str, actual: f64, expected: f64| {
            let b = &fixture["tolerances"][key];
            let limit = number(&b[0]) + number(&b[1]) * expected.abs();
            assert!(
                (actual - expected).abs() <= limit,
                "{key}: {actual} vs {expected}"
            );
        };
        assert_eq!(state.pressure_pa, number(&outlet["p"]));
        close("temperature_K", state.temperature_k, number(&outlet["T"]));
        close(
            "enthalpy_J_per_mol",
            state.enthalpy_j_mol,
            number(&outlet["target_h"]),
        );
        close(
            "phase_fraction",
            state.vapor_fraction.unwrap(),
            number(&outlet["vapor_fraction"]),
        );
    }
}

#[test]
fn outlet_temperature_and_signed_duty_round_trip_in_v4() {
    let mut tank = binary_line(10.0);
    for setpoint in [225.0, 340.0] {
        tank.set(SeparatorThermal::OutletTemperature(Some(setpoint)), 0.0);
        let r = tank.solve().unwrap();
        tank.check_balances(&r);
        let q = r.units[&tank.tank].duty_w;
        assert_eq!(q.signum(), (setpoint - 250.0).signum());
        assert_eq!(
            r.streams[&tank.outlet]
                .state
                .as_ref()
                .unwrap()
                .temperature_k,
            setpoint
        );
        tank.set(SeparatorThermal::Duty(Some(q)), 0.0);
        let json = tank.project.to_json().unwrap();
        tank.project = Project::from_json(&json).unwrap();
        assert_eq!(tank.project.to_json().unwrap(), json);
        let r = tank.solve().unwrap();
        tank.check_balances(&r);
        assert_eq!(r.units[&tank.tank].duty_w, q);
        let t = r.streams[&tank.outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k;
        assert!((t - setpoint).abs() < 2e-6, "{t} vs {setpoint}");
    }
}

#[test]
fn legacy_tank_keeps_inlet_state_and_zero_flow_gives_zero_duty() {
    let mut tank = binary_line(10.0);
    let mut json: Value = serde_json::from_str(&tank.project.to_json().unwrap()).unwrap();
    let legacy = json["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "tank")
        .unwrap();
    legacy["spec"]["unit"] = serde_json::json!({"kind": "tank"});
    tank.project = Project::from_json(&json.to_string()).unwrap();
    let r = tank.solve().unwrap();
    tank.check_balances(&r);
    assert_eq!(r.streams[&tank.outlet].state, r.streams[&tank.inlet].state);
    assert_eq!(r.units[&tank.tank].tank_sizing, None);
    tank.project.results = Some(r);
    let saved = tank.project.to_json().unwrap();
    assert!(!saved.contains("tank_sizing"));
    assert_eq!(
        Project::from_json(&saved).unwrap().results,
        tank.project.results
    );

    let mut empty = binary_line(0.0);
    empty.set(SeparatorThermal::Duty(Some(100.0)), 0.0);
    let r = empty.solve().unwrap();
    assert_eq!(r.streams[&empty.outlet].molar_flow_mol_s, 0.0);
    assert_eq!(r.streams[&empty.outlet].state, None);
    assert_eq!(r.energy_streams[&empty.energy].duty_w, 0.0);
    assert!(r.units[&empty.tank].warnings[0].contains("Zero inlet flow"));
}

fn pure_line(component: &str, t: f64, p: f64) -> TankLine {
    line(
        PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec![component.into()],
            "single-component tank sizing test",
        ),
        vec![1.0],
        t,
        p,
        10.0,
    )
}

fn capacity_basis() -> TankSizingSpec {
    TankSizingSpec {
        interval_s: Some(3600.0),
        working_fill_fraction: Some(0.8),
        geometry: None,
    }
}

#[test]
fn sizing_uses_solved_outlet_density_and_only_prescribed_geometry() {
    let mut tank = pure_line("propane", 285.0, 3e6);
    tank.set(SeparatorThermal::OutletTemperature(Some(260.0)), 1e6);
    let baseline = tank.solve().unwrap();
    let basis = capacity_basis();
    tank.size(basis);
    let r = tank.solve().unwrap();
    tank.check_balances(&r);
    let outlet = &r.streams[&tank.outlet];
    let prior_outlet = &baseline.streams[&tank.outlet];
    assert_eq!(outlet.state, prior_outlet.state);
    assert_eq!(outlet.molar_flow_mol_s, prior_outlet.molar_flow_mol_s);
    assert_ne!(outlet.fingerprint, prior_outlet.fingerprint);
    assert_eq!(
        r.energy_streams[&tank.energy].duty_w,
        baseline.energy_streams[&tank.energy].duty_w
    );
    let TankSizing::Calculated(values) = r.units[&tank.tank].tank_sizing.as_ref().unwrap() else {
        panic!("{:?}", r.units[&tank.tank].tank_sizing);
    };
    let phase = &outlet.state.as_ref().unwrap().phases[0];
    let rho = phase
        .engineering_liquid_density
        .as_ref()
        .unwrap()
        .density_kg_m3
        .unwrap();
    let flow = outlet.mass_flow_kg_s / rho;
    let close = |actual: f64, expected: f64| assert!((actual - expected).abs() <= 1e-12 * expected);
    close(values.outlet_liquid_flow_m3_s, flow);
    close(values.working_volume_m3, flow * 3600.0);
    close(values.total_volume_m3 * 0.8, values.working_volume_m3);
    assert!(values.density_basis.starts_with("COSTALD"));
    assert_eq!(values.density_validity, "within declared domain");
    assert_eq!(values.vertical_flat_end_cylinder, None);

    tank.size(TankSizingSpec {
        geometry: Some(TankGeometry::VerticalFlatEndCylinder {
            inside_diameter_m: Some(2.0),
        }),
        ..basis
    });
    let json = tank.project.to_json().unwrap();
    tank.project = Project::from_json(&json).unwrap();
    assert_eq!(tank.project.to_json().unwrap(), json);
    let r = tank.solve().unwrap();
    let TankSizing::Calculated(values) = r.units[&tank.tank].tank_sizing.as_ref().unwrap() else {
        panic!("{:?}", r.units[&tank.tank].tank_sizing);
    };
    let dimensions = values.vertical_flat_end_cylinder.unwrap();
    assert_eq!(dimensions.inside_diameter_m, 2.0);
    close(
        dimensions.inside_height_m * std::f64::consts::PI,
        values.total_volume_m3,
    );
    tank.project.results = Some(r);
    let loaded = Project::from_json(&tank.project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.results, tank.project.results);
}

fn check_sizing_issue(tank: &TankLine, message: &str) {
    let r = tank.solve().unwrap();
    tank.check_balances(&r);
    let Some(TankSizing::Unavailable { reason }) = &r.units[&tank.tank].tank_sizing else {
        panic!("{:?}", r.units[&tank.tank].tank_sizing);
    };
    assert!(reason.contains(message), "{reason}");
}

#[test]
fn incomplete_and_invalid_sizing_inputs_preserve_the_solved_balance() {
    let mut tank = pure_line("propane", 260.0, 3e6);
    for (basis, message) in [
        (TankSizingSpec::default(), "interval (s) is required"),
        (
            TankSizingSpec {
                interval_s: Some(0.0),
                ..capacity_basis()
            },
            "interval (s) must be finite and positive",
        ),
        (
            TankSizingSpec {
                working_fill_fraction: Some(1.01),
                ..capacity_basis()
            },
            "must be at most 1",
        ),
        (
            TankSizingSpec {
                working_fill_fraction: Some(f64::NAN),
                ..capacity_basis()
            },
            "fill fraction must be finite and positive",
        ),
        (
            TankSizingSpec {
                geometry: Some(TankGeometry::VerticalFlatEndCylinder {
                    inside_diameter_m: Some(-1.0),
                }),
                ..capacity_basis()
            },
            "Inside diameter (m) must be finite and positive",
        ),
    ] {
        tank.size(basis);
        check_sizing_issue(&tank, message);
    }
    tank.size(TankSizingSpec {
        interval_s: Some(f64::INFINITY),
        ..capacity_basis()
    });
    assert!(tank.project.to_json().is_err());
}

#[test]
fn sizing_reports_empty_vapor_mixed_and_out_of_domain_outlets() {
    let mut empty = binary_line(0.0);
    empty.size(capacity_basis());
    check_sizing_issue(&empty, "positive outlet throughput");

    let mut vapor = pure_line("methane", 300.0, 1e5);
    vapor.size(capacity_basis());
    check_sizing_issue(&vapor, "single liquid phase");

    let mut mixed = binary_line(10.0);
    mixed.size(capacity_basis());
    check_sizing_issue(&mixed, "single liquid phase");

    let mut outside = pure_line("water", 300.0, 1.2e7);
    outside.size(capacity_basis());
    check_sizing_issue(&outside, "outside validity domain");
}

#[test]
fn sizing_reports_packages_without_engineering_liquid_density() {
    let package = PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        vec!["methanol".into(), "water".into()],
        "",
    );
    let mut tank = line(package, vec![0.5, 0.5], 300.0, 1e5, 10.0);
    tank.size(capacity_basis());
    check_sizing_issue(&tank, "unsupported");
}

#[test]
fn invalid_pressure_drop_and_unset_thermal_spec_fail() {
    let mut tank = binary_line(10.0);
    tank.set(SeparatorThermal::Adiabatic, 3e6);
    let error = tank.solve().unwrap_err();
    assert_eq!(error.unit, Some(tank.tank));
    assert!(
        error
            .message
            .contains("nonpositive absolute outlet pressure")
    );

    tank.set(SeparatorThermal::OutletTemperature(None), 0.0);
    assert!(
        tank.solve()
            .unwrap_err()
            .message
            .contains("outlet temperature")
    );

    tank.set(SeparatorThermal::Duty(Some(f64::NAN)), 0.0);
    assert!(tank.project.to_json().is_err());
}
