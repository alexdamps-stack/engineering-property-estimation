use block_balance::{
    BlockTemplate, BuiltinTemplate, Chart, Direction, Document, Endpoint, EnergyKind, EnergySpec,
    FlowMedium, FlowSpec, MassSpec, Quantity, Rate, Role, Status, TemplatePort,
};

#[test]
fn all_built_in_examples_close_both_balances_and_support_sankey_export() {
    let cases = [
        (BuiltinTemplate::Mixer, "Product", 1000.0, 100.0),
        (BuiltinTemplate::Splitter, "Branch A", 500.0, 50.0),
        (BuiltinTemplate::Heater, "Product", 1000.0, 115.0),
        (BuiltinTemplate::Cooler, "Product", 1000.0, 85.0),
        (BuiltinTemplate::Pump, "Product", 1000.0, 102.5),
        (BuiltinTemplate::BulkSeparator, "Product", 900.0, 90.0),
    ];
    assert_eq!(cases.len(), BuiltinTemplate::ALL.len());
    for (preset, outlet, mass, energy) in cases {
        let document = preset.example();
        let saved = document.to_json().unwrap();
        let document = Document::from_json(&saved).unwrap();
        let flow = document
            .flows
            .iter()
            .find(|flow| flow.name == outlet && flow.from_port.is_some())
            .unwrap();
        let evaluation = document.evaluate();
        for (quantity, expected) in [(Quantity::Mass, mass), (Quantity::Energy, energy)] {
            assert_eq!(
                evaluation.status(quantity),
                Status::Closed,
                "{preset:?} {quantity:?}"
            );
            let actual = evaluation.rate(quantity, flow.id).value().unwrap();
            assert!((quantity.to_display(actual) - expected).abs() < 1e-8);
            assert!(Chart::new(&document, &evaluation, quantity).svg().is_ok());
        }
    }
}

#[test]
fn splitter_energy_follows_an_edited_mass_split() {
    let mut document = BuiltinTemplate::Splitter.example();
    let branch = document
        .flows
        .iter_mut()
        .find(|flow| flow.name == "Branch A")
        .unwrap();
    let FlowSpec::Material { mass, .. } = &mut branch.spec else {
        unreachable!()
    };
    *mass = Some(MassSpec::Share(0.3));
    let id = branch.id;
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    let actual = evaluation.rate(Quantity::Energy, id).value().unwrap();
    assert!((actual - 30_000.0).abs() < 1e-8);
}

#[test]
fn a_missing_utility_port_blocks_only_energy_and_prevents_a_false_remainder() {
    let mut document = BuiltinTemplate::Heater.example();
    let roles = |block| {
        document
            .blocks
            .iter()
            .find(|node| node.id == block)
            .unwrap()
            .role
    };
    let heater = document
        .blocks
        .iter()
        .find(|block| roles(block.id) == Role::Process)
        .unwrap()
        .id;
    let utility = document
        .flows
        .iter()
        .find(|flow| flow.name == "Heat input")
        .unwrap()
        .id;
    let outlet = document
        .flows
        .iter()
        .find(|flow| flow.name == "Product")
        .unwrap()
        .id;
    document.remove(utility);
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    assert_eq!(evaluation.status(Quantity::Energy), Status::Incomplete);
    assert_eq!(
        evaluation.missing_ports(Quantity::Energy, heater),
        &[(Direction::Inlet, "Heat input".into())]
    );
    assert_eq!(
        evaluation.rate(Quantity::Energy, outlet),
        Rate::Invalid("Connect the required inlets")
    );
    assert!(
        evaluation
            .csv(&document)
            .contains("Heat input is unconnected")
    );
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
}

#[test]
fn named_ports_enforce_direction_medium_and_single_connection() {
    let mut document = Document::default();
    let heater = document
        .place_template(BuiltinTemplate::Heater.template(), [150.0, 0.0])
        .unwrap();
    let source = document
        .add_block(Role::Source, "Source".into(), [0.0; 2])
        .unwrap();
    let sink = document
        .add_block(Role::Sink, "Sink".into(), [300.0, 0.0])
        .unwrap();
    let source = Endpoint::block(source);
    let sink = Endpoint::block(sink);
    let port = |index| Endpoint {
        block: heater,
        port: Some(index),
    };
    assert!(
        document
            .connect_ports(source, port(1), FlowMedium::Material)
            .is_err()
    );
    assert!(
        document
            .connect_ports(port(0), sink, FlowMedium::Material)
            .is_err()
    );
    assert!(
        document
            .connect_ports(source, Endpoint::block(heater), FlowMedium::Material)
            .is_err()
    );
    assert!(document.flows.is_empty());
    let link = document
        .connect_ports(source, port(0), FlowMedium::Material)
        .unwrap();
    assert!(
        document
            .connect_ports(source, port(0), FlowMedium::Material)
            .is_err()
    );
    document.remove(link);
    assert!(
        document
            .connect_ports(source, port(0), FlowMedium::Material)
            .is_ok()
    );
    let product = document
        .connect_ports(port(2), sink, FlowMedium::Material)
        .unwrap();
    let flow = document
        .flows
        .iter()
        .find(|flow| flow.id == product)
        .unwrap();
    assert_eq!(
        flow.spec,
        FlowSpec::Material {
            mass: Some(MassSpec::Remainder),
            energy: Some(EnergySpec::Remainder),
        }
    );
    document.flows[0].to_port = Some(8);
    assert!(document.to_json().is_err());
}

#[test]
fn custom_templates_round_trip_and_place_independent_instances() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("custom.block-template.json");
    let mut template = BlockTemplate::blank();
    template.name = "Cooling stage".into();
    template.ports[0].name = "Warm inlet".into();
    let mut bypass = TemplatePort::new("Optional bypass", Direction::Outlet, FlowMedium::Material);
    bypass.required = false;
    template.ports.push(bypass);
    template.save(&file).unwrap();
    let mut loaded = BlockTemplate::open(&file).unwrap();
    assert_eq!(loaded, template);
    let mut document = Document::default();
    let first = document
        .place_template(loaded.clone(), [150.0, 0.0])
        .unwrap();
    loaded.ports[0].name = "Second feed".into();
    let second = document.place_template(loaded, [350.0, 0.0]).unwrap();
    let evaluation = document.evaluate();
    assert!(
        evaluation
            .missing_ports(Quantity::Mass, first)
            .iter()
            .any(|(_, name)| name == "Warm inlet")
    );
    assert!(
        !evaluation
            .missing_ports(Quantity::Mass, first)
            .iter()
            .any(|(_, name)| name == "Optional bypass")
    );
    assert!(
        evaluation
            .missing_ports(Quantity::Mass, second)
            .iter()
            .any(|(_, name)| name == "Second feed")
    );
    template.ports[2].name = " product ".into();
    assert!(template.save(&file).is_err());
    assert_eq!(BlockTemplate::open(&file).unwrap().name, "Cooling stage");
}

#[test]
fn utility_default_applies_only_at_the_boundary() {
    let mut document = Document::default();
    let mut cooler = BuiltinTemplate::Cooler.template();
    cooler.ports[2].specification = FlowSpec::Energy {
        energy: Some(EnergySpec::FromUtility),
    };
    let cooler = document.place_template(cooler, [0.0; 2]).unwrap();
    let recovery = document
        .add_block(Role::Process, "Recovery".into(), [200.0, 0.0])
        .unwrap();
    let sink = document
        .add_block(Role::Sink, "Utility return".into(), [200.0, 100.0])
        .unwrap();
    let heat = Endpoint {
        block: cooler,
        port: Some(2),
    };
    for (target, expected) in [(recovery, None), (sink, Some(EnergySpec::FromUtility))] {
        let link = document
            .connect_ports(heat, Endpoint::block(target), FlowMedium::Energy)
            .unwrap();
        assert_eq!(document.flows[0].spec.energy(), expected);
        assert_eq!(document.flows[0].duty_kind(), Some(EnergyKind::Cooling));
        document.remove(link);
    }
}
