use thermo_data::aqueous::{AqueousElement, AqueousSystem, recognize_aqueous_electrolyte};
use thermo_solvers::speciation::{
    AqueousActivities, AqueousLiquid, AqueousSpeciation, speciate_aqueous,
};
use thermo_types::{CalculationError, ComponentId, InputError, Pressure, Temperature};

const WATER_MOLES_PER_KG: f64 = 1.0 / 0.018015268;
const BALANCE_RTOL: f64 = 1e-12;
const MASS_ACTION_TOLERANCE: f64 = 1e-10;

fn feed(entries: &[(&str, f64)]) -> Vec<(ComponentId, f64)> {
    entries
        .iter()
        .map(|(id, amount)| (ComponentId::new(*id).unwrap(), *amount))
        .collect()
}

fn assemble(entries: &[(&str, f64)]) -> AqueousSystem {
    recognize_aqueous_electrolyte(&feed(entries))
        .unwrap()
        .unwrap()
}

fn state() -> (Temperature, Pressure) {
    (
        Temperature::new(298.15).unwrap(),
        Pressure::new(101_325.0).unwrap(),
    )
}

fn ideal(liquid: &AqueousLiquid<'_>) -> AqueousActivities {
    AqueousActivities {
        basis: liquid.activity_basis,
        solute_ln_activities: liquid
            .solute_molalities
            .iter()
            .map(|molality| molality.ln())
            .collect(),
        water_ln_activity: 0.0,
    }
}

fn solve_ideal(system: &AqueousSystem) -> AqueousSpeciation<'_> {
    let (t, p) = state();
    speciate_aqueous(system, t, p, |liquid| Ok(ideal(liquid))).unwrap()
}

fn amount(result: &AqueousSpeciation<'_>, id: &str) -> f64 {
    let i = result
        .system
        .species()
        .iter()
        .position(|record| record.id == id)
        .unwrap();
    result.species_moles[i]
}

fn assert_balanced(result: &AqueousSpeciation<'_>) {
    let species = result.system.species();
    for element in [
        AqueousElement::Hydrogen,
        AqueousElement::Oxygen,
        AqueousElement::Carbon,
        AqueousElement::Sodium,
        AqueousElement::Chlorine,
    ] {
        let total: f64 = species
            .iter()
            .zip(&result.species_moles)
            .map(|(record, amount)| f64::from(record.atoms(element)) * amount)
            .sum();
        let expected = result.system.element_moles(element);
        assert!(
            (total - expected).abs() <= BALANCE_RTOL * expected,
            "{element:?}: {total} != {expected}"
        );
    }
    let charge: f64 = species
        .iter()
        .zip(&result.species_moles)
        .map(|(record, amount)| f64::from(record.charge) * amount)
        .sum();
    assert!(charge.abs() <= 1e-13 * result.system.feed_water_kg());
    assert!(result.charge_residual_mol_per_kg_feed_water.abs() <= 1e-13);
    assert!(result.max_balance_residual <= MASS_ACTION_TOLERANCE);
    for (reaction, reported) in result
        .system
        .reactions()
        .iter()
        .zip(&result.mass_action_residuals)
    {
        let ln_q: f64 = species
            .iter()
            .zip(&result.ln_activities)
            .map(|(record, activity)| {
                f64::from(*reaction.stoichiometry.get(&record.id).unwrap_or(&0)) * activity
            })
            .sum();
        let ln_k = reaction.log10_k * std::f64::consts::LN_10;
        assert_eq!(*reported, ln_q - ln_k);
        assert!((ln_q - ln_k).abs() <= MASS_ACTION_TOLERANCE);
    }
}

#[test]
fn recognition_uses_positive_curated_mappings_and_canonical_order() {
    for entries in [
        vec![("water", 10.0)],
        vec![("water", 10.0), ("methanol", 1.0)],
        vec![
            ("water", 10.0),
            ("carbon-dioxide", 1.0),
            ("sodium-carbonate", 0.0),
        ],
    ] {
        assert!(
            recognize_aqueous_electrolyte(&feed(&entries))
                .unwrap()
                .is_none()
        );
    }
    let sodium_chloride = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("NaCl", 0.1),
        ("carbon-dioxide", 0.0),
    ]);
    assert_eq!(sodium_chloride.reactions().len(), 1);
    assert_eq!(sodium_chloride.species().len(), 5);
    assert_eq!(sodium_chloride.reactions()[0].id, "water-dissociation");
    assert_eq!(
        sodium_chloride.apparent_feed()[0].0.as_str(),
        "carbon-dioxide"
    );
    assert_eq!(sodium_chloride.apparent_feed()[0].1, 0.0);
    assert_eq!(sodium_chloride.metadata().version, "1.0.0");
    assert!(sodium_chloride.metadata().source.contains("USGS"));

    let mixed = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("sodium-chloride", 0.1),
        ("carbon-dioxide", 0.01),
    ]);
    let permuted = assemble(&[
        ("cas:124-38-9", 0.01),
        ("cas:7732-18-5", WATER_MOLES_PER_KG),
        ("NaCl", 0.1),
    ]);
    assert_eq!(mixed, permuted);
    assert_eq!(mixed.reactions().len(), 3);
    assert_eq!(mixed.species().len(), 8);
    assert_eq!(
        solve_ideal(&mixed).species_moles,
        solve_ideal(&permuted).species_moles
    );
}

#[test]
fn salt_dilution_preserves_trace_material_and_water_equilibrium() {
    for loading in [0.1, 1e-6, 1e-120] {
        let system = assemble(&[("water", WATER_MOLES_PER_KG), ("sodium-chloride", loading)]);
        let result = solve_ideal(&system);
        assert_balanced(&result);
        assert!((amount(&result, "aqueous:sodium-ion") / loading - 1.0).abs() <= BALANCE_RTOL);
        assert!((amount(&result, "aqueous:chloride") / loading - 1.0).abs() <= BALANCE_RTOL);
        assert!(
            (amount(&result, "aqueous:hydrogen-ion") - amount(&result, "aqueous:hydroxide")).abs()
                <= 1e-20
        );
        let hydrogen = system
            .species()
            .iter()
            .position(|record| record.id == "aqueous:hydrogen-ion")
            .unwrap();
        assert!((result.ln_activities[hydrogen].exp() - 1e-7).abs() <= 1e-18);
    }
}

#[test]
fn carbonate_closes_at_trace_loading_and_across_acid_and_base_feeds() {
    let acidic = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("sodium-chloride", 0.1),
        ("carbon-dioxide", 0.001),
    ]);
    let basic = assemble(&[("water", WATER_MOLES_PER_KG), ("Na2CO3", 0.01)]);
    let buffered = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("NaHCO3", 0.5),
        ("carbon-dioxide", 0.001),
    ]);
    let trace = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("NaCl", 0.1),
        ("Na2CO3", 1e-100),
    ]);
    for system in [&acidic, &basic, &buffered, &trace] {
        let result = solve_ideal(system);
        assert_balanced(&result);
        assert!(amount(&result, "aqueous:carbon-dioxide") > 0.0);
        assert!(amount(&result, "aqueous:bicarbonate") > 0.0);
        assert!(amount(&result, "aqueous:carbonate") > 0.0);
    }
    for (system, acidic_solution) in [(&acidic, true), (&basic, false)] {
        let result = solve_ideal(system);
        let hydrogen = amount(&result, "aqueous:hydrogen-ion");
        let hydroxide = amount(&result, "aqueous:hydroxide");
        assert_eq!(hydrogen > hydroxide, acidic_solution);
    }
}

#[test]
fn activity_adapter_controls_both_solute_and_water_activities() {
    let system = assemble(&[
        ("water", WATER_MOLES_PER_KG),
        ("NaCl", 0.1),
        ("NaHCO3", 0.5),
        ("carbon-dioxide", 0.001),
    ]);
    let (t, p) = state();
    let result = speciate_aqueous(&system, t, p, |liquid| {
        let water = liquid.species_mol_per_kg_feed_water[liquid.water_index];
        let total: f64 = liquid.species_mol_per_kg_feed_water.iter().sum();
        let charge: f64 = liquid
            .species
            .iter()
            .zip(liquid.species_mol_per_kg_feed_water)
            .map(|(species, amount)| f64::from(species.charge) * amount)
            .sum();
        assert!(charge.abs() <= 1e-13);
        let solutes: Vec<_> = liquid
            .species
            .iter()
            .filter(|species| !species.solvent)
            .collect();
        let twice_ionic_strength: f64 = liquid
            .solute_molalities
            .iter()
            .zip(&solutes)
            .map(|(molality, species)| molality * f64::from(species.charge).powi(2))
            .sum();
        let root = (0.5 * twice_ionic_strength).sqrt();
        let mut activities = ideal(liquid);
        activities.water_ln_activity = (water / total).ln();
        for (activity, species) in activities.solute_ln_activities.iter_mut().zip(solutes) {
            *activity -= 0.5 * f64::from(species.charge).powi(2) * root / (1.0 + root);
        }
        Ok(activities)
    })
    .unwrap();
    assert_balanced(&result);
    assert!(result.iterations > 0);
    assert!(result.ln_activities[system.water_index()] < 0.0);
    assert_ne!(result.species_moles, solve_ideal(&system).species_moles);
}

#[test]
fn unsupported_missing_and_invalid_requests_have_distinct_errors() {
    for entries in [
        vec![("NaCl", 0.1)],
        vec![("water", 10.0), ("methanol", 1.0), ("NaCl", 0.1)],
        vec![("water", 10.0), ("aqueous:chloride", 0.1)],
    ] {
        assert!(matches!(
            recognize_aqueous_electrolyte(&feed(&entries)),
            Err(CalculationError::UnsupportedCapability(_))
        ));
    }
    assert!(matches!(
        recognize_aqueous_electrolyte(&feed(&[("water", 10.0), ("NaCl", 0.1), ("potassium-chloride", 0.1)])),
        Err(CalculationError::MissingParameter(message)) if message.contains("potassium-chloride")
    ));
    assert!(matches!(
        recognize_aqueous_electrolyte(&feed(&[
            ("water", 10.0),
            ("NaCl", 0.1),
            ("sodium-chloride", 0.0)
        ])),
        Err(CalculationError::InvalidInput(
            InputError::DuplicateComponent
        ))
    ));
    let system = assemble(&[("water", 1.0), ("NaCl", 0.1)]);
    let (t, p) = state();
    assert!(matches!(
        speciate_aqueous(&system, t, p, |_| unreachable!(
            "catalog validates before activity evaluation"
        )),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    let system = assemble(&[("water", WATER_MOLES_PER_KG), ("NaCl", 0.1)]);
    assert!(matches!(
        speciate_aqueous(
            &system,
            t,
            Pressure::new(100_000.0).unwrap(),
            |_| unreachable!()
        ),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert_eq!(
        speciate_aqueous(&system, t, p, |_| Err(CalculationError::MissingParameter(
            "activity pair".into()
        )))
        .unwrap_err(),
        CalculationError::MissingParameter("activity pair".into())
    );
    assert!(matches!(
        speciate_aqueous(&system, t, p, |liquid| {
            let mut activities = ideal(liquid);
            activities.water_ln_activity = f64::NAN;
            Ok(activities)
        }),
        Err(CalculationError::NumericalFailure(_))
    ));
    assert!(matches!(
        speciate_aqueous(&system, t, p, |liquid| Ok(AqueousActivities {
            basis: liquid.activity_basis,
            solute_ln_activities: vec![
                -7.0 * std::f64::consts::LN_10;
                liquid.solute_molalities.len()
            ],
            water_ln_activity: 0.001,
        })),
        Err(CalculationError::NonConvergence(_))
    ));
}
