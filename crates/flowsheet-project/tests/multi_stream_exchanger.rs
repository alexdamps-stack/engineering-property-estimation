//! Fixed approaches, automatic duty, full-span zones and v4 project records for #181.

use std::ops::ControlFlow;

use flowsheet_core::units::HeatTransportSpec;
use flowsheet_core::units::heat_transport::{ExchangerPassThermal, MultiStreamExchangerSpec};
use flowsheet_core::{PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, MultiStreamExchangerSizingBasis, MultiStreamExchangerSizingError,
    MultiStreamExchangerSizingResults, PackageSelection, Project, ResultSet, SolveFailure,
    solve_project, solve_project_with_multi_stream_exchanger_sizing,
};
use serde_json::{Value, json};

struct ExchangerProject {
    project: Project,
    exchanger: UnitId,
    inlets: [StreamId; 3],
    outlets: [StreamId; 3],
}

impl ExchangerProject {
    fn new() -> Self {
        let mut project = Project::new(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into(), "nitrogen".into()],
            "explicit zero interactions for the multi-stream project test",
        ));
        let fs = &mut project.flowsheet;
        let exchanger = fs.add_unit(UnitKind::MultiStreamExchanger);
        let connections: [(StreamId, StreamId); 3] = std::array::from_fn(|i| {
            let feed = fs.add_unit(UnitKind::Feed);
            let product = fs.add_unit(UnitKind::Product);
            let (t, n, z) = [
                (410.0, 2.0, [1.0, 0.0]),
                (300.0, 1.0, [0.0, 1.0]),
                (290.0, 1.5, [0.6, 0.4]),
            ][i];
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
                .connect(PortRef::new(feed, 0), PortRef::new(exchanger, i * 2))
                .unwrap();
            let outlet = fs
                .connect(PortRef::new(exchanger, i * 2 + 1), PortRef::new(product, 0))
                .unwrap();
            (inlet, outlet)
        });
        Self {
            project,
            exchanger,
            inlets: connections.map(|(inlet, _)| inlet),
            outlets: connections.map(|(_, outlet)| outlet),
        }
    }

    fn set(&mut self, spec: MultiStreamExchangerSpec) {
        self.project.flowsheet.set_spec(
            self.exchanger,
            UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)),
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

    fn solve_with_sizing(
        &self,
        basis: MultiStreamExchangerSizingBasis,
    ) -> (ResultSet, MultiStreamExchangerSizingResults) {
        solve_project_with_multi_stream_exchanger_sizing(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
            &[(self.exchanger, basis)].into(),
        )
        .unwrap()
    }

    fn pure_feeds(&mut self, component: &str, conditions: [(f64, f64, f64); 3]) {
        self.project.package = PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec![component.into()],
            "pure-fluid sizing test",
        );
        for (inlet, (t, p, n)) in self.inlets.into_iter().zip(conditions) {
            let feed = self.project.flowsheet.stream(inlet).unwrap().from.unit;
            self.project.flowsheet.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(t),
                    pressure_pa: Some(p),
                    molar_flow_mol_s: Some(n),
                },
            );
            self.project.feeds.insert(feed, vec![1.0]);
        }
    }

    fn reopen(&mut self) {
        let saved = self.project.to_json().unwrap();
        self.project = Project::from_json(&saved).unwrap();
        assert_eq!(self.project.to_json().unwrap(), saved);
    }
}

fn fixed_spec() -> MultiStreamExchangerSpec {
    let mut spec = MultiStreamExchangerSpec::default();
    spec.passes[0].thermal = ExchangerPassThermal::TerminalApproach {
        reference_pass: 2,
        approach_k: Some(65.0),
    };
    spec.passes[1].thermal = ExchangerPassThermal::TerminalApproach {
        reference_pass: 1,
        approach_k: Some(80.0),
    };
    spec.passes[0].pressure_drop_pa = 20_000.0;
    spec.passes[2].pressure_drop_pa = 5_000.0;
    spec.minimum_approach_k = 5.0;
    spec
}

const SIZING_BASIS: MultiStreamExchangerSizingBasis = MultiStreamExchangerSizingBasis {
    overall_u_w_m2_k: 200.0,
    area_margin_fraction: 0.15,
};

#[test]
fn opt_in_sizing_uses_legacy_project_results_without_changing_them() {
    let mut line = ExchangerProject::new();
    line.set(fixed_spec());
    line.reopen();
    let legacy = line.solve().unwrap();
    let (results, sizing) = line.solve_with_sizing(SIZING_BASIS);
    assert_eq!(
        serde_json::to_value(&results).unwrap(),
        serde_json::to_value(&legacy).unwrap()
    );
    assert!(
        results.units[&line.exchanger]
            .exchanger_zone_pinch
            .is_none()
    );
    let report = sizing[&line.exchanger].as_ref().unwrap();
    assert_eq!(report.basis, SIZING_BASIS);
    assert_eq!(
        Some(report.transferred_duty_w),
        results.units[&line.exchanger].transferred_duty_w
    );
    assert_eq!(report.zones.len(), 32);
    assert_eq!(report.zones.first().unwrap().cold_end.duty_fraction, 0.0);
    assert_eq!(report.zones.last().unwrap().hot_end.duty_fraction, 1.0);
    let zone_duty: f64 = report
        .zones
        .iter()
        .map(|zone| zone.transferred_duty_w)
        .sum();
    assert!((zone_duty - report.transferred_duty_w).abs() < 1e-10);
    assert!(report.effective_ua_w_k > 0.0);
    assert!((report.base_effective_area_m2 - report.effective_ua_w_k / 200.0).abs() < 1e-12);
    assert_eq!(
        report.design_effective_area_m2,
        report.base_effective_area_m2 * 1.15
    );

    // At a positive specified pinch limit the same finite area is available.
    let mut spec = fixed_spec();
    spec.minimum_approach_k = report.pinch.unwrap().temperature_difference_k;
    spec.check_internal_zones = true;
    line.set(spec);
    let (checked, sizing_at_limit) = line.solve_with_sizing(SIZING_BASIS);
    let at_limit = sizing_at_limit[&line.exchanger].as_ref().unwrap();
    let solved_pinch = checked.units[&line.exchanger].exchanger_zone_pinch.unwrap();
    assert_eq!(
        at_limit.pinch.unwrap().temperature_difference_k,
        solved_pinch.temperature_difference_k
    );
    assert_eq!(at_limit.effective_ua_w_k, report.effective_ua_w_k);
}

#[test]
fn invalid_sizing_basis_preserves_the_successful_project_solve() {
    let mut line = ExchangerProject::new();
    line.set(fixed_spec());
    for (u, margin) in [
        (0.0, 0.0),
        (-10.0, 0.0),
        (f64::NAN, 0.0),
        (f64::INFINITY, 0.0),
        (200.0, -0.01),
        (200.0, f64::INFINITY),
    ] {
        let (results, sizing) = line.solve_with_sizing(MultiStreamExchangerSizingBasis {
            overall_u_w_m2_k: u,
            area_margin_fraction: margin,
        });
        assert!(results.units[&line.exchanger].transferred_duty_w.unwrap() > 0.0);
        assert!(matches!(
            sizing[&line.exchanger],
            Err(MultiStreamExchangerSizingError::InvalidBasis(_))
        ));
    }
}

#[test]
fn sizing_refuses_positive_duty_at_zero_pinch_and_accepts_zero_duty() {
    use ExchangerPassThermal::{AutomaticDuty, OutletTemperature};

    let mut line = ExchangerProject::new();
    line.pure_feeds(
        "methane",
        [(400.0, 1e5, 2.0), (300.0, 1e5, 1.0), (300.0, 1e5, 1.0)],
    );
    let mut spec = MultiStreamExchangerSpec::default();
    spec.passes[0].thermal = OutletTemperature(Some(300.0));
    spec.passes[1].thermal = AutomaticDuty;
    spec.passes[2].thermal = AutomaticDuty;
    line.set(spec.clone());
    let (results, sizing) = line.solve_with_sizing(SIZING_BASIS);
    assert!(results.units[&line.exchanger].transferred_duty_w.unwrap() > 0.0);
    let Err(MultiStreamExchangerSizingError::ZeroDrivingForce(pinch)) = &sizing[&line.exchanger]
    else {
        panic!("{sizing:?}");
    };
    assert!(pinch.temperature_difference_k.abs() <= 1e-6);

    spec.passes[0].thermal = OutletTemperature(Some(400.0));
    line.set(spec);
    let (_, sizing) = line.solve_with_sizing(SIZING_BASIS);
    let idle = sizing[&line.exchanger].as_ref().unwrap();
    assert_eq!(idle.effective_ua_w_k, 0.0);
    assert_eq!(idle.design_effective_area_m2, 0.0);
    assert!(idle.zones.is_empty());
}

#[test]
fn sizing_enforces_internal_phase_pinch_in_terminal_only_project() {
    use ExchangerPassThermal::{Balance, Duty, OutletTemperature};

    let mut line = ExchangerProject::new();
    line.pure_feeds(
        "propane",
        [(345.0, 1.2e6, 1.0), (245.0, 1e6, 1.0), (290.0, 1e6, 0.0)],
    );
    let mut spec = MultiStreamExchangerSpec::default();
    spec.passes[0].thermal = Balance;
    spec.passes[1].thermal = OutletTemperature(Some(330.0));
    spec.passes[2].thermal = Duty(Some(0.0));
    spec.minimum_approach_k = 10.0;
    line.set(spec.clone());
    let (results, sizing) = line.solve_with_sizing(SIZING_BASIS);
    assert!(
        results.units[&line.exchanger]
            .exchanger_zone_pinch
            .is_none()
    );
    let Err(MultiStreamExchangerSizingError::InfeasiblePinch {
        pinch,
        minimum_approach_k,
    }) = &sizing[&line.exchanger]
    else {
        panic!("{sizing:?}");
    };
    assert_eq!(*minimum_approach_k, 10.0);
    assert_eq!((pinch.hot_pass, pinch.cold_pass), (1, 2));
    assert!(pinch.duty_fraction > 0.0 && pinch.duty_fraction < 1.0);
    assert!(pinch.temperature_difference_k > 0.0 && pinch.temperature_difference_k < 10.0);

    spec.minimum_approach_k = 0.0;
    line.set(spec);
    let (_, sizing) = line.solve_with_sizing(SIZING_BASIS);
    let report = sizing[&line.exchanger].as_ref().unwrap();
    assert_eq!(report.pinch, Some(*pinch));
    assert!(report.zones.len() > 32);
    assert!(report.design_effective_area_m2.is_finite());
}

#[test]
fn fixed_approaches_and_zone_pinch_survive_v4_reload() {
    let mut line = ExchangerProject::new();
    let mut spec = fixed_spec();
    line.set(spec.clone());
    let legacy = line.solve().unwrap();
    assert!(legacy.units[&line.exchanger].exchanger_zone_pinch.is_none());
    line.project.results = Some(legacy.clone());
    let saved = line.project.to_json().unwrap();
    assert!(!saved.contains("check_internal_zones"));
    assert!(!saved.contains("exchanger_zone_pinch"));
    line.reopen();
    assert_eq!(
        legacy.unit_currency(line.exchanger, &line.project.fingerprints()),
        Currency::Current
    );

    spec.check_internal_zones = true;
    line.set(spec);
    assert_eq!(
        legacy.unit_currency(line.exchanger, &line.project.fingerprints()),
        Currency::Stale
    );
    assert!(
        line.project
            .to_json()
            .unwrap()
            .contains("check_internal_zones")
    );
    line.reopen();
    let results = line.solve().unwrap();
    let mut duties = [0.0; 3];
    for (k, duty) in duties.iter_mut().enumerate() {
        let inlet = &results.streams[&line.inlets[k]];
        let outlet = &results.streams[&line.outlets[k]];
        assert_eq!(outlet.state, legacy.streams[&line.outlets[k]].state);
        assert_eq!(inlet.molar_flow_mol_s, outlet.molar_flow_mol_s);
        let a = inlet.state.as_ref().unwrap();
        let b = outlet.state.as_ref().unwrap();
        assert_eq!(a.mole_fractions, b.mole_fractions);
        assert_eq!(b.pressure_pa, [1_980_000.0, 2_000_000.0, 1_995_000.0][k]);
        *duty = inlet.molar_flow_mol_s * (b.enthalpy_j_mol - a.enthalpy_j_mol);
    }
    let t = |stream: StreamId| {
        results.streams[&stream]
            .state
            .as_ref()
            .unwrap()
            .temperature_k
    };
    assert!((t(line.outlets[0]) - t(line.inlets[1]) - 65.0).abs() <= 1e-9);
    assert!((t(line.inlets[0]) - t(line.outlets[1]) - 80.0).abs() <= 1e-9);
    assert!(duties[0] < 0.0 && duties[1] > 0.0 && duties[2] > 0.0);
    assert!(duties.iter().sum::<f64>().abs() <= 1e-5, "{duties:?}");
    let unit = &results.units[&line.exchanger];
    assert_eq!(unit.duty_w, 0.0);
    assert!((unit.transferred_duty_w.unwrap() + duties[0]).abs() <= 1e-5);
    assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
    assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
    let pinch = unit.exchanger_zone_pinch.unwrap();
    assert!(pinch.temperature_difference_k >= 5.0);
    line.project.results = Some(results);
    line.reopen();
    let stored = line.project.results.as_ref().unwrap();
    assert_eq!(
        stored.unit_currency(line.exchanger, &line.project.fingerprints()),
        Currency::Current
    );
    assert_eq!(
        stored.units[&line.exchanger].exchanger_zone_pinch,
        Some(pinch)
    );
    assert_eq!(
        line.solve().unwrap().units[&line.exchanger].exchanger_zone_pinch,
        Some(pinch)
    );
}

#[test]
fn automatic_duty_and_its_pinch_survive_v4_reload() {
    use ExchangerPassThermal::AutomaticDuty;

    let mut line = ExchangerProject::new();
    let mut spec = fixed_spec();
    line.set(spec.clone());
    let explicit = line.solve().unwrap();
    spec.passes[1].thermal = AutomaticDuty;
    spec.passes[2].thermal = AutomaticDuty;
    line.set(spec.clone());
    assert!(!spec.check_internal_zones);
    assert_eq!(
        explicit.unit_currency(line.exchanger, &line.project.fingerprints()),
        Currency::Stale,
    );
    let saved = line.project.to_json().unwrap();
    assert_eq!(saved.matches("\"automatic_duty\"").count(), 2);
    assert!(!saved.contains("check_internal_zones"));
    line.reopen();
    assert_eq!(
        line.project.flowsheet.unit(line.exchanger).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)),
    );

    let calculated = line.solve().unwrap();
    let pinch = calculated.units[&line.exchanger]
        .exchanger_zone_pinch
        .unwrap();
    for i in [1, 2] {
        let h = |stream| {
            calculated.streams[&stream]
                .state
                .as_ref()
                .unwrap()
                .enthalpy_j_mol
        };
        assert!(h(line.outlets[i]) > h(line.inlets[i]));
    }
    line.project.results = Some(calculated);
    line.reopen();
    let stored = line.project.results.as_ref().unwrap();
    assert_eq!(
        stored.unit_currency(line.exchanger, &line.project.fingerprints()),
        Currency::Current,
    );
    assert_eq!(
        stored.units[&line.exchanger].exchanger_zone_pinch,
        Some(pinch)
    );
}

#[test]
fn rejects_infeasible_and_over_or_under_specified_approaches() {
    let mut line = ExchangerProject::new();
    let mut spec = fixed_spec();
    spec.minimum_approach_k = 66.0;
    line.set(spec);
    let error = line.solve().unwrap_err();
    assert_eq!(error.unit, Some(line.exchanger));
    assert!(error.message.contains("approach"), "{error:?}");

    let mut spec = fixed_spec();
    spec.passes[1].thermal = ExchangerPassThermal::TerminalApproach {
        reference_pass: 1,
        approach_k: Some(500.0),
    };
    line.set(spec);
    assert_eq!(line.solve().unwrap_err().unit, Some(line.exchanger));

    for (reference_pass, approach_k) in [(3, Some(80.0)), (8, Some(80.0)), (1, None)] {
        let mut spec = fixed_spec();
        spec.passes[1].thermal = ExchangerPassThermal::TerminalApproach {
            reference_pass,
            approach_k,
        };
        line.set(spec);
        assert!(line.solve().is_err());
    }

    let mut spec = fixed_spec();
    spec.passes[2].thermal = ExchangerPassThermal::Duty(Some(1_000.0));
    line.set(spec);
    assert!(line.solve().is_err()); // No remaining degree of freedom for the heat balance.
}

#[test]
fn a_fixed_approach_requires_a_flowing_reference_pass() {
    let mut line = ExchangerProject::new();
    let feed = line
        .project
        .flowsheet
        .stream(line.inlets[1])
        .unwrap()
        .from
        .unit;
    line.project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(0.0),
        },
    );
    let mut spec = fixed_spec();
    spec.passes[1].thermal = ExchangerPassThermal::Duty(Some(0.0));
    line.set(spec);
    let error = line.solve().unwrap_err();
    assert_eq!(error.unit, Some(line.exchanger));
    assert!(error.message.contains("reference"), "{error:?}");
}

#[test]
fn legacy_v4_count_and_connections_survive_without_thermal_settings() {
    let mut line = ExchangerProject::new();
    line.set(fixed_spec());
    let mut value: Value = serde_json::from_str(&line.project.to_json().unwrap()).unwrap();
    assert_eq!(value["format_version"], 5);
    let unit = value["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "multi_stream_exchanger")
        .unwrap();
    let record = &mut unit["spec"]["unit"];
    // A payload cannot specify an approach and an outlet temperature together.
    record["pass_specs"][0]["thermal"]["terminal_approach"]["outlet_temperature_k"] = json!(365.0);
    assert!(Project::from_json(&value.to_string()).is_err());
    let record = &mut value["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "multi_stream_exchanger")
        .unwrap()["spec"]["unit"];
    *record = json!({"kind": "multi_stream_exchanger", "passes": 3});
    line.project = Project::from_json(&value.to_string()).unwrap();
    for (k, port) in line.outlets.iter().enumerate() {
        let stream = line.project.flowsheet.stream(*port).unwrap();
        assert_eq!(stream.from, PortRef::new(line.exchanger, k * 2 + 1));
    }
    assert_eq!(
        line.project.flowsheet.unit(line.exchanger).unwrap().spec,
        UnitKind::MultiStreamExchanger.default_spec(),
    );
    assert!(line.solve().is_err());
}
