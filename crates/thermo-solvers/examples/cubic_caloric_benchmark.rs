//! Release-mode PH and PS comparison using exact inputs from the A14 fixture.
use serde_json::Value;
use std::{hint::black_box, time::Instant};
use thermo_data::ComponentDatabase;
use thermo_models::{CubicModel, CubicVariant};
use thermo_solvers::{FlashPhase, PhFlashOptions, ph_flash, ps_flash};
use thermo_types::{
    ComponentId, Composition, CompositionBasis, NormalizationPolicy, Phase, Pressure,
};

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn measure(mut solve: impl FnMut()) -> [f64; 7] {
    const CALLS_PER_SAMPLE: u32 = 2000;
    solve();
    let mut samples = [0.0; 7];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..CALLS_PER_SAMPLE {
            solve();
        }
        *sample = start.elapsed().as_secs_f64() * 1e6 / f64::from(CALLS_PER_SAMPLE);
    }
    samples.sort_by(f64::total_cmp);
    samples
}

fn main() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../validation/rotating/ps-v1.json")).unwrap();
    let database = ComponentDatabase::embedded().unwrap();
    let options = PhFlashOptions::default();
    for (variant, id) in [
        ("PR-BM", "binary-vapor"),
        ("PR", "binary-liquid"),
        ("PR-BM", "ng-split"),
        ("PR", "narrow-boiling"),
    ] {
        let case = fixture["ps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["variant"] == variant && case["id"] == id)
            .unwrap();
        let compare = |key: &str, actual: f64, expected: f64| {
            let budget = &fixture["tolerances"][key];
            let limit = number(&budget[0]) + number(&budget[1]) * expected.abs();
            assert!(
                (actual - expected).abs() <= limit,
                "{variant} {id} {key}: {actual:e} vs {expected:e}, tolerance {limit:e}"
            );
        };
        let z = case["z"].as_array().unwrap();
        let composition = Composition::new(
            CompositionBasis::Mole,
            case["ids"]
                .as_array()
                .unwrap()
                .iter()
                .zip(z)
                .map(|(id, fraction)| {
                    (
                        ComponentId::new(id.as_str().unwrap()).unwrap(),
                        number(fraction),
                    )
                })
                .collect(),
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        let kij = case["kij"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row.as_array().unwrap().iter().map(number).collect())
            .collect();
        let model = CubicModel::new(
            &database,
            &composition,
            if variant == "PR" {
                CubicVariant::PengRobinson
            } else {
                CubicVariant::PengRobinsonBostonMathias
            },
            kij,
            "A14 cubic caloric benchmark interactions",
        )
        .unwrap();
        let pressure = Pressure::new(number(&case["p"])).unwrap();
        let h = number(&case["target_h"]);
        let s = number(&case["target_s"]);
        let check = |temperature, enthalpy, entropy, phases: &[FlashPhase], residual: f64| {
            compare("temperature_K", temperature, number(&case["T"]));
            compare("enthalpy_J_per_mol", enthalpy, h);
            compare("entropy_J_per_mol_K", entropy, s);
            assert!(residual.abs() <= options.energy_tolerance);
            assert_eq!(phases.len() as u64, case["phases"].as_u64().unwrap());
            for phase in phases {
                let (fraction, expected) = if phases.len() == 1 {
                    (1.0, z)
                } else {
                    let vapor = number(&case["vapor_fraction"]);
                    if phase.phase == Phase::Vapor {
                        (vapor, case["vapor"].as_array().unwrap())
                    } else {
                        (1.0 - vapor, case["liquid"].as_array().unwrap())
                    }
                };
                compare("phase_fraction", phase.phase_fraction, fraction);
                assert_eq!(phase.composition.len(), expected.len());
                for (&actual, expected) in phase.composition.iter().zip(expected) {
                    compare("composition", actual, number(expected));
                }
            }
        };
        let print = |spec, iterations: usize, samples: [f64; 7]| {
            // These cases use the outer TP solve. Both endpoints are sampled
            // once, then each reported outer iteration evaluates one TP flash.
            println!(
                "{variant} {id} {spec}: {} TP samples, {:.3} us/op [{:.3}, {:.3}]",
                iterations + 2,
                samples[3],
                samples[0],
                samples[6],
            );
        };
        let ph = ph_flash(&model, pressure, h, options).unwrap();
        check(
            ph.temperature_k,
            ph.enthalpy,
            ph.tp.as_ref().unwrap().entropy(),
            &ph.phases,
            ph.scaled_energy_residual,
        );
        print(
            "PH",
            ph.iterations,
            measure(|| {
                black_box(ph_flash(black_box(&model), pressure, black_box(h), options).unwrap());
            }),
        );
        let ps = ps_flash(&model, pressure, s, options).unwrap();
        check(
            ps.temperature_k,
            ps.enthalpy,
            ps.entropy,
            &ps.phases,
            ps.scaled_entropy_residual,
        );
        print(
            "PS",
            ps.iterations,
            measure(|| {
                black_box(ps_flash(black_box(&model), pressure, black_box(s), options).unwrap());
            }),
        );
    }
}
