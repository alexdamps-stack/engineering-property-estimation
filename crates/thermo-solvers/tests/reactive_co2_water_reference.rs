use serde_json::Value;
use thermo_solvers::reactive_co2_water::{
    ReactiveCo2WaterInventory, ReactiveCo2WaterPhase, ReactiveCo2WaterThermalState,
    reactive_co2_water_ph, reactive_co2_water_thermal_tp, reactive_co2_water_tp,
};
use thermo_types::CalculationError;

fn number(value: &Value) -> f64 {
    value.as_f64().expect("numeric reference value")
}

fn compare(case: &str, field: &str, actual: f64, expected: f64, budget: &Value) {
    let tolerance = number(&budget["atol"]) + number(&budget["rtol"]) * expected.abs();
    assert!(
        (actual - expected).abs() <= tolerance,
        "{case} {field}: {actual:.16e} vs {expected:.16e} (tolerance {tolerance:.3e})"
    );
}

fn components(inventory: ReactiveCo2WaterInventory) -> [(&'static str, f64); 2] {
    [
        ("water", inventory.water_mol),
        ("carbon-dioxide", inventory.carbon_dioxide_mol),
    ]
}

fn phase_label(phase: ReactiveCo2WaterPhase) -> &'static str {
    match phase {
        ReactiveCo2WaterPhase::LiquidOnly => "liquid-only",
        ReactiveCo2WaterPhase::VaporLiquid => "two-phase",
        ReactiveCo2WaterPhase::VaporOnly => "vapor-only",
    }
}

#[test]
fn reactive_tp_matches_independent_decimal_cases() {
    let reference: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-v1.json"
    ))
    .unwrap();
    let formulation = &reference["formulation"];
    let pressure = number(&formulation["pressure_pa"]);
    let temperature = number(&formulation["temperature_k"]);
    let water_saturation = number(&formulation["water_saturation_pressure_pa"]);
    let henry = number(&formulation["molecular_co2_molality_coefficient_mol_per_kg_water_per_pa"]);
    let water_mass = number(&formulation["water_molar_mass_kg_per_mol"]);
    let budgets = &reference["comparison_budgets"];

    for row in reference["cases"].as_array().unwrap() {
        let case = row["id"].as_str().unwrap();
        let feed = &row["feed_apparent_mol"];
        let water = number(&feed["water"]);
        let co2 = number(&feed["carbon-dioxide"]);
        let expected = &row["expected"];
        let state = reactive_co2_water_tp(temperature, pressure, water, co2)
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(
            Some(phase_label(state.phase)),
            expected["phase"].as_str(),
            "{case}"
        );

        for (field, inventory) in [
            ("liquid_apparent_mol", state.liquid),
            ("vapor_apparent_mol", state.vapor),
        ] {
            for (id, moles) in components(inventory) {
                compare(
                    case,
                    id,
                    moles,
                    number(&expected[field][id]),
                    &budgets["apparent_phase_amount"],
                );
            }
        }
        let vapor_total = state.vapor.water_mol + state.vapor.carbon_dioxide_mol;
        compare(
            case,
            "vapor fraction",
            vapor_total / (water + co2),
            number(&expected["vapor_fraction_apparent_molar"]),
            &budgets["vapor_fraction_apparent_molar"],
        );
        for ((id, vapor), (_, liquid)) in components(state.vapor)
            .into_iter()
            .zip(components(state.liquid))
        {
            compare(
                case,
                id,
                vapor + liquid,
                number(&feed[id]),
                &budgets["element_balance"],
            );
        }
        if vapor_total > 0.0 {
            for (id, moles) in components(state.vapor) {
                compare(
                    case,
                    id,
                    pressure * moles / vapor_total,
                    number(&expected["vapor_partial_pressure_pa"][id]),
                    &budgets["pressure"],
                );
            }
            compare(
                case,
                "water partial pressure relative to saturation",
                pressure * state.vapor.water_mol / vapor_total - water_saturation,
                number(&expected["vapor_water_saturation_pressure_excess_pa"]),
                &budgets["pressure"],
            );
        }
        let Some(ph) = state.ph else {
            assert!(
                expected["liquid_ph"].is_null() && state.liquid_species.is_empty(),
                "{case}"
            );
            continue;
        };
        compare(
            case,
            "pH",
            ph,
            number(&expected["liquid_ph"]),
            &budgets["liquid_ph"],
        );
        let solvent = state
            .liquid_species
            .iter()
            .find(|species| species.id == "aqueous:water")
            .expect("liquid water species");
        compare(
            case,
            "true liquid solvent mass",
            solvent.moles * water_mass,
            number(&expected["liquid_solvent_water_kg"]),
            &budgets["liquid_solvent_water_kg"],
        );

        for (id, amount) in expected["liquid_true_species_mol"].as_object().unwrap() {
            let actual = state
                .liquid_species
                .iter()
                .find(|species| species.id == *id);
            let actual_moles = actual.map_or(0.0, |species| species.moles);
            compare(
                case,
                id,
                actual_moles,
                number(amount),
                &budgets["liquid_true_species_mol"],
            );
            let expected_molality = &expected["liquid_solute_molality_mol_per_kg_water"][id];
            if let Some(expected_molality) = expected_molality.as_f64() {
                compare(
                    case,
                    id,
                    actual.and_then(|species| species.molality).unwrap_or(0.0),
                    expected_molality,
                    &budgets["liquid_solute_molality_mol_per_kg_water"],
                );
            }
        }
        compare(
            case,
            "charge residual",
            state.charge_residual_mol_per_kg_feed_water.unwrap()
                * state.liquid.water_mol
                * water_mass,
            0.0,
            &budgets["charge_balance"],
        );
        compare(
            case,
            "mass action residual",
            state.max_mass_action_residual.unwrap(),
            0.0,
            &budgets["ln_mass_action_residual"],
        );
        let dissolved_co2 = state
            .liquid_species
            .iter()
            .find(|species| species.id == "aqueous:carbon-dioxide")
            .and_then(|species| species.molality)
            .unwrap_or(0.0);
        compare(
            case,
            "incipient vapor pressure excess",
            water_saturation + dissolved_co2 / henry - pressure,
            number(&expected["liquid_incipient_vapor_pressure_excess_pa"]),
            &budgets["pressure"],
        );
    }
}

#[test]
fn reactive_thermal_tp_and_ph_match_independent_decimal_cases() {
    let reference: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-ph-v1.json"
    ))
    .unwrap();
    let budgets = &reference["comparison_budgets"];
    let water_mass = number(&reference["formulation"]["water_molar_mass_kg_per_mol"]);

    for row in reference["cases"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let expected = &row["expected"];
        let pressure = number(&row["pressure_pa"]);
        let target = number(&row["target_enthalpy_j_per_mol_apparent_feed"]);
        let feed = &row["feed_apparent_mol"];
        let water = number(&feed["water"]);
        let co2 = number(&feed["carbon-dioxide"]);
        for (calculation, state) in [
            (
                "TP",
                reactive_co2_water_thermal_tp(
                    number(&expected["temperature_k"]),
                    pressure,
                    water,
                    co2,
                ),
            ),
            ("PH", reactive_co2_water_ph(pressure, target, water, co2)),
        ] {
            let case = format!("{id} {calculation}");
            let state = state.unwrap_or_else(|error| panic!("{case}: {error}"));
            assert_eq!(state.pressure_pa, pressure, "{case}");
            compare_thermal_state(&case, &state, feed, expected, budgets, water_mass);
            if calculation == "PH" {
                compare(
                    &case,
                    "PH enthalpy residual",
                    state.enthalpy_residual_j_per_mol_apparent_feed.unwrap(),
                    0.0,
                    &budgets["total_enthalpy_j_per_mol_apparent_feed"],
                );
            }
        }
    }

    for row in reference["failure_cases"].as_array().unwrap() {
        let feed = &row["feed_apparent_mol"];
        let result = reactive_co2_water_ph(
            number(&row["pressure_pa"]),
            number(&row["target_enthalpy_j_per_mol_apparent_feed"]),
            number(&feed["water"]),
            number(&feed["carbon-dioxide"]),
        );
        assert_eq!(row["expected_error"], "outside-enthalpy-bracket");
        assert!(
            matches!(result, Err(CalculationError::OutsideValidityDomain(_))),
            "{}: {result:?}",
            row["id"]
        );
    }
}

fn compare_thermal_state(
    case: &str,
    state: &ReactiveCo2WaterThermalState,
    feed: &Value,
    expected: &Value,
    budgets: &Value,
    water_mass: f64,
) {
    let equilibrium = &state.equilibrium;
    assert_eq!(
        Some(phase_label(equilibrium.phase)),
        expected["phase"].as_str(),
        "{case}"
    );
    let vapor = equilibrium.vapor.water_mol + equilibrium.vapor.carbon_dioxide_mol;
    let feed_total = number(&feed["water"]) + number(&feed["carbon-dioxide"]);
    for (field, actual, budget) in [
        ("temperature_k", state.temperature_k, "temperature_k"),
        (
            "vapor_fraction_apparent_molar",
            vapor / feed_total,
            "vapor_fraction_apparent_molar",
        ),
        (
            "liquid_enthalpy_j",
            state.phase_enthalpies.liquid_j,
            "phase_enthalpy_j",
        ),
        (
            "vapor_enthalpy_j",
            state.phase_enthalpies.vapor_j,
            "phase_enthalpy_j",
        ),
        (
            "total_enthalpy_j_per_mol_apparent_feed",
            state.enthalpy_j_per_mol_apparent_feed,
            "total_enthalpy_j_per_mol_apparent_feed",
        ),
    ] {
        compare(
            case,
            field,
            actual,
            number(&expected[field]),
            &budgets[budget],
        );
    }
    for ((id, liquid), (_, vapor)) in components(equilibrium.liquid)
        .into_iter()
        .zip(components(equilibrium.vapor))
    {
        for (field, amount) in [
            ("liquid_apparent_mol", liquid),
            ("vapor_apparent_mol", vapor),
        ] {
            compare(
                case,
                field,
                amount,
                number(&expected[field][id]),
                &budgets["apparent_phase_amount"],
            );
        }
        compare(
            case,
            id,
            liquid + vapor,
            number(&feed[id]),
            &budgets["element_balance"],
        );
    }
    for (id, amount) in expected["liquid_true_species_mol"].as_object().unwrap() {
        let actual = equilibrium
            .liquid_species
            .iter()
            .find(|species| species.id == *id)
            .map_or(0.0, |species| species.moles);
        let budget = if id == "aqueous:water" {
            "liquid_true_water_mol"
        } else {
            "liquid_true_species_mol"
        };
        compare(case, id, actual, number(amount), &budgets[budget]);
    }
    if let Some(ph) = equilibrium.ph {
        compare(
            case,
            "liquid_ph",
            ph,
            number(&expected["liquid_ph"]),
            &budgets["liquid_ph"],
        );
        compare(
            case,
            "mass action residual",
            equilibrium.max_mass_action_residual.unwrap(),
            0.0,
            &budgets["ln_mass_action_residual"],
        );
        let charge_equivalents = equilibrium.charge_residual_mol_per_kg_feed_water.unwrap()
            * equilibrium.liquid.water_mol
            * water_mass;
        compare(
            case,
            "charge residual",
            charge_equivalents,
            0.0,
            &budgets["charge_balance"],
        );
    } else {
        assert!(
            expected["liquid_ph"].is_null() && equilibrium.liquid_species.is_empty(),
            "{case}"
        );
    }
}
