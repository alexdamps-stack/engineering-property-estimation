use block_balance::{
    Chart, Document, EnergyKind, EnergySpec, FlowSpec, MassSpec, Quantity, Rate, Role, Status,
    UtilityEntry, UtilityMassBasis, UtilityMaterialPair, UtilityService, UtilitySpec, UtilityState,
};

fn paired_utility() -> Document {
    let mut document = Document::default();
    document.energy_reference = "Steam and condensate datum".into();
    let steam = document
        .add_block(Role::Source, "Steam".into(), [0.0; 2])
        .unwrap();
    let process = document
        .add_block(Role::Process, "Process".into(), [0.0; 2])
        .unwrap();
    let drain = document
        .add_block(Role::Sink, "Drain".into(), [0.0; 2])
        .unwrap();
    let material = |energy| FlowSpec::Material {
        mass: Some(MassSpec::Fixed(1.0)),
        energy: Some(energy),
    };
    let supply = document
        .add_flow(
            steam,
            process,
            "Supply".into(),
            material(EnergySpec::Fixed(140_000.0)),
        )
        .unwrap();
    let return_flow = document
        .add_flow(
            process,
            drain,
            "Return".into(),
            material(EnergySpec::Remainder),
        )
        .unwrap();
    document
        .add_energy_flow(
            steam,
            process,
            "Steam duty".into(),
            EnergyKind::Heat,
            EnergySpec::Fixed(100_000.0),
        )
        .unwrap();
    document
        .add_energy_flow(
            process,
            drain,
            "Process heat loss".into(),
            EnergyKind::Heat,
            EnergySpec::Fixed(100_000.0),
        )
        .unwrap();
    document.flows[2].utility_material_pair = Some(UtilityMaterialPair {
        supply: Some(supply),
        return_flow: Some(return_flow),
    });
    document
}

#[test]
fn linked_utility_duty_is_detail_only_in_closure_chart_and_csv() {
    let mut document = paired_utility();
    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(reopened, document);
    let duty = document.flows[2].id;
    let energy = Quantity::Energy;
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(energy), Status::Closed);
    assert_eq!(evaluation.rate(energy, duty), Rate::NotApplicable);
    assert_eq!(
        evaluation.rate(energy, document.flows[1].id),
        Rate::Value(40_000.0)
    );
    assert_eq!(evaluation.boundary(energy).inlet, Some(140_000.0));
    assert_eq!(evaluation.boundary(Quantity::Mass).inlet, Some(1.0));
    let detail = evaluation.linked_utility_duty(duty).unwrap();
    assert_eq!(detail.declared, Rate::Value(100_000.0));
    assert_eq!(detail.material_rate, Some(100_000.0));
    assert_eq!(detail.mismatch, None);
    let chart = Chart::new(&document, &evaluation, energy);
    assert!(chart.ribbons.iter().all(|ribbon| ribbon.id != duty));
    let svg = chart.svg().unwrap();
    assert!(svg.contains(&format!("Steam duty (#{duty}) · Linked duty 100 kW")));
    assert!(svg.contains("Declared duty matches material enthalpy change"));
    let csv = evaluation.csv(&document);
    let row = csv
        .lines()
        .find(|line| line.starts_with(&format!("flow,{duty},")))
        .unwrap();
    assert_eq!(row.split(',').nth(7), Some(""));
    assert!(row.contains("Linked to material supply and return"));
    assert!(row.ends_with(",100,100,,,,"));
    assert!(
        csv.lines()
            .all(|line| line.split(',').count() == csv.lines().next().unwrap().split(',').count())
    );

    document.flows[2].utility_material_pair = None;
    let standalone = document.evaluate();
    assert!(standalone.linked_utility_duty(duty).is_none());
    assert_eq!(standalone.rate(energy, duty), Rate::Value(100_000.0));
    assert_eq!(standalone.boundary(energy).inlet, Some(240_000.0));
    assert_eq!(standalone.boundary(Quantity::Mass).inlet, Some(1.0));
}

#[test]
fn linked_duty_mismatch_is_reported_on_the_flow_and_block_above_tolerance() {
    let mut document = paired_utility();
    let duty = document.flows[2].id;
    let block = document.flows[2].to;
    for (declared, mismatch) in [(100_000.05, None), (125_000.0, Some(25_000.0))] {
        document.flows[2].spec = FlowSpec::Energy {
            energy: Some(EnergySpec::Fixed(declared)),
        };
        let evaluation = document.evaluate();
        assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
        assert_eq!(
            evaluation.linked_utility_duty(duty).unwrap().mismatch,
            mismatch
        );
        let csv = evaluation.csv(&document);
        for prefix in [format!("flow,{duty},"), format!("balance,{block},")] {
            let row = csv
                .lines()
                .filter(|line| line.contains(",Energy,kW,"))
                .find(|line| line.starts_with(&prefix))
                .unwrap();
            assert_eq!(
                row.contains("Declared duty differs from material enthalpy change by 25 kW"),
                mismatch.is_some()
            );
        }
        let svg = Chart::new(&document, &evaluation, Quantity::Energy)
            .svg()
            .unwrap();
        assert_eq!(
            svg.contains("Declared duty differs from material enthalpy change by 25 kW"),
            mismatch.is_some()
        );
    }
}

#[test]
fn exports_report_a_known_linked_duty_failed_utility_and_mismatch_independently() {
    use engineering_units::{Quantity as Measure, UnitOverride};

    let mut document = paired_utility();
    let flow = &mut document.flows[2];
    flow.spec = FlowSpec::Energy {
        energy: Some(EnergySpec::Fixed(125_000.0)),
    };
    flow.utility = Some(UtilityEntry::new(UtilityService::SteamHp));
    let duty = flow.id;
    document
        .display_units
        .set_override(Measure::Duty, Some(UnitOverride::Megawatt));

    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    let error = evaluation
        .properties()
        .utility(duty)
        .unwrap()
        .as_ref()
        .unwrap_err();
    let csv = evaluation.csv(&document);
    let header = csv.lines().next().unwrap();
    assert!(header.ends_with(
        "calculation_provenance_json,utility_calculation_status,utility_calculation_diagnostic"
    ));
    let row = csv
        .lines()
        .find(|line| line.starts_with(&format!("flow,{duty},")))
        .unwrap();
    assert!(row.contains("\"Known\""));
    assert!(row.contains(",0.125,0.1,0.025,,Failed,"));
    assert!(row.contains(error));

    let chart = Chart::new(&document, &evaluation, Quantity::Energy);
    assert!(chart.ribbons.iter().all(|ribbon| ribbon.id != duty));
    let svg = chart.svg().unwrap();
    assert!(svg.contains(&format!(
        "Steam duty (#{duty}) · Duty 0.125 MW · Utility calculation Failed"
    )));
    assert!(svg.contains(&format!("Steam duty (#{duty}) · Linked duty 0.125 MW")));
    assert!(svg.contains("Declared duty differs from material enthalpy change by 0.025 MW"));
    assert!(svg.contains(error));
}

#[test]
fn removing_or_reusing_a_linked_stream_blocks_energy_until_repaired() {
    let mut document = paired_utility();
    let duty = document.flows[2].id;
    document.flows[3].utility_material_pair = document.flows[2].utility_material_pair;
    let duplicate = document.evaluate();
    assert_eq!(
        duplicate.rate(Quantity::Energy, duty),
        Rate::Invalid("A material flow can only be linked to one duty")
    );
    document.flows[3].utility_material_pair = None;
    document.remove(document.flows[1].id);
    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    let evaluation = reopened.evaluate();
    assert_eq!(evaluation.status(Quantity::Energy), Status::Incomplete);
    assert!(matches!(
        evaluation.rate(Quantity::Energy, duty),
        Rate::Invalid(_)
    ));
    assert!(
        evaluation
            .csv(&reopened)
            .contains("Invalid material association")
    );
}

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
        "../../../../../validation/fixtures/utility-if97-v1.json"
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
    let ungrouped_csv = evaluation.csv(&document);
    let ungrouped_svg = Chart::new(&document, &evaluation, Quantity::Energy)
        .svg()
        .unwrap();
    let members = document
        .blocks
        .iter()
        .filter(|block| block.role == Role::Process)
        .map(|block| block.id)
        .collect();
    document.add_stage("Process stage".into(), members).unwrap();
    let grouped = document.evaluate();
    let grouped_csv = grouped.csv(&document);
    let grouped_svg = Chart::new(&document, &grouped, Quantity::Energy)
        .svg()
        .unwrap();
    let prefix = format!("flow,{id},");
    let flow_rows = |csv: &str| {
        csv.lines()
            .find(|row| row.starts_with(&prefix) && row.contains(",Energy,"))
            .unwrap()
            .to_owned()
    };
    let flow_row = flow_rows(&grouped_csv);
    assert!(flow_row.contains("iapws"));
    assert!(flow_row.contains("\"\"mass_rate_kg_s\"\":2.5"));
    assert_eq!(flow_row, flow_rows(&ungrouped_csv));
    let metadata = |svg: &str| {
        svg.lines()
            .find(|line| line.starts_with("<metadata id=\"calculation-provenance\">"))
            .unwrap()
            .to_owned()
    };
    assert_eq!(metadata(&ungrouped_svg), metadata(&grouped_svg));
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
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/utility-humid-air-v1.json"
    ))
    .unwrap();
    let row = &fixture["cooling_example_3"];
    let n = |key| row[key].as_f64().unwrap();
    let expected_mass_rate =
        15_000.0 * n("volume_rate_in_m3_per_s") / (n("heat_removed_W") * n("v_in"));
    let expected_drain_rate = expected_mass_rate * (n("W_in") - n("W_out"));
    assert!((rates.utility.value() - expected_mass_rate).abs() < 0.01 * expected_mass_rate);
    assert!(
        (rates.condensate.unwrap().value() - expected_drain_rate).abs()
            < 0.02 * expected_drain_rate
    );
    assert_eq!(evaluation.rate(Quantity::Energy, id), Rate::Value(15_000.0));

    let entry = document
        .flows
        .iter_mut()
        .find(|flow| flow.id == id)
        .unwrap()
        .utility
        .as_mut()
        .unwrap();
    entry.spec.return_state = UtilityState::HumidAirCoolingReturn {
        temperature_k: 270.0,
    };
    assert!(matches!(
        document.evaluate().properties().utility(id),
        Some(Err(_))
    ));
}

#[test]
fn saturated_and_wet_steam_at_the_if97_pressure_limit() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/utility-if97-v1.json"
    ))
    .unwrap();
    let tables = &fixture["published_steam_tables"];
    let row = &tables["table_2"][3];
    let pressure_pa = row[1].as_f64().unwrap() * 100_000.0;
    let latent_heat = (row[6].as_f64().unwrap() - row[5].as_f64().unwrap()) * 1000.0;
    let quality = tables["wet_steam_qualification_quality"].as_f64().unwrap();
    for service in [
        UtilityService::SteamLp,
        UtilityService::SteamMp,
        UtilityService::SteamHp,
    ] {
        let mut document = Document::example();
        let flow = document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Utility heat")
            .unwrap();
        let id = flow.id;
        flow.spec = FlowSpec::Energy {
            energy: Some(EnergySpec::FromUtility),
        };
        let mut entry = UtilityEntry::new(service);
        entry.spec.return_state = UtilityState::SaturatedCondensate { pressure_pa };
        entry.mass_rate_kg_s = Some(2.0);
        for (supply, expected) in [
            (
                UtilityState::SaturatedSteam { pressure_pa },
                Some(2.0 * latent_heat),
            ),
            (
                UtilityState::WetSteam {
                    pressure_pa,
                    quality_mass_fraction: quality,
                },
                Some(2.0 * quality * latent_heat),
            ),
            (
                UtilityState::WetSteam {
                    pressure_pa,
                    quality_mass_fraction: 0.0,
                },
                None,
            ),
            (
                UtilityState::SaturatedSteam {
                    pressure_pa: pressure_pa + 1.0,
                },
                None,
            ),
        ] {
            entry.spec.supply = supply;
            document
                .flows
                .iter_mut()
                .find(|flow| flow.id == id)
                .unwrap()
                .utility = Some(entry.clone());
            let evaluation = document.evaluate();
            let rate = evaluation.rate(Quantity::Energy, id);
            if let Some(expected) = expected {
                let tolerance = 4.0
                    * fixture["tolerances"]["table_enthalpy_j_kg"]
                        .as_f64()
                        .unwrap();
                assert!((rate.value().unwrap() - expected).abs() <= tolerance);
            } else {
                assert!(matches!(rate, Rate::Invalid(_)));
            }
        }
    }
}

fn cooling_document(spec: UtilitySpec) -> (Document, block_balance::Id) {
    let mut document = Document::example();
    let flow = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Heat loss")
        .unwrap();
    flow.energy_kind = EnergyKind::Cooling;
    flow.spec = FlowSpec::Energy {
        energy: Some(EnergySpec::FromUtility),
    };
    flow.utility = Some(UtilityEntry {
        spec,
        mass_rate_kg_s: Some(2.0),
    });
    let id = flow.id;
    (document, id)
}

fn check_cooling_duty(spec: UtilitySpec, per_kg: f64, tolerance: f64) {
    let (document, id) = cooling_document(spec);
    let evaluated = document.evaluate();
    let flow = document.flows.iter().find(|flow| flow.id == id).unwrap();
    let rate = evaluated.rate(Quantity::Energy, id).value().unwrap();
    assert!((rate - 2.0 * per_kg).abs() <= 2.0 * tolerance);
    assert!(
        (evaluated
            .infer_utility_rate(&document, flow)
            .unwrap()
            .unwrap()
            .utility
            .value()
            - 2.0)
            .abs()
            < 1e-12
    );
}

#[test]
fn dry_air_duty_at_the_temperature_and_pressure_bounds() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/utility-dry-air-v1.json"
    ))
    .unwrap();
    let rows = fixture["points"].as_array().unwrap();
    let supply = &rows[7];
    let returned = &rows[10];
    let h = |row: &serde_json::Value| row[3].as_f64().unwrap();
    let molar_mass = 0.028_958_6;
    let mut spec = UtilitySpec {
        service: UtilityService::DryAir,
        supply: temperature_pressure(250.0, 1_000_000.0),
        return_state: temperature_pressure(500.0, 1_000_000.0),
        glycol_mass_fraction: None,
    };
    let tolerance = 2.0 * fixture["tolerances"]["h_J_per_mol"][0].as_f64().unwrap() / molar_mass;
    check_cooling_duty(spec, (h(returned) - h(supply)) / molar_mass, tolerance);

    spec.return_state = spec.supply;
    let (document, id) = cooling_document(spec);
    let evaluated = document.evaluate();
    let flow = document.flows.iter().find(|flow| flow.id == id).unwrap();
    assert_eq!(evaluated.rate(Quantity::Energy, id), Rate::Value(0.0));
    assert!(
        evaluated
            .infer_utility_rate(&document, flow)
            .unwrap()
            .is_err()
    );
    spec.return_state = temperature_pressure(500.01, 1_000_000.0);
    let (document, id) = cooling_document(spec);
    assert!(matches!(
        document.evaluate().rate(Quantity::Energy, id),
        Rate::Invalid(_)
    ));
}

#[test]
fn glycol_duties_and_concentration_limits() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../validation/fixtures/aqueous-glycol-reproduction-v1.json"
    ))
    .unwrap();
    for (service, name, maximum) in [
        (UtilityService::EthyleneGlycol, "ethylene_glycol", 0.40),
        (UtilityService::PropyleneGlycol, "propylene_glycol", 0.55),
    ] {
        let h = |temperature| {
            fixture["states"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| {
                    row["glycol"] == name
                        && row["glycol_mass_fraction"].as_f64() == Some(maximum)
                        && row["temperature_k"].as_f64() == Some(temperature)
                        && row["pressure_pa"].as_f64() == Some(500_000.0)
                })
                .unwrap()["enthalpy_j_per_kg"]
                .as_f64()
                .unwrap()
        };
        let mut spec = UtilitySpec {
            service,
            supply: temperature_pressure(298.15, 500_000.0),
            return_state: temperature_pressure(353.15, 500_000.0),
            glycol_mass_fraction: Some(maximum),
        };
        check_cooling_duty(spec, h(353.15) - h(298.15), 2e-6);
        spec.glycol_mass_fraction = Some(maximum + 0.001);
        let (document, id) = cooling_document(spec);
        assert!(matches!(
            document.evaluate().rate(Quantity::Energy, id),
            Rate::Invalid(_)
        ));
    }
}
