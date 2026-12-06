use block_balance::{
    Document, EnergyKind, EnergySpec, FlowSpec, Quantity, Rate, Status, UtilityEntry,
    UtilityMassBasis, UtilityService, UtilitySpec, UtilityState,
};

fn temperature_pressure(temperature_k: f64, pressure_pa: f64) -> UtilityState {
    UtilityState::TemperaturePressure {
        temperature_k,
        pressure_pa,
    }
}

#[test]
fn steam_duty_reuses_the_if97_reference_and_does_not_add_process_mass() {
    let mut document = Document::example();
    let flow = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Utility heat")
        .unwrap();
    flow.spec = FlowSpec::Energy {
        energy: Some(EnergySpec::FromUtility),
    };
    flow.utility = Some(UtilityEntry {
        spec: UtilitySpec {
            service: UtilityService::SteamHp,
            supply: UtilityState::SuperheatedSteam {
                temperature_k: 563.15,
                pressure_pa: 1e6,
            },
            return_state: temperature_pressure(353.15, 1e6),
            glycol_mass_fraction: None,
        },
        mass_rate_kg_s: Some(2.5),
    });
    let id = flow.id;
    let evaluation = document.evaluate();
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/utility-if97-v1.json"
    ))
    .unwrap();
    let expected = reference["published_steam_tables"]["duties_from_table_3"][0][3]
        .as_f64()
        .unwrap();
    let window = 2.0
        * 2.5
        * reference["tolerances"]["table_enthalpy_j_kg"]
            .as_f64()
            .unwrap();
    let actual = evaluation.rate(Quantity::Energy, id).value().unwrap();
    assert!(
        (actual - expected).abs() <= window,
        "{actual} != {expected} ± {window}"
    );
    assert_eq!(evaluation.rate(Quantity::Mass, id), Rate::NotApplicable);
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    let inferred = evaluation
        .infer_utility_rate(
            &document,
            document.flows.iter().find(|flow| flow.id == id).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(inferred.utility.value(), 2.5);
    assert!(evaluation.csv(&document).contains("iapws"));
    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(reopened, document);
    assert_eq!(
        reopened.evaluate().rate(Quantity::Energy, id),
        Rate::Value(actual)
    );
    document
        .flows
        .iter_mut()
        .find(|flow| flow.id == id)
        .unwrap()
        .energy_kind = EnergyKind::ElectricalPower;
    let incorrect = document.evaluate();
    assert_eq!(
        incorrect.rate(Quantity::Energy, id),
        Rate::Invalid("Thermal utilities require a heat or cooling link")
    );
    assert_eq!(incorrect.status(Quantity::Mass), Status::Closed);
}

#[test]
fn cooling_service_checks_duty_direction_and_ignores_outdated_properties() {
    let mut document = Document::example();
    let cooling = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Heat loss")
        .unwrap();
    cooling.energy_kind = EnergyKind::Cooling;
    cooling.spec = FlowSpec::Energy {
        energy: Some(EnergySpec::FromUtility),
    };
    cooling.utility = Some(UtilityEntry {
        spec: UtilitySpec {
            service: UtilityService::Water,
            supply: temperature_pressure(298.15, 200_000.0),
            return_state: temperature_pressure(313.15, 200_000.0),
            glycol_mass_fraction: None,
        },
        mass_rate_kg_s: Some(3.0),
    });
    let id = cooling.id;
    let original = document.property_request().calculate();
    let valid = document.evaluate_with_properties(Some(&original));
    let duty = valid.rate(Quantity::Energy, id).value().unwrap();
    assert!((duty - 188_073.0).abs() <= 30.6);
    let cooling = document
        .flows
        .iter_mut()
        .find(|flow| flow.id == id)
        .unwrap();
    let spec = &mut cooling.utility.as_mut().unwrap().spec;
    std::mem::swap(&mut spec.supply, &mut spec.return_state);
    let stale = document.evaluate_with_properties(Some(&original));
    assert!(stale.properties().utility(id).is_none());
    let invalid = document.evaluate();
    assert!(matches!(
        invalid.rate(Quantity::Energy, id),
        Rate::Invalid(_)
    ));
    assert_eq!(invalid.status(Quantity::Energy), Status::Incomplete);
    assert_eq!(invalid.status(Quantity::Mass), Status::Closed);
}

#[test]
fn humid_air_reports_dry_air_and_condensate_for_a_fixed_duty() {
    let mut document = Document::example();
    let flow = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Utility heat")
        .unwrap();
    flow.utility = Some(UtilityEntry {
        spec: UtilitySpec {
            service: UtilityService::HumidAir,
            supply: UtilityState::HumidAir {
                temperature_k: 303.15,
                pressure_pa: 101_325.0,
                humidity_ratio_kg_kg_dry_air: 0.0133,
            },
            return_state: UtilityState::HumidAirCoolingReturn {
                temperature_k: 283.15,
            },
            glycol_mass_fraction: None,
        },
        mass_rate_kg_s: None,
    });
    let id = flow.id;
    let evaluation = document.evaluate();
    let result = evaluation
        .properties()
        .utility(id)
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(result.mass_basis, UtilityMassBasis::DryAir);
    let rates = evaluation
        .infer_utility_rate(
            &document,
            document.flows.iter().find(|flow| flow.id == id).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert!(rates.utility.value() > 0.0);
    assert!(rates.condensate.unwrap().value() > 0.0);
    assert_eq!(evaluation.rate(Quantity::Energy, id), Rate::Value(15_000.0));
}
