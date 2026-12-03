use std::{ops::ControlFlow, sync::Arc};

use flowsheet_project::{PackageChoice, PackageSelection, Project, solve_project};
use property_packages::AminePackage;
use serde_json::Value;
use thermo_data::aqueous::solvent::mea_chemistry;
use thermo_types::{CalculationError, InputError};

// Put carbon first to exercise lookup by canonical identity rather than index.
fn selection() -> PackageSelection {
    PackageSelection::default_for(
        PackageChoice::Amine,
        ["carbon-dioxide", "water", "monoethanolamine"]
            .map(String::from)
            .to_vec(),
        "",
    )
}

fn apparent_fractions(unloaded_mea_mass: f64, loading: f64) -> [f64; 3] {
    let [mw_water, mw_mea] = mea_chemistry().unwrap().solvent_molar_masses_kg_per_mol();
    let water = (1.0 - unloaded_mea_mass) / mw_water;
    let mea = unloaded_mea_mass / mw_mea;
    let carbon = loading * mea;
    let total = water + mea + carbon;
    [carbon / total, water / total, mea / total]
}

#[test]
fn selected_amine_package_reloads_and_dispatches_the_frozen_screening_case() {
    assert!(PackageChoice::ALL.contains(&PackageChoice::Amine));
    assert_eq!(PackageChoice::Amine.label(), "Amine Package — Experimental");
    assert_eq!(
        PackageSelection::available_components_for(PackageChoice::Amine).unwrap(),
        AminePackage::COMPONENTS,
    );
    let project = Project::new(selection());
    let saved = project.to_json().unwrap();
    assert!(saved.contains(r#""variant": "Amine""#));
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.package, project.package);
    let prepared = reopened.package.prepare().unwrap();
    let pkg = prepared.package();
    assert!(pkg.supports_equilibrium_co2_partial_pressure());
    assert_eq!(
        pkg.component_ids(),
        ["carbon-dioxide", "water", "monoethanolamine"]
    );
    assert!(!Arc::ptr_eq(
        pkg.identity(),
        reopened.package.build().unwrap().identity()
    ));
    assert!(prepared.provenance().caloric_reference.is_none());

    let x = apparent_fractions(0.30, 0.35);
    let result = pkg.equilibrium_co2_partial_pressure(&x, 353.15).unwrap();
    assert!((result.co2_loading_mol_per_mol - 0.35).abs() <= 1e-14);
    assert!((result.unloaded_mea_mass_fraction - 0.30).abs() <= 1e-14);
    assert_eq!(result.model.identifier, prepared.provenance().model);
    assert_eq!(
        result.model.implementation_version,
        prepared.provenance().model_version
    );
    assert_eq!(result.data.identifier, prepared.provenance().data);
    assert_eq!(result.data.version, prepared.provenance().data_version);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/mea-pressure-estimate-v1.json"
    ))
    .unwrap();
    let example = &fixture["worked_example_353_15_k_0_35"];
    let relative_budget = fixture["tolerances"]["relative_replay"].as_f64().unwrap();
    for (field, actual) in [
        ("pressure_pa", result.estimate.pressure_pa),
        ("screening_lower_pa", result.estimate.screening_lower_pa),
        ("screening_upper_pa", result.estimate.screening_upper_pa),
    ] {
        let expected = example[field].as_f64().unwrap();
        assert!((actual / expected - 1.0).abs() <= relative_budget);
    }
}

#[test]
fn screening_checks_apparent_basis_and_has_no_flash_fallback() {
    let pkg = selection().build().unwrap();
    for t in AminePackage::TEMPERATURE_RANGE_K {
        for a in AminePackage::LOADING_RANGE {
            let x = apparent_fractions(0.30, a);
            assert!(pkg.validate_composition(&x).is_ok());
            assert!(
                pkg.equilibrium_co2_partial_pressure(&x, t)
                    .unwrap()
                    .estimate
                    .pressure_pa
                    > 0.0
            );
        }
    }
    for (x, t) in [
        (apparent_fractions(0.31, 0.35), 353.15),
        (apparent_fractions(0.30, 0.45), 353.15),
        (apparent_fractions(0.30, 0.30 - 2e-12), 353.15),
        (apparent_fractions(0.30, 0.40 + 2e-12), 353.15),
        (apparent_fractions(0.30, 0.35), 313.15_f64.next_down()),
        (apparent_fractions(0.30, 0.35), 393.15_f64.next_up()),
        (apparent_fractions(0.30, 0.35), f64::INFINITY),
    ] {
        assert!(matches!(
            pkg.equilibrium_co2_partial_pressure(&x, t),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    assert!(matches!(
        pkg.validate_composition(&[f64::NAN, 1.0, 0.0]),
        Err(CalculationError::InvalidInput(InputError::NonFinite(_)))
    ));
    assert!(matches!(
        pkg.validate_composition(&[0.1, 0.8, 0.2]),
        Err(CalculationError::InvalidInput(InputError::NotNormalized))
    ));

    let x = apparent_fractions(0.30, 0.35);
    let unsupported = |error| matches!(error, CalculationError::UnsupportedCapability(_));
    assert!(unsupported(pkg.tp(&x, 353.15, 100_000.0).unwrap_err()));
    assert!(unsupported(pkg.ph(&x, 100_000.0, 0.0).unwrap_err()));
    assert!(unsupported(pkg.ps(&x, 100_000.0, 0.0).unwrap_err()));
    assert!(unsupported(
        pkg.require_flowsheet_equilibrium().unwrap_err()
    ));
    assert!(unsupported(pkg.formation_components().unwrap_err()));
    assert!(unsupported(
        pkg.saturation_temperature_interval().unwrap_err()
    ));
    let project = Project::new(selection());
    let error = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_err();
    assert!(error.message.contains("Flowsheet solve requires TP and PH"));

    let mut invalid = selection();
    invalid.components[1] = "methane".into();
    assert!(
        invalid
            .prepare()
            .unwrap_err()
            .to_string()
            .contains(AminePackage::ROSTER_REQUIREMENT)
    );
    let conventional = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "test",
    )
    .build()
    .unwrap();
    assert!(!conventional.supports_equilibrium_co2_partial_pressure());
    assert!(conventional.require_flowsheet_equilibrium().is_ok());
    assert!(unsupported(
        conventional
            .equilibrium_co2_partial_pressure(&[1.0], 353.15)
            .unwrap_err()
    ));
}
