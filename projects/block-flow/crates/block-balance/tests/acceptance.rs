use block_balance::{
    Chart, Document, EnergyKind, EnergySpec, FlowSpec, MassSpec, Quantity, Rate, Role, Status,
};

fn check_rate(actual: Rate, quantity: Quantity, expected: f64) {
    let value = quantity.to_display(actual.value().expect("known rate"));
    assert!((value - expected).abs() < 1e-8, "{value} != {expected}");
}

#[test]
fn example_balances_exports_and_updates_from_one_document() {
    let mut document = Document::example();
    let product = document
        .flows
        .iter()
        .find(|flow| flow.name == "Product")
        .unwrap()
        .id;
    let feed = document
        .flows
        .iter()
        .find(|flow| flow.name == "Feed")
        .unwrap()
        .id;
    for (expected_mass, expected_energy) in [(950.0, 107.5), (1900.0, 202.5)] {
        let evaluation = document.evaluate();
        for (quantity, expected) in [
            (Quantity::Mass, expected_mass),
            (Quantity::Energy, expected_energy),
        ] {
            assert_eq!(evaluation.status(quantity), Status::Closed);
            assert!(evaluation.boundary(quantity).residual.unwrap().abs() < 1e-8);
            check_rate(evaluation.rate(quantity, product), quantity, expected);
            let chart = Chart::new(&document, &evaluation, quantity);
            assert!(
                chart
                    .svg()
                    .unwrap()
                    .contains(&quantity.format_rate(quantity.from_display(expected)))
            );
            if quantity == Quantity::Mass {
                let width = |id| {
                    chart
                        .ribbons
                        .iter()
                        .find(|ribbon| ribbon.id == id)
                        .unwrap()
                        .width
                };
                assert!((width(product) / width(feed) - 0.95).abs() < 1e-6);
            }
        }
        let csv = evaluation.csv(&document);
        assert!(csv.contains("\"Plant boundary\""));
        assert!(csv.contains("Demonstration reference"));
        let flow = document
            .flows
            .iter_mut()
            .find(|flow| flow.id == feed)
            .unwrap();
        let FlowSpec::Material { mass, .. } = &mut flow.spec else {
            unreachable!()
        };
        *mass = Some(MassSpec::Fixed(2000.0 / 3600.0));
    }
}

#[test]
fn documents_reopen_and_reject_invalid_data() {
    let document = Document::example();
    let text = document.to_json().unwrap();
    assert_eq!(Document::from_json(&text).unwrap(), document);
    let mut future: serde_json::Value = serde_json::from_str(&text).unwrap();
    future["format_version"] = u32::MAX.into();
    assert!(Document::from_json(&future.to_string()).is_err());
    let mut invalid = document;
    invalid.flows[0].to = u64::MAX;
    assert!(invalid.to_json().is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.balance.json");
    Document::default().save(&path).unwrap();
    assert!(invalid.save(&path).is_err());
    assert_eq!(Document::open(&path).unwrap(), Document::default());
}

#[test]
fn legacy_projects_keep_their_energy_rates_and_gain_default_display_units() {
    let example = Document::example();
    let expected = example.evaluate();
    let saved = example.to_json().unwrap();
    let dir = tempfile::tempdir().unwrap();
    for version in 1..=6 {
        let mut legacy: serde_json::Value = serde_json::from_str(&saved).unwrap();
        legacy["format_version"] = version.into();
        for flow in legacy["flows"].as_array_mut().unwrap() {
            let flow = flow.as_object_mut().unwrap();
            if version < 6 {
                flow.remove("confirmed_energy_reference");
            }
            if version < 5 {
                flow.remove("energy_kind");
            }
        }
        let path = dir.path().join(format!("legacy-v{version}.balance.json"));
        std::fs::write(&path, serde_json::to_string(&legacy).unwrap()).unwrap();
        let loaded = Document::open(&path).unwrap();
        assert!(loaded.stages().is_empty());
        let mut expected_document = example.clone();
        if version < 5 {
            for flow in &mut expected_document.flows {
                flow.energy_kind = EnergyKind::Unspecified;
            }
        }
        assert_eq!(loaded, expected_document);
        let evaluation = loaded.evaluate();
        assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
        for flow in &loaded.flows {
            assert_eq!(
                evaluation.rate(Quantity::Energy, flow.id),
                expected.rate(Quantity::Energy, flow.id)
            );
            assert!(flow.utility_material_pair.is_none());
            if flow.duty_kind().is_some() && version < 5 {
                assert_eq!(flow.energy_kind, EnergyKind::Unspecified);
            }
        }
        loaded.save(&path).unwrap();
        let migrated: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(migrated["format_version"], 8);
        assert_eq!(loaded.display_units.rate_symbol(Quantity::Mass), "kg/h");
        assert_eq!(loaded.display_units.rate_symbol(Quantity::Energy), "kW");
        assert_eq!(Document::open(&path).unwrap(), loaded);
    }
}

#[test]
fn version_seven_resaves_as_eight_with_its_display_units() {
    use engineering_units::{DisplayUnits, Quantity as Measure, UnitOverride};

    let mut example = Document::example();
    example.display_units.preset = DisplayUnits::Si;
    example
        .display_units
        .set_override(Measure::Duty, Some(UnitOverride::Megawatt));

    let mut legacy: serde_json::Value = serde_json::from_str(&example.to_json().unwrap()).unwrap();
    legacy["format_version"] = 7.into();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("version-seven.balance.json");
    std::fs::write(&path, legacy.to_string()).unwrap();
    let loaded = Document::open(&path).unwrap();
    assert_eq!(loaded, example);
    loaded.save(&path).unwrap();
    legacy["format_version"] = 8.into();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved, legacy);

    legacy["format_version"] = 7.into();
    legacy["stages"] = serde_json::json!([]);
    assert_eq!(
        Document::from_json(&legacy.to_string()).unwrap_err(),
        "Stage groups require format 8."
    );
}

#[test]
fn pending_manual_energy_confirmation_survives_reopen() {
    let mut document = Document::example();
    document.energy_reference = "New material energy basis".into();
    let document = Document::from_json(&document.to_json().unwrap()).unwrap();
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Energy), Status::Incomplete);
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    assert_eq!(
        evaluation.rate(Quantity::Energy, document.flows[1].id),
        Rate::Value(15_000.0)
    );
    assert!(
        Chart::new(&document, &evaluation, Quantity::Energy)
            .svg()
            .is_err()
    );
    let mut document = document;
    for flow in &mut document.flows {
        if flow.spec.has_manual_material_energy() {
            assert!(matches!(
                evaluation.rate(Quantity::Energy, flow.id),
                Rate::Invalid(_)
            ));
            flow.confirm_material_energy(&document.energy_reference);
        }
    }
    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(reopened.evaluate().status(Quantity::Energy), Status::Closed);
}

#[test]
fn unresolved_energy_preserves_mass_and_zero_flow_is_explicit() {
    let mut document = Document::example();
    document.energy_reference.clear();
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    assert_eq!(evaluation.status(Quantity::Energy), Status::Incomplete);
    assert!(
        Chart::new(&document, &evaluation, Quantity::Mass)
            .svg()
            .is_ok()
    );
    assert!(
        Chart::new(&document, &evaluation, Quantity::Energy)
            .svg()
            .is_err()
    );
    let feed = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Feed")
        .unwrap();
    feed.spec = FlowSpec::Material {
        mass: Some(MassSpec::Fixed(0.0)),
        energy: None,
    };
    let feed = feed.id;
    let draft = document.evaluate();
    assert_eq!(draft.rate(Quantity::Mass, feed), Rate::Value(0.0));
    assert_eq!(draft.rate(Quantity::Energy, feed), Rate::Value(0.0));
}

#[test]
fn conflicting_remainders_and_cycles_report_missing_inputs() {
    let mut document = Document::example();
    let waste = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Waste")
        .unwrap();
    waste.spec = FlowSpec::Material {
        mass: Some(MassSpec::Remainder),
        energy: None,
    };
    assert!(matches!(
        document
            .evaluate()
            .rate(Quantity::Mass, document.flows[4].id),
        Rate::Invalid(_)
    ));

    let mut document = Document::default();
    let a = document
        .add_block(Role::Process, "A".into(), [0.0; 2])
        .unwrap();
    let b = document
        .add_block(Role::Process, "B".into(), [0.0; 2])
        .unwrap();
    let forward = document
        .add_flow(
            a,
            b,
            "forward".into(),
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: None,
            },
        )
        .unwrap();
    let back = document
        .add_flow(
            b,
            a,
            "return".into(),
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: None,
            },
        )
        .unwrap();
    assert_eq!(
        document.evaluate().rate(Quantity::Mass, forward),
        Rate::Unresolved
    );
    document
        .flows
        .iter_mut()
        .find(|flow| flow.id == back)
        .unwrap()
        .spec = FlowSpec::Material {
        mass: Some(MassSpec::Fixed(1.0)),
        energy: None,
    };
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    let chart = Chart::new(&document, &evaluation, Quantity::Mass);
    assert!(
        chart
            .ribbons
            .iter()
            .any(|ribbon| ribbon.points[0][0] > ribbon.points.last().unwrap()[0])
    );
}

#[test]
fn negative_material_enthalpy_reverses_only_the_energy_ribbon() {
    let mut document = Document::example();
    let feed = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Feed")
        .unwrap();
    let FlowSpec::Material { energy, .. } = &mut feed.spec else {
        unreachable!()
    };
    *energy = Some(EnergySpec::SpecificEnthalpy(-360_000.0));
    let (id, physical_source, physical_target) = (feed.id, feed.from, feed.to);
    let evaluation = document.evaluate();
    for (quantity, from, to) in [
        (Quantity::Mass, physical_source, physical_target),
        (Quantity::Energy, physical_target, physical_source),
    ] {
        let chart = Chart::new(&document, &evaluation, quantity);
        let source = chart.blocks.iter().find(|block| block.id == from).unwrap();
        let ribbon = chart.ribbons.iter().find(|ribbon| ribbon.id == id).unwrap();
        assert_eq!((ribbon.from, ribbon.to), (from, to));
        assert_eq!(ribbon.points[0][0], source.x + source.width);
    }
}

#[test]
fn display_distinguishes_tiny_rates_and_csv_round_trips() {
    let mut document = Document::example();
    let feed = &mut document.flows[0];
    let id = feed.id;
    let tiny = 1.234_567_89e-7;
    let quantity = Quantity::Mass;
    feed.spec = FlowSpec::Material {
        mass: Some(MassSpec::Fixed(quantity.from_display(tiny))),
        energy: None,
    };
    let evaluation = document.evaluate();
    let actual = evaluation.rate(quantity, id).value().unwrap();
    assert_eq!(quantity.format_value(0.0), "0");
    assert_eq!(
        quantity.format_value(actual).parse::<f64>().unwrap(),
        quantity.to_display(actual)
    );
    let csv = evaluation.csv(&document);
    let row = csv
        .lines()
        .find(|line| line.starts_with(&format!("flow,{id},")))
        .unwrap();
    assert_eq!(
        row.split(',').nth(7).unwrap().parse::<f64>().unwrap(),
        quantity.to_display(actual)
    );
    assert_ne!(Quantity::Energy.format_value(f64::from_bits(1)), "0");
}

#[test]
fn energy_residual_readout_distinguishes_both_sides_of_closure_tolerance() {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Test material reference".into();
    let source = document
        .add_block(Role::Source, "Feed".into(), [0.0; 2])
        .unwrap();
    let process = document
        .add_block(Role::Process, "Process".into(), [0.0; 2])
        .unwrap();
    let sink = document
        .add_block(Role::Sink, "Product".into(), [0.0; 2])
        .unwrap();
    let material = |watts| FlowSpec::Material {
        mass: Some(MassSpec::Fixed(1.0)),
        energy: Some(EnergySpec::Fixed(watts)),
    };
    document
        .add_flow(source, process, "Feed".into(), material(115_000.0))
        .unwrap();
    document
        .add_flow(
            process,
            sink,
            "Product".into(),
            material(115_000.0 - 0.114_99),
        )
        .unwrap();
    let quantity = Quantity::Energy;
    // The plant boundary closes at 1 ppm of its 115 kW inlet.
    let closed = document.evaluate();
    document.flows[1].spec = material(115_000.0 - 0.115_01);
    let open = document.evaluate();
    for (evaluation, expected) in [(closed, Status::Closed), (open, Status::Unbalanced)] {
        let boundary = evaluation.boundary(quantity);
        assert_eq!(boundary.status, expected);
        let shown_rate = quantity.format_residual(boundary.residual.unwrap());
        let shown: f64 = shown_rate
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(shown <= 0.000_115, expected == Status::Closed);
    }
    assert_eq!(quantity.format_residual(1.150_01), "0.00115001 kW");
}
#[test]
fn sankey_export_reasons_distinguish_disabled_zero_missing_invalid_and_pending_rates() {
    let mut document = Document::example();
    let reason = |document: &Document| {
        let evaluation = document.evaluate_with_properties(None);
        let chart = Chart::new(document, &evaluation, Quantity::Energy);
        let reason = chart.export_blocker().unwrap();
        assert_eq!(chart.svg().unwrap_err(), reason);
        reason
    };
    document.energy_enabled = false;
    assert!(reason(&document).contains("Track energy"));
    document.energy_enabled = true;
    for flow in &mut document.flows {
        flow.spec = match flow.spec.medium() {
            block_balance::FlowMedium::Material => FlowSpec::Material {
                mass: Some(MassSpec::Fixed(1.0)),
                energy: Some(EnergySpec::Fixed(0.0)),
            },
            block_balance::FlowMedium::Energy => FlowSpec::Energy {
                energy: Some(EnergySpec::Fixed(0.0)),
            },
        };
        flow.confirm_material_energy(&document.energy_reference);
    }
    assert!(reason(&document).contains("All rates are zero"));
    for (energy, expected) in [
        (None, "missing rates"),
        (Some(EnergySpec::FromState), "pending"),
        (Some(EnergySpec::FollowMassSplit), "invalid rates"),
    ] {
        document.flows[0].spec = FlowSpec::Material {
            mass: Some(MassSpec::Fixed(1.0)),
            energy,
        };
        assert!(reason(&document).contains(expected));
    }
}

#[test]
fn wide_parallel_returns_reserve_stroke_clearance_and_keep_full_block_records() {
    let mut document = Document::default();
    let mut ids = Vec::new();
    for (role, name) in [
        (Role::Source, "Long feed name for a dense chart"),
        (Role::Process, "Long first process stage name"),
        (Role::Process, "Long second process stage name"),
        (Role::Sink, "Long product name for a dense chart"),
    ] {
        ids.push(document.add_block(role, name.into(), [0.0; 2]).unwrap());
    }
    let [feed, first, second, product] = ids[..] else {
        panic!("Expected four blocks")
    };
    for (from, to, name, rate) in [
        (feed, first, "Feed", 10.0),
        (first, second, "Forward", 30.0),
        (second, first, "Return one", 10.0),
        (second, first, "Return two", 10.0),
        (second, product, "Product", 10.0),
    ] {
        document
            .add_flow(
                from,
                to,
                name.into(),
                FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(rate)),
                    energy: None,
                },
            )
            .unwrap();
    }
    let chart = Chart::new(&document, &document.evaluate(), Quantity::Mass);
    let returns: Vec<_> = chart
        .ribbons
        .iter()
        .filter(|ribbon| ribbon.is_return)
        .collect();
    assert_eq!(returns.len(), 2);
    let [a, b] = [returns[0], returns[1]];
    let clearance = b.points[2][1] - a.points[2][1] - (a.width + b.width) * 0.5;
    assert!(clearance >= 9.0, "Return clearance {clearance}");
    let svg = chart.svg().unwrap();
    for block in &chart.blocks {
        assert!(block.label.is_some(), "Missing label for {}", block.name);
        assert!(svg.contains(&format!("{} (#{}) · In", block.name, block.id)));
    }
}

#[test]
fn project_overrides_round_trip_and_exports_use_units_and_csv_decimal_choice() {
    use engineering_units::{DecimalPreference, DisplayUnits, Quantity as Measure, UnitOverride};

    let mut document = Document::example();
    let before = document.evaluate();
    document.display_units.preset = DisplayUnits::Si;
    document
        .display_units
        .set_override(Measure::MassFlow, Some(UnitOverride::TonnePerHour));
    document
        .display_units
        .set_override(Measure::Duty, Some(UnitOverride::Megawatt));
    let json = document.to_json().unwrap();
    let document = Document::from_json(&json).unwrap();
    assert_eq!(document.display_units.preset, DisplayUnits::Si);
    assert_eq!(document.display_units.rate_symbol(Quantity::Mass), "t/h");
    assert_eq!(document.display_units.rate_symbol(Quantity::Energy), "MW");

    let evaluation = document.evaluate();
    for flow in &document.flows {
        for quantity in [Quantity::Mass, Quantity::Energy] {
            assert_eq!(
                evaluation.rate(quantity, flow.id),
                before.rate(quantity, flow.id)
            );
        }
    }

    let decimal = DecimalPreference::Comma.resolve();
    let svg = Chart::new(&document, &evaluation, Quantity::Energy)
        .with_decimal(decimal)
        .svg()
        .unwrap();
    assert!(svg.contains("0,1075 MW"));
    assert!(
        evaluation
            .csv_with_decimal(&document, decimal)
            .contains(";Energy;MW;0,1075;")
    );
    assert!(evaluation.csv(&document).contains(",Energy,MW,0.1075,"));

    let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
    old["format_version"] = 6.into();
    assert!(Document::from_json(&old.to_string()).is_err());
    let mut incompatible: serde_json::Value = serde_json::from_str(&json).unwrap();
    incompatible["display_units"]["overrides"]["duty"] = "tonne_per_hour".into();
    assert!(Document::from_json(&incompatible.to_string()).is_err());
}
