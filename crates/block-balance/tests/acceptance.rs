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
                    .contains(&format!("{expected:.6} {}", quantity.unit()))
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
    assert!(
        Document::from_json(&text.replace("\"format_version\": 5", "\"format_version\": 6"))
            .is_err()
    );
    let mut unclassified = document.clone();
    for flow in &mut unclassified.flows {
        flow.energy_kind = EnergyKind::Unspecified;
    }
    let unclassified_json = unclassified.to_json().unwrap();
    for version in [1, 2, 3, 4] {
        let legacy = unclassified_json.replace(
            "\"format_version\": 5",
            &format!("\"format_version\": {version}"),
        );
        assert_eq!(Document::from_json(&legacy).unwrap(), unclassified);
    }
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
