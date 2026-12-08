use block_balance::{Chart, Document, EnergyKind, Evaluation, ProcessExample, Quantity, Status};

fn display_rate(
    document: &Document,
    evaluation: &Evaluation,
    name: &str,
    quantity: Quantity,
) -> f64 {
    let flow = document
        .flows
        .iter()
        .find(|flow| flow.name == name)
        .unwrap();
    quantity.to_display(evaluation.rate(quantity, flow.id).value().unwrap())
}

fn check_rate(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
}

fn check_closed(document: &Document, evaluation: &Evaluation, mass_kg_h: f64, energy_kw: f64) {
    for (quantity, expected) in [(Quantity::Mass, mass_kg_h), (Quantity::Energy, energy_kw)] {
        assert_eq!(evaluation.status(quantity), Status::Closed);
        let boundary = evaluation.boundary(quantity);
        check_rate(quantity.to_display(boundary.inlet.unwrap()), expected);
        check_rate(quantity.to_display(boundary.outlet.unwrap()), expected);
        assert!(Chart::new(document, evaluation, quantity).svg().is_ok());
    }
}

#[test]
fn combined_cycle_closes_the_steam_loop_and_separates_electricity_from_cooling() {
    let document = ProcessExample::GasFiredCombinedCycle.document();
    let document = Document::from_json(&document.to_json().unwrap()).unwrap();
    let evaluation = document.evaluate();
    check_closed(&document, &evaluation, 367_200.0, 100_000.0);
    let rate = |name, quantity| display_rate(&document, &evaluation, name, quantity);
    check_rate(rate("High-pressure steam", Quantity::Mass), 66_000.0);
    check_rate(rate("Condensate return", Quantity::Mass), 66_000.0);
    check_rate(rate("Stack gas", Quantity::Mass), 367_200.0);
    check_rate(
        rate("High-pressure steam", Quantity::Energy) - rate("Condensate return", Quantity::Energy),
        50_000.0,
    );
    check_rate(rate("Net electricity", Quantity::Energy), 56_000.0);
    check_rate(rate("Condenser cooling", Quantity::Energy), 28_000.0);
    assert!(
        evaluation
            .energy_boundary_rates()
            .iter()
            .all(|row| row.kind != Some(EnergyKind::ShaftWork))
    );
}

#[test]
fn biomass_example_retains_digestate_and_offgas_on_the_balance() {
    let document = ProcessExample::BiomassToBiomethane.document();
    let document = Document::from_json(&document.to_json().unwrap()).unwrap();
    let evaluation = document.evaluate();
    check_closed(&document, &evaluation, 12_000.0, 10_700.0);
    let rate = |name, quantity| display_rate(&document, &evaluation, name, quantity);
    check_rate(rate("Raw biogas", Quantity::Mass), 1000.0);
    check_rate(rate("Wet digestate", Quantity::Mass), 11_000.0);
    check_rate(rate("Biomethane product", Quantity::Mass), 330.0);
    check_rate(rate("CO₂-rich offgas", Quantity::Mass), 670.0);
    check_rate(
        rate("Biomethane product", Quantity::Energy),
        314.0 * 50_000.0 / 3600.0,
    );
    check_rate(
        rate("CO₂-rich offgas", Quantity::Energy),
        6.0 * 50_000.0 / 3600.0,
    );
    check_rate(rate("Upgrading cooling", Quantity::Energy), 250.0);
}
