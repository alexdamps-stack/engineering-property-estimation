use std::collections::BTreeMap;

use serde_json::Value;
use thermo_data::aqueous::{
    AqueousElement, AqueousSystem, assemble_reactive_aqueous_system, recognize_aqueous_electrolyte,
    recognize_aqueous_enrtl_nacl,
};
use thermo_models::EnrtlModel;
use thermo_solvers::speciation::{
    AqueousActivities, AqueousSpeciation, speciate_aqueous, speciate_aqueous_enrtl_nacl,
};
use thermo_types::{CalculationError, ComponentId, Pressure, Temperature};

fn fixture() -> Value {
    let data: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/aqueous-electrolytes-v1.json"
    ))
    .unwrap();
    assert_eq!(data["schema"], "aqueous-electrolytes-v1");
    data
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn compare(actual: f64, expected: f64, scale: f64, budget: &Value, label: &str) {
    let tolerance = number(&budget[0]) + number(&budget[1]) * scale;
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "{label}: {actual:.16e} vs {expected:.16e}, tolerance {tolerance:.1e}"
    );
}

fn pressure_temperature(parameters: &Value, pressure_key: &str) -> (Temperature, Pressure) {
    (
        Temperature::new(number(&parameters["temperature_k"])).unwrap(),
        Pressure::new(number(&parameters[pressure_key])).unwrap(),
    )
}

fn feed(entries: &[(&str, f64)]) -> Vec<(ComponentId, f64)> {
    entries
        .iter()
        .map(|&(id, amount)| (ComponentId::new(id).unwrap(), amount))
        .collect()
}

fn nacl_system(molality: f64, water_mass: f64) -> AqueousSystem {
    recognize_aqueous_enrtl_nacl(&feed(&[
        ("cas:7732-18-5", 1.0 / water_mass),
        ("NaCl", molality),
    ]))
    .unwrap()
    .unwrap()
}

fn mean_molal_coefficient(result: &AqueousSpeciation<'_>, molality: f64) -> f64 {
    let ln_activity_sum: f64 = result
        .system
        .species()
        .iter()
        .zip(&result.ln_activities)
        .filter_map(|(species, &ln_activity)| (!species.solvent).then_some(ln_activity))
        .sum();
    0.5 * ln_activity_sum - molality.ln()
}

#[test]
fn matched_nacl_and_apparent_feed_activity_basis() {
    let fixture = fixture();
    let budgets = &fixture["tolerances"];
    let section = &fixture["matched_nacl"];
    let (t, p) = pressure_temperature(&section["parameters"], "lookup_pressure_pa");
    let water_mass = number(&fixture["water_molar_mass_kg_per_mol"]);

    for case in section["cases"].as_array().unwrap() {
        let m = number(&case["molality_mol_per_kg_water"]);
        let expected = &case["expected"];
        let (g, ln_water, ln_gamma) = if m == 0.0 {
            let pure = EnrtlModel::sodium_chloride()
                .evaluate(t, p, &[1.0, 0.0, 0.0])
                .unwrap();
            (
                pure.g_excess_over_rt,
                pure.ln_water_activity,
                pure.ln_mean_ionic_activity_coefficient_molal,
            )
        } else {
            let system = nacl_system(m, water_mass);
            assert_eq!(system.metadata().version, "1.0.0+1.0.0");
            let result = speciate_aqueous_enrtl_nacl(&system, t, p).unwrap();
            assert_eq!(result.iterations, 0);
            assert_eq!(result.species_moles, system.seed_moles());
            assert_eq!(result.charge_residual_mol_per_kg_feed_water, 0.0);
            assert!(result.mass_action_residuals.is_empty());
            assert_eq!(system.species().len(), 3);
            assert_eq!(system.species()[system.water_index()].id, "aqueous:water");
            let ids: Vec<_> = system
                .species()
                .iter()
                .map(|species| species.id.as_str())
                .collect();
            let bound_model = EnrtlModel::for_species(&ids).unwrap();
            let total: f64 = result.species_moles.iter().sum();
            let fractions: Vec<_> = result
                .species_moles
                .iter()
                .map(|moles| moles / total)
                .collect();
            let direct = bound_model.evaluate(t, p, &fractions).unwrap();
            for (i, id) in ids.into_iter().enumerate() {
                if matches!(id, "aqueous:sodium-ion" | "aqueous:chloride") {
                    compare(
                        result.ln_activities[i] - m.ln(),
                        number(&expected["ln_mean_ionic_activity_coefficient_molal"]),
                        0.0,
                        &budgets["matched_nacl_ln_mean_ionic_activity_coefficient_molal"],
                        id,
                    );
                }
            }
            (
                direct.g_excess_over_rt,
                result.ln_activities[system.water_index()],
                mean_molal_coefficient(&result, m),
            )
        };
        for (quantity, actual) in [
            ("ge_over_rt", g),
            ("ln_water_activity", ln_water),
            ("ln_mean_ionic_activity_coefficient_molal", ln_gamma),
        ] {
            compare(
                actual,
                number(&expected[quantity]),
                0.0,
                &budgets[format!("matched_nacl_{quantity}")],
                quantity,
            );
        }
        if let Some(osmotic) = expected["osmotic_coefficient"].as_f64() {
            compare(
                -ln_water / (2.0 * water_mass * m),
                osmotic,
                0.0,
                &budgets["matched_nacl_osmotic_coefficient"],
                "osmotic coefficient",
            );
        }
    }
}

#[test]
fn observed_nacl_water_and_mean_ionic_activities() {
    let fixture = fixture();
    let budgets = &fixture["tolerances"];
    let observed = &fixture["observed_nacl"]["source_series"];
    // Both series are near ambient. Evaluate at the binary model's nominal pressure.
    let (t, p) = pressure_temperature(&fixture["matched_nacl"]["parameters"], "lookup_pressure_pa");
    let water_mass = number(&fixture["water_molar_mass_kg_per_mol"]);
    for (series, quantity) in [
        ("hygrometry", "water_activity"),
        ("emf", "mean_ionic_activity_coefficient_molal"),
    ] {
        for row in observed[series]["rows"].as_array().unwrap() {
            let m = number(&row[0]);
            let system = nacl_system(m, water_mass);
            let state = speciate_aqueous_enrtl_nacl(&system, t, p).unwrap();
            let actual = if series == "hygrometry" {
                state.ln_activities[system.water_index()].exp()
            } else {
                mean_molal_coefficient(&state, m).exp()
            };
            compare(
                actual,
                number(&row[1]),
                0.0,
                &budgets[format!("observed_nacl_{quantity}")],
                series,
            );
        }
    }
}

#[test]
fn matched_ideal_dilute_carbonate_species_and_closure() {
    let fixture = fixture();
    let budgets = &fixture["tolerances"];
    let section = &fixture["matched_carbonate"];
    let (t, p) = pressure_temperature(section, "pressure_pa");
    let water_mass = number(&fixture["water_molar_mass_kg_per_mol"]);
    for case in section["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let expected = &case["expected"];
        let mut entries = vec![("water", number(&case["initial_water_kg"]) / water_mass)];
        entries.extend(
            case["feed_mol"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(id, moles)| (id.as_str(), number(moles))),
        );
        let system = assemble_reactive_aqueous_system(&feed(&entries)).unwrap();
        let result = speciate_aqueous(&system, t, p, |liquid| {
            Ok(AqueousActivities {
                basis: liquid.activity_basis,
                solute_ln_activities: liquid.solute_molalities.iter().map(|m| m.ln()).collect(),
                water_ln_activity: number(&section["water_activity"]).ln(),
            })
        })
        .unwrap();
        let amounts: BTreeMap<_, _> = system
            .species()
            .iter()
            .zip(&result.species_moles)
            .map(|(species, &moles)| (species.id.strip_prefix("aqueous:").unwrap(), moles))
            .collect();
        let activities: BTreeMap<_, _> = system
            .species()
            .iter()
            .zip(&result.ln_activities)
            .map(|(species, &ln_activity)| {
                (species.id.strip_prefix("aqueous:").unwrap(), ln_activity)
            })
            .collect();
        assert!(
            amounts
                .values()
                .all(|&moles| moles.is_finite() && moles > 0.0)
        );
        let reference_amounts = expected["species_mol"].as_object().unwrap();
        assert!(
            amounts
                .keys()
                .all(|name| reference_amounts.contains_key(*name))
        );
        for (name, moles) in reference_amounts {
            let moles = number(moles);
            compare(
                amounts.get(name.as_str()).copied().unwrap_or(0.0),
                moles,
                moles.abs(),
                &budgets["matched_carbonate_species_mol"],
                name,
            );
        }
        compare(
            -activities["hydrogen-ion"] / std::f64::consts::LN_10,
            number(&expected["ph"]),
            0.0,
            &budgets["matched_carbonate_ph"],
            id,
        );

        for (symbol, element) in [
            ("H", AqueousElement::Hydrogen),
            ("O", AqueousElement::Oxygen),
            ("C", AqueousElement::Carbon),
            ("Na", AqueousElement::Sodium),
            ("Cl", AqueousElement::Chlorine),
        ] {
            let total = system
                .species()
                .iter()
                .zip(&result.species_moles)
                .map(|(species, moles)| f64::from(species.atoms(element)) * moles)
                .sum();
            let target = number(&case["element_feed_totals_mol"][symbol]);
            compare(
                total,
                target,
                target.abs(),
                &budgets["matched_carbonate_material_mol"],
                symbol,
            );
        }
        let (charge, charge_scale) = system
            .species()
            .iter()
            .zip(&result.species_moles)
            .map(|(species, moles)| f64::from(species.charge) * moles)
            .fold((0.0, 0.0), |(sum, scale), value| {
                (sum + value, scale + value.abs())
            });
        compare(
            charge,
            0.0,
            charge_scale,
            &budgets["matched_carbonate_charge_equivalents"],
            id,
        );
        let alkalinity = amounts["bicarbonate"] + 2.0 * amounts["carbonate"] + amounts["hydroxide"]
            - amounts["hydrogen-ion"];
        let target_alkalinity = number(&case["total_alkalinity_equivalents"]);
        compare(
            alkalinity,
            target_alkalinity,
            target_alkalinity.abs(),
            &budgets["matched_carbonate_alkalinity_equivalents"],
            id,
        );

        let reference_reactions = section["reactions"].as_object().unwrap();
        assert_eq!(system.reactions().len(), reference_reactions.len());
        for reaction in system.reactions() {
            let reference = &reference_reactions[&reaction.id];
            assert_eq!(reaction.log10_k, number(&reference["log10_k"]));
            let stoichiometry = reference["stoichiometry"].as_object().unwrap();
            assert_eq!(reaction.stoichiometry.len(), stoichiometry.len());
            let ln_q: f64 = stoichiometry
                .iter()
                .map(|(name, coefficient)| {
                    assert_eq!(
                        i64::from(reaction.stoichiometry[&format!("aqueous:{name}")]),
                        coefficient.as_i64().unwrap()
                    );
                    number(coefficient) * activities[name.as_str()]
                })
                .sum();
            compare(
                ln_q - number(&reference["log10_k"]) * std::f64::consts::LN_10,
                0.0,
                0.0,
                &budgets["matched_carbonate_ln_mass_action"],
                &reaction.id,
            );
        }
    }
}

#[test]
fn binary_enrtl_rejects_reactive_chemistry_and_outside_domain_feeds() {
    let fixture = fixture();
    let water_mass = number(&fixture["water_molar_mass_kg_per_mol"]);
    let (t, p) = pressure_temperature(&fixture["matched_nacl"]["parameters"], "lookup_pressure_pa");
    let water = ("water", 1.0 / water_mass);
    assert!(
        recognize_aqueous_enrtl_nacl(&feed(&[water, ("NaCl", 0.0)]))
            .unwrap()
            .is_none()
    );
    for extra in ["NaHCO3", "carbon-dioxide", "methanol"] {
        assert!(matches!(
            recognize_aqueous_enrtl_nacl(&feed(&[water, ("NaCl", 0.01), (extra, 0.01)])),
            Err(CalculationError::UnsupportedCapability(_))
        ));
    }
    let reactive_nacl = recognize_aqueous_electrolyte(&feed(&[water, ("NaCl", 0.1)]))
        .unwrap()
        .unwrap();
    assert!(matches!(
        speciate_aqueous_enrtl_nacl(&reactive_nacl, t, p),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    let too_concentrated = nacl_system(6.01, water_mass);
    assert!(matches!(
        speciate_aqueous_enrtl_nacl(&too_concentrated, t, p),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    let nominal = nacl_system(1.0, water_mass);
    assert!(matches!(
        speciate_aqueous_enrtl_nacl(&nominal, t, Pressure::new(100_000.0).unwrap()),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
}
