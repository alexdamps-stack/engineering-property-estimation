use block_balance::{Document, EnergySpec, FlowSpec, Id, MassSpec, Quantity, Rate, Role, Status};

fn block(document: &mut Document, role: Role, name: &str) -> Id {
    document.add_block(role, name.into(), [0.0; 2]).unwrap()
}

fn material(mass: MassSpec, energy: EnergySpec) -> FlowSpec {
    FlowSpec::Material {
        mass: Some(mass),
        energy: Some(energy),
    }
}

fn duty(energy: EnergySpec) -> FlowSpec {
    FlowSpec::Energy {
        energy: Some(energy),
    }
}

#[test]
fn calculated_outlets_require_an_inlet_for_the_quantity() {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Test reference".into();
    let process = block(&mut document, Role::Process, "Process");
    let sink = block(&mut document, Role::Sink, "Sink");
    let outlet = document
        .add_flow(
            process,
            sink,
            "Material outlet".into(),
            material(MassSpec::Remainder, EnergySpec::Fixed(0.0)),
        )
        .unwrap();
    let loss = document
        .add_flow(process, sink, "Loss".into(), duty(EnergySpec::Remainder))
        .unwrap();
    let evaluation = document.evaluate();
    assert_eq!(
        evaluation.rate(Quantity::Mass, outlet),
        Rate::Invalid("Connect a material inlet to calculate this outlet")
    );
    assert_eq!(
        evaluation.rate(Quantity::Energy, loss),
        Rate::Invalid("Connect an inlet to calculate this energy outlet")
    );

    let utility = block(&mut document, Role::Source, "Utility");
    document
        .add_flow(
            utility,
            process,
            "Heat".into(),
            duty(EnergySpec::Fixed(125.0)),
        )
        .unwrap();
    let evaluation = document.evaluate();
    assert_eq!(evaluation.status(Quantity::Mass), Status::Incomplete);
    assert_eq!(evaluation.rate(Quantity::Energy, loss), Rate::Value(125.0));
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);

    let feed = block(&mut document, Role::Source, "Feed");
    let feed = document
        .add_flow(
            feed,
            process,
            "Feed".into(),
            material(MassSpec::Fixed(0.0), EnergySpec::Fixed(0.0)),
        )
        .unwrap();
    let evaluation = document.evaluate();
    assert_eq!(evaluation.rate(Quantity::Mass, outlet), Rate::Value(0.0));
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);

    document
        .flows
        .iter_mut()
        .find(|flow| flow.id == feed)
        .unwrap()
        .spec = material(MassSpec::Fixed(0.0), EnergySpec::FollowMassSplit);
    assert_eq!(
        document.evaluate().rate(Quantity::Energy, feed),
        Rate::Invalid("A calculated outlet must start at a process block"),
    );
}

#[test]
fn total_energy_share_and_mass_split_use_different_inlet_bases() {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Test reference".into();
    let source = block(&mut document, Role::Source, "Feed and utility");
    let process = block(&mut document, Role::Process, "Heated split");
    let sink = block(&mut document, Role::Sink, "Products");
    document
        .add_flow(
            source,
            process,
            "Feed A".into(),
            material(
                MassSpec::Fixed(2.0),
                EnergySpec::SpecificEnthalpy(100_000.0),
            ),
        )
        .unwrap();
    document
        .add_flow(
            source,
            process,
            "Feed B".into(),
            material(MassSpec::Fixed(1.0), EnergySpec::Fixed(400_000.0)),
        )
        .unwrap();
    document
        .add_flow(
            source,
            process,
            "Heat".into(),
            duty(EnergySpec::Fixed(90_000.0)),
        )
        .unwrap();
    let branch = document
        .add_flow(
            process,
            sink,
            "Branch".into(),
            material(MassSpec::Share(0.25), EnergySpec::FollowMassSplit),
        )
        .unwrap();
    let rest = document
        .add_flow(
            process,
            sink,
            "Remainder".into(),
            material(MassSpec::Remainder, EnergySpec::Remainder),
        )
        .unwrap();

    for (spec, branch_w) in [
        (EnergySpec::FollowMassSplit, 150_000.0),
        (EnergySpec::InletShare(0.25), 172_500.0),
    ] {
        document
            .flows
            .iter_mut()
            .find(|flow| flow.id == branch)
            .unwrap()
            .spec = material(MassSpec::Share(0.25), spec);
        let evaluation = document.evaluate();
        assert_eq!(evaluation.rate(Quantity::Mass, branch), Rate::Value(0.75));
        assert_eq!(evaluation.rate(Quantity::Mass, rest), Rate::Value(2.25));
        assert_eq!(
            evaluation.rate(Quantity::Energy, branch),
            Rate::Value(branch_w)
        );
        assert_eq!(
            evaluation.rate(Quantity::Energy, rest),
            Rate::Value(690_000.0 - branch_w)
        );
        assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
        assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
    }

    document.flows[0].spec = FlowSpec::Material {
        mass: None,
        energy: None,
    };
    document
        .flows
        .iter_mut()
        .find(|flow| flow.id == branch)
        .unwrap()
        .spec = material(MassSpec::Share(0.0), EnergySpec::InletShare(0.0));
    let evaluation = document.evaluate();
    for quantity in [Quantity::Mass, Quantity::Energy] {
        assert_eq!(evaluation.rate(quantity, branch), Rate::Value(0.0));
        assert_eq!(evaluation.rate(quantity, rest), Rate::Unresolved);
        assert_eq!(evaluation.status(quantity), Status::Incomplete);
    }
}

#[test]
fn follow_mass_split_accepts_a_full_outlet_at_roundoff() {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Test reference".into();
    let source = block(&mut document, Role::Source, "Feed");
    let process = block(&mut document, Role::Process, "Mixer");
    let sink = block(&mut document, Role::Sink, "Product");
    for (name, mass) in [("A", 0.1), ("B", 0.7)] {
        document
            .add_flow(
                source,
                process,
                name.into(),
                material(MassSpec::Fixed(mass), EnergySpec::Fixed(5_000.0)),
            )
            .unwrap();
    }
    let outlet = document
        .add_flow(
            process,
            sink,
            "Product".into(),
            material(MassSpec::Fixed(0.8), EnergySpec::FollowMassSplit),
        )
        .unwrap();
    let evaluation = document.evaluate();
    assert_eq!(
        evaluation.rate(Quantity::Energy, outlet),
        Rate::Value(10_000.0)
    );
    assert_eq!(evaluation.status(Quantity::Mass), Status::Closed);
    assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
}
