//! Standalone flash vessels (#176, #177) through the project solver.

use std::ops::ControlFlow;

use flowsheet_core::units::MultiphaseSpec;
use flowsheet_core::units::multiphase::{
    DecanterLiquid, DecanterSizingBasis, DecanterSizingIssue, DecanterSpec,
    MultiphaseSeparatorSpec, SeparatorLiquidDensitySource, SizingIssue, ThreePhaseSeparatorSizing,
    ThreePhaseSeparatorSizingSpec,
};
use flowsheet_core::{PortRef, SeparatorThermal, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    PackageChoice, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};
use serde_json::{Value, json};
use thermo_data::PseudoComponentInput;

const FIXTURE: &str = include_str!("../../../validation/fixtures/vlle-v1.json");
const PETROLEUM_DECANT: &str =
    include_str!("../../../validation/fixtures/petroleum-decant-v1.json");
const PSEUDO_COMPONENTS: &str =
    include_str!("../../../validation/fixtures/pseudo-components-v1.json");
const FLOW: f64 = 5.0;

struct VesselLine {
    project: Project,
    feed: UnitId,
    vessel: UnitId,
    inlet: StreamId,
    outlets: Vec<StreamId>,
    duty: StreamId,
}

impl VesselLine {
    fn new(
        kind: UnitKind,
        package: PackageSelection,
        feed_fractions: Vec<f64>,
        temperature: f64,
        pressure: f64,
        flow: f64,
    ) -> Self {
        let mut project = Project::new(package);
        let fs = &mut project.flowsheet;
        let feed = fs.add_unit(UnitKind::Feed);
        fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(temperature),
                pressure_pa: Some(pressure),
                molar_flow_mol_s: Some(flow),
            },
        );
        project.feeds.insert(feed, feed_fractions);
        let vessel = fs.add_unit(kind);
        let inlet = fs
            .connect(PortRef::new(feed, 0), PortRef::new(vessel, 0))
            .unwrap();
        let last_outlet = if kind == UnitKind::Decanter { 2 } else { 3 };
        let outlets = (1..=last_outlet)
            .map(|port| {
                let product = fs.add_unit(UnitKind::Product);
                fs.connect(PortRef::new(vessel, port), PortRef::new(product, 0))
                    .unwrap()
            })
            .collect();
        let source = fs.add_unit(UnitKind::EnergySource);
        let duty = fs
            .connect(
                PortRef::new(source, 0),
                PortRef::new(vessel, last_outlet + 1),
            )
            .unwrap();
        Self {
            project,
            feed,
            vessel,
            inlet,
            outlets,
            duty,
        }
    }

    fn set(&mut self, thermal: SeparatorThermal, pressure_drop_pa: f64) {
        let fs = &mut self.project.flowsheet;
        let spec = MultiphaseSeparatorSpec {
            thermal,
            pressure_drop_pa,
            sizing: None,
        };
        let spec = match fs.unit(self.vessel).unwrap().kind {
            UnitKind::ThreePhaseSeparator => MultiphaseSpec::ThreePhaseSeparator(spec),
            UnitKind::Decanter => MultiphaseSpec::Decanter(DecanterSpec {
                vessel: spec,
                sizing: None,
            }),
            _ => unreachable!(),
        };
        assert!(fs.set_spec(self.vessel, UnitSpec::Multiphase(spec)));
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }

    fn set_sizing(&mut self, sizing: ThreePhaseSeparatorSizingSpec) {
        let fs = &mut self.project.flowsheet;
        let UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseSeparator(mut spec)) =
            fs.unit(self.vessel).unwrap().spec.clone()
        else {
            panic!("sizing requires a three-phase separator");
        };
        spec.sizing = Some(sizing);
        assert!(fs.set_spec(
            self.vessel,
            UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseSeparator(spec)),
        ));
    }

    fn check_balance(&self, solved: &ResultSet) {
        let unit = &solved.units[&self.vessel];
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-8);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 2e-9);
        assert_eq!(solved.energy_streams[&self.duty].duty_w, unit.duty_w);
    }

    fn fails_with(&self, expected: &str) {
        let error = self.solve().unwrap_err();
        assert_eq!(error.unit, Some(self.vessel), "{}", error.message);
        assert!(error.message.contains(expected), "{}", error.message);
    }

    fn has_spec_issue(&self, field: &str) {
        let vessel = self.project.flowsheet.unit(self.vessel).unwrap();
        assert!(vessel.issues().iter().any(|issue| issue.field == field));
        let error = self.solve().unwrap_err();
        assert!(error.message.contains(field), "{}", error.message);
    }
}

fn numbers(json: &Value) -> Vec<f64> {
    json.as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect()
}

fn close(actual: f64, expected: f64, tolerances: &Value) {
    let absolute = tolerances[0].as_f64().unwrap();
    let relative = tolerances[1].as_f64().unwrap();
    assert!(
        (actual - expected).abs() <= absolute + relative * expected.abs(),
        "actual {actual}, expected {expected}"
    );
}

fn check_phases(line: &VesselLine, result: &ResultSet, case: &Value, tolerances: &Value) {
    line.check_balance(result);
    let phases = case["phases"].as_array().unwrap();
    assert_eq!(line.outlets.len(), phases.len());
    for (stream, expected) in line.outlets.iter().zip(phases) {
        let outlet = &result.streams[stream];
        close(
            outlet.molar_flow_mol_s / FLOW,
            expected["fraction"].as_f64().unwrap(),
            &tolerances["fraction"],
        );
        let state = outlet.state.as_ref().unwrap();
        close(
            state.temperature_k,
            case["T"].as_f64().unwrap(),
            &tolerances["temperature"],
        );
        assert_eq!(state.pressure_pa, case["p"].as_f64().unwrap());
        assert_eq!(state.phases.len(), 1);
        assert_eq!(state.phases[0].fraction, 1.0);
        for (&actual, expected) in state
            .mole_fractions
            .iter()
            .zip(numbers(&expected["composition"]))
        {
            close(actual, expected, &tolerances["composition"]);
        }
        close(
            state.phases[0].density_kg_m3,
            expected["state"]["mass_density"].as_f64().unwrap(),
            &tolerances["mass_density"],
        );
        close(
            state.enthalpy_j_mol,
            expected["state"]["h"].as_f64().unwrap(),
            &tolerances["h"],
        );
    }
}

fn nrtl() -> PackageSelection {
    PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        vec!["water".into(), "1-butanol".into()],
        "",
    )
}

fn sizing_basis() -> ThreePhaseSeparatorSizingSpec {
    ThreePhaseSeparatorSizingSpec {
        vapor_k_m_s: 0.1,
        vapor_open_area_fraction: 0.8,
        light_retention_s: 120.0,
        heavy_retention_s: 180.0,
        light_working_depth_m: 0.5,
        heavy_working_depth_m: 0.6,
        vapor_flow_factor: 1.15,
        light_flow_factor: 1.2,
        heavy_flow_factor: 1.3,
        light_density_kg_m3: Some(550.0),
        heavy_density_kg_m3: Some(990.0),
    }
}

#[test]
fn project_solves_and_saves_optional_sizing_without_changing_phase_balances() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let case = &fixture["cubic_tp"][0];
    let pressure = case["p"].as_f64().unwrap();
    let mut package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "propane".into(), "water".into()],
        "Water-hydrocarbon VLLE fixture",
    );
    package.kij = case["kij"]
        .as_array()
        .unwrap()
        .iter()
        .map(numbers)
        .collect();
    let mut line = VesselLine::new(
        UnitKind::ThreePhaseSeparator,
        package,
        numbers(&case["z"]),
        500.0,
        pressure,
        FLOW,
    );
    line.set(SeparatorThermal::OutletTemperature(case["T"].as_f64()), 0.0);
    let baseline = line.solve().unwrap();
    assert_eq!(
        baseline.units[&line.vessel].three_phase_separator_sizing,
        None
    );

    let basis = sizing_basis();
    line.set_sizing(basis);
    line.project = Project::from_json(&line.project.to_json().unwrap()).unwrap();
    let result = line.solve().unwrap();
    line.check_balance(&result);
    let unit = &result.units[&line.vessel];
    let ThreePhaseSeparatorSizing::VerticalGravityHoldup(estimate) =
        unit.three_phase_separator_sizing.as_ref().unwrap()
    else {
        panic!("{:?}", unit.three_phase_separator_sizing);
    };
    for outlet in &line.outlets {
        assert_eq!(result.streams[outlet].state, baseline.streams[outlet].state);
        assert_eq!(
            result.streams[outlet].molar_flow_mol_s,
            baseline.streams[outlet].molar_flow_mol_s
        );
    }
    assert_eq!(unit.duty_w, baseline.units[&line.vessel].duty_w);
    let vapor = &result.streams[&line.outlets[0]];
    let light = &result.streams[&line.outlets[1]];
    let heavy = &result.streams[&line.outlets[2]];
    let expected_gas_flow = basis.vapor_flow_factor * vapor.mass_flow_kg_s
        / vapor.state.as_ref().unwrap().phases[0].density_kg_m3;
    assert!((estimate.vapor_design_flow_m3_s - expected_gas_flow).abs() < 1e-12);
    assert_eq!(
        estimate.light.density_source,
        SeparatorLiquidDensitySource::UserSpecified
    );
    let expected_light_volume =
        basis.light_retention_s * basis.light_flow_factor * light.mass_flow_kg_s
            / basis.light_density_kg_m3.unwrap();
    let expected_heavy_volume =
        basis.heavy_retention_s * basis.heavy_flow_factor * heavy.mass_flow_kg_s
            / basis.heavy_density_kg_m3.unwrap();
    assert!((estimate.light.required_working_volume_m3 - expected_light_volume).abs() < 1e-12);
    assert!((estimate.heavy.required_working_volume_m3 - expected_heavy_volume).abs() < 1e-12);
    assert_eq!(estimate.pressure_pa, pressure);
    line.project.results = Some(result.clone());
    let saved = Project::from_json(&line.project.to_json().unwrap()).unwrap();
    assert_eq!(
        saved.results.unwrap().units[&line.vessel].three_phase_separator_sizing,
        unit.three_phase_separator_sizing,
    );

    line.set_sizing(ThreePhaseSeparatorSizingSpec {
        heavy_density_kg_m3: None,
        ..basis
    });
    let result = line.solve().unwrap();
    let Some(ThreePhaseSeparatorSizing::VerticalGravityHoldup(estimate)) =
        &result.units[&line.vessel].three_phase_separator_sizing
    else {
        panic!(
            "{:?}",
            result.units[&line.vessel].three_phase_separator_sizing
        );
    };
    assert_eq!(
        estimate.heavy.density_source,
        SeparatorLiquidDensitySource::PackageEngineering
    );
    assert!(
        (estimate.heavy.design_flow_m3_s
            - basis.heavy_flow_factor
                * result.streams[&line.outlets[2]]
                    .engineering_liquid_volume_flow_m3_s
                    .unwrap())
        .abs()
            < 1e-12
    );

    line.set_sizing(ThreePhaseSeparatorSizingSpec {
        heavy_density_kg_m3: Some(500.0),
        ..basis
    });
    let result = line.solve().unwrap();
    line.check_balance(&result);
    assert!(matches!(
        &result.units[&line.vessel].three_phase_separator_sizing,
        Some(ThreePhaseSeparatorSizing::Unavailable(SizingIssue::OutsideDomain(reason)))
            if reason.contains("vapor density < light liquid density < heavy liquid density")
    ));
}

#[test]
fn sizing_diagnostics_keep_project_results_for_invalid_basis_and_absent_phases() {
    let mut line = VesselLine::new(
        UnitKind::ThreePhaseSeparator,
        nrtl(),
        vec![1.0, 0.0],
        310.0,
        2e5,
        FLOW,
    );
    let basis = sizing_basis();
    line.set_sizing(ThreePhaseSeparatorSizingSpec {
        light_flow_factor: 0.9,
        ..basis
    });
    let result = line.solve().unwrap();
    line.check_balance(&result);
    assert!(matches!(
        &result.units[&line.vessel].three_phase_separator_sizing,
        Some(ThreePhaseSeparatorSizing::Unavailable(SizingIssue::InvalidBasis(reason)))
            if reason.contains("light liquid flow factor")
    ));

    line.set_sizing(basis);
    let result = line.solve().unwrap();
    line.check_balance(&result);
    assert!(matches!(
        &result.units[&line.vessel].three_phase_separator_sizing,
        Some(ThreePhaseSeparatorSizing::Unavailable(SizingIssue::MissingData(reason)))
            if reason.contains("vapor")
    ));
}

#[test]
fn petroleum_decant_pr_reference_checks_cold_split_disappearance_and_duty() {
    let fixture: Value = serde_json::from_str(PETROLEUM_DECANT).unwrap();
    let cuts: Value = serde_json::from_str(PSEUDO_COMPONENTS).unwrap();
    let cut = cuts["species"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "pseudo:surrogate-n-decane")
        .unwrap();
    let number = |object: &Value, key: &str| object[key].as_f64().unwrap();
    let kij = number(&fixture, "kij");
    let package = PackageSelection::with_pseudo_components(
        PackageChoice::PengRobinson,
        vec!["water".into()],
        vec![PseudoComponentInput::new(
            cut["id"].as_str().unwrap(),
            number(cut, "normal_boiling_point_K"),
            number(cut, "specific_gravity_60F"),
        )],
        vec![vec![0.0, kij], vec![kij, 0.0]],
        "Explicit water/pseudo-component approximation from petroleum-v1, for implementation comparison",
    );
    let cold = number(&fixture, "condenser_temperature_K");
    let hot = number(&fixture, "inlet_temperature_K");
    let p = number(&fixture, "pressure_Pa");
    let tolerances: Value = serde_json::from_str::<Value>(FIXTURE).unwrap()["tolerances"].clone();
    for case in fixture["cases"].as_array().unwrap() {
        let mut line = VesselLine::new(
            UnitKind::Decanter,
            package.clone(),
            numbers(&case["feed"]),
            hot,
            p,
            FLOW,
        );
        line.set(SeparatorThermal::OutletTemperature(Some(cold)), 0.0);
        let result = line
            .solve()
            .unwrap_or_else(|e| panic!("{}: {}", case["id"], e.message));
        line.check_balance(&result);
        let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
        close(
            inlet.enthalpy_j_mol,
            number(&case["inlet"], "enthalpy_j_mol"),
            &tolerances["h"],
        );
        close(
            -result.energy_streams[&line.duty].duty_w / FLOW,
            number(case, "heat_removed_j_mol"),
            &tolerances["h"],
        );
        let liquids = case["liquids"].as_array().unwrap();
        for (k, stream) in line.outlets.iter().enumerate() {
            let outlet = &result.streams[stream];
            let Some(expected) = liquids.get(k) else {
                assert_eq!(outlet.molar_flow_mol_s, 0.0);
                assert!(outlet.state.is_none());
                continue;
            };
            close(
                outlet.molar_flow_mol_s / FLOW,
                number(expected, "fraction"),
                &tolerances["fraction"],
            );
            let state = outlet.state.as_ref().unwrap();
            assert_eq!(state.temperature_k, cold);
            assert_eq!(state.pressure_pa, p);
            for (&actual, expected) in state
                .mole_fractions
                .iter()
                .zip(numbers(&expected["composition"]))
            {
                close(actual, expected, &tolerances["composition"]);
            }
            assert_eq!(state.phases.len(), 1);
            close(
                state.phases[0].density_kg_m3,
                number(expected, "mass_density_kg_m3"),
                &tolerances["mass_density"],
            );
            close(
                state.enthalpy_j_mol,
                number(expected, "enthalpy_j_mol"),
                &tolerances["h"],
            );
        }

        line.project.results = Some(result);
        let saved = line.project.to_json().unwrap();
        assert_eq!(
            Project::from_json(&saved).unwrap().to_json().unwrap(),
            saved
        );
        line.set(SeparatorThermal::OutletTemperature(Some(hot)), 0.0);
        line.fails_with("vapor forms in the decanter");
    }
}

#[test]
fn cubic_three_phase_separator_matches_independent_tp_references() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in [&fixture["cubic_tp"][0], &fixture["cubic_tp"][2]] {
        let p = case["p"].as_f64().unwrap();
        let t = case["T"].as_f64().unwrap();
        let choice = match case["variant"].as_str().unwrap() {
            "PR" => PackageChoice::PengRobinson,
            "PR-BM" => PackageChoice::PengRobinsonBostonMathias,
            id => panic!("unexpected variant {id}"),
        };
        let mut package = PackageSelection::zero_interactions(
            choice,
            vec!["methane".into(), "propane".into(), "water".into()],
            "Explicit water-hydrocarbon approximation from the VLLE fixture",
        );
        package.kij = case["kij"]
            .as_array()
            .unwrap()
            .iter()
            .map(numbers)
            .collect();
        let drop = 1e5;
        let mut line = VesselLine::new(
            UnitKind::ThreePhaseSeparator,
            package,
            numbers(&case["z"]),
            500.0,
            p + drop,
            FLOW,
        );
        line.set(SeparatorThermal::OutletTemperature(Some(t)), drop);
        let result = line.solve().unwrap_or_else(|e| panic!("{}", e.message));
        check_phases(&line, &result, case, &fixture["tolerances"]);
        assert!(result.units[&line.vessel].duty_w < 0.0);
    }
}

#[test]
fn physical_nrtl_decanter_and_separator_match_tp_and_invariant_ph() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let tp = &fixture["physical_nrtl_tp"][0];
    let ph = &fixture["physical_nrtl_ph_invariant"][0];
    let feed_pressure = 120_000.0;
    let fractions = numbers(&tp["z"]);
    assert_eq!(fractions, numbers(&ph["z"]));
    let mut decanter = VesselLine::new(
        UnitKind::Decanter,
        nrtl(),
        fractions.clone(),
        395.0,
        feed_pressure,
        FLOW,
    );
    let drop = feed_pressure - tp["p"].as_f64().unwrap();
    decanter.set(SeparatorThermal::OutletTemperature(tp["T"].as_f64()), drop);
    let result = decanter.solve().unwrap_or_else(|e| panic!("{}", e.message));
    check_phases(&decanter, &result, tp, &fixture["tolerances"]);
    let inlet_h = result.streams[&decanter.inlet]
        .state
        .as_ref()
        .unwrap()
        .enthalpy_j_mol;
    decanter.project.results = Some(result);
    let saved = decanter.project.to_json().unwrap();
    assert_eq!(
        Project::from_json(&saved).unwrap().to_json().unwrap(),
        saved
    );

    let duty = FLOW * (ph["target_h"].as_f64().unwrap() - inlet_h);
    let drop = feed_pressure - ph["p"].as_f64().unwrap();
    let mut separator = VesselLine::new(
        UnitKind::ThreePhaseSeparator,
        nrtl(),
        fractions,
        395.0,
        feed_pressure,
        FLOW,
    );
    separator.set(SeparatorThermal::Duty(Some(duty)), drop);
    let result = separator
        .solve()
        .unwrap_or_else(|e| panic!("{}", e.message));
    check_phases(&separator, &result, ph, &fixture["tolerances"]);
    assert_eq!(result.units[&separator.vessel].duty_w, duty);

    decanter.set(SeparatorThermal::Duty(Some(duty)), drop);
    decanter.fails_with("vapor forms in the decanter");
}

#[test]
fn decanter_sizing_uses_solved_outlet_loads_and_round_trips_as_a_report() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let tp = &fixture["physical_nrtl_tp"][0];
    let pressure = tp["p"].as_f64().unwrap();
    let mut line = VesselLine::new(
        UnitKind::Decanter,
        nrtl(),
        numbers(&tp["z"]),
        395.0,
        pressure,
        FLOW,
    );
    line.set(SeparatorThermal::OutletTemperature(tp["T"].as_f64()), 0.0);
    let baseline = line.solve().unwrap();
    assert!(baseline.units[&line.vessel].decanter_sizing.is_none());
    let set_basis = |project: &mut Project, sizing| {
        assert!(project.flowsheet.set_spec(
            line.vessel,
            UnitSpec::Multiphase(MultiphaseSpec::Decanter(DecanterSpec {
                vessel: MultiphaseSeparatorSpec {
                    thermal: SeparatorThermal::OutletTemperature(tp["T"].as_f64()),
                    pressure_drop_pa: 0.0,
                    sizing: None,
                },
                sizing: Some(sizing),
            })),
        ));
    };
    let mut basis = DecanterSizingBasis {
        continuous_phase: Some(DecanterLiquid::Heavy),
        settling_velocity_m_s: Some(0.005),
        light_holdup_s: Some(60.0),
        heavy_holdup_s: Some(120.0),
        load_factor: Some(1.25),
        area_factor: Some(1.5),
        light_density_kg_m3: None,
        heavy_density_kg_m3: None,
    };
    set_basis(&mut line.project, basis);
    assert!(matches!(
        line.solve().unwrap().units[&line.vessel].decanter_sizing.as_ref(),
        Some(Err(DecanterSizingIssue::MissingData(message))) if message.contains("engineering density")
    ));

    basis.light_density_kg_m3 = Some(800.0);
    basis.heavy_density_kg_m3 = Some(1000.0);
    set_basis(&mut line.project, basis);
    let solved = line.solve().unwrap();
    line.check_balance(&solved);
    let flash = &solved.units[&line.vessel];
    assert_eq!(flash.duty_w, baseline.units[&line.vessel].duty_w);
    assert_eq!(
        flash.scaled_energy_residual,
        baseline.units[&line.vessel].scaled_energy_residual
    );
    assert_ne!(flash.fingerprint, baseline.units[&line.vessel].fingerprint);
    let estimate = flash.decanter_sizing.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(
        estimate.method,
        "Ideal horizontal gravity settling (FEL-1/FEL-2)"
    );
    assert_eq!(estimate.dispersed_phase, DecanterLiquid::Light);
    for (id, sizing_load) in line.outlets.iter().zip([&estimate.light, &estimate.heavy]) {
        let outlet = &solved.streams[id];
        assert_eq!(outlet.state, baseline.streams[id].state);
        assert_eq!(
            outlet.molar_flow_mol_s,
            baseline.streams[id].molar_flow_mol_s
        );
        assert_eq!(
            sizing_load.design_volumetric_flow_m3_s,
            outlet.mass_flow_kg_s / sizing_load.density_kg_m3 * 1.25,
        );
    }
    assert_eq!(
        estimate.required_interface_area_m2,
        estimate.heavy.design_volumetric_flow_m3_s / 0.005 * 1.5,
    );
    line.project.results = Some(solved);
    let saved = line.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    line.project = reopened;
    basis.heavy_density_kg_m3 = basis.light_density_kg_m3;
    set_basis(&mut line.project, basis);
    assert!(matches!(
        line.solve().unwrap().units[&line.vessel].decanter_sizing.as_ref(),
        Some(Err(DecanterSizingIssue::OutsideDomain(message))) if message.contains("density")
    ));

    basis.heavy_density_kg_m3 = Some(1000.0);
    basis.settling_velocity_m_s = Some(0.0);
    set_basis(&mut line.project, basis);
    assert!(matches!(
        line.solve().unwrap().units[&line.vessel].decanter_sizing.as_ref(),
        Some(Err(DecanterSizingIssue::InvalidBasis(message))) if message.contains("settling velocity")
    ));

    basis.settling_velocity_m_s = Some(0.005);
    set_basis(&mut line.project, basis);
    line.project.feeds.insert(line.feed, vec![1.0, 0.0]);
    let single_liquid = line.solve().unwrap();
    line.check_balance(&single_liquid);
    assert!(matches!(
        single_liquid.units[&line.vessel].decanter_sizing.as_ref(),
        Some(Err(DecanterSizingIssue::OutsideDomain(message))) if message.contains("heavy liquid outlet")
    ));
}

#[test]
fn legacy_project_records_keep_ports_and_send_one_liquid_to_light_outlet() {
    for (kind, record) in [
        (UnitKind::ThreePhaseSeparator, "three_phase_separator"),
        (UnitKind::Decanter, "decanter"),
    ] {
        assert!(kind.calculation_planned());
        let mut line = VesselLine::new(kind, nrtl(), vec![1.0, 0.0], 310.0, 2e5, FLOW);
        line.set(SeparatorThermal::Duty(Some(100.0)), 1e5);
        let mut saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        assert_eq!(saved["format_version"], 5);
        let vessel = saved["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|unit| unit["kind"] == record)
            .unwrap();
        vessel["spec"]["unit"] = json!({"kind": record});
        let legacy = Project::from_json(&saved.to_string()).unwrap();
        assert_eq!(
            legacy.flowsheet.unit(line.vessel).unwrap().spec,
            kind.default_spec()
        );
        for stream in line.project.flowsheet.streams() {
            assert_eq!(legacy.flowsheet.stream(stream.id).unwrap(), stream);
        }
        line.project = legacy;
        for drop in [0.0, 25_000.0] {
            line.set(SeparatorThermal::Adiabatic, drop);
            let result = line.solve().unwrap_or_else(|e| panic!("{}", e.message));
            line.check_balance(&result);
            assert_eq!(
                result.units[&line.vessel].three_phase_separator_sizing,
                None
            );
            assert!(result.units[&line.vessel].decanter_sizing.is_none());
            let light = usize::from(kind == UnitKind::ThreePhaseSeparator);
            for (index, id) in line.outlets.iter().enumerate() {
                let stream = &result.streams[id];
                if index == light {
                    assert_eq!(stream.molar_flow_mol_s, FLOW);
                    assert_eq!(stream.state.as_ref().unwrap().pressure_pa, 2e5 - drop);
                } else {
                    assert_eq!(stream.molar_flow_mol_s, 0.0);
                    assert!(stream.state.is_none());
                }
            }
            assert_eq!(result.units[&line.vessel].duty_w, 0.0);
        }
    }
}

#[test]
fn nonliquid_single_phases_use_the_separator_vapor_outlet() {
    let package = PackageSelection::zero_interactions(
        PackageChoice::SoaveRedlichKwong,
        vec!["methane".into()],
        "Pure methane for single-phase vessel routing",
    );
    for (pressure, expected, failure) in [
        (1e5, "vapor", "vapor forms"),
        (5e6, "supercritical", "supercritical phase forms"),
    ] {
        let separator = VesselLine::new(
            UnitKind::ThreePhaseSeparator,
            package.clone(),
            vec![1.0],
            310.0,
            pressure,
            FLOW,
        );
        let result = separator
            .solve()
            .unwrap_or_else(|e| panic!("{}", e.message));
        separator.check_balance(&result);
        let vapor = &result.streams[&separator.outlets[0]];
        assert_eq!(vapor.molar_flow_mol_s, FLOW);
        assert_eq!(vapor.state.as_ref().unwrap().phases[0].label, expected);
        for id in &separator.outlets[1..] {
            assert!(result.streams[id].state.is_none());
        }
        let decanter = VesselLine::new(
            UnitKind::Decanter,
            package.clone(),
            vec![1.0],
            310.0,
            pressure,
            FLOW,
        );
        decanter.fails_with(failure);
    }
}

#[test]
fn unsupported_packages_and_invalid_vessel_settings_fail_at_the_unit() {
    for kind in [UnitKind::ThreePhaseSeparator, UnitKind::Decanter] {
        let mut line = VesselLine::new(kind, nrtl(), vec![1.0, 0.0], 310.0, 2e5, FLOW);
        line.set(SeparatorThermal::Adiabatic, -1.0);
        line.has_spec_issue("pressure drop");
        line.set(SeparatorThermal::OutletTemperature(None), 0.0);
        line.has_spec_issue("outlet temperature");
        line.set(SeparatorThermal::Duty(None), 0.0);
        line.has_spec_issue("duty");
        line.set(SeparatorThermal::Adiabatic, 2e5);
        line.fails_with("nonpositive absolute outlet pressure");
        line.set(SeparatorThermal::OutletTemperature(Some(900.0)), 0.0);
        line.fails_with("package search interval");

        line.project.package = PackageSelection::default_for(
            PackageChoice::Gerg2008,
            vec!["methane".into(), "ethane".into()],
            "",
        );
        line.set(SeparatorThermal::Adiabatic, 0.0);
        line.fails_with("VLLE/LLE");
    }
}

#[test]
fn empty_vessels_report_zero_duty_and_reject_nonzero_duty() {
    for kind in [UnitKind::ThreePhaseSeparator, UnitKind::Decanter] {
        let mut line = VesselLine::new(kind, nrtl(), vec![1.0, 0.0], 310.0, 2e5, 0.0);
        line.set(SeparatorThermal::Duty(Some(0.0)), 0.0);
        let result = line.solve().unwrap_or_else(|e| panic!("{}", e.message));
        line.check_balance(&result);
        for outlet in &line.outlets {
            assert_eq!(result.streams[outlet].molar_flow_mol_s, 0.0);
            assert!(result.streams[outlet].state.is_none());
        }
        line.set(SeparatorThermal::Duty(Some(-100.0)), 0.0);
        line.fails_with("nonzero specified duty requires positive inlet flow");
    }
}

#[test]
fn recycle_rejects_nonzero_duty_on_a_vessel_that_converges_to_empty() {
    for kind in [UnitKind::ThreePhaseSeparator, UnitKind::Decanter] {
        let mut line = VesselLine::new(kind, nrtl(), vec![1.0, 0.0], 310.0, 2e5, FLOW);
        let fs = &mut line.project.flowsheet;
        let mixer = fs.add_unit(UnitKind::Mixer);
        let splitter = fs.add_unit(UnitKind::Splitter);
        let product = fs.stream(line.outlets[0]).unwrap().to.unit;
        fs.set_spec(
            splitter,
            UnitSpec::Splitter {
                fraction_to_first: Some(0.0),
            },
        );
        fs.disconnect(line.inlet);
        fs.disconnect(line.outlets[0]);
        for (from, out, to, inlet) in [
            (line.feed, 0, mixer, 0),
            (line.vessel, 1, mixer, 1),
            (mixer, 2, splitter, 0),
            (splitter, 1, line.vessel, 0),
            (splitter, 2, product, 0),
        ] {
            fs.connect(PortRef::new(from, out), PortRef::new(to, inlet))
                .unwrap();
        }
        let result = line.solve().unwrap_or_else(|e| panic!("{}", e.message));
        assert!(result.recycle.is_some());
        line.check_balance(&result);
        line.set(SeparatorThermal::Duty(Some(100.0)), 0.0);
        line.fails_with("nonzero specified duty requires positive inlet flow");
    }
}
