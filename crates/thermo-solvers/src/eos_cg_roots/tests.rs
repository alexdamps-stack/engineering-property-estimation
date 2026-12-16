use serde_json::Value;

use super::*;

const REFERENCE: &str = include_str!("../../../../validation/eos-cg/co2-water-roots-v1.json");

fn compare_number(budgets: &Value, id: &str, quantity: &str, actual: f64, expected: f64) {
    let budget = &budgets[quantity];
    let tolerance =
        budget["atol"].as_f64().unwrap() + budget["rtol"].as_f64().unwrap() * expected.abs();
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "{id} {quantity}: actual={actual:.15e}, expected={expected:.15e}, tolerance={tolerance:.3e}"
    );
}

fn compare_root(
    budgets: &Value,
    id: &str,
    temperature: f64,
    actual: &EosCgCo2RichRoot,
    expected: &Value,
) {
    let state = &actual.state;
    for (quantity, computed) in [
        ("molar_density_mol_m3", actual.molar_density_mol_m3),
        ("pressure_pa", state.pressure),
        ("dp_drho_pa_m3_mol", actual.dp_drho_pa_m3_mol),
        ("alpha_residual", state.alpha_residual),
        ("enthalpy_j_mol", state.enthalpy),
        ("residual_enthalpy_j_mol", state.residual_enthalpy),
        ("entropy_j_mol_k", state.entropy),
        ("gibbs_j_mol", state.enthalpy - temperature * state.entropy),
    ] {
        compare_number(
            budgets,
            id,
            quantity,
            computed,
            expected[quantity].as_f64().unwrap(),
        );
    }
    let expected_phi = expected["ln_phi"].as_array().unwrap();
    assert_eq!(state.ln_fugacity_coefficients.len(), expected_phi.len());
    for (&computed, expected) in state.ln_fugacity_coefficients.iter().zip(expected_phi) {
        compare_number(budgets, id, "ln_phi", computed, expected.as_f64().unwrap());
    }
}

#[test]
fn wet_and_dry_co2_roots_match_independent_eos_cg_states() {
    let fixture: Value = serde_json::from_str(REFERENCE).unwrap();
    assert_eq!(fixture["component_order"], serde_json::json!(COMPONENTS));
    let budgets = &fixture["comparison_budgets"];
    let cases = fixture["warm_homogeneous_cases"].as_array().unwrap();
    assert_eq!(cases.len(), 19);
    for case in cases {
        let temperature = case["temperature_k"].as_f64().unwrap();
        let pressure = case["target_pressure_pa"].as_f64().unwrap();
        let water = case["mole_fractions"][1].as_f64().unwrap();
        let actual = eos_cg_co2_rich_root(
            Temperature::new(temperature).unwrap(),
            Pressure::new(pressure).unwrap(),
            water,
            RootSelection::MinimumGibbs,
        )
        .unwrap();
        let expected = case["selected_exterior_root_index"].as_u64().unwrap() as usize;
        compare_root(
            budgets,
            case["id"].as_str().unwrap(),
            temperature,
            &actual,
            &case["roots"][expected],
        );
    }
}

#[test]
fn exterior_selection_excludes_the_subcritical_interior_crossings() {
    let fixture: Value = serde_json::from_str(REFERENCE).unwrap();
    let budgets = &fixture["comparison_budgets"];
    let cases = fixture["cooler_diagnostic_cases"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let temperature = case["temperature_k"].as_f64().unwrap();
        let pressure = case["target_pressure_pa"].as_f64().unwrap();
        let fractions = case["mole_fractions"].as_array().unwrap();
        let model = EosCg2021::new(
            &COMPONENTS,
            &[
                fractions[0].as_f64().unwrap(),
                fractions[1].as_f64().unwrap(),
            ],
        )
        .unwrap();
        let roots = exterior_roots(&model, temperature, pressure).unwrap();
        let expected = case["roots"].as_array().unwrap();
        let expected_exteriors: Vec<_> = expected
            .iter()
            .filter(|root| {
                matches!(
                    root["branch"].as_str().unwrap(),
                    "low-density-exterior" | "high-density-exterior"
                )
            })
            .collect();
        assert_eq!(roots.len(), expected_exteriors.len(), "{id}");
        for (root, expected_root) in roots.iter().zip(&expected_exteriors) {
            compare_root(budgets, id, temperature, root, expected_root);
        }
        let selected = case["selected_exterior_root_index"].as_u64().unwrap() as usize;
        for (selection, expected_root) in [
            (RootSelection::MinimumGibbs, &expected[selected]),
            (RootSelection::LargestVolume, expected_exteriors[0]),
            (
                RootSelection::SmallestVolume,
                expected_exteriors[expected_exteriors.len() - 1],
            ),
        ] {
            let actual = select_root(roots.clone(), temperature, selection).unwrap();
            compare_root(budgets, id, temperature, &actual, expected_root);
        }
    }
}

#[test]
fn rejects_states_outside_the_warm_wet_co2_scope() {
    for (temperature, pressure, water) in [
        (293.15, 5e6, 0.0),
        (373.2, 8e6, 0.001),
        (348.1, 1.99e6, 0.0),
        (348.1, 20.01e6, 0.0),
        (348.1, 8e6, 0.0011),
        (348.1, 8e6, f64::NAN),
    ] {
        let result = eos_cg_co2_rich_root(
            Temperature::new(temperature).unwrap(),
            Pressure::new(pressure).unwrap(),
            water,
            RootSelection::MinimumGibbs,
        );
        assert!(matches!(
            result,
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}

#[test]
fn storage_screen_homogeneous_states_match_the_independent_potential() {
    let original: Value = serde_json::from_str(REFERENCE).unwrap();
    let budgets = &original["comparison_budgets"];
    let screen: Value = serde_json::from_str(include_str!(
        "../../../../validation/eos-cg/storage-screen-v1.json"
    ))
    .unwrap();
    for group in [
        "hou_tie_lines",
        "sanchez_vicente_trusler_phase_samples",
        "koschel_calorimetric_saturation",
    ] {
        let rows = screen[group].as_array().unwrap();
        assert!(!rows.is_empty());
        for row in rows {
            let t = row["temperature_k"].as_f64().unwrap();
            let p = row["pressure_mpa"].as_f64().unwrap() * 1e6;
            let y = row["modeled_rich_water"].as_f64().unwrap();
            let id = format!("{group} {t} K {p} Pa");
            let model = EosCg2021::new(&COMPONENTS, &[1.0 - y, y]).unwrap();
            // These fixed-composition comparisons exercise the internal
            // selector outside the public dry-end screening envelope.
            let roots = exterior_roots(&model, t, p).unwrap();
            assert_eq!(
                roots.len() as u64,
                row["rich_exterior_root_count"].as_u64().unwrap(),
                "{id}"
            );
            let actual = select_root(roots, t, RootSelection::MinimumGibbs).unwrap();
            compare_root(budgets, &id, t, &actual, &row["rich_root"]);
        }
    }
}
