use serde::Deserialize;
use thermo_models::neutral_co2_standard::{NeutralCo2Standard, NeutralCo2State};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT, Pressure, Temperature, ValidityStatus};

const REFERENCE: &str =
    include_str!("../../../validation/fixtures/neutral-co2-standard-reference-v1.json");

#[derive(Deserialize)]
struct Fixture {
    schema: String,
    states: Vec<ReferenceState>,
}

#[derive(Deserialize)]
struct ReferenceState {
    temperature_k: f64,
    pressure_pa: f64,
    saturation_pressure_pa: f64,
    molal_henry_pa: f64,
    pressure_correction_j_mol: f64,
    partial_molar_volume_m3_mol: f64,
    transfer_gibbs_j_mol: f64,
    transfer_entropy_j_mol_k: f64,
    transfer_enthalpy_j_mol: f64,
    transfer_cp_j_mol_k: f64,
}

fn evaluate(model: NeutralCo2Standard, t: f64, p: f64) -> NeutralCo2State {
    model
        .evaluate(Temperature::new(t).unwrap(), Pressure::new(p).unwrap())
        .unwrap()
}

fn assert_relative(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs(),
        "expected {expected}, got {actual}"
    );
}

#[test]
fn absolute_henry_values_match_iapws_g7_04() {
    // G7-04 Table 6, CO₂ in H₂O, ln(k_H / 1 GPa) rounded to four places.
    // https://iapws.org/relguide/HenGuide.pdf#page=8
    let cases = [
        (300.0, -1.7508),
        (400.0, -0.5450),
        (500.0, -0.6524),
        (600.0, -1.3489),
    ];
    let model = NeutralCo2Standard::new().unwrap();
    for (t, expected) in cases {
        let state = model.at_saturation(Temperature::new(t).unwrap()).unwrap();
        let log_henry = (state.mole_fraction_henry_pa / 1e9).ln();
        assert!(
            (log_henry - expected).abs() <= 5.0001e-5,
            "expected log Henry {expected} at {t} K, got {log_henry}"
        );
        assert_relative(
            state.molal_henry_pa,
            0.018_015_268 * state.mole_fraction_henry_pa,
            1e-14,
        );
    }
}

#[test]
fn table_6_volume_and_neutral_transfer_match_independent_decimal_reference() {
    let reference: Fixture = serde_json::from_str(REFERENCE).unwrap();
    assert_eq!(reference.schema, "neutral-co2-standard-reference-v1");
    let model = NeutralCo2Standard::new().unwrap();
    // Numeric agreement budget. The Decimal reference differentiates the
    // complete scalar at fixed pressure using a five-point stencil.
    let tolerance = 5e-12;
    for expected in reference.states {
        let state = evaluate(model, expected.temperature_k, expected.pressure_pa);
        for (actual, expected) in [
            (
                state.saturation.water_saturation_pressure.value(),
                expected.saturation_pressure_pa,
            ),
            (state.molal_henry_pa, expected.molal_henry_pa),
            (
                state.pressure_correction_j_mol,
                expected.pressure_correction_j_mol,
            ),
            (
                state.partial_molar_volume_m3_mol,
                expected.partial_molar_volume_m3_mol,
            ),
            (state.transfer_gibbs_j_mol, expected.transfer_gibbs_j_mol),
            (
                state.transfer_entropy_j_mol_k,
                expected.transfer_entropy_j_mol_k,
            ),
            (
                state.transfer_enthalpy_j_mol,
                expected.transfer_enthalpy_j_mol,
            ),
            (state.transfer_cp_j_mol_k, expected.transfer_cp_j_mol_k),
        ] {
            assert_relative(actual, expected, tolerance);
        }
        assert_eq!(state.validity, ValidityStatus::Unassessed);
    }
}

#[test]
fn volume_and_caloric_properties_are_derivatives_of_the_same_potential() {
    let model = NeutralCo2Standard::new().unwrap();
    let dt = 0.01;
    let dp = 1000.0;
    for (t, p) in [(325.0, 3e6), (365.0, 19e6)] {
        let center = evaluate(model, t, p);
        let (cold, hot) = (evaluate(model, t - dt, p), evaluate(model, t + dt, p));
        let (low_p, high_p) = (evaluate(model, t, p - dp), evaluate(model, t, p + dp));
        let dg_dp = (high_p.transfer_gibbs_j_mol - low_p.transfer_gibbs_j_mol) / (2.0 * dp);
        let dg_dt = (hot.transfer_gibbs_j_mol - cold.transfer_gibbs_j_mol) / (2.0 * dt);
        let dh_dt = (hot.transfer_enthalpy_j_mol - cold.transfer_enthalpy_j_mol) / (2.0 * dt);
        let ds_dp = (high_p.transfer_entropy_j_mol_k - low_p.transfer_entropy_j_mol_k) / (2.0 * dp);
        let dv_dt =
            (hot.partial_molar_volume_m3_mol - cold.partial_molar_volume_m3_mol) / (2.0 * dt);
        assert_relative(dg_dp, center.partial_molar_volume_m3_mol, 1e-8);
        assert_relative(-dg_dt, center.transfer_entropy_j_mol_k, 1e-8);
        assert_relative(dh_dt, center.transfer_cp_j_mol_k, 1e-8);
        assert_relative(ds_dp, -dv_dt, 1e-8);
        assert_relative(
            (center.molal_henry_pa / center.saturation.molal_henry_pa).ln(),
            center.pressure_correction_j_mol / (MOLAR_GAS_CONSTANT * t),
            1e-12,
        );
    }
}

#[test]
fn saturation_source_and_pressure_screening_have_distinct_bounds() {
    let model = NeutralCo2Standard::new().unwrap();
    let [minimum_t, maximum_t] = NeutralCo2Standard::SCREENING_TEMPERATURE_RANGE_K;
    let [minimum_p, maximum_p] = NeutralCo2Standard::SCREENING_PRESSURE_RANGE_PA;
    for (t, p) in [
        (minimum_t.next_down(), minimum_p),
        (maximum_t.next_up(), maximum_p),
        (minimum_t, minimum_p.next_down()),
        (maximum_t, maximum_p.next_up()),
    ] {
        let result = model.evaluate(Temperature::new(t).unwrap(), Pressure::new(p).unwrap());
        assert!(matches!(
            result,
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    for t in [274.18, 642.67] {
        assert!(matches!(
            model.at_saturation(Temperature::new(t).unwrap()),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}
