use serde_json::Value;
use thermo_data::aqueous::{AqueousElement, co2_water::co2_water_parameters};
use thermo_models::Co2WaterVolatility;
use thermo_solvers::co2_water::{Co2WaterLiquid, Co2WaterTp, co2_water_tp};
use thermo_types::{CalculationError, InputError, Pressure, Temperature};

fn fixture() -> Value {
    let data: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-v1.json"
    ))
    .unwrap();
    assert_eq!(data["schema"], "reactive-co2-water-reference-1");
    data
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn compare(actual: f64, expected: f64, budget: &Value, label: &str) {
    let tolerance = number(&budget[0]) + number(&budget[1]) * expected.abs();
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: actual={actual:.15e}, expected={expected:.15e}, limit={tolerance:.3e}"
    );
}

fn flash(case: &Value) -> ([f64; 2], Co2WaterTp) {
    let feed = [
        number(&case["feed_moles"][0]),
        number(&case["feed_moles"][1]),
    ];
    let t = Temperature::new(number(&case["temperature_k"])).unwrap();
    let p = Pressure::new(number(&case["pressure_pa"])).unwrap();
    (feed, co2_water_tp(feed, t, p).unwrap())
}

fn compare_phase(
    actual_moles: [f64; 2],
    actual_fugacity: [f64; 2],
    expected: &Value,
    budgets: &Value,
    id: &str,
) {
    for i in 0..2 {
        compare(
            actual_moles[i],
            number(&expected["apparent_moles"][i]),
            &budgets["matched_apparent_moles"],
            id,
        );
        compare(
            actual_fugacity[i],
            number(&expected["fugacities_pa"][i]),
            &budgets["matched_fugacity_pa"],
            id,
        );
    }
}

fn check_liquid_closure(state: &Co2WaterTp, liquid: &Co2WaterLiquid, budgets: &Value, id: &str) {
    let system = co2_water_parameters()
        .unwrap()
        .assemble_liquid(liquid.apparent_moles, state.temperature, state.pressure)
        .unwrap();
    let species = || system.species().iter().zip(&liquid.species);
    for element in [
        AqueousElement::Hydrogen,
        AqueousElement::Oxygen,
        AqueousElement::Carbon,
    ] {
        let total: f64 = species()
            .map(|(record, amount)| f64::from(record.atoms(element)) * amount.moles)
            .sum();
        compare(
            total,
            system.element_moles(element),
            &budgets["component_or_element_balance_mol"],
            id,
        );
    }
    let charge: f64 = species()
        .map(|(record, amount)| f64::from(record.charge) * amount.moles)
        .sum();
    compare(charge, 0.0, &budgets["charge_balance_equivalents"], id);
    assert!(liquid.max_chemical_balance_residual <= 1e-10, "{id}");
    for reaction in system.reactions() {
        let ln_q: f64 = liquid
            .species
            .iter()
            .filter_map(|amount| {
                reaction
                    .stoichiometry
                    .get(&amount.id)
                    .map(|&coefficient| f64::from(coefficient) * amount.ln_activity)
            })
            .sum();
        let residual = ln_q - reaction.log10_k * std::f64::consts::LN_10;
        compare(residual, 0.0, &budgets["ln_mass_action_or_fugacity"], id);
    }
    if liquid.apparent_moles[1] > 0.0 {
        assert!(liquid.molecular_co2_moles() > 0.0);
        assert!(liquid.molecular_co2_moles() < liquid.apparent_moles[1]);
    }
}

#[test]
fn reactive_co2_water_matches_independent_tp_and_closes_balances() {
    let fixture = fixture();
    let budgets = &fixture["tolerances"];
    for case in fixture["matched"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let (feed, state) = flash(case);
        assert_eq!(state.liquid.is_some(), !case["liquid"].is_null(), "{id}");
        assert_eq!(state.vapor.is_some(), !case["vapor"].is_null(), "{id}");
        let mut recovered = [0.0; 2];
        if let Some(liquid) = &state.liquid {
            compare_phase(
                liquid.apparent_moles,
                liquid.fugacities_pa,
                &case["liquid"],
                budgets,
                id,
            );
            let expected = case["liquid"]["species_moles"].as_object().unwrap();
            assert_eq!(liquid.species.len(), expected.len(), "{id}");
            for species in &liquid.species {
                compare(
                    species.moles,
                    number(expected.get(&species.id).unwrap()),
                    &budgets["matched_species_moles"],
                    id,
                );
            }
            check_liquid_closure(&state, liquid, budgets, id);
            recovered = liquid.apparent_moles;
        }
        if let Some(vapor) = &state.vapor {
            compare_phase(
                vapor.apparent_moles,
                vapor.fugacities_pa,
                &case["vapor"],
                budgets,
                id,
            );
            for (total, amount) in recovered.iter_mut().zip(vapor.apparent_moles) {
                *total += amount;
            }
        }
        for (total, initial) in recovered.into_iter().zip(feed) {
            compare(
                total,
                initial,
                &budgets["component_or_element_balance_mol"],
                id,
            );
        }
        if let (Some(liquid), Some(vapor)) = (&state.liquid, &state.vapor) {
            for (fl, fv) in liquid.fugacities_pa.into_iter().zip(vapor.fugacities_pa) {
                compare(
                    (fl / fv).ln(),
                    0.0,
                    &budgets["ln_mass_action_or_fugacity"],
                    id,
                );
            }
            compare(
                state.max_ln_fugacity_residual.unwrap(),
                0.0,
                &budgets["ln_mass_action_or_fugacity"],
                id,
            );
        } else {
            assert_eq!(state.max_ln_fugacity_residual, None);
        }
    }
}

#[test]
fn henry_standard_matches_iapws_rounded_check_value() {
    let standard = Co2WaterVolatility::at(
        Temperature::new(300.0).unwrap(),
        Pressure::new(100_000.0).unwrap(),
    )
    .unwrap();
    // IAPWS G7-04, Table 6 (CO2, 300 K). Allow half a unit in the last place.
    let log_h_gpa = (standard.molecular_co2_henry_pa / 1e9).ln();
    assert!((log_h_gpa - (-1.7508)).abs() <= 5e-5, "{log_h_gpa}");
}

#[test]
fn reactive_co2_water_checks_measured_bulk_solubility() {
    let fixture = fixture();
    let budgets = &fixture["tolerances"];
    for row in fixture["observed"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let (_, state) = flash(row);
        assert!(state.vapor.is_some());
        let [water, co2] = state.liquid.unwrap().apparent_moles;
        let x_co2 = co2 / (water + co2);
        compare(
            x_co2,
            number(&row["equation_apparent_x_co2"]),
            &budgets["matched_apparent_moles"],
            id,
        );
        let error = (x_co2 - number(&row["measured_apparent_x_co2"]))
            / number(&row["u_measured_apparent_x_co2"]);
        compare(
            error,
            0.0,
            &budgets["observed_apparent_x_co2_in_standard_uncertainties"],
            id,
        );
    }
}

#[test]
fn reactive_co2_water_refuses_invalid_feeds_and_outside_states() {
    let t = Temperature::new(298.15).unwrap();
    let p = Pressure::new(100_000.0).unwrap();
    assert!(matches!(
        co2_water_tp([0.0, 0.0], t, p),
        Err(CalculationError::InvalidInput(InputError::ZeroTotal))
    ));
    assert!(matches!(
        co2_water_tp([1.0, -0.5], t, p),
        Err(CalculationError::InvalidInput(InputError::Negative(_)))
    ));
    assert!(matches!(
        co2_water_tp([1.0, f64::NAN], t, p),
        Err(CalculationError::InvalidInput(InputError::NonFinite(_)))
    ));
    for (t, p) in [
        (298.14, 100_000.0),
        (303.21, 100_000.0),
        (298.15, 99_999.0),
        (298.15, 600_001.0),
    ] {
        assert!(matches!(
            co2_water_tp(
                [1.0, 1.0],
                Temperature::new(t).unwrap(),
                Pressure::new(p).unwrap()
            ),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}
