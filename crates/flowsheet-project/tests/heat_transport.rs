//! Heat-transfer modes through the normal solver and version 4 records.
use std::ops::ControlFlow;

use flowsheet_core::units::heat_transport::{
    AirCoolerAirSide, AirCoolerFanRating, AirCoolerSpec, AirCoolerThermal, FiredHeaterSizingSpec,
    FiredHeaterSpec, FuelHeatingValueBasis, PipeFlowModel, PipeSegmentSpec,
};
use flowsheet_core::units::simple_logical::{
    AuditDirection::{In, Out},
    AuditReference, AuditSource, BalanceSpec,
};
use flowsheet_core::units::{HeatTransportSpec, SimpleLogicalSpec};
use flowsheet_core::{
    EnergySourceDuty, ExchangerSpec, PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, PackageChoice, PackageSelection, Project, ResultSet, SolveFailure,
    solve_project,
};
use property_packages::SaturationKind;
use serde_json::{Value, json};

struct ProcessLine {
    project: Project,
    unit: UnitId,
    source: UnitId,
    inlet: StreamId,
    outlet: StreamId,
    energy: StreamId,
}

impl ProcessLine {
    fn new(kind: UnitKind, package: PackageSelection, z: Vec<f64>, t: f64, p: f64, n: f64) -> Self {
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
        let unit = fs.add_unit(kind);
        let product = fs.add_unit(UnitKind::Product);
        let source = fs.add_unit(UnitKind::EnergySource);
        let inlet = fs
            .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
            .unwrap();
        let outlet = fs
            .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
            .unwrap();
        let energy = fs
            .connect(PortRef::new(source, 0), PortRef::new(unit, 2))
            .unwrap();
        Self {
            project,
            unit,
            source,
            inlet,
            outlet,
            energy,
        }
    }

    fn air(n: f64) -> Self {
        Self::new(
            UnitKind::AirCooler,
            PackageSelection::zero_interactions(
                CubicVariantChoice::PengRobinson,
                vec!["methane".into()],
                "single-component air-cooler test",
            ),
            vec![1.0],
            360.0,
            2e6,
            n,
        )
    }

    fn set(&mut self, spec: HeatTransportSpec) {
        self.project
            .flowsheet
            .set_spec(self.unit, UnitSpec::HeatTransport(spec));
    }

    fn source(&mut self, duty: EnergySourceDuty) {
        self.project
            .flowsheet
            .set_spec(self.source, UnitSpec::EnergySource { duty });
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }

    fn check_balances(&self, result: &ResultSet) {
        let inlet = &result.streams[&self.inlet];
        let outlet = &result.streams[&self.outlet];
        assert_eq!(outlet.molar_flow_mol_s, inlet.molar_flow_mol_s);
        if inlet.molar_flow_mol_s > 0.0 {
            assert_eq!(
                outlet.state.as_ref().unwrap().mole_fractions,
                inlet.state.as_ref().unwrap().mole_fractions,
            );
        }
        let unit = &result.units[&self.unit];
        assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
        assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }

    fn reopen(&mut self) {
        let saved = self.project.to_json().unwrap();
        self.project = Project::from_json(&saved).unwrap();
        assert_eq!(self.project.to_json().unwrap(), saved);
    }
}

fn specified_air(flow: f64, power: f64) -> AirCoolerAirSide {
    AirCoolerAirSide::Specified {
        air_mass_flow_kg_s: Some(flow),
        fan_power_w: power,
    }
}

#[test]
fn air_cooler_rated_fan_round_trips_and_reports_shaft_work() {
    let mut line = ProcessLine::air(25.0);
    let mut rating = AirCoolerFanRating {
        ambient_pressure_pa: Some(86_115.0),
        reference_density_kg_m3: Some(1.2),
        low_flow_m3_s: Some(4.0),
        low_flow_total_pressure_pa: Some(300.0),
        high_flow_m3_s: Some(12.0),
        high_flow_total_pressure_pa: Some(100.0),
        reference_flow_area_m2: Some(0.8),
        total_loss_coefficient: Some(4.0),
        total_efficiency: Some(0.6),
    };
    let mut spec = AirCoolerSpec {
        ambient_temperature_k: Some(300.0),
        thermal: AirCoolerThermal::Ua(Some(900.0)),
        air_side: AirCoolerAirSide::FanRating(Box::new(rating.clone())),
        ..Default::default()
    };
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    line.reopen();
    assert_eq!(
        line.project.flowsheet.unit(line.unit).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(spec.clone()))
    );
    let rated = line.solve().unwrap();
    line.check_balances(&rated);
    let fan_power = rated.energy_streams[&line.energy].duty_w;
    assert!((fan_power - 2_214.195_991_780_71).abs() < 1e-8);

    let mut saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
    assert_eq!(saved["format_version"], 5);
    let unit = saved["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "air_cooler")
        .unwrap();
    assert_eq!(
        unit["spec"]["unit"]["fan_rating"]["reference_flow_area_m2"],
        0.8
    );
    unit["spec"]["unit"]["air_mass_flow_kg_s"] = json!(5.0);
    assert!(
        Project::from_json(&saved.to_string())
            .unwrap_err()
            .to_string()
            .contains("conflicts")
    );

    spec.air_side = specified_air(7.519_213_730_733_139, fan_power);
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    assert!(!line.project.to_json().unwrap().contains("fan_rating"));
    let specified = line.solve().unwrap();
    assert!((rated.units[&line.unit].duty_w - specified.units[&line.unit].duty_w).abs() < 1e-6);

    rating.total_efficiency = Some(f64::NAN);
    spec.air_side = AirCoolerAirSide::FanRating(Box::new(rating));
    line.set(HeatTransportSpec::AirCooler(spec));
    assert!(line.project.to_json().is_err());
}

#[test]
fn air_cooler_keeps_process_duty_and_fan_work_separate() {
    let mut line = ProcessLine::air(25.0);
    let mut spec = AirCoolerSpec {
        thermal: AirCoolerThermal::OutletTemperature(Some(320.0)),
        pressure_drop_pa: 20_000.0,
        ambient_temperature_k: Some(300.0),
        air_side: specified_air(5.0, 250.0),
    };
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    line.reopen();
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
    assert_eq!(outlet.temperature_k, 320.0);
    assert_eq!(outlet.pressure_pa, 1_980_000.0);
    let duty = result.units[&line.unit].duty_w;
    assert!(duty < 0.0);
    assert_eq!(result.energy_streams[&line.energy].duty_w, 250.0);
    let air_t = spec.air_outlet_temperature_k(duty).unwrap();
    let air_gain = 5_025.0 * (air_t - 300.0);
    assert!((air_gain + duty - 250.0).abs() < 1e-8);
    line.project.results = Some(result);
    line.reopen();
    let saved = line.project.results.take().unwrap();
    assert_eq!(saved.units[&line.unit].duty_w, duty);
    assert_eq!(saved.energy_streams[&line.energy].duty_w, 250.0);

    spec.thermal = AirCoolerThermal::Duty(Some(duty));
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    line.reopen();
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let t = result.streams[&line.outlet]
        .state
        .as_ref()
        .unwrap()
        .temperature_k;
    assert!((t - 320.0).abs() <= 2e-6, "{t}");
    line.source(EnergySourceDuty::Specified(Some(250.0)));
    assert!(line.solve().is_err());

    spec.thermal = AirCoolerThermal::OutletTemperature(Some(290.0));
    line.source(EnergySourceDuty::Calculated);
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    assert_eq!(line.solve().unwrap_err().unit, Some(line.unit));
    spec.thermal = AirCoolerThermal::OutletTemperature(Some(320.0));
    spec.air_side = specified_air(0.001, 250.0);
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    assert_eq!(line.solve().unwrap_err().unit, Some(line.unit));
    spec.air_side = specified_air(0.001, f64::INFINITY);
    line.set(HeatTransportSpec::AirCooler(spec));
    assert!(line.project.to_json().is_err());
}

#[test]
fn air_cooler_fixed_approaches_round_trip_and_keep_fan_heat_separate() {
    let mut line = ProcessLine::air(25.0);
    let base = AirCoolerSpec {
        pressure_drop_pa: 20_000.0,
        ambient_temperature_k: Some(300.0),
        air_side: specified_air(1.0, 502.5),
        ..Default::default()
    };
    for thermal in [
        AirCoolerThermal::HotEndApproach(Some(40.0)),
        AirCoolerThermal::ColdEndApproach(Some(25.0)),
    ] {
        let spec = AirCoolerSpec {
            thermal,
            ..base.clone()
        };
        line.set(HeatTransportSpec::AirCooler(spec.clone()));
        line.reopen();
        let result = line.solve().unwrap();
        line.check_balances(&result);
        let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
        assert_eq!(outlet.pressure_pa, 1_980_000.0);
        let duty = result.units[&line.unit].duty_w;
        let pre_fan = spec.pre_fan_air_outlet_temperature_k(duty).unwrap();
        let discharge = spec.air_outlet_temperature_k(duty).unwrap();
        assert_eq!(result.energy_streams[&line.energy].duty_w, 502.5);
        assert!((discharge - pre_fan - 0.5).abs() < 1e-9);
        assert!((1_005.0 * (pre_fan - 300.0) + duty).abs() < 1e-8);
        match thermal {
            AirCoolerThermal::HotEndApproach(_) => {
                assert!((360.0 - pre_fan - 40.0).abs() < 1e-9);
                assert!((duty + 20_100.0).abs() < 1e-8);
            }
            AirCoolerThermal::ColdEndApproach(_) => {
                assert!((outlet.temperature_k - 300.0 - 25.0).abs() < 1e-9);
                assert!(duty < 0.0);
            }
            _ => unreachable!(),
        }
        line.project.results = Some(result);
        line.reopen();
        line.project.results = None;
    }
    line.set(HeatTransportSpec::AirCooler(AirCoolerSpec {
        thermal: AirCoolerThermal::HotEndApproach(Some(61.0)),
        ..base.clone()
    }));
    assert_eq!(line.solve().unwrap_err().unit, Some(line.unit));
    line.set(HeatTransportSpec::AirCooler(AirCoolerSpec {
        thermal: AirCoolerThermal::ColdEndApproach(Some(f64::NAN)),
        ..base
    }));
    assert!(line.project.to_json().is_err());
}

#[test]
fn air_cooler_ua_round_trip_closes_heat_at_both_terminals() {
    let mut line = ProcessLine::air(25.0);
    let mut spec = AirCoolerSpec {
        thermal: AirCoolerThermal::Ua(Some(900.0)),
        pressure_drop_pa: 20_000.0,
        ambient_temperature_k: Some(300.0),
        air_side: specified_air(1.0, 502.5),
    };
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    line.reopen();
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
    assert_eq!(outlet.pressure_pa, 1_980_000.0);
    let duty = result.units[&line.unit].duty_w;
    let air_out = spec.pre_fan_air_outlet_temperature_k(duty).unwrap();
    let discharge = spec.air_outlet_temperature_k(duty).unwrap();
    let hot_gap = 360.0 - air_out;
    let cold_gap = outlet.temperature_k - 300.0;
    assert!(duty < 0.0 && hot_gap > 0.0 && cold_gap > 0.0);
    let lmtd = (hot_gap - cold_gap) / (hot_gap / cold_gap).ln();
    assert!((duty + 900.0 * lmtd).abs() < 1e-8 * duty.abs());
    assert!((1005.0 * (discharge - 300.0) + duty - 502.5).abs() < 1e-8);
    assert_eq!(result.energy_streams[&line.energy].duty_w, 502.5);
    line.project.results = Some(result);
    line.reopen();
    assert_eq!(
        line.project.results.take().unwrap().units[&line.unit].duty_w,
        duty
    );

    // Even a fan that raises discharge above the process inlet leaves the
    // exchanger duty and pre-fan terminal unchanged.
    let mut high_fan = spec.clone();
    high_fan.air_side = specified_air(1.0, 100_500.0);
    line.set(HeatTransportSpec::AirCooler(high_fan.clone()));
    let result = line.solve().unwrap();
    assert_eq!(result.units[&line.unit].duty_w, duty);
    assert!(high_fan.air_outlet_temperature_k(duty).unwrap() > 360.0);

    // Valid zero conductance keeps the pressure drop and fan load.
    spec.thermal = AirCoolerThermal::Ua(Some(0.0));
    line.set(HeatTransportSpec::AirCooler(spec.clone()));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    assert_eq!(result.units[&line.unit].duty_w, 0.0);
    assert_eq!(result.energy_streams[&line.energy].duty_w, 502.5);

    // Positive UA with hot ambient would require reverse heat transfer.
    spec.thermal = AirCoolerThermal::Ua(Some(900.0));
    let mut hot_ambient = spec.clone();
    hot_ambient.ambient_temperature_k = Some(361.0);
    line.set(HeatTransportSpec::AirCooler(hot_ambient));
    assert_eq!(line.solve().unwrap_err().unit, Some(line.unit));

    // Validate the added record payload the same way as other thermal modes.
    for ua in [None, Some(-1.0)] {
        spec.thermal = AirCoolerThermal::Ua(ua);
        line.set(HeatTransportSpec::AirCooler(spec.clone()));
        line.reopen();
        assert!(line.solve().unwrap_err().message.contains("effective UA"));
    }
    spec.thermal = AirCoolerThermal::Ua(Some(f64::INFINITY));
    line.set(HeatTransportSpec::AirCooler(spec));
    assert!(line.project.to_json().is_err());
}

#[test]
fn legacy_exchanger_fixed_approaches_round_trip_and_close_both_passes() {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "nitrogen".into()],
        "fixed terminal approach project test",
    ));
    let exchanger = project.flowsheet.add_unit(UnitKind::HeatExchanger);
    let connections: [(StreamId, StreamId); 2] = std::array::from_fn(|i| {
        let (t, n, z) = [(430.0, 3.0, [1.0, 0.0]), (300.0, 2.0, [0.0, 1.0])][i];
        let fs = &mut project.flowsheet;
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(t),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(n),
            },
        );
        project.feeds.insert(feed, z.to_vec());
        let inlet = fs
            .connect(PortRef::new(feed, 0), PortRef::new(exchanger, i))
            .unwrap();
        let outlet = fs
            .connect(PortRef::new(exchanger, i + 2), PortRef::new(product, 0))
            .unwrap();
        (inlet, outlet)
    });
    for thermal in [
        ExchangerSpec::HotEndApproach(Some(65.0)),
        ExchangerSpec::ColdEndApproach(Some(90.0)),
    ] {
        project.flowsheet.set_spec(
            exchanger,
            UnitSpec::HeatExchanger {
                thermal,
                hot_pressure_drop_pa: 20_000.0,
                cold_pressure_drop_pa: 15_000.0,
                sizing: None,
            },
        );
        let json = project.to_json().unwrap();
        let record: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(record["format_version"], 5);
        project = Project::from_json(&json).unwrap();
        assert_eq!(project.to_json().unwrap(), json);
        let result = solve_project(
            &project,
            &project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
        .unwrap();
        let mut duties = [0.0; 2];
        let mut out_t = [0.0; 2];
        for (i, (inlet, outlet)) in connections.iter().enumerate() {
            let a = &result.streams[inlet];
            let b = &result.streams[outlet];
            assert_eq!(a.molar_flow_mol_s, b.molar_flow_mol_s);
            let (a_state, b_state) = (a.state.as_ref().unwrap(), b.state.as_ref().unwrap());
            assert_eq!(a_state.mole_fractions, b_state.mole_fractions);
            assert_eq!(b_state.pressure_pa, [1_980_000.0, 1_985_000.0][i]);
            duties[i] = a.molar_flow_mol_s * (b_state.enthalpy_j_mol - a_state.enthalpy_j_mol);
            out_t[i] = b_state.temperature_k;
        }
        let expected = match thermal {
            ExchangerSpec::HotEndApproach(_) => (430.0 - out_t[1], 65.0),
            ExchangerSpec::ColdEndApproach(_) => (out_t[0] - 300.0, 90.0),
            _ => unreachable!(),
        };
        assert!((expected.0 - expected.1).abs() < 1e-9);
        assert!(duties[0] < 0.0 && duties[1] > 0.0);
        assert!((duties[0] + duties[1]).abs() < 1e-5, "{duties:?}");
        let unit = &result.units[&exchanger];
        assert_eq!(unit.duty_w, 0.0);
        assert!((unit.transferred_duty_w.unwrap() - duties[1]).abs() < 1e-5);
        assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
        assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }
}

#[test]
fn zero_process_flow_has_no_process_duty_but_fan_can_run() {
    let mut line = ProcessLine::air(0.0);
    line.set(HeatTransportSpec::AirCooler(AirCoolerSpec {
        thermal: AirCoolerThermal::OutletTemperature(Some(320.0)),
        ambient_temperature_k: Some(300.0),
        air_side: specified_air(1.0, 502.5),
        ..Default::default()
    }));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    assert_eq!(result.units[&line.unit].duty_w, 0.0);
    assert_eq!(result.streams[&line.outlet].state, None);
    assert_eq!(result.energy_streams[&line.energy].duty_w, 502.5);
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn fired_heater_reverses_independent_cooling_reference() {
    // Reverse the independent process fixture's constant-pressure cooler.
    // Composition and total molar flow stay fixed across both directions.
    let fixture: Value =
        serde_json::from_str(include_str!("../../../validation/fixtures/process-v1.json")).unwrap();
    for c in fixture["cases"].as_array().unwrap() {
        let streams = c["streams"].as_array().unwrap();
        let cold = streams.iter().find(|s| s["id"] == "cool").unwrap();
        let hot = streams.iter().find(|s| s["id"] == "mix").unwrap();
        let variant = if c["variant"] == "PR" {
            CubicVariantChoice::PengRobinson
        } else {
            CubicVariantChoice::PengRobinsonBostonMathias
        };
        let package = PackageSelection::zero_interactions(
            variant,
            cold["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_str().unwrap().into())
                .collect(),
            "matched zero-interaction approximation from the independent process fixture",
        );
        let n = number(&cold["flow_mol_per_s"]);
        let mut line = ProcessLine::new(
            UnitKind::FiredHeater,
            package,
            cold["z"].as_array().unwrap().iter().map(number).collect(),
            number(&cold["T"]),
            number(&cold["p"]),
            n,
        );
        let expected_duty = n * (number(&hot["target_h"]) - number(&cold["target_h"]));
        let expected_t = number(&hot["T"]);
        for thermal in [
            ThermalSpec::OutletTemperature(Some(expected_t)),
            ThermalSpec::Duty(Some(expected_duty)),
            ThermalSpec::EnergyStream,
        ] {
            line.set(HeatTransportSpec::FiredHeater(FiredHeaterSpec {
                thermal,
                pressure_drop_pa: 0.0,
                sizing: None,
            }));
            if thermal == ThermalSpec::EnergyStream {
                // The connection is retained when switching its determining end.
                assert!(line.solve().is_err());
                line.source(EnergySourceDuty::Specified(Some(expected_duty)));
            }
            line.reopen();
            let result = line.solve().unwrap();
            line.check_balances(&result);
            assert!(result.units[&line.unit].fired_heater_sizing.is_none());
            let duty = result.units[&line.unit].duty_w;
            assert!((duty - expected_duty).abs() / n <= 4e-5);
            assert_eq!(duty, result.energy_streams[&line.energy].duty_w);
            let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
            assert!((outlet.temperature_k - expected_t).abs() <= 2e-6);
            let expected_h = number(&hot["target_h"]);
            assert!((outlet.enthalpy_j_mol - expected_h).abs() <= 2e-5 + 2e-9 * expected_h.abs());
        }
    }
}

#[test]
fn fired_heater_fel_sizing_round_trips_and_preserves_the_process_solution() {
    let package = ProcessLine::air(25.0).project.package;
    let mut line = ProcessLine::new(UnitKind::FiredHeater, package, vec![1.0], 360.0, 2e6, 25.0);
    let duty = 12_000.0;
    let mut heater = FiredHeaterSpec {
        thermal: ThermalSpec::EnergyStream,
        pressure_drop_pa: 1e4,
        sizing: None,
    };
    line.source(EnergySourceDuty::Specified(Some(duty)));
    line.set(HeatTransportSpec::FiredHeater(heater.clone()));
    line.reopen();
    let legacy = line.solve().unwrap();
    assert!(legacy.units[&line.unit].fired_heater_sizing.is_none());

    heater.sizing = Some(FiredHeaterSizingSpec::default());
    line.set(HeatTransportSpec::FiredHeater(heater.clone()));
    let draft = line.solve().unwrap();
    assert!(draft.units[&line.unit].fired_heater_sizing.is_none());
    assert!(
        draft.units[&line.unit]
            .warnings
            .iter()
            .any(|w| w.contains("efficiency is missing"))
    );
    assert_eq!(
        draft.streams[&line.outlet].state,
        legacy.streams[&line.outlet].state
    );

    heater.sizing = Some(FiredHeaterSizingSpec {
        thermal_efficiency: Some(0.75),
        efficiency_basis: Some(FuelHeatingValueBasis::Hhv),
        allowable_absorbed_flux_w_m2: Some(30_000.0),
        absorbed_duty_margin: Some(0.25),
        fuel_heating_value_j_kg: Some(50_000_000.0),
        fuel_heating_value_basis: Some(FuelHeatingValueBasis::Hhv),
    });
    line.set(HeatTransportSpec::FiredHeater(heater.clone()));
    line.reopen();
    assert_eq!(
        line.project.flowsheet.unit(line.unit).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::FiredHeater(heater))
    );
    let rated = line.solve().unwrap();
    let unit = &rated.units[&line.unit];
    let sizing = unit.fired_heater_sizing.unwrap();
    assert_eq!(sizing.design_absorbed_duty_w, 15_000.0);
    assert_eq!(sizing.fired_input_w, 20_000.0);
    assert_eq!(sizing.exposed_surface_m2, 0.5);
    assert_eq!(sizing.fuel_mass_flow_kg_s, Some(0.0004));
    assert_eq!(sizing.efficiency_basis, FuelHeatingValueBasis::Hhv);
    assert_eq!(
        rated.streams[&line.outlet].state,
        legacy.streams[&line.outlet].state
    );
    assert_eq!(
        rated.energy_streams[&line.energy].duty_w,
        legacy.energy_streams[&line.energy].duty_w
    );
    assert_eq!(unit.duty_w, duty);
    assert_ne!(unit.fingerprint, legacy.units[&line.unit].fingerprint);
    line.check_balances(&rated);
    line.project.results = Some(rated);
    line.reopen();
    assert_eq!(
        line.project.results.as_ref().unwrap().units[&line.unit].fired_heater_sizing,
        Some(sizing)
    );
}

#[test]
fn legacy_v4_heat_transport_records_load_with_inputs_unset() {
    for (kind, name, missing_field) in [
        (UnitKind::AirCooler, "air_cooler", "outlet temperature"),
        (UnitKind::FiredHeater, "fired_heater", "outlet temperature"),
        (UnitKind::PipeSegment, "pipe_segment", "pipe length"),
    ] {
        let mut line = ProcessLine::air(25.0);
        if kind != UnitKind::AirCooler {
            line = ProcessLine::new(kind, line.project.package, vec![1.0], 360.0, 2e6, 25.0);
        }
        let mut saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        assert_eq!(saved["format_version"], 5);
        let unit = saved["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|u| u["kind"] == name)
            .unwrap();
        unit["spec"]["unit"] = json!({"kind": name});
        let original_ports = line.project.flowsheet.unit(line.unit).unwrap().ports();
        line.project = Project::from_json(&saved.to_string()).unwrap();
        let loaded = line.project.flowsheet.unit(line.unit).unwrap();
        assert_eq!(loaded.spec, kind.default_spec());
        assert_eq!(loaded.ports(), original_ports);
        assert!(line.solve().unwrap_err().message.contains(missing_field));
    }
}

fn pipe_line(component: &str, t: f64, p: f64, n: f64) -> ProcessLine {
    ProcessLine::new(
        UnitKind::PipeSegment,
        PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec![component.into()],
            "single-component pipe test",
        ),
        vec![1.0],
        t,
        p,
        n,
    )
}

fn pipe_spec() -> PipeSegmentSpec {
    PipeSegmentSpec {
        flow_model: PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3: Some(997.0),
        },
        length_m: Some(100.0),
        inside_diameter_m: Some(0.05),
        darcy_friction_factor: Some(0.024),
        elevation_change_m: 12.0,
    }
}

#[test]
fn pipe_matches_analytic_cases_and_reloads_specs_and_results() {
    // Independent Darcy–Weisbach calculation for 1 kg/s of water: 0.510828303 m/s,
    // 6243.905239 Pa friction loss, and 117326.7606 Pa signed static head at 12 m.
    // A 12 m rise exchanges 2.120033135 J/mol of enthalpy for elevation.
    let mut line = pipe_line("water", 300.0, 2e6, 1.0 / 0.018015268);
    let audit = line.project.flowsheet.add_unit(UnitKind::Balance);
    line.project.flowsheet.set_spec(
        audit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Balance(BalanceSpec::Audit {
            references: vec![
                AuditReference {
                    source: AuditSource::Material(line.inlet),
                    direction: In,
                },
                AuditReference {
                    source: AuditSource::Material(line.outlet),
                    direction: Out,
                },
                AuditReference {
                    source: AuditSource::UnitTerms(line.unit),
                    direction: In,
                },
            ],
        })),
    );
    for (elevation, expected_pressure, expected_delta_h) in [
        (12.0, 1_876_429.334_161, -2.120_033_135),
        (0.0, 1_993_756.094_761, 0.0),
        (-12.0, 2_111_082.855_361, 2.120_033_135),
    ] {
        line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            elevation_change_m: elevation,
            ..pipe_spec()
        }));
        // A configured liquid pipe still saves in the legacy v4 record shape.
        let saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        let spec = pipe_record(&saved);
        assert!(spec.get("flow_model").is_none());
        assert_eq!(spec["reference_density_kg_m3"], 997.0);
        line.reopen();
        let result = line.solve().unwrap();
        line.check_balances(&result);
        let residual = result.units[&audit].audit_residuals.as_ref().unwrap();
        assert_eq!(residual.component_flows_mol_s, [0.0]);
        assert!(residual.energy_w.abs() < 1e-3, "{residual:?}");
        assert!(result.units[&audit].warnings.is_empty());
        let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
        let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
        assert!((outlet.pressure_pa - expected_pressure).abs() < 1e-3);
        assert!((outlet.enthalpy_j_mol - inlet.enthalpy_j_mol - expected_delta_h).abs() < 2e-5);
        assert_eq!(outlet.phases[0].label, "liquid");
        assert_eq!(result.units[&line.unit].duty_w, 0.0);
        assert_eq!(result.energy_streams[&line.energy].duty_w, 0.0);
        let solved_pressure = outlet.pressure_pa;
        line.project.results = Some(result);
        line.reopen();
        let saved = line.project.results.as_ref().unwrap();
        assert_eq!(
            saved.streams[&line.outlet]
                .state
                .as_ref()
                .unwrap()
                .pressure_pa,
            solved_pressure
        );
    }
}

#[test]
fn pipe_uses_package_engineering_density_when_reference_is_unset() {
    let mut line = pipe_line("propane", 260.0, 3e6, 2.0);
    line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        darcy_friction_factor: Some(0.0),
        flow_model: PipeFlowModel::default(),
        ..pipe_spec()
    }));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
    let liquid = &inlet.phases[0];
    let rho = liquid
        .engineering_liquid_density
        .as_ref()
        .unwrap()
        .density_kg_m3
        .unwrap();
    assert!((rho - liquid.density_kg_m3).abs() > 1.0);
    let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
    assert!((inlet.pressure_pa - outlet.pressure_pa - rho * 9.80665 * 12.0).abs() < 1e-6);
}

#[test]
fn pipe_accepts_reference_density_for_a_package_without_engineering_density() {
    let mut line = pipe_line("water", 300.0, 2e5, 2.0);
    line.project.package =
        PackageSelection::default_for(PackageChoice::NrtlIdealGas, vec!["water".into()], "");
    line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        flow_model: PipeFlowModel::default(),
        ..pipe_spec()
    }));
    let error = line.solve().unwrap_err();
    assert_eq!(error.unit, Some(line.unit));
    assert!(
        error.message.contains("Supply a reference density"),
        "{error:?}"
    );

    line.set(HeatTransportSpec::PipeSegment(pipe_spec()));
    line.check_balances(&line.solve().unwrap());
}

#[test]
fn pipe_rejects_invalid_geometry_and_out_of_domain_states() {
    let mut liquid = pipe_line("water", 300.0, 2e6, 1.0);
    for (spec, field) in [
        (
            PipeSegmentSpec {
                inside_diameter_m: Some(0.0),
                ..pipe_spec()
            },
            "inside diameter",
        ),
        (
            PipeSegmentSpec {
                darcy_friction_factor: Some(-0.024),
                ..pipe_spec()
            },
            "Darcy friction factor",
        ),
        (
            PipeSegmentSpec {
                elevation_change_m: 101.0,
                ..pipe_spec()
            },
            "elevation change",
        ),
        (
            PipeSegmentSpec {
                flow_model: PipeFlowModel::IncompressibleLiquid {
                    reference_density_kg_m3: Some(-1.0),
                },
                ..pipe_spec()
            },
            "reference density",
        ),
        (
            PipeSegmentSpec {
                inside_diameter_m: Some(0.001),
                ..pipe_spec()
            },
            "positive absolute outlet pressure",
        ),
    ] {
        liquid.set(HeatTransportSpec::PipeSegment(spec));
        let error = liquid.solve().unwrap_err();
        assert!(error.message.contains(field), "{error:?}");
    }

    let mut vapor = pipe_line("propane", 360.0, 1e6, 2.0);
    vapor.set(HeatTransportSpec::PipeSegment(pipe_spec()));
    let error = vapor.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("inlet must be a single liquid phase"),
        "{error:?}"
    );

    let mut flashing = pipe_line("propane", 300.0, 1.5e6, 2.0);
    flashing.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(200.0),
        darcy_friction_factor: Some(0.0),
        elevation_change_m: 200.0,
        flow_model: PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3: Some(500.0),
        },
        ..pipe_spec()
    }));
    let error = flashing.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("outlet must be a single liquid phase"),
        "{error:?}"
    );

    let mut variable_density = pipe_line("propane", 360.0, 7e6, 2.0);
    variable_density.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(490.0),
        darcy_friction_factor: Some(0.0),
        elevation_change_m: 490.0,
        flow_model: PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3: Some(500.0),
        },
        ..pipe_spec()
    }));
    let error = variable_density.solve().unwrap_err();
    assert!(error.message.contains("at most 5% change"), "{error:?}");
}

#[test]
fn pipe_with_zero_flow_has_no_outlet_state_or_duty() {
    let mut line = pipe_line("water", 300.0, 2e6, 0.0);
    line.set(HeatTransportSpec::PipeSegment(pipe_spec()));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    assert!(result.streams[&line.outlet].state.is_none());
    assert_eq!(result.units[&line.unit].duty_w, 0.0);
}

fn pipe_record(project: &Value) -> &Value {
    &project["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["kind"] == "pipe_segment")
        .unwrap()["spec"]["unit"]
}

fn gas_spec() -> PipeSegmentSpec {
    PipeSegmentSpec {
        flow_model: PipeFlowModel::LowMachGas,
        length_m: Some(60.0),
        inside_diameter_m: Some(0.1),
        darcy_friction_factor: Some(0.02),
        elevation_change_m: 0.0,
    }
}

fn steam_pipe(t: f64, n: f64) -> ProcessLine {
    ProcessLine::new(
        UnitKind::PipeSegment,
        PackageSelection::default_for(PackageChoice::NrtlIdealGas, vec!["water".into()], ""),
        vec![1.0],
        t,
        200_000.0,
        n,
    )
}

#[test]
fn gas_pipe_matches_ideal_gas_pressure_and_elevation_references() {
    let mut line = steam_pipe(430.0, 25.0);
    // Horizontal: p_out² = p_in² - (f_D L/D) G² R T/M (DOE 861668, eq. A.2.16).
    // Frictionless grade: h(T_out) - h(T_in) = -M g dz and s_out = s_in.
    // The two grade references independently integrate the source NASA7 cp/R
    // for water to get T_out from enthalpy and p_out/p_in from entropy.
    for (spec, expected_p, expected_t, expected_dh) in [
        (gas_spec(), 179_356.801_254, 430.0, 0.0),
        (
            PipeSegmentSpec {
                elevation_change_m: 1_000.0,
                length_m: Some(1_000.0),
                darcy_friction_factor: Some(0.0),
                ..gas_spec()
            },
            190_300.782_761,
            424.879_973,
            -176.669_427_932,
        ),
        (
            PipeSegmentSpec {
                elevation_change_m: -1_000.0,
                length_m: Some(1_000.0),
                darcy_friction_factor: Some(0.0),
                ..gas_spec()
            },
            210_069.999_724,
            435.113_153,
            176.669_427_932,
        ),
    ] {
        line.set(HeatTransportSpec::PipeSegment(spec));
        let saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        assert_eq!(pipe_record(&saved)["flow_model"], "low_mach_gas");
        line.reopen();
        let result = line.solve().unwrap();
        line.check_balances(&result);
        let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
        let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
        assert!((outlet.pressure_pa - expected_p).abs() < 0.02, "{outlet:?}");
        assert!(
            (outlet.temperature_k - expected_t).abs() < 2e-5,
            "{outlet:?}"
        );
        assert!((outlet.enthalpy_j_mol - inlet.enthalpy_j_mol - expected_dh).abs() < 1e-4);
        assert_eq!(outlet.phases[0].label, "vapor");
        assert_eq!(result.units[&line.unit].duty_w, 0.0);
        assert_eq!(result.energy_streams[&line.energy].duty_w, 0.0);
        line.project.results = Some(result);
        line.reopen();
    }
}

#[test]
fn gas_pipe_uses_cubic_vapor_properties() {
    let mut line = pipe_line("methane", 320.0, 2e6, 90.0);
    line.set(HeatTransportSpec::PipeSegment(gas_spec()));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
    let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
    assert!(outlet.pressure_pa < inlet.pressure_pa);
    assert!(outlet.temperature_k < inlet.temperature_k);
    assert!((outlet.enthalpy_j_mol - inlet.enthalpy_j_mol).abs() < 1e-4);
}

#[test]
fn gas_pipe_rejects_inlets_outside_its_vapor_domain() {
    for (mut line, diagnostic) in [
        (steam_pipe(300.0, 1.0), "inlet must be a single vapor phase"),
        (
            pipe_line("methane", 320.0, 6e6, 1.0),
            "inlet must be a single vapor phase",
        ),
        (
            pipe_line("propane", 360.0, 2.5e6, 1.0),
            "inlet requires vapor compressibility Z between 0.8 and 1.2",
        ),
        (steam_pipe(430.0, 60.0), "inlet exceeds the Mach 0.2 limit"),
    ] {
        line.set(HeatTransportSpec::PipeSegment(gas_spec()));
        let error = line.solve().unwrap_err();
        assert_eq!(error.unit, Some(line.unit));
        assert!(error.message.contains(diagnostic), "{error:?}");
    }
}

#[test]
fn gas_pipe_rejects_downstream_speed_phase_and_flash_limits() {
    let mut fast = steam_pipe(430.0, 25.0);
    fast.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(400.0),
        ..gas_spec()
    }));
    let error = fast.solve().unwrap_err();
    assert!(
        error.message.contains("exceeds the Mach 0.2 limit"),
        "{error:?}"
    );
    assert!(
        error.message.contains("Last rejected state: gas pipe at"),
        "{error:?}"
    );

    let mut condensing = steam_pipe(394.0, 10.0);
    condensing.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(1_500.0),
        elevation_change_m: 1_500.0,
        darcy_friction_factor: Some(0.0),
        ..gas_spec()
    }));
    let error = condensing.solve().unwrap_err();
    // At the dew boundary the package may lose its single-phase PH bracket
    // before it can return a two-phase state.
    assert_eq!(error.unit, Some(condensing.unit));
    assert!(
        error.message.contains("must be a single vapor phase")
            || error
                .message
                .contains("PH single-phase temperature not bracketed"),
        "{error:?}"
    );
    assert!(
        error.message.contains("Last rejected state: gas pipe at"),
        "{error:?}"
    );

    let mut outside = steam_pipe(449.0, 10.0);
    outside.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(1_000.0),
        elevation_change_m: -1_000.0,
        darcy_friction_factor: Some(0.0),
        ..gas_spec()
    }));
    let error = outside.solve().unwrap_err();
    assert!(
        error.message.contains("Last rejected state: gas pipe at")
            && error.message.contains("PH flash"),
        "{error:?}"
    );
}

#[test]
fn gas_pipe_preserves_empty_flow_and_adiabatic_port_rules() {
    let mut line = steam_pipe(430.0, 0.0);
    line.set(HeatTransportSpec::PipeSegment(gas_spec()));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    assert!(result.streams[&line.outlet].state.is_none());
    assert_eq!(result.energy_streams[&line.energy].duty_w, 0.0);

    line.source(EnergySourceDuty::Specified(Some(100.0)));
    let error = line.solve().unwrap_err();
    assert!(error.message.contains("determine its duty"), "{error:?}");
}

#[test]
fn variable_density_pipe_records_reject_liquid_reference_density() {
    let mut line = steam_pipe(430.0, 25.0);
    for spec in [gas_spec(), homogeneous_spec()] {
        line.set(HeatTransportSpec::PipeSegment(spec));
        let mut saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        let unit = saved["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|unit| unit["kind"] == "pipe_segment")
            .unwrap();
        unit["spec"]["unit"]["reference_density_kg_m3"] = json!(997.0);
        let error = Project::from_json(&saved.to_string()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot specify a liquid reference density")
        );
    }
}

fn wet_steam_pipe(quality: f64, flow: f64) -> ProcessLine {
    let mut line = ProcessLine::new(
        UnitKind::PipeSegment,
        PackageSelection::default_for(PackageChoice::NrtlIdealGas, vec!["water".into()], ""),
        vec![1.0],
        430.0,
        100_000.0,
        flow,
    );
    // At saturation, temperature and pressure do not specify pure-fluid
    // quality. Set it through a cooler duty upstream of the pipe.
    let prepared = line.project.package.prepare().unwrap();
    let package = prepared.package();
    let feed = package.tp(&[1.0], 430.0, 100_000.0).unwrap();
    let sat = package
        .saturation_temperature(&[1.0], 100_000.0, SaturationKind::Bubble)
        .unwrap();
    let target_h = sat.liquid.enthalpy + quality * (sat.vapor.enthalpy - sat.liquid.enthalpy);
    let fs = &mut line.project.flowsheet;
    let inlet = fs.disconnect(line.inlet).unwrap();
    let cooler = fs.add_unit(UnitKind::Cooler);
    fs.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(flow * (target_h - feed.enthalpy()))),
            pressure_drop_pa: 0.0,
        },
    );
    fs.connect(inlet.from, PortRef::new(cooler, 0)).unwrap();
    line.inlet = fs.connect(PortRef::new(cooler, 1), inlet.to).unwrap();
    line
}

fn homogeneous_spec() -> PipeSegmentSpec {
    PipeSegmentSpec {
        flow_model: PipeFlowModel::HomogeneousVaporLiquid,
        length_m: Some(20.0),
        inside_diameter_m: Some(0.1),
        darcy_friction_factor: Some(0.02),
        elevation_change_m: 0.0,
    }
}

#[test]
fn homogeneous_pipe_matches_short_steam_table_references_and_reloads() {
    let mut line = wet_steam_pipe(0.2, 6.0);
    // NISTIR 5078 table 2 at 100 kPa (v_l=0.00104315, v_v=1.6939 m³/kg):
    // at 20% mass quality v=0.33961452 m³/kg.
    // The short-segment constant-inlet-properties reference gives
    // f(L/D)G²v/2 = 128.653154 Pa and g(10 m)/v = 288.758266 Pa.
    // The 7 Pa allowance covers the NRTL-IG ideal steam volume and
    // the small variation of pressure, quality and properties along the pipe.
    for (rise, pressure) in [
        (0.0, 99_871.346_846),
        (10.0, 99_582.588_580),
        (-10.0, 100_160.105_112),
    ] {
        line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            elevation_change_m: rise,
            ..homogeneous_spec()
        }));
        let saved: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
        assert_eq!(
            pipe_record(&saved)["flow_model"],
            "homogeneous_vapor_liquid"
        );
        line.reopen();
        let result = line.solve().unwrap();
        line.check_balances(&result);
        let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
        let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
        assert_eq!(outlet.phases.len(), 2);
        assert!((outlet.pressure_pa - pressure).abs() < 7.0, "{outlet:?}");
        assert!(
            (outlet.enthalpy_j_mol - inlet.enthalpy_j_mol + 0.018_015_268 * 9.806_65 * rise).abs()
                < 1e-6
        );
        assert_eq!(result.units[&line.unit].duty_w, 0.0);
        assert_eq!(result.energy_streams[&line.energy].duty_w, 0.0);
        line.project.results = Some(result);
        line.reopen();
    }
}

#[test]
fn homogeneous_pipe_carries_trace_vapor_and_trace_liquid() {
    for quality in [0.0001, 0.9999] {
        let mut line = wet_steam_pipe(quality, 2.0);
        line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            length_m: Some(1.0),
            ..homogeneous_spec()
        }));
        let result = line.solve().unwrap();
        line.check_balances(&result);
        let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
        assert_eq!(outlet.phases.len(), 2);
        let vapor = outlet
            .phases
            .iter()
            .find(|phase| phase.label == "vapor")
            .unwrap();
        assert!((vapor.fraction - quality).abs() < 2e-5, "{outlet:?}");
        assert!(outlet.pressure_pa < 100_000.0);
    }
}

#[test]
fn homogeneous_pipe_matches_binary_mixture_pressure_integral() {
    let composition = [0.5, 0.5];
    let selection = PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        vec!["water".into(), "methanol".into()],
        "",
    );
    let prepared = selection.prepare().unwrap();
    let package = prepared.package();
    let inlet_pressure = 100_000.0;
    let saturation_t = |kind| {
        package
            .saturation_temperature(&composition, inlet_pressure, kind)
            .unwrap()
            .temperature_k
    };
    let t = saturation_t(SaturationKind::Bubble).midpoint(saturation_t(SaturationKind::Dew));
    let mut line = ProcessLine::new(
        UnitKind::PipeSegment,
        selection,
        composition.to_vec(),
        t,
        inlet_pressure,
        5.0,
    );
    line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
        length_m: Some(60.0),
        ..homogeneous_spec()
    }));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    let inlet = result.streams[&line.inlet].state.as_ref().unwrap();
    let outlet = result.streams[&line.outlet].state.as_ref().unwrap();
    assert_eq!(inlet.phases.len(), 2);
    assert_eq!(outlet.phases.len(), 2);
    assert!(outlet.pressure_pa < inlet_pressure);

    // Independently integrate the horizontal momentum balance in pressure
    // coordinates at fixed enthalpy. Convert phase compositions to masses
    // using component molar masses, then use the mass-quality mixing rule.
    let molar_mass = |z: &[f64]| z[0] * 0.018_015_268 + z[1] * 0.032_042_16;
    let mixture_mass = molar_mass(&composition);
    let density = |p| {
        let flash = package.ph(&composition, p, inlet.enthalpy_j_mol).unwrap();
        let v = flash
            .phases
            .iter()
            .map(|phase| {
                let mass_fraction =
                    phase.phase_fraction * molar_mass(&phase.composition) / mixture_mass;
                mass_fraction / phase.state.mass_density
            })
            .sum::<f64>();
        v.recip()
    };
    let dp = (inlet_pressure - outlet.pressure_pa) / 8.0;
    let integrated_density = [1.0, 4.0, 2.0, 4.0, 2.0, 4.0, 2.0, 4.0, 1.0]
        .into_iter()
        .enumerate()
        .map(|(i, weight)| weight * density(outlet.pressure_pa + i as f64 * dp))
        .sum::<f64>()
        * (dp / 3.0);
    let mass_flux = 5.0 * mixture_mass / (std::f64::consts::PI * 0.05_f64.powi(2));
    let reference = 0.02 * (60.0 / 0.1) * mass_flux.powi(2) / 2.0;
    assert!((integrated_density / reference - 1.0).abs() < 1e-5);
}

#[test]
fn homogeneous_pipe_rejects_phase_boundaries_and_large_inertia() {
    let cases: [(_, _, &[_]); 3] = [
        (
            steam_pipe(430.0, 2.0),
            20.0,
            &["inlet requires one vapor and one liquid phase"],
        ),
        (
            wet_steam_pipe(0.999, 10.0),
            100.0,
            &[
                "Last rejected state: vapor–liquid pipe at",
                "Phase appearance and disappearance",
            ],
        ),
        (
            wet_steam_pipe(0.8, 60.0),
            20.0,
            &["inlet exceeds the 0.04 homogeneous inertia limit"],
        ),
    ];
    for (mut line, length, diagnostics) in cases {
        line.set(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            length_m: Some(length),
            ..homogeneous_spec()
        }));
        let error = line.solve().unwrap_err();
        assert_eq!(error.unit, Some(line.unit));
        for &diagnostic in diagnostics {
            assert!(error.message.contains(diagnostic), "{error:?}");
        }
    }
}

#[test]
fn homogeneous_pipe_passes_a_zero_flow_without_fabricating_phases() {
    let mut line = steam_pipe(430.0, 0.0);
    line.set(HeatTransportSpec::PipeSegment(homogeneous_spec()));
    let result = line.solve().unwrap();
    line.check_balances(&result);
    assert!(result.streams[&line.outlet].state.is_none());
    assert_eq!(result.energy_streams[&line.energy].duty_w, 0.0);
}
