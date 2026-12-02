use thermo_data::aqueous::{AqueousElement, solvent::mea_chemistry};
use thermo_solvers::speciation::{AqueousActivities, AqueousLiquid, speciate_aqueous};
use thermo_types::{CalculationError, ComponentId, Pressure, Temperature};

fn id(name: &str) -> ComponentId {
    ComponentId::new(name).unwrap()
}

fn state() -> (Temperature, Pressure) {
    (
        Temperature::new(298.15).unwrap(),
        Pressure::new(100_000.0).unwrap(),
    )
}

/// Manufactured, composition-dependent activities to exercise the coupling.
/// These coefficients have no thermodynamic or experimental interpretation.
fn test_activities(liquid: &AqueousLiquid<'_>) -> AqueousActivities {
    let m: f64 = liquid.solute_molalities.iter().sum();
    AqueousActivities {
        basis: liquid.activity_basis,
        solute_ln_activities: liquid
            .species
            .iter()
            .filter(|species| !species.solvent)
            .zip(liquid.solute_molalities)
            .map(|(species, molality)| {
                molality.ln() - 0.015 * f64::from(species.charge).powi(2) * m
            })
            .collect(),
        water_ln_activity: -0.02 * m,
    }
}

#[test]
fn closed_mea_speciation_conserves_charge_elements_and_apparent_moieties() {
    let data = mea_chemistry().unwrap();
    let (t, p) = state();
    for carbon in [0.0, 1e-12, 0.25, 0.5, 0.75, 1.0] {
        let system = data
            .assemble(
                &[(id("water"), 8.0), (id("MEA"), 1.0), (id("CO2"), carbon)],
                t,
                p,
            )
            .unwrap();
        let speciation =
            speciate_aqueous(&system, t, p, |liquid| Ok(test_activities(liquid))).unwrap();
        assert!(speciation.max_balance_residual < 1e-10);
        assert!(speciation.charge_residual_mol_per_kg_feed_water.abs() < 1e-10);
        assert!(speciation.iterations > 0);
        assert!(
            speciation
                .mass_action_residuals
                .iter()
                .all(|value| value.abs() <= 1e-10)
        );
        assert_eq!(system.reactions().len(), if carbon == 0.0 { 2 } else { 5 });
        for element in [
            AqueousElement::Hydrogen,
            AqueousElement::Oxygen,
            AqueousElement::Carbon,
            AqueousElement::Nitrogen,
        ] {
            let actual: f64 = system
                .species()
                .iter()
                .zip(&speciation.species_moles)
                .map(|(species, moles)| f64::from(species.atoms(element)) * moles)
                .sum();
            assert!((actual - system.element_moles(element)).abs() < 1e-11);
        }
        let moles = |name| {
            system
                .species()
                .iter()
                .zip(&speciation.species_moles)
                .find(|(species, _)| species.id == name)
                .map_or(0.0, |(_, &moles)| moles)
        };
        let carbamate = moles("aqueous:mea-carbamate");
        assert_eq!(carbamate > 0.0, carbon > 0.0);
        let co2 = moles("aqueous:carbon-dioxide")
            + moles("aqueous:bicarbonate")
            + moles("aqueous:carbonate")
            + carbamate;
        if carbon > 0.0 {
            assert!((co2 / carbon - 1.0).abs() < 1e-11);
        }
        assert!(
            (moles("aqueous:monoethanolamine") + moles("aqueous:monoethanolammonium") + carbamate
                - 1.0)
                .abs()
                < 1e-11
        );
    }
}

#[test]
fn missing_mea_activities_surface_as_missing_parameters() {
    let data = mea_chemistry().unwrap();
    let (t, p) = state();
    let system = data
        .assemble(
            &[(id("water"), 8.0), (id("MEA"), 1.0), (id("CO2"), 0.4)],
            t,
            p,
        )
        .unwrap();
    assert!(matches!(
        speciate_aqueous(&system, t, p, |_| data.liquid_interactions().map(|_| unreachable!())),
        Err(CalculationError::MissingParameter(message)) if message.contains("liquid interactions")
    ));
    assert!(matches!(
        speciate_aqueous(&system, t, p, |liquid| {
            let mut activities = test_activities(liquid);
            activities.solute_ln_activities.pop();
            Ok(activities)
        }),
        Err(CalculationError::InvalidInput(_))
    ));
}
