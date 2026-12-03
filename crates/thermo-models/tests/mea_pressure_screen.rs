use serde_json::Value;
use thermo_models::mea_pressure_screen::{
    LOADING_RANGE, SCREENING_FACTOR, TEMPERATURE_RANGE_K, estimate_co2_pressure,
};
use thermo_types::CalculationError;

#[test]
fn experimental_mea_pressure_matches_the_independent_python_fixture() {
    let reference: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/mea-pressure-estimate-v1.json"
    ))
    .unwrap();
    let tolerances = &reference["tolerances"];
    let absolute = tolerances["absolute_replay"].as_f64().unwrap();
    let relative = tolerances["relative_replay"].as_f64().unwrap();
    assert_eq!(
        SCREENING_FACTOR,
        tolerances["nominal_screening_factor"].as_f64().unwrap()
    );
    let check = |actual: f64, expected: &Value, context: &str| {
        let expected = expected.as_f64().unwrap();
        assert!(
            (actual - expected).abs() <= absolute.max(relative * expected.abs()),
            "{context}: {actual} Pa versus {expected} Pa"
        );
    };

    let mut supported = 0;
    for row in reference["comparisons"].as_array().unwrap() {
        let t = row["temperature_k_nominal"].as_f64().unwrap();
        let a = row["loading_mol_per_mol"].as_f64().unwrap();
        let calculation = estimate_co2_pressure(t, a);
        if row["inside_callable_domain"].as_bool().unwrap() {
            check(
                calculation.unwrap().pressure_pa,
                &row["estimate_pa"],
                row["source"].as_str().unwrap(),
            );
            supported += 1;
        } else {
            assert!(matches!(
                calculation,
                Err(CalculationError::OutsideValidityDomain(_))
            ));
        }
    }
    assert_eq!(supported, 10);
    let example = reference["worked_example_353_15_k_0_35"]
        .as_object()
        .unwrap();
    let result = estimate_co2_pressure(353.15, 0.35).unwrap();
    for (field, actual) in [
        ("pressure_pa", result.pressure_pa),
        ("screening_lower_pa", result.screening_lower_pa),
        ("screening_upper_pa", result.screening_upper_pa),
    ] {
        check(actual, &example[field], field);
    }
}

#[test]
fn experimental_mea_pressure_is_bounded_and_increasing() {
    let [t0, t1] = TEMPERATURE_RANGE_K;
    let [a0, a1] = LOADING_RANGE;
    let pressure = |t, a| estimate_co2_pressure(t, a).unwrap().pressure_pa;
    for t in [t0, t1] {
        for a in [a0, a1] {
            let result = estimate_co2_pressure(t, a).unwrap();
            assert!(result.screening_lower_pa > 0.0);
            assert!(result.screening_lower_pa < result.pressure_pa);
            assert!(result.screening_upper_pa > result.pressure_pa);
            assert!(result.screening_upper_pa.is_finite());
        }
    }
    for (t, a) in [
        (t0.next_down(), a0),
        (t1.next_up(), a0),
        (t0, a0.next_down()),
        (t0, a1.next_up()),
        (t0, 0.45),
        (f64::NAN, a1),
        (t1, f64::INFINITY),
    ] {
        assert!(matches!(
            estimate_co2_pressure(t, a),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }

    let grid = |low, high| (0..=40).map(move |i| low + (high - low) * (f64::from(i) / 40.0));
    for a in grid(a0, a1) {
        for (t, next_t) in grid(t0, t1).zip(grid(t0, t1).skip(1)) {
            assert!(pressure(t, a) < pressure(next_t, a));
        }
    }
    for t in grid(t0, t1) {
        for (a, next_a) in grid(a0, a1).zip(grid(a0, a1).skip(1)) {
            assert!(pressure(t, a) < pressure(t, next_a));
        }
    }

    let knot: f64 = 353.15;
    for a in grid(a0, a1) {
        let p_knot = pressure(knot, a);
        for adjacent in [knot.next_down(), knot.next_up()] {
            assert!((pressure(adjacent, a) / p_knot - 1.0).abs() <= 1e-12);
        }
        for (lo, hi) in [(t0, knot), (knot, t1)] {
            let harmonic_midpoint = 2.0 / (1.0 / lo + 1.0 / hi);
            let geometric_pressure = (pressure(lo, a) * pressure(hi, a)).sqrt();
            assert!((pressure(harmonic_midpoint, a) / geometric_pressure - 1.0).abs() <= 1e-12);
        }
    }
}
