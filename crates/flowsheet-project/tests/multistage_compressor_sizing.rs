use std::ops::ControlFlow;

use flowsheet_core::units::RotatingSpec;
use flowsheet_core::units::rotating::{
    CompressorSizingBasis, CompressorSizingDiagnostic, CompressorSizingResult,
    MultistageCompressorSpec,
};
use flowsheet_core::{EnergySourceDuty, PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{CubicVariantChoice, PackageSelection, Project, ResultSet, solve_project};

const SOLVED_FLOW: f64 = 10.0;
const INLET_T: f64 = 315.0;
const INLET_P: f64 = 100_000.0;
const COOLER_T: f64 = 300.0;
const BASIS: CompressorSizingBasis = CompressorSizingBasis {
    design_molar_flow_mol_s: Some(25.0),
    capacity_margin_fraction: 0.1,
    driver_margin_fraction: 0.2,
    intercooler_margin_fraction: 0.3,
};

struct Train {
    project: Project,
    unit: UnitId,
    outlet: StreamId,
    driver: StreamId,
    cooling: StreamId,
}

impl Train {
    fn new(flow: f64, outlet_pressure: f64, stages: u16) -> Self {
        let mut project = Project::new(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["nitrogen".into()],
            "pure nitrogen sizing test",
        ));
        let fs = &mut project.flowsheet;
        let feed = fs.add_unit(UnitKind::Feed);
        let unit = fs.add_unit(UnitKind::MultistageCompressor);
        let product = fs.add_unit(UnitKind::Product);
        let energy_source = fs.add_unit(UnitKind::EnergySource);
        let energy_sink = fs.add_unit(UnitKind::EnergySink);
        assert!(fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(INLET_T),
                pressure_pa: Some(INLET_P),
                molar_flow_mol_s: Some(flow),
            },
        ));
        assert!(fs.set_spec(
            energy_source,
            UnitSpec::EnergySource {
                duty: EnergySourceDuty::Calculated,
            },
        ));
        assert!(fs.set_spec(
            unit,
            UnitSpec::Rotating(RotatingSpec::MultistageCompressor(
                MultistageCompressorSpec {
                    stages,
                    outlet_pressure_pa: Some(outlet_pressure),
                    efficiency: 0.8,
                    intercooler_temperature_k: (stages > 1).then_some(COOLER_T),
                    sizing: None,
                }
            )),
        ));
        project.feeds.insert(feed, vec![1.0]);
        fs.connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
            .unwrap();
        let outlet = fs
            .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
            .unwrap();
        let driver = fs
            .connect(PortRef::new(energy_source, 0), PortRef::new(unit, 2))
            .unwrap();
        let cooling = fs
            .connect(PortRef::new(unit, 3), PortRef::new(energy_sink, 0))
            .unwrap();
        Self {
            project,
            unit,
            outlet,
            driver,
            cooling,
        }
    }

    fn size(&mut self, basis: CompressorSizingBasis) {
        let UnitSpec::Rotating(RotatingSpec::MultistageCompressor(mut spec)) =
            self.project.flowsheet.unit(self.unit).unwrap().spec.clone()
        else {
            panic!("expected multistage compressor");
        };
        spec.sizing = Some(basis);
        assert!(self.project.flowsheet.set_spec(
            self.unit,
            UnitSpec::Rotating(RotatingSpec::MultistageCompressor(spec)),
        ));
    }

    fn solve(&self) -> ResultSet {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
        .unwrap()
    }

    fn sizing(&self, result: &ResultSet) -> CompressorSizingResult {
        result.units[&self.unit]
            .rotating
            .as_ref()
            .unwrap()
            .compressor_sizing
            .clone()
            .unwrap()
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-8 * expected.abs().max(1.0),
        "{actual} vs {expected}"
    );
}

#[test]
fn design_basis_uses_each_stage_inlet_and_preserves_legacy_balances_and_results() {
    let mut train = Train::new(SOLVED_FLOW, 800_000.0, 3);
    train.project.results = Some(train.solve());
    let legacy_json = train.project.to_json().unwrap();
    assert!(!legacy_json.contains("\"sizing\"") && !legacy_json.contains("\"compressor_sizing\""));
    train.project = Project::from_json(&legacy_json).unwrap();
    let legacy = train.project.results.take().unwrap();
    assert_eq!(train.solve(), legacy);
    assert!(
        legacy.units[&train.unit]
            .rotating
            .as_ref()
            .unwrap()
            .compressor_sizing
            .is_none()
    );

    train.size(BASIS);
    train.project = Project::from_json(&train.project.to_json().unwrap()).unwrap();
    let solved = train.solve();
    let CompressorSizingResult::Calculated(report) = train.sizing(&solved) else {
        panic!(
            "expected a calculated design point: {:?}",
            train.sizing(&solved)
        );
    };
    assert_eq!(report.basis, BASIS);
    assert_eq!(report.solved_molar_flow_mol_s, SOLVED_FLOW);
    assert_eq!(report.stages.len(), 3);
    assert_eq!(report.controlling_capacity_stage, 1);
    assert!(report.property_domain_unassessed);

    let operating = legacy.units[&train.unit].rotating.as_ref().unwrap();
    let design_flow = BASIS.design_molar_flow_mol_s.unwrap();
    let package = train.project.package.prepare().unwrap();
    for (i, stage) in report.stages.iter().enumerate() {
        let pressure = INLET_P * 2.0_f64.powi(i as i32);
        let temperature = if i == 0 { INLET_T } else { COOLER_T };
        let inlet = package.package().tp(&[1.0], temperature, pressure).unwrap();
        let volume = design_flow * inlet.phases[0].state.molar_volume;
        assert_eq!(stage.stage, i as u16 + 1);
        close(stage.inlet_pressure_pa, pressure);
        close(stage.inlet_temperature_k, temperature);
        close(stage.actual_inlet_flow_m3_s, volume);
        close(stage.inlet_capacity_basis_m3_s, volume * 1.1);
        close(stage.shaft_load_w, operating.stages[i].power_w * 2.5);
        if i < 2 {
            let discharge = package
                .package()
                .tp(
                    &[1.0],
                    operating.stages[i].outlet_temperature_k,
                    2.0 * pressure,
                )
                .unwrap();
            let cooled = package
                .package()
                .tp(&[1.0], COOLER_T, 2.0 * pressure)
                .unwrap();
            let expected = design_flow * (discharge.enthalpy() - cooled.enthalpy()) * 1.3;
            close(stage.intercooler_duty_basis_w.unwrap(), expected);
        } else {
            assert_eq!(stage.intercooler_duty_basis_w, None);
        }
    }
    close(report.design_shaft_load_w, operating.power_w() * 2.5);
    close(report.driver_shaft_basis_w, operating.power_w() * 2.5 * 1.2);
    close(
        report.train_intercooler_duty_basis_w,
        operating.intercooler_duty_w * 2.5 * 1.3,
    );
    let baseline_unit = &legacy.units[&train.unit];
    let sized_unit = &solved.units[&train.unit];
    assert_eq!(sized_unit.duty_w, baseline_unit.duty_w);
    assert_eq!(
        sized_unit.scaled_energy_residual,
        baseline_unit.scaled_energy_residual
    );
    assert_eq!(
        sized_unit.max_scaled_component_residual,
        baseline_unit.max_scaled_component_residual
    );
    assert_eq!(
        solved.streams[&train.outlet].state,
        legacy.streams[&train.outlet].state
    );
    assert_eq!(solved.streams[&train.outlet].molar_flow_mol_s, SOLVED_FLOW);
    for stream in [train.driver, train.cooling] {
        assert_eq!(
            solved.energy_streams[&stream].duty_w,
            legacy.energy_streams[&stream].duty_w
        );
    }
    train.project.results = Some(solved.clone());
    let reopened = Project::from_json(&train.project.to_json().unwrap()).unwrap();
    assert_eq!(reopened.results.unwrap(), solved);
}

#[test]
fn invalid_or_missing_basis_and_outside_domain_leave_the_simulation_available() {
    let mut train = Train::new(SOLVED_FLOW, 200_000.0, 1);
    let legacy = train.solve();
    for invalid in [
        CompressorSizingBasis {
            design_molar_flow_mol_s: Some(0.0),
            ..BASIS
        },
        CompressorSizingBasis {
            capacity_margin_fraction: -0.1,
            ..BASIS
        },
        CompressorSizingBasis {
            driver_margin_fraction: f64::INFINITY,
            ..BASIS
        },
        CompressorSizingBasis {
            intercooler_margin_fraction: f64::NAN,
            ..BASIS
        },
    ] {
        train.size(invalid);
        let solved = train.solve();
        assert!(matches!(
            train.sizing(&solved),
            CompressorSizingResult::Unavailable(CompressorSizingDiagnostic::InvalidBasis(_))
        ));
        assert_eq!(
            solved.units[&train.unit].duty_w,
            legacy.units[&train.unit].duty_w
        );
    }
    train.size(CompressorSizingBasis {
        design_molar_flow_mol_s: None,
        ..BASIS
    });
    assert!(matches!(
        train.sizing(&train.solve()),
        CompressorSizingResult::Unavailable(CompressorSizingDiagnostic::MissingData(_))
    ));

    let mut zero = Train::new(0.0, 200_000.0, 1);
    zero.size(BASIS);
    assert!(matches!(
        zero.sizing(&zero.solve()),
        CompressorSizingResult::Unavailable(CompressorSizingDiagnostic::MissingData(_))
    ));

    let mut no_pressure_rise = Train::new(SOLVED_FLOW, INLET_P, 1);
    no_pressure_rise.size(BASIS);
    assert!(matches!(
        no_pressure_rise.sizing(&no_pressure_rise.solve()),
        CompressorSizingResult::Unavailable(CompressorSizingDiagnostic::OutsideDomain(_))
    ));

    train.size(BASIS);
    let CompressorSizingResult::Calculated(one_stage) = train.sizing(&train.solve()) else {
        panic!("expected a calculated single stage");
    };
    assert_eq!(one_stage.controlling_capacity_stage, 1);
    assert_eq!(one_stage.stages[0].intercooler_duty_basis_w, None);
    assert_eq!(one_stage.train_intercooler_duty_basis_w, 0.0);
}
