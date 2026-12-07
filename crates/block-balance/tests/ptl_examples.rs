use block_balance::{Chart, Document, EnergyKind, PtlExample, Quantity, Status};

#[test]
fn ptl_routes_close_on_the_same_basis_with_internal_recycle_and_heat_recovery() {
    for (route, recycle, recovered, jet) in [
        (PtlExample::FischerTropsch, 1200.0, 3000.0, 1090.0),
        (PtlExample::MethanolToJet, 800.0, 2000.0, 1080.0),
    ] {
        let document = route.document();
        let document = Document::from_json(&document.to_json().unwrap()).unwrap();
        let evaluation = document.evaluate();
        let rate = |name, quantity: Quantity| {
            let flow = document
                .flows
                .iter()
                .find(|flow| flow.name == name)
                .unwrap();
            quantity.to_display(evaluation.rate(quantity, flow.id).value().unwrap())
        };
        let close = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-8);

        for (quantity, expected) in [(Quantity::Mass, 26_850.0), (Quantity::Energy, 100_000.0)] {
            assert_eq!(
                evaluation.status(quantity),
                Status::Closed,
                "{}",
                route.label()
            );
            let boundary = evaluation.boundary(quantity);
            close(quantity.to_display(boundary.inlet.unwrap()), expected);
            close(quantity.to_display(boundary.outlet.unwrap()), expected);
            let chart = Chart::new(&document, &evaluation, quantity);
            let returned = chart
                .ribbons
                .iter()
                .find(|ribbon| ribbon.name == "Light-gas recycle")
                .unwrap();
            assert!(returned.is_return);
            assert!(returned.points.first().unwrap()[0] > returned.points.last().unwrap()[0]);
            assert!(chart.svg().unwrap().contains("Jet-range product"));
        }
        close(rate("Light-gas recycle", Quantity::Mass), recycle);
        close(
            rate("Heat recovery to capture", Quantity::Energy),
            recovered,
        );
        close(rate("Jet-range product", Quantity::Mass), jet);
        close(
            rate("Jet-range product", Quantity::Energy),
            jet * 43.0 / 3.6,
        );

        let energy_chart = Chart::new(&document, &evaluation, Quantity::Energy);
        assert_eq!(
            energy_chart.energy_kinds().into_iter().collect::<Vec<_>>(),
            vec![
                None,
                Some(EnergyKind::ElectricalPower),
                Some(EnergyKind::Heat),
                Some(EnergyKind::Cooling)
            ]
        );
        let svg = energy_chart.svg().unwrap();
        assert!(svg.contains("Cooling</text>"));
        assert!(svg.contains("Electrical power</title>"));
        let csv = evaluation.csv(&document);
        assert!(csv.lines().next().unwrap().contains(",energy_type,"));
        assert!(
            csv.lines()
                .any(|line| line.contains("\"Electrolysis power\"")
                    && line.contains(",\"Electrical power\",\"Standalone duty\","))
        );

        let boundary = evaluation.energy_boundary_rates();
        let electricity = boundary
            .iter()
            .find(|row| row.kind == Some(EnergyKind::ElectricalPower))
            .unwrap();
        assert_eq!(electricity.inlet, Some(100e6));
        assert_eq!(electricity.outlet, Some(0.0));
        let cooling = boundary
            .iter()
            .find(|row| row.kind == Some(EnergyKind::Cooling))
            .unwrap();
        assert_eq!(cooling.inlet, Some(0.0));
        let material = boundary.iter().find(|row| row.kind.is_none()).unwrap();
        close(
            Quantity::Energy.to_display(cooling.outlet.unwrap() + material.outlet.unwrap()),
            100_000.0,
        );
        assert_eq!(boundary.len(), 3); // Recovered heat stays inside the plant boundary.
    }
}
