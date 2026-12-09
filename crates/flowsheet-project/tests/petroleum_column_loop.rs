//! A dry two-fractionator loop using the existing project/recycle interface.
//! The independent reference solves both MESH blocks in one residual system.

use std::ops::ControlFlow;

use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::{
    BottomSpecification, ColumnInternals, DistillationCondenser, FractionatorBottom,
    PetroleumFractionatorSpec, TopSpecification,
};
use flowsheet_core::{
    Calculation, EnergySourceDuty, MaterialStream, PortRef, RecycleOptions, RecycleSolver,
    StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{PackageChoice, PackageSelection, Project, ResultSet, solve_project};
use serde_json::Value;
use thermo_data::PseudoComponentInput;

const FIXTURE: &str = include_str!("../../../validation/columns/petroleum-column-loop-v1.json");

fn number(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap()
}

fn count(value: &Value, key: &str) -> u16 {
    u16::try_from(value[key].as_u64().unwrap()).unwrap()
}

fn numbers(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn near(actual: f64, expected: f64, absolute: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= absolute + relative * expected.abs(),
        "actual {actual}, expected {expected}"
    );
}

struct ColumnPorts {
    unit: UnitId,
    condenser: StreamId,
    reboiler: StreamId,
}

fn column(
    project: &mut Project,
    data: &Value,
    pressure: f64,
    return_stage: Option<u16>,
) -> ColumnPorts {
    let fs = &mut project.flowsheet;
    let unit = fs.add_unit(UnitKind::PetroleumFractionator);
    assert!(
        fs.set_spec(
            unit,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(
                PetroleumFractionatorSpec {
                    feeds: if return_stage.is_some() { 2 } else { 1 },
                    feed_stages: std::iter::once(count(data, "feedStage"))
                        .chain(return_stage)
                        .collect(),
                    internals: ColumnInternals::Trays(count(data, "trays")),
                    pressure_pa: Some(pressure),
                    condenser: match data["condenser"].as_str().unwrap() {
                        "total" => DistillationCondenser::Total,
                        "partial_vapor" => DistillationCondenser::PartialVapor,
                        unknown => panic!("unknown condenser {unknown}"),
                    },
                    top: TopSpecification::RefluxRatio(Some(number(data, "refluxRatio"))).into(),
                    bottom: FractionatorBottom::Reboiler(BottomSpecification::DistillateFraction(
                        Some(number(data, "distillateFraction"),)
                    )),
                    ..Default::default()
                },
            ))
        )
    );
    let ports = fs.unit(unit).unwrap().ports();
    let index = |label| ports.iter().position(|p| p.label() == label).unwrap();
    let sink = fs.add_unit(UnitKind::EnergySink);
    let condenser = fs
        .connect(
            PortRef::new(unit, index("condenser duty")),
            PortRef::new(sink, 0),
        )
        .unwrap();
    let source = fs.add_unit(UnitKind::EnergySource);
    assert!(fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated
        }
    ));
    let reboiler = fs
        .connect(
            PortRef::new(source, 0),
            PortRef::new(unit, index("reboiler duty")),
        )
        .unwrap();
    ColumnPorts {
        unit,
        condenser,
        reboiler,
    }
}

struct Rig {
    project: Project,
    columns: [ColumnPorts; 2],
    feed: StreamId,
    products: [StreamId; 2],
    transfer: StreamId,
    vapor: StreamId,
    tear: Option<StreamId>,
}

impl Rig {
    fn new(fixture: &Value, feedback: bool) -> Self {
        let components = fixture["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                PseudoComponentInput::new(
                    c["id"].as_str().unwrap(),
                    number(c, "tb"),
                    number(c, "sg"),
                )
            })
            .collect();
        let mut project = Project::new(PackageSelection::with_pseudo_components(
            PackageChoice::PengRobinson,
            vec![],
            components,
            vec![vec![0.0; 2]; 2],
            "explicit zero-kij approximation on the independently characterised petroleum-v1 cuts",
        ));
        let pressure = number(fixture, "pressure");
        let a = column(
            &mut project,
            &fixture["sections"][0],
            pressure,
            feedback.then(|| count(fixture, "returnStage")),
        );
        let b = column(&mut project, &fixture["sections"][1], pressure, None);
        let fs = &mut project.flowsheet;
        let fresh = fs.add_unit(UnitKind::Feed);
        let input = &fixture["feed"];
        assert!(fs.set_spec(
            fresh,
            UnitSpec::Feed {
                temperature_k: Some(number(input, "temperature")),
                pressure_pa: Some(pressure),
                molar_flow_mol_s: Some(number(input, "flow")),
            }
        ));
        project.feeds.insert(fresh, numbers(&input["composition"]));
        let feed = fs
            .connect(PortRef::new(fresh, 0), PortRef::new(a.unit, 0))
            .unwrap();
        let transfer = fs
            .connect(PortRef::new(a.unit, 2), PortRef::new(b.unit, 0))
            .unwrap();
        let top = fs.add_unit(UnitKind::Product);
        let bottom = fs.add_unit(UnitKind::Product);
        let products = [
            fs.connect(PortRef::new(a.unit, 1), PortRef::new(top, 0))
                .unwrap(),
            fs.connect(PortRef::new(b.unit, 2), PortRef::new(bottom, 0))
                .unwrap(),
        ];
        let (vapor, tear) = if feedback {
            let recycle = fs.add_unit(UnitKind::RecycleBlock);
            let second_feed = fs
                .unit(a.unit)
                .unwrap()
                .ports()
                .iter()
                .position(|p| p.label() == "feed 2")
                .unwrap();
            (
                fs.connect(PortRef::new(b.unit, 1), PortRef::new(recycle, 0))
                    .unwrap(),
                Some(
                    fs.connect(PortRef::new(recycle, 1), PortRef::new(a.unit, second_feed))
                        .unwrap(),
                ),
            )
        } else {
            let overhead = fs.add_unit(UnitKind::Product);
            (
                fs.connect(PortRef::new(b.unit, 1), PortRef::new(overhead, 0))
                    .unwrap(),
                None,
            )
        };
        Self {
            project,
            columns: [a, b],
            feed,
            products,
            transfer,
            vapor,
            tear,
        }
    }

    fn check(&self, result: &ResultSet, data: &Value, pressure: f64) {
        let identifiers = self.products.into_iter().chain([self.transfer, self.vapor]);
        let streams = data["products"]
            .as_array()
            .unwrap()
            .iter()
            .chain([&data["transfer"], &data["vapor"]]);
        for (id, expected) in identifiers.zip(streams) {
            let actual = &result.streams[&id];
            near(actual.molar_flow_mol_s, number(expected, "flow"), 2e-5, 0.0);
            let state = actual.state.as_ref().unwrap();
            assert_eq!(state.pressure_pa, pressure);
            assert_eq!(
                state.vapor_fraction,
                Some(if id == self.vapor { 1.0 } else { 0.0 })
            );
            near(
                state.temperature_k,
                number(expected, "temperature"),
                2e-5,
                0.0,
            );
            near(state.enthalpy_j_mol, number(expected, "h"), 0.02, 0.0);
            for (&x, y) in state
                .mole_fractions
                .iter()
                .zip(numbers(&expected["composition"]))
            {
                near(x, y, 2e-7, 0.0);
            }
        }
        let mut net_duty = 0.0;
        for (ports, expected) in self.columns.iter().zip(data["columns"].as_array().unwrap()) {
            let unit = &result.units[&ports.unit];
            assert!(unit.max_scaled_component_residual.unwrap() < 1e-8);
            assert!(unit.scaled_energy_residual.unwrap().abs() < 2e-9);
            let column = unit.distillation_column.as_ref().unwrap();
            let temperatures = numbers(&expected["temperatures"]);
            assert_eq!(column.stage_temperatures_k.len(), temperatures.len());
            for (&t, target) in column.stage_temperatures_k.iter().zip(temperatures) {
                near(t, target, 2e-5, 0.0);
            }
            near(
                column.reflux_mol_s.unwrap(),
                number(expected, "reflux"),
                2e-5,
                0.0,
            );
            for (key, port, duty) in [
                (
                    "condenser_duty_w",
                    ports.condenser,
                    -column.condenser_duty_w,
                ),
                ("reboiler_duty_w", ports.reboiler, column.reboiler_duty_w),
            ] {
                near(duty, number(expected, key), 0.02, 2e-6);
                let port_duty = result.energy_streams[&port].duty_w;
                assert_eq!(
                    port_duty,
                    if port == ports.condenser { -duty } else { duty }
                );
                net_duty += duty;
            }
        }

        let connected = |id| &result.streams[&id];
        let feed = connected(self.feed);
        let external: Vec<_> = self
            .products
            .into_iter()
            .chain((self.tear.is_none()).then_some(self.vapor))
            .map(connected)
            .collect();
        for (i, z) in feed
            .state
            .as_ref()
            .unwrap()
            .mole_fractions
            .iter()
            .enumerate()
        {
            let output: f64 = external
                .iter()
                .map(|s| s.molar_flow_mol_s * s.state.as_ref().unwrap().mole_fractions[i])
                .sum();
            near(output, feed.molar_flow_mol_s * z, 2e-6, 0.0);
        }
        let output_h: f64 = external
            .iter()
            .map(|s| s.molar_flow_mol_s * s.state.as_ref().unwrap().enthalpy_j_mol)
            .sum();
        near(
            output_h,
            feed.molar_flow_mol_s * feed.state.as_ref().unwrap().enthalpy_j_mol + net_duty,
            0.05,
            0.0,
        );
    }
}

#[test]
fn coupled_fractionators_match_the_simultaneous_reference_and_once_through_case() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut top_flows = Vec::new();
    for (feedback, case) in [(false, "once_through"), (true, "coupled")] {
        let mut rig = Rig::new(&fixture, feedback);
        let package = rig.project.package.prepare().unwrap();
        let result = if feedback {
            let feeds = rig.project.feed_compositions().unwrap();
            let solve = |solver: RecycleSolver| {
                let report = rig
                    .project
                    .flowsheet
                    .solve_network_with_recycle_options(
                        package.package(),
                        &feeds,
                        RecycleOptions {
                            method: solver.method(),
                            ..Default::default()
                        },
                        |_| ControlFlow::Continue(()),
                    )
                    .unwrap_or_else(|e| panic!("{}: {}", solver.label(), e.message));
                eprintln!(
                    "{}: {} passes, {:?}, {:.3} s",
                    solver.label(),
                    report.recycle.as_ref().unwrap().iterations,
                    report.performance.work,
                    report.performance.elapsed.as_secs_f64()
                );
                assert!(report.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
                report
            };
            let wegstein = solve(RecycleSolver::Wegstein);
            let to_results = |report: &Calculation, solver| {
                ResultSet::from_calculation(
                    report,
                    &rig.project.flowsheet,
                    &rig.project.fingerprints().with_recycle_solver(solver),
                    package.provenance().clone(),
                    0,
                )
            };
            for solver in [RecycleSolver::DirectSubstitution, RecycleSolver::Broyden] {
                let candidate = solve(solver);
                rig.check(
                    &to_results(&candidate, solver),
                    &fixture[case],
                    number(&fixture, "pressure"),
                );
                for (id, actual) in &candidate.streams {
                    let expected = &wegstein.streams[id];
                    let tolerance = 1e-10;
                    let check = |a: f64, b: f64, floor: f64| {
                        near(a, b, tolerance * a.abs().max(b.abs()).max(floor), 0.0);
                    };
                    check(actual.molar_flow_mol_s, expected.molar_flow_mol_s, 1.0);
                    check(
                        actual.enthalpy_flow_w(),
                        expected.enthalpy_flow_w(),
                        actual
                            .thermal_scale_w()
                            .max(expected.thermal_scale_w())
                            .max(1.0),
                    );
                    if let (Some(a), Some(b)) = (&actual.state, &expected.state) {
                        check(a.temperature_k, b.temperature_k, 1.0);
                        check(a.pressure_pa, b.pressure_pa, 1.0);
                        for (&x, &y) in a.mole_fractions.iter().zip(&b.mole_fractions) {
                            check(x, y, 1.0);
                            check(
                                x * actual.molar_flow_mol_s,
                                y * expected.molar_flow_mol_s,
                                1.0,
                            );
                        }
                    }
                }
            }
            to_results(&wegstein, RecycleSolver::Wegstein)
        } else {
            solve_project(&rig.project, &package, |_| ControlFlow::Continue(()), 0)
                .unwrap_or_else(|e| panic!("{case}: {}", e.message))
        };
        near(
            result.streams[&rig.feed]
                .state
                .as_ref()
                .unwrap()
                .enthalpy_j_mol,
            number(&fixture["feed"], "h"),
            0.02,
            0.0,
        );
        rig.check(&result, &fixture[case], number(&fixture, "pressure"));
        top_flows.push(result.streams[&rig.products[0]].molar_flow_mol_s);
        if let Some(tear) = rig.tear {
            let recycle = result.recycle.as_ref().unwrap();
            assert_eq!(recycle.tears.len(), 1);
            assert_eq!(recycle.tears[0].0, tear.0);
            assert!(recycle.iterations > 1 && recycle.max_scaled_residual <= 1e-10);
            assert!(rig.project.flowsheet.calculation_order().is_err());
            let failed = rig
                .project
                .flowsheet
                .solve_recycles(
                    package.package(),
                    &rig.project.feed_compositions().unwrap(),
                    &[(
                        tear,
                        MaterialStream {
                            particles: Vec::new(),
                            molar_flow_mol_s: 0.0,
                            state: None,
                        },
                    )]
                    .into(),
                    RecycleOptions {
                        maximum_iterations: 1,
                        ..Default::default()
                    },
                    |_| ControlFlow::Continue(()),
                )
                .unwrap_err();
            assert!(
                failed
                    .message
                    .contains("Recycle did not converge after 1 iterations"),
                "{}",
                failed.message
            );
        } else {
            assert!(result.recycle.is_none());
        }
        rig.project.results = Some(result);
        let saved = rig.project.to_json().unwrap();
        assert_eq!(
            Project::from_json(&saved).unwrap().to_json().unwrap(),
            saved
        );
    }
    assert!(top_flows[1] - top_flows[0] > 5.0);
}

#[test]
fn column_transfer_at_insufficient_pressure_is_rejected() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut rig = Rig::new(&fixture, false);
    let b = rig.columns[1].unit;
    let mut spec = rig.project.flowsheet.unit(b).unwrap().spec.clone();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(column)) = &mut spec else {
        panic!("expected fractionator")
    };
    column.pressure_pa = Some(number(&fixture, "pressure") + 5000.0);
    assert!(rig.project.flowsheet.set_spec(b, spec));
    let package = rig.project.package.prepare().unwrap();
    let error =
        solve_project(&rig.project, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert_eq!(error.unit, Some(b));
    assert!(
        error
            .message
            .contains("column pressure exceeds feed 1 pressure"),
        "{}",
        error.message
    );
}
