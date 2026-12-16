use property_packages::reactive_analysis::{ReactiveAnalysis, ReactiveSpecification, SolventBasis};
use property_packages::{PackageChoice, PackageDescriptor};
use serde_json::Value;
use thermo_solvers::reactive_co2_water::reactive_co2_water_tp;
use thermo_solvers::speciation::MeaCaptureScreen;
use thermo_types::{CalculationError, Pressure, Temperature};

fn number(value: &Value) -> f64 {
    value.as_f64().expect("numeric reference value")
}

fn compare(actual: f64, expected: f64, budget: &Value) {
    let tolerance = number(&budget["atol"]) + number(&budget["rtol"]) * expected.abs();
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} ± {tolerance}"
    );
}

#[test]
fn thermal_tp_and_ph_on_the_analysis_feed_basis_match_the_reference() {
    let reference: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-ph-v1.json"
    ))
    .unwrap();
    let budgets = &reference["comparison_budgets"];
    let analysis = ReactiveAnalysis::new(&["carbon-dioxide".into(), "water".into()]).unwrap();
    for row in reference["cases"].as_array().unwrap() {
        let feed = &row["feed_apparent_mol"];
        let carbon = number(&feed["carbon-dioxide"]);
        let water = number(&feed["water"]);
        let total = carbon + water;
        let fractions = [carbon / total, water / total];
        let expected = &row["expected"];
        let t = number(&expected["temperature_k"]);
        let h = number(&row["target_enthalpy_j_per_mol_apparent_feed"]);
        for spec in [
            ReactiveSpecification::Tp(t),
            ReactiveSpecification::Ph {
                enthalpy_j_mol: h,
                bracket_k: None,
            },
        ] {
            let point = analysis
                .evaluate(&fractions, number(&row["pressure_pa"]), spec)
                .unwrap_or_else(|error| panic!("{}: {error}", row["id"]));
            compare(point.temperature_k, t, &budgets["temperature_k"]);
            compare(
                point.enthalpy_j_mol,
                h,
                &budgets["total_enthalpy_j_per_mol_apparent_feed"],
            );
            compare(
                point.phase_amounts[1],
                number(&expected["vapor_fraction_apparent_molar"]),
                &budgets["vapor_fraction_apparent_molar"],
            );
            assert!(point.verification.phase_balance < 1e-12);
            if let Some(ph) = expected["liquid_ph"].as_f64() {
                compare(point.ph.unwrap(), ph, &budgets["liquid_ph"]);
                compare(
                    point.verification.mass_action.unwrap(),
                    0.0,
                    &budgets["ln_mass_action_residual"],
                );
            } else {
                assert!(point.ph.is_none());
                assert!(point.species.is_empty());
            }
            for (id, amount) in expected["liquid_true_species_mol"].as_object().unwrap() {
                let species = point.species.iter().find(|species| species.id == *id);
                let budget = if id == "aqueous:water" {
                    "liquid_true_water_mol"
                } else {
                    "liquid_true_species_mol"
                };
                compare(
                    species.map_or(0.0, |species| species.amount) * total,
                    number(amount),
                    &budgets[budget],
                );
            }
        }
    }
    assert!(matches!(
        analysis.evaluate(&[0.5, 0.5], 100_000.0, ReactiveSpecification::Tp(298.15)),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
}

#[test]
fn fixed_temperature_fixture_retains_its_separate_reference() {
    // The original TP fixture uses different carbonate constants and unit
    // water activity. Compare it to that entry point rather than using its
    // numbers as tolerances for the thermal formulation exposed in analysis.
    let reference: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-v1.json"
    ))
    .unwrap();
    let formulation = &reference["formulation"];
    let budgets = &reference["comparison_budgets"];
    for row in reference["cases"].as_array().unwrap() {
        let feed = &row["feed_apparent_mol"];
        let water = number(&feed["water"]);
        let carbon = number(&feed["carbon-dioxide"]);
        let state = reactive_co2_water_tp(
            number(&formulation["temperature_k"]),
            number(&formulation["pressure_pa"]),
            water,
            carbon,
        )
        .unwrap();
        let expected = &row["expected"];
        compare(
            (state.vapor.water_mol + state.vapor.carbon_dioxide_mol) / (water + carbon),
            number(&expected["vapor_fraction_apparent_molar"]),
            &budgets["vapor_fraction_apparent_molar"],
        );
        if let Some(ph) = expected["liquid_ph"].as_f64() {
            compare(state.ph.unwrap(), ph, &budgets["liquid_ph"]);
        } else {
            assert!(state.ph.is_none());
        }
    }
}

#[test]
fn mea_analysis_preserves_engine_stage_and_its_enthalpy_reference() {
    let roster = [
        "carbon-dioxide".into(),
        "water".into(),
        "monoethanolamine".into(),
    ];
    let model = PackageDescriptor::reactive_analysis(&roster).unwrap();
    let domain = thermo_data::enrtl::mixed::reduced_mea_water_pdh().domain;
    assert_eq!(model.envelope.temperature_k, domain.temperature_k);
    assert_eq!(model.envelope.pressure_pa, Some(domain.pressure_pa));
    let basis =
        SolventBasis::for_roster(PackageChoice::Amine.descriptor(), &roster, Some(model)).unwrap();
    let fractions = basis.mole_fractions(31.0, 0.4).unwrap();
    let [carbon, water, amine] = fractions.as_slice() else {
        panic!("Expected a ternary feed");
    };
    let feed = [*water, *amine, *carbon, 0.0, 0.0];
    let temperature = 319.0;
    let pressure = 102_300.0;
    let engine = MeaCaptureScreen::new().unwrap();
    let stage = engine
        .tp_stage(
            feed,
            Temperature::new(temperature).unwrap(),
            Pressure::new(pressure).unwrap(),
        )
        .unwrap();
    let enthalpy = stage.enthalpy_j().unwrap();
    let analysis = ReactiveAnalysis::new(&roster).unwrap();
    for spec in [
        ReactiveSpecification::Tp(temperature),
        ReactiveSpecification::Ph {
            enthalpy_j_mol: enthalpy,
            bracket_k: Some([310.0, 330.0]),
        },
    ] {
        let point = analysis.evaluate(&fractions, pressure, spec).unwrap();
        assert!((point.temperature_k - temperature).abs() < 1e-6);
        assert!((point.enthalpy_j_mol - enthalpy).abs() < 1e-8 * enthalpy.abs());
        assert!((point.phase_amounts[1] - stage.vapor_moles.iter().sum::<f64>()).abs() < 1e-10);
        assert!(
            (point.loading.unwrap() - stage.liquid_moles[2] / stage.liquid_moles[1]).abs() < 1e-8
        );
        assert!(point.ph.is_none());
        for (row, amount) in point.species.iter().zip(stage.liquid.liquid.species_moles) {
            assert!((row.amount - amount).abs() < 1e-8);
        }
        assert!(point.verification.mass_action.unwrap() < 1e-8);
        assert!(point.verification.liquid_balance.unwrap() < 1e-12);
        assert!(point.verification.phase_balance < 1e-12);
        assert!(point.verification.charge.unwrap().abs() < 1e-12);
    }
}

#[test]
fn reactive_bubble_and_boiling_solvent_use_project_order() {
    let roster = [
        "carbon-dioxide".into(),
        "water".into(),
        "monoethanolamine".into(),
    ];
    let analysis = ReactiveAnalysis::new(&roster).unwrap();
    let basis = SolventBasis::for_roster(
        PackageChoice::Amine.descriptor(),
        &roster,
        PackageDescriptor::reactive_analysis(&roster),
    )
    .unwrap();
    let liquid = basis.mole_fractions(30.0, 0.3485).unwrap();
    let bubble = analysis.bubble_pressure(&liquid, 373.15).unwrap();
    // Independent calculation for Moioli Table 3 row 8.
    assert!((bubble.pressure_pa / 109058.47613 - 1.0).abs() < 5e-5);
    let partials = bubble.partial_pressures_pa;
    assert!((partials[0] / 19813.17681 - 1.0).abs() < 5e-5);
    assert!(partials[1] > partials[0] && partials[0] > partials[2]);
    assert!(analysis.bubble_pressure(&[0.1, 0.1, 0.1], 373.15).is_err());
    let water = ReactiveAnalysis::new(&roster[..2]).unwrap();
    assert!(matches!(
        water.bubble_pressure(&[0.1, 0.9], 373.15),
        Err(CalculationError::UnsupportedCapability(_))
    ));

    let lean = basis.mole_fractions(30.0, 0.05).unwrap();
    let point = analysis
        .evaluate(&lean, 88_000.0, ReactiveSpecification::Tp(373.15))
        .unwrap();
    assert!(point.phase_amounts.iter().all(|&n| n > 0.0));
    assert!(point.verification.phase_balance < 1e-12);
    assert!(point.verification.phase_equilibrium.unwrap() < 1e-8);
    assert!(point.verification.mass_action.unwrap() < 1e-8);
}

#[test]
fn solvent_composition_round_trips_in_project_order_with_each_envelope() {
    let roster = [
        "carbon-dioxide".into(),
        "water".into(),
        "monoethanolamine".into(),
    ];
    let package = PackageChoice::Amine.descriptor();
    let screening = SolventBasis::for_roster(package, &roster, None).unwrap();
    let reactive = SolventBasis::for_roster(
        package,
        &roster,
        PackageDescriptor::reactive_analysis(&roster),
    )
    .unwrap();
    for (basis, wt, loading) in [
        (screening, 30.0, 0.30),
        (screening, 30.0, 0.40),
        (reactive, 31.0, 0.48),
        (reactive, reactive.wt_percent_range()[1], 1.0),
    ] {
        let fractions = basis.mole_fractions(wt, loading).unwrap();
        assert!((fractions.iter().sum::<f64>() - 1.0).abs() < 1e-15);
        assert!((fractions[0] / fractions[2] - loading).abs() < 1e-15);
        let [recovered_wt, recovered_loading] = basis.unloaded_inputs(&fractions).unwrap();
        assert!((recovered_wt - wt).abs() < 1e-12);
        assert!((recovered_loading - loading).abs() < 1e-12);
        assert!(
            basis
                .mole_fractions(recovered_wt, recovered_loading)
                .is_ok()
        );
    }
    assert!(screening.mole_fractions(31.0, 0.35).is_err());
    assert!(screening.mole_fractions(30.0, 0.5).is_err());
    assert!(reactive.mole_fractions(90.0, 0.35).is_err());
    assert!(reactive.mole_fractions(30.0, 1.01).is_err());
}
