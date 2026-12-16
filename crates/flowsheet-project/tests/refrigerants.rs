use flowsheet_core::{StreamId, UnitId};
use flowsheet_project::{PackageChoice, Project, solve_project};
use serde::Deserialize;
use std::ops::ControlFlow;

#[derive(Deserialize)]
struct Cycle {
    component: String,
    suction_k: f64,
    low_pa: f64,
    high_pa: f64,
    discharge_k: f64,
    valve_quality: f64,
    power_w: f64,
    cooling_w: f64,
    cop: f64,
}
#[derive(Deserialize)]
struct References {
    cycles: Vec<Cycle>,
}

#[test]
fn refrigeration_examples_solve_close_and_reopen() {
    let refs: References = serde_json::from_str(include_str!(
        "../../../validation/refrigerants/heos-v1.json"
    ))
    .unwrap();
    let cases = [
        include_str!("../../../examples/r744-refrigeration.flowsheet.json"),
        include_str!("../../../examples/r717-refrigeration.flowsheet.json"),
    ];
    for (json, reference) in cases.into_iter().zip(refs.cycles) {
        let mut project = Project::from_json(json).unwrap();
        assert_eq!(project.package.variant, PackageChoice::Refrigerant);
        assert_eq!(project.package.components, [reference.component]);
        let run = |p: &Project| {
            solve_project(
                p,
                &p.package.prepare().unwrap(),
                |_| ControlFlow::Continue(()),
                0,
            )
            .unwrap()
        };
        let results = run(&project);
        let state = |id| results.streams[&StreamId(id)].state.as_ref().unwrap();
        let power = results.units[&UnitId(2)].rotating.as_ref().unwrap().stages[0].power_w;
        let cooling = results.units[&UnitId(5)].duty_w;
        let rejected = -results.units[&UnitId(3)].duty_w;
        let quality = state(4).vapor_fraction.unwrap();
        println!(
            "{}: discharge {} K, power {power} W, cooling {cooling} W, COP {}, quality {quality}",
            project.package.components[0],
            state(2).temperature_k,
            cooling / power
        );
        for (actual, expected) in [
            (state(1).temperature_k, reference.suction_k),
            (state(1).pressure_pa, reference.low_pa),
            (state(2).pressure_pa, reference.high_pa),
            (state(2).temperature_k, reference.discharge_k),
            (power, reference.power_w),
            (cooling, reference.cooling_w),
            (cooling / power, reference.cop),
            (quality, reference.valve_quality),
        ] {
            // Fixed-pressure comparison includes the Gao/HEOS R difference.
            assert!(
                (actual / expected - 1.).abs() < 5e-6,
                "{actual} vs {expected}"
            );
        }
        assert!((power + cooling - rejected).abs() < 1e-3);
        assert!((state(3).enthalpy_j_mol - state(4).enthalpy_j_mol).abs() < 1e-5);
        assert_eq!(state(1).pressure_pa, state(5).pressure_pa);
        assert_eq!(state(1).enthalpy_j_mol, state(5).enthalpy_j_mol);
        assert!(
            results
                .streams
                .values()
                .all(|s| (s.mass_flow_kg_s - 1.).abs() < 1e-9)
        );
        project.results = Some(results);
        let reopened = Project::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(reopened.package, project.package);
        assert_eq!(run(&reopened).streams, reopened.results.unwrap().streams);
    }
}
