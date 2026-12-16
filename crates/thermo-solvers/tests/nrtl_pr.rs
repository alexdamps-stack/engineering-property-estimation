//! Offline checks against independently solved, formulation-matched Clapeyron cases.
mod common;

use serde_json::Value;
use thermo_models::{ActivityPhaseState, NrtlPrModel};
use thermo_solvers::{nrtl_pr_bubble_pressure, nrtl_pr_tp_flash};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT as R, Phase, Pressure, Temperature};

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn close(f: &Value, key: &str, actual: f64, expected: f64) {
    let b = &f["tolerances"][key];
    let limit = number(&b[0]) + number(&b[1]) * expected.abs();
    assert!(
        (actual - expected).abs() <= limit,
        "{key}: engine {actual}, reference {expected}, budget {limit}"
    );
}

fn check_phase(f: &Value, phase: &ActivityPhaseState, reference: &Value) {
    for (key, actual) in [
        ("h", phase.enthalpy),
        ("s", phase.entropy),
        ("cp", phase.cp),
        ("molar_volume", phase.molar_volume),
    ] {
        close(f, key, actual, number(&reference[key]));
    }
    for (i, &ln_phi) in phase.ln_fugacity_coefficients.iter().enumerate() {
        close(f, "ln_phi", ln_phi, number(&reference["ln_phi"][i]));
    }
}

#[test]
fn bubble_and_tp_match_clapeyron_with_real_vapor_calorics() {
    let f: Value =
        serde_json::from_str(include_str!("../../../validation/fixtures/nrtl-pr-v1.json")).unwrap();
    assert_eq!(f["schema"], "nrtl-pr-reference-v1");
    assert_eq!(f["julia_version"], "1.11.7");
    assert_eq!(f["clapeyron_version"], "0.6.30");
    common::assert_input_hashes("nrtl-pr-v1.json", &f);
    common::assert_input_sha256(
        "nrtl-pr-v1.json",
        "validation/julia/generate_nrtl_pr.jl",
        f["generator_sha256"].as_str().unwrap(),
    );
    common::assert_input_sha256(
        "nrtl-pr-v1.json",
        "validation/julia/Manifest.toml",
        f["manifest_sha256"].as_str().unwrap(),
    );
    let model = NrtlPrModel::from_embedded().unwrap();
    let bubbles = f["bubble"].as_array().unwrap();
    let splits = f["split"].as_array().unwrap();
    assert_eq!(bubbles.len(), 5);
    assert_eq!(splits.len(), 4);
    for row in bubbles {
        let t = Temperature::new(number(&row["T"])).unwrap();
        let actual = nrtl_pr_bubble_pressure(&model, t, number(&row["x"])).unwrap();
        close(&f, "p", actual.pressure_pa, number(&row["p"]));
        close(&f, "composition", actual.vapor[0], number(&row["y"]));
        assert!(actual.max_ln_fugacity_residual <= 3e-12);
    }
    for row in splits {
        let t = Temperature::new(number(&row["T"])).unwrap();
        let p = Pressure::new(number(&row["p"])).unwrap();
        let actual = nrtl_pr_tp_flash(&model, t, p, number(&row["z"])).unwrap();
        let [vapor, liquid] = &actual.phases[..] else {
            panic!("expected two phases")
        };
        assert_eq!((vapor.phase, liquid.phase), (Phase::Vapor, Phase::Liquid));
        close(&f, "fraction", vapor.phase_fraction, number(&row["beta"]));
        close(&f, "composition", vapor.composition[0], number(&row["y"]));
        close(&f, "composition", liquid.composition[0], number(&row["x"]));
        check_phase(&f, &vapor.state, &row["vapor"]);
        check_phase(&f, &liquid.state, &row["liquid"]);
        assert_eq!(
            vapor.state.caloric_reference,
            liquid.state.caloric_reference
        );
        assert_eq!(vapor.state.model.implementation_version, "nrtl-pr-v1");
        assert!(vapor.state.ln_fugacity_coefficients[0].abs() > 0.01);
        assert!(p.value() * vapor.state.molar_volume / (R * t.value()) < 0.99);
        assert!(liquid.state.inferred_regression_interval);
        assert!(actual.liquid_stability.unwrap().stable_in_trials);
        assert!(actual.max_ln_fugacity_residual <= 3e-12);
        assert!(actual.max_component_balance_residual < 1e-14);
        let at = model.at_temperature(t).unwrap();
        let z = number(&row["z"]);
        let homogeneous = [at.liquid(p, z), at.vapor(p, [z, 1.0 - z])];
        let split_g = vapor.phase_fraction * vapor.state.gibbs_energy
            + liquid.phase_fraction * liquid.state.gibbs_energy;
        for state in homogeneous {
            assert!(split_g < state.unwrap().gibbs_energy);
        }
    }
}

#[test]
fn bounded_phase_classification_and_pure_saturation() {
    let model = NrtlPrModel::from_embedded().unwrap();
    let t = Temperature::new(360.0).unwrap();
    for (p, phase) in [(20_000.0, Phase::Vapor), (400_000.0, Phase::Liquid)] {
        let flash = nrtl_pr_tp_flash(&model, t, Pressure::new(p).unwrap(), 0.5).unwrap();
        assert_eq!(flash.phases.len(), 1);
        assert_eq!(flash.phases[0].phase, phase);
        assert_eq!(flash.phases[0].phase_fraction, 1.0);
    }
    let at = model.at_temperature(t).unwrap();
    for x in [0.0, 1.0] {
        let sat = nrtl_pr_bubble_pressure(&model, t, x).unwrap();
        let p = Pressure::new(sat.pressure_pa).unwrap();
        let liquid = at.liquid(p, x).unwrap();
        let vapor = at.vapor(p, [x, 1.0 - x]).unwrap();
        assert!((liquid.gibbs_energy - vapor.gibbs_energy).abs() < 1e-7);
        assert!(vapor.enthalpy - liquid.enthalpy > 30_000.0);
        let flash = nrtl_pr_tp_flash(&model, t, p, x).unwrap();
        assert_eq!(flash.phases[0].phase, Phase::Liquid);
    }
    assert!(matches!(
        model.at_temperature(Temperature::new(380.0).unwrap()),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert!(matches!(
        at.vapor(Pressure::new(500_000.0).unwrap(), [0.5, 0.5]),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert!(matches!(
        nrtl_pr_tp_flash(&model, t, Pressure::new(101_300.0).unwrap(), f64::NAN),
        Err(CalculationError::InvalidInput(_))
    ));
}

#[test]
fn bubble_branch_is_monotone_and_retains_trace_vapor_components() {
    let model = NrtlPrModel::from_embedded().unwrap();
    for t in [337.69, 355.0, 373.13] {
        let t = Temperature::new(t).unwrap();
        let mut previous_pressure = 0.0;
        for x in [0.0, 1e-12, 0.05, 0.2, 0.4, 0.6, 0.8, 0.95, 1.0 - 1e-12, 1.0] {
            let sat = nrtl_pr_bubble_pressure(&model, t, x).unwrap();
            // Near a pure endpoint, the pressure change can be comparable
            // to the root tolerance. Check strict ordering at resolved steps.
            if (0.05..=0.95).contains(&x) {
                assert!(sat.pressure_pa > previous_pressure);
            }
            if 0.0 < x && x < 1.0 {
                assert!(sat.vapor[0] > x);
                assert!(sat.vapor[1] > 0.0);
            }
            previous_pressure = sat.pressure_pa;
        }
    }
}
