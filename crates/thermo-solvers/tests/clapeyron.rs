//! Mandatory offline Clapeyron checks. The live CI check supplies a freshly
//! generated candidate through THERMO_CLAPEYRON_REFERENCE without replacing Git fixtures.
mod common;

use serde_json::Value;
use thermo_data::ComponentDatabase;
use thermo_models::{CubicModel, CubicVariant, HomogeneousState, RootSelection};
use thermo_solvers::{
    CubicSaturationKind, FlashOptions, FlashPhase, PhFlashOptions, SaturationOptions, ph_flash,
    ph_flash_from, ps_flash, saturation_pressure, tp_flash,
};
use thermo_types::{
    ComponentId, Composition, CompositionBasis, NormalizationPolicy, Pressure, Temperature,
};

fn fixture() -> Value {
    let input = match std::env::var_os("THERMO_CLAPEYRON_REFERENCE") {
        Some(path) => std::fs::read_to_string(path).expect("read live Clapeyron candidate"),
        None => include_str!("../../../validation/fixtures/clapeyron-v1.json").into(),
    };
    let f: Value = serde_json::from_str(&input).expect("valid Clapeyron JSON");
    assert_eq!(f["schema"], "clapeyron-reference-v1");
    assert_eq!(f["clapeyron_version"], "0.6.30");
    assert_eq!(f["julia_version"], "1.11.7");
    common::assert_input_hashes("clapeyron-v1.json", &f);
    assert_eq!(f["ph"].as_array().unwrap().len(), 28);
    assert_eq!(f["homogeneous"].as_array().unwrap().len(), 60);
    assert_eq!(
        f["homogeneous"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["evaluation_precision_bits"] == 256)
            .count(),
        2
    );
    f
}

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn model(case: &Value, fractions: &str) -> CubicModel {
    let composition = Composition::new(
        CompositionBasis::Mole,
        case["ids"]
            .as_array()
            .unwrap()
            .iter()
            .zip(numbers(&case[fractions]))
            .map(|(id, x)| (ComponentId::new(id.as_str().unwrap()).unwrap(), x))
            .collect(),
        NormalizationPolicy::RequireUnitSum,
    )
    .unwrap();
    let variant = match case["variant"].as_str().unwrap() {
        "PR" => CubicVariant::PengRobinson,
        "PR-BM" => CubicVariant::PengRobinsonBostonMathias,
        "SRK" => CubicVariant::SoaveRedlichKwong,
        other => panic!("unknown Julia fixture variant {other}"),
    };
    CubicModel::new(
        &ComponentDatabase::embedded().unwrap(),
        &composition,
        variant,
        case["kij"]
            .as_array()
            .unwrap()
            .iter()
            .map(numbers)
            .collect(),
        "explicit matched Clapeyron fixture interactions",
    )
    .unwrap()
}

#[test]
fn srk_matches_independent_clapeyron() {
    let input = match std::env::var_os("THERMO_SRK_REFERENCE") {
        Some(path) => std::fs::read_to_string(path).expect("read live SRK candidate"),
        None => include_str!("../../../validation/fixtures/srk-clapeyron-v1.json").into(),
    };
    let f: Value = serde_json::from_str(&input).expect("valid SRK JSON");
    assert_eq!(f["schema"], "srk-clapeyron-reference-v1");
    assert_eq!(f["clapeyron_version"], "0.6.30");
    assert_eq!(f["julia_version"], "1.11.7");
    common::assert_input_hashes("srk-clapeyron-v1.json", &f);
    common::assert_input_sha256(
        "srk-clapeyron-v1.json",
        "validation/julia/generate_srk.jl",
        f["generator_sha256"].as_str().unwrap(),
    );
    common::assert_input_sha256(
        "srk-clapeyron-v1.json",
        "validation/julia/Manifest.toml",
        f["manifest_sha256"].as_str().unwrap(),
    );
    let homogeneous = f["homogeneous"].as_array().unwrap();
    assert_eq!(homogeneous.len(), 5);
    for case in homogeneous {
        let id = case["id"].as_str().unwrap();
        let t = Temperature::new(case["T"].as_f64().unwrap()).unwrap();
        let p = Pressure::new(case["p"].as_f64().unwrap()).unwrap();
        let root = match case["root"].as_str().unwrap() {
            "liquid" => RootSelection::SmallestVolume,
            "vapour" => RootSelection::LargestVolume,
            other => panic!("unknown SRK reference root {other}"),
        };
        let state = model(case, "x").evaluate(t, p, root).unwrap();
        compare_state(&f, &state, &case["state"], id);
        println!(
            "{id}: |d rho|={:e} kg/m3, |dh|={:e} J/mol, |d cp|={:e} J/(mol K)",
            (state.mass_density - case["state"]["mass_density"].as_f64().unwrap()).abs(),
            (state.enthalpy - case["state"]["h"].as_f64().unwrap()).abs(),
            (state.cp - case["state"]["cp"].as_f64().unwrap()).abs(),
        );
    }

    let tp_cases = f["tp"].as_array().unwrap();
    let pure = f["pure_saturation"].as_array().unwrap();
    assert_eq!(tp_cases.len(), 4);
    assert_eq!(pure.len(), 1);
    for case in tp_cases.iter().chain(pure) {
        let id = case["id"].as_str().unwrap();
        let m = model(case, "z");
        let t = Temperature::new(case["T"].as_f64().unwrap()).unwrap();
        let p = Pressure::new(case["p"].as_f64().unwrap()).unwrap();
        let expected = case["phases"].as_array().unwrap();
        if case["vapor_fraction"].is_null() {
            let tp = tp_flash(&m, t, p, FlashOptions::default()).unwrap();
            assert!(tp.max_ln_fugacity_residual <= 1e-10);
            assert!(tp.max_component_balance_residual <= 1e-10);
            compare_srk_phases(&f, &tp.phases, expected, &format!("{id} TP"));
        } else {
            let sat = saturation_pressure(
                &m,
                t,
                CubicSaturationKind::Bubble,
                SaturationOptions::default(),
            )
            .unwrap();
            close(&f, "pressure", sat.pressure_pa, p.value(), id);
            println!(
                "{id}: |dp_sat|={:e} Pa",
                (sat.pressure_pa - p.value()).abs()
            );
        }
        let h = case["targets"]["h"].as_f64().unwrap();
        let s = case["targets"]["s"].as_f64().unwrap();
        let ph = ph_flash(&m, p, h, PhFlashOptions::default()).unwrap();
        let ps = ps_flash(&m, p, s, PhFlashOptions::default()).unwrap();
        assert!(ph.scaled_energy_residual.abs() <= 1e-10);
        assert!(ps.scaled_entropy_residual.abs() <= 1e-10);
        for (solve, temperature, phases) in [
            ("PH", ph.temperature_k, &ph.phases),
            ("PS", ps.temperature_k, &ps.phases),
        ] {
            let context = format!("{id} {solve}");
            close(&f, "temperature", temperature, t.value(), &context);
            compare_srk_phases(&f, phases, expected, &context);
            println!("{context}: |dT|={:e} K", (temperature - t.value()).abs());
        }
    }
}

fn compare_srk_phases(f: &Value, actual: &[FlashPhase], expected: &[Value], context: &str) {
    assert_eq!(actual.len(), expected.len(), "{context}: phase count");
    for (phase, reference) in actual.iter().zip(expected) {
        let fraction = reference["fraction"].as_f64().unwrap();
        close(f, "fraction", phase.phase_fraction, fraction, context);
        let composition = numbers(&reference["composition"]);
        assert_eq!(phase.composition.len(), composition.len(), "{context}");
        for (a, b) in phase.composition.iter().zip(composition) {
            close(f, "composition", *a, b, context);
        }
        compare_state(f, &phase.state, &reference["state"], context);
        if actual.len() == 2 {
            println!(
                "{context}: |d fraction|={:e}",
                (phase.phase_fraction - fraction).abs()
            );
        }
    }
}

fn close(f: &Value, key: &str, actual: f64, expected: f64, context: &str) {
    let b = numbers(&f["tolerances"][key]);
    let limit = b[0] + b[1] * expected.abs();
    assert!(
        actual.is_finite() && expected.is_finite() && (actual - expected).abs() <= limit,
        "{context}: {key}: Rust {actual:e}, Clapeyron {expected:e}, deviation {:e}, budget {limit:e}",
        (actual - expected).abs()
    );
}

fn compare_state(f: &Value, s: &HomogeneousState, expected: &Value, context: &str) {
    for (key, actual) in [
        ("Z", s.compressibility),
        ("molar_volume", s.molar_volume),
        ("mass_density", s.mass_density),
        ("h", s.enthalpy),
        ("s", s.entropy),
        ("h_res", s.residual_enthalpy),
        ("s_res", s.residual_entropy),
        ("cp", s.cp),
        ("cv", s.cv),
        ("sound", s.speed_of_sound),
    ] {
        close(f, key, actual, expected[key].as_f64().unwrap(), context);
    }
    let ln_phi = numbers(&expected["ln_phi"]);
    assert_eq!(ln_phi.len(), s.ln_fugacity_coefficients.len());
    for (actual, expected) in s.ln_fugacity_coefficients.iter().zip(ln_phi) {
        close(f, "ln_phi", *actual, expected, context);
    }
}

#[test]
fn homogeneous_properties_match_clapeyron() {
    let f = fixture();
    let mut max_density: f64 = 0.0;
    let mut max_enthalpy: f64 = 0.0;
    let mut max_cp: f64 = 0.0;
    for case in f["homogeneous"].as_array().unwrap() {
        let m = model(case, "x");
        let t = thermo_types::Temperature::new(case["T"].as_f64().unwrap()).unwrap();
        let p = Pressure::new(case["p"].as_f64().unwrap()).unwrap();
        let context = format!(
            "{} {:?}, T={}, p={}",
            case["variant"],
            case["ids"],
            t.value(),
            p.value()
        );
        assert!(!case["roots"].as_array().unwrap().is_empty());
        for root in case["roots"].as_array().unwrap() {
            let selection = match root["selection"].as_str().unwrap() {
                "smallest-volume" => RootSelection::SmallestVolume,
                "largest-volume" => RootSelection::LargestVolume,
                other => panic!("unknown selection {other}"),
            };
            let state = m.evaluate(t, p, selection).unwrap();
            compare_state(&f, &state, &root["state"], &context);
            max_density = max_density
                .max((state.mass_density - root["state"]["mass_density"].as_f64().unwrap()).abs());
            max_enthalpy =
                max_enthalpy.max((state.enthalpy - root["state"]["h"].as_f64().unwrap()).abs());
            max_cp = max_cp.max((state.cp - root["state"]["cp"].as_f64().unwrap()).abs());
        }
    }
    println!(
        "60 homogeneous Clapeyron comparisons: max |d density|={max_density:e} kg/m3, |dh|={max_enthalpy:e} J/mol, |d cp|={max_cp:e} J/(mol K)"
    );
}

#[test]
fn ph_equilibrium_matches_native_clapeyron_solver() {
    check_ph_equilibrium(f64::NAN);
}

#[test]
fn hinted_ph_equilibrium_matches_native_clapeyron_solver() {
    check_ph_equilibrium(1.0);
}

fn check_ph_equilibrium(hint_offset_k: f64) {
    let f = fixture();
    let mut max_temperature: f64 = 0.0;
    let mut max_fraction: f64 = 0.0;
    let mut max_enthalpy: f64 = 0.0;
    for case in f["ph"].as_array().unwrap() {
        let m = model(case, "z");
        let p = Pressure::new(case["p"].as_f64().unwrap()).unwrap();
        let target = case["target_h"].as_f64().unwrap();
        let expected_t = case["T"].as_f64().unwrap();
        let r = ph_flash_from(
            &m,
            p,
            target,
            PhFlashOptions::default(),
            expected_t + hint_offset_k,
        )
        .unwrap();
        let context = format!("{} {}", case["variant"], case["id"]);
        close(&f, "temperature", r.temperature_k, expected_t, &context);
        close(&f, "h", r.enthalpy, case["h"].as_f64().unwrap(), &context);
        max_enthalpy = max_enthalpy.max((r.enthalpy - case["h"].as_f64().unwrap()).abs());
        assert!(r.scaled_energy_residual.abs() <= 1e-10);
        // Saturation endpoints may retain an incipient phase (Rust) or contain
        // only the material phase (Clapeyron). Compare material phases using
        // the declared phase-fraction budget, then their complete properties.
        let threshold = f["tolerances"]["fraction"][0].as_f64().unwrap();
        close(
            &f,
            "fraction",
            case["phases"]
                .as_array()
                .unwrap()
                .iter()
                .map(|ph| ph["fraction"].as_f64().unwrap())
                .sum(),
            1.0,
            &context,
        );
        let phases: Vec<_> = case["phases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|ph| ph["fraction"].as_f64().unwrap() > threshold)
            .collect();
        let actual_phases: Vec<_> = r
            .phases
            .iter()
            .filter(|ph| ph.phase_fraction > threshold)
            .collect();
        assert!(!phases.is_empty(), "{context}: no material phase");
        assert_eq!(
            actual_phases.len(),
            phases.len(),
            "{context}: material phase count"
        );
        max_temperature = max_temperature.max((r.temperature_k - expected_t).abs());
        for (actual, expected) in actual_phases.iter().zip(phases) {
            let beta = expected["fraction"].as_f64().unwrap();
            close(&f, "fraction", actual.phase_fraction, beta, &context);
            max_fraction = max_fraction.max((actual.phase_fraction - beta).abs());
            assert_eq!(
                actual.composition.len(),
                expected["composition"].as_array().unwrap().len(),
                "{context}: component count"
            );
            for (x, y) in actual
                .composition
                .iter()
                .zip(numbers(&expected["composition"]))
            {
                close(&f, "composition", *x, y, &context);
            }
            compare_state(&f, &actual.state, &expected["state"], &context);
        }
    }
    println!(
        "28 native Clapeyron PH comparisons: max |dT|={max_temperature:e} K, |d beta|={max_fraction:e}, |dh|={max_enthalpy:e} J/mol"
    );
}
