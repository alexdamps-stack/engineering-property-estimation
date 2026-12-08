use block_balance::{
    Document, EnergySpec, FlowSpec, MassSpec, PROCESS_MODELS, PackageChoice, ProcessPackage,
    Quantity, Rate, Role, Status, StreamEnthalpy, StreamState,
};
use serde_json::Value;

fn document(
    model: PackageChoice,
    ids: &[&str],
    fractions: &[f64],
    temperature_k: f64,
    pressure_pa: f64,
) -> Document {
    let mut document = Document::default();
    document.energy_enabled = true;
    let mut package = ProcessPackage {
        model,
        components: ids.iter().map(|id| (*id).into()).collect(),
        kij: Vec::new(),
        interaction_source: String::new(),
    };
    if model.uses_kij() {
        package.use_zero_interactions();
    }
    document.process_package = Some(package);
    let source = document
        .add_block(Role::Source, "Feed".into(), [0.0, 0.0])
        .unwrap();
    let stage = document
        .add_block(Role::Process, "Stage".into(), [150.0, 0.0])
        .unwrap();
    let sink = document
        .add_block(Role::Sink, "Product".into(), [300.0, 0.0])
        .unwrap();
    document
        .add_flow(
            source,
            stage,
            "Feed".into(),
            FlowSpec::Material {
                mass: Some(MassSpec::Fixed(2.0)),
                energy: Some(EnergySpec::FromState),
            },
        )
        .unwrap();
    document
        .add_flow(
            stage,
            sink,
            "Product".into(),
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: Some(EnergySpec::Remainder),
            },
        )
        .unwrap();
    document.flows[0].state = Some(StreamState {
        temperature_k: Some(temperature_k),
        pressure_pa: Some(pressure_pa),
        mole_fractions: ids
            .iter()
            .zip(fractions)
            .map(|(id, fraction)| ((*id).into(), *fraction))
            .collect(),
    });
    document
}

fn state(document: &Document) -> StreamEnthalpy {
    let results = document.property_request().calculate();
    assert!(results.setup_error.is_none(), "{:?}", results.setup_error);
    assert!(!results.package.as_ref().unwrap().data_version.is_empty());
    let feed = document.flows[0].id;
    let state = results.state(feed).unwrap().as_ref().unwrap().clone();
    let mut document = document.clone();
    document
        .energy_reference
        .clone_from(&state.caloric_reference);
    let evaluation = document.evaluate_with_properties(Some(&results));
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    close_to(
        evaluation.rate(Quantity::Energy, feed).value().unwrap(),
        2.0 * state.molar_enthalpy_j_mol / state.molar_mass_kg_mol,
        1e-8,
    );
    state
}

#[test]
fn each_exposed_process_model_rejects_invalid_pressure_and_composition() {
    for (model, component) in PROCESS_MODELS.into_iter().zip([
        "methane",
        "methane",
        "methane",
        "water",
        "water",
        "methane",
        "carbon-dioxide",
    ]) {
        let mut document = document(model, &[component], &[1.0], 300.0, -1.0);
        for invalid_pressure in [true, false] {
            let input = document.flows[0].state.as_mut().unwrap();
            if !invalid_pressure {
                input.pressure_pa = Some(101_325.0);
                input.mole_fractions.insert("outside-roster".into(), 0.1);
            }
            let result = document.evaluate();
            assert!(
                matches!(
                    result.properties().state(document.flows[0].id),
                    Some(Err(_))
                ),
                "{model:?}: {:?}",
                result.properties().setup_error
            );
            assert_eq!(result.status(Quantity::Energy), Status::Incomplete);
            assert_eq!(result.status(Quantity::Mass), Status::Closed);
        }
    }
}

fn fixture_case(model: PackageChoice, row: &Value, fractions_key: &str) -> Document {
    let ids = row["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect::<Vec<_>>();
    let fractions = row[fractions_key]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect::<Vec<_>>();
    document(
        model,
        &ids,
        &fractions,
        row["T"].as_f64().unwrap(),
        row["p"].as_f64().unwrap(),
    )
}

fn close_to(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} != {expected} ± {tolerance}"
    );
}

fn check_reference(actual: f64, expected: &Value, fixture: &Value) {
    let expected = expected.as_f64().unwrap();
    let [absolute, relative]: [f64; 2] =
        serde_json::from_value(fixture["tolerances"]["h"].clone()).unwrap();
    close_to(actual, expected, absolute + relative * expected.abs());
}

#[test]
fn cubic_adapter_matches_the_frozen_clapeyron_enthalpy_reference() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/clapeyron-v1.json"
    ))
    .unwrap();
    for (model, label) in [
        (PackageChoice::PengRobinson, "PR"),
        (PackageChoice::PengRobinsonBostonMathias, "PR-BM"),
    ] {
        let row = fixture["homogeneous"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| {
                row["variant"] == label
                    && row["roots"].as_array().unwrap().len() == 1
                    && row["p"].as_f64() == Some(100_000.0)
            })
            .unwrap();
        let doc = fixture_case(model, row, "x");
        let result = state(&doc);
        assert_eq!(result.phases, 1);
        check_reference(
            result.molar_enthalpy_j_mol,
            &row["roots"][0]["state"]["h"],
            &fixture,
        );
    }
}

#[test]
fn gerg_and_nrtl_reuse_their_independent_equilibrium_references() {
    let gerg: Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/gerg-equilibrium-v1.json"
    ))
    .unwrap();
    let row = &gerg["tp"][0];
    let result = state(&fixture_case(PackageChoice::Gerg2008, row, "z"));
    assert_eq!(result.phases, row["phases"].as_u64().unwrap() as usize);
    check_reference(result.molar_enthalpy_j_mol, &row["enthalpy"], &gerg);

    let nrtl: Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/nrtl-v1.json"
    ))
    .unwrap();
    for row in nrtl["tp"].as_array().unwrap() {
        let fractions = row["z"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_f64().unwrap())
            .collect::<Vec<_>>();
        let doc = document(
            PackageChoice::NrtlIdealGas,
            &["methanol", "water"],
            &fractions,
            row["T"].as_f64().unwrap(),
            row["p"].as_f64().unwrap(),
        );
        check_reference(state(&doc).molar_enthalpy_j_mol, &row["h"], &nrtl);
    }
}

#[test]
fn eos_cg_preserves_the_independent_enthalpy_difference() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/package-operations-v1.json"
    ))
    .unwrap();
    let row = &fixture["eoscg_units"][0];
    let ids = row["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect::<Vec<_>>();
    let fractions = row["z"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect::<Vec<_>>();
    let at = |key| {
        let condition: &Value = &row[key];
        state(&document(
            PackageChoice::EosCg2021,
            &ids,
            &fractions,
            condition["T"].as_f64().unwrap(),
            condition["p"].as_f64().unwrap(),
        ))
    };
    let inlet = at("inlet");
    let outlet = at("outlet");
    assert_eq!(inlet.caloric_reference, outlet.caloric_reference);
    check_reference(
        outlet.molar_enthalpy_j_mol - inlet.molar_enthalpy_j_mol,
        &row["outlet"]["h_minus_inlet"],
        &fixture,
    );
}

const GAS_CONSTANT: f64 = 8.314_462_618_153_24;

#[test]
fn srk_matches_an_independent_pure_gas_volume_and_departure_calculation() {
    let data: Value = serde_json::from_str(include_str!(
        "../../../../../data/source-extracts/components.provisional.json"
    ))
    .unwrap();
    let methane = data["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "methane")
        .unwrap();
    let tc = methane["constants"]["critical_temperature_K"]
        .as_f64()
        .unwrap();
    let pc = methane["constants"]["critical_pressure_Pa"]
        .as_f64()
        .unwrap();
    let omega = methane["constants"]["acentric_factor"].as_f64().unwrap();
    let expected_mass = methane["constants"]["molar_mass_kg_per_mol"]
        .as_f64()
        .unwrap();
    let temperature = 298.15;
    let pressure = 4e6;
    let srk = document(
        PackageChoice::SoaveRedlichKwong,
        &["methane"],
        &[1.0],
        temperature,
        pressure,
    );
    let result = state(&srk);
    // Solve the pressure as a function of molar volume by bisection. The TP
    // implementation instead solves the cubic compressibility polynomial.
    let critical_factor = 2.0_f64.cbrt() - 1.0;
    let ac = (GAS_CONSTANT * tc).powi(2) / (9.0 * critical_factor * pc);
    let b = critical_factor * GAS_CONSTANT * tc / (3.0 * pc);
    let m = 0.48 + 1.574 * omega - 0.176 * omega.powi(2);
    let root_t = (temperature / tc).sqrt();
    let alpha_root = 1.0 + m * (1.0 - root_t);
    let a = ac * alpha_root.powi(2);
    let rt = GAS_CONSTANT * temperature;
    let (mut lower, mut upper) = (b * 1.01, 2.0 * rt / pressure);
    for _ in 0..64 {
        let volume = (lower + upper) * 0.5;
        if rt / (volume - b) - a / (volume * (volume + b)) > pressure {
            lower = volume;
        } else {
            upper = volume;
        }
    }
    let volume = (lower + upper) * 0.5;
    let expected_h =
        pressure * volume - rt + (-ac * m * root_t * alpha_root - a) * (1.0 + b / volume).ln() / b;
    assert_eq!(result.phases, 1);
    close_to(result.molar_enthalpy_j_mol, expected_h, 2e-5);
    close_to(result.molar_mass_kg_mol, expected_mass, 1e-12);
}

#[test]
fn dilute_henry_enthalpy_matches_the_water_standard_and_sander_slope() {
    let data: Value = serde_json::from_str(include_str!(
        "../../../../../data/source-extracts/components.provisional.json"
    ))
    .unwrap();
    let nitrogen = data["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "nitrogen")
        .unwrap();
    let henry: Value = serde_json::from_str(include_str!(
        "../../../../../data/source-extracts/aqueous-henry-flue-gas-v1.json"
    ))
    .unwrap();
    let slope = henry["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "nitrogen")
        .unwrap()["slope_K"]
        .as_f64()
        .unwrap();
    let nrtl: Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/nrtl-v1.json"
    ))
    .unwrap();
    let temperature = 300.0_f64;
    let water = nrtl["pure"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "water" && row["T"].as_f64() == Some(temperature))
        .unwrap();
    let ideal_nitrogen = GAS_CONSTANT
        * nitrogen["ideal_gas"]["coefficients"][0]
            .as_array()
            .unwrap()
            .iter()
            .take(5)
            .enumerate()
            .map(|(index, coefficient)| {
                let power = index as i32 + 1;
                coefficient.as_f64().unwrap() * (temperature.powi(power) - 298.15_f64.powi(power))
                    / f64::from(power)
            })
            .sum::<f64>();
    let fraction = 1e-6;
    let expected = (1.0 - fraction) * water["h_liquid"].as_f64().unwrap()
        + fraction * (ideal_nitrogen - GAS_CONSTANT * slope);
    let liquid = document(
        PackageChoice::AqueousHenryIdealGas,
        &["water", "nitrogen"],
        &[1.0 - fraction, fraction],
        temperature,
        101_325.0,
    );
    let actual = state(&liquid);
    assert_eq!(actual.phases, 1);
    close_to(actual.molar_enthalpy_j_mol, expected, 2e-5);
    let split = document(
        PackageChoice::AqueousHenryIdealGas,
        &["water", "nitrogen"],
        &[0.5, 0.5],
        310.0,
        101_325.0,
    );
    assert_eq!(state(&split).phases, 2);
}

#[test]
fn stale_incompatible_and_failed_states_leave_the_mass_balance_available() {
    let mut document = document(
        PackageChoice::PengRobinson,
        &["methane"],
        &[1.0],
        380.0,
        200_000.0,
    );
    let feed = document.flows[0].id;
    let old = document.property_request().calculate();
    let enthalpy = old.state(feed).unwrap().as_ref().unwrap();
    assert_eq!(
        document
            .evaluate_with_properties(Some(&old))
            .status(Quantity::Energy),
        Status::Incomplete
    );
    document.energy_reference = enthalpy.caloric_reference.clone();
    let evaluation = document.evaluate_with_properties(Some(&old));
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    close_to(
        evaluation.rate(Quantity::Energy, feed).value().unwrap(),
        2.0 * enthalpy.specific_enthalpy_j_kg,
        1e-8,
    );
    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(reopened, document);
    assert_eq!(reopened.evaluate().status(Quantity::Energy), Status::Closed);
    assert!(
        evaluation
            .csv(&document)
            .contains("Temperature-pressure flash")
    );

    document.flows[0].state.as_mut().unwrap().temperature_k = Some(10.0);
    let stale = document.evaluate_with_properties(Some(&old));
    assert!(stale.properties().state(feed).is_none());
    let bad = document.evaluate();
    assert!(matches!(bad.properties().state(feed), Some(Err(_))));
    assert_eq!(bad.status(Quantity::Energy), Status::Incomplete);
    assert_eq!(bad.status(Quantity::Mass), Status::Closed);
    assert_eq!(bad.rate(Quantity::Mass, feed), Rate::Value(2.0));

    document
        .process_package
        .as_mut()
        .unwrap()
        .clear_interactions();
    assert!(
        document
            .evaluate()
            .properties()
            .setup_error
            .as_ref()
            .unwrap()
            .contains("interaction")
    );
}
