use std::ops::ControlFlow;

use flowsheet_core::{PortRef, PressureSpec, UnitKind, UnitSpec};
use flowsheet_project::{Currency, PackageChoice, PackageSelection, Project, solve_project};
use property_packages::KclBrinePackage;

#[test]
fn native_brine_tp_and_ph_streams_solve_and_rebuild_from_saved_project() {
    let variant = PackageChoice::KclBrine;
    let selection = PackageSelection::default_for(
        variant,
        PackageSelection::available_components_for(variant).unwrap(),
        "",
    );
    let mut project = Project::new(selection);
    let prepared = project.package.prepare().unwrap();
    let masses = prepared.package().component_molar_masses_kg_mol().unwrap();

    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    let valve = project.flowsheet.add_unit(UnitKind::Valve);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    let flows = [masses[0].recip(), 5.0];
    let total = flows.iter().sum::<f64>();
    let fractions = flows.map(|n| n / total);
    project.feeds.insert(feed, fractions.to_vec());
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(301.15),
            pressure_pa: Some(102_000.0),
            molar_flow_mol_s: Some(total),
        },
    );
    project.flowsheet.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(100_000.0)),
        },
    );
    let inlet = project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
        .unwrap();
    let outlet = project
        .flowsheet
        .connect(PortRef::new(valve, 1), PortRef::new(product, 0))
        .unwrap();

    let solve = |project: &Project| {
        let package = project.package.prepare().unwrap();
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let result = solve(&project);
    let inlet_result = &result.streams[&inlet];
    let outlet_result = &result.streams[&outlet];
    let state = outlet_result.state.as_ref().unwrap();
    assert_eq!(state.pressure_pa, 100_000.0);
    assert!((state.temperature_k - 301.15).abs() < 5e-10);
    assert!((outlet_result.mass_flow_kg_s - (1.0 + 5.0 * masses[1])).abs() < 1e-12);
    for (x, expected) in state.mole_fractions.iter().zip(flows) {
        assert!((x * outlet_result.molar_flow_mol_s - expected).abs() < 1e-10);
    }
    let energy_residual = outlet_result.molar_flow_mol_s * state.enthalpy_j_mol
        - inlet_result.molar_flow_mol_s * inlet_result.state.as_ref().unwrap().enthalpy_j_mol;
    assert!(energy_residual.abs() < 1e-6);
    assert!(
        outlet_result
            .warnings
            .iter()
            .any(|w| w.contains("KCL-BRINE-SUPERSATURATED"))
    );
    assert_eq!(
        result.provenance.caloric_reference.as_deref(),
        Some(KclBrinePackage::REFERENCE)
    );

    project.results = Some(result.clone());
    let saved = project.to_json().unwrap();
    assert!(saved.contains("\"variant\": \"KCl-Brine\""));
    let reopened = Project::from_json(&saved).unwrap();
    let stored = reopened.results.as_ref().unwrap();
    assert_eq!(stored.streams[&outlet], result.streams[&outlet]);
    assert_eq!(
        stored.stream_currency(&reopened.flowsheet, outlet, &reopened.fingerprints()),
        Currency::Current
    );
    assert_eq!(solve(&reopened).streams[&outlet], result.streams[&outlet]);
}

#[test]
fn brine_selection_requires_both_binary_components_and_rejects_cubic_inputs() {
    let variant = PackageChoice::KclBrine;
    for roster in [
        vec!["water"],
        vec!["water", "water"],
        vec!["potassium_chloride", "methanol"],
    ] {
        let selection = PackageSelection::default_for(
            variant,
            roster.into_iter().map(String::from).collect(),
            "",
        );
        assert!(
            selection
                .build()
                .unwrap_err()
                .to_string()
                .contains(KclBrinePackage::ROSTER_REQUIREMENT)
        );
    }
    let mut selection = PackageSelection::default_for(
        variant,
        PackageSelection::available_components_for(variant).unwrap(),
        "",
    );
    assert!(
        selection
            .model_change_refusal(PackageChoice::PengRobinson)
            .is_some()
    );
    selection.kij = vec![vec![0.0; 2]; 2];
    assert!(
        selection
            .build()
            .unwrap_err()
            .to_string()
            .contains("Clear the cubic matrix")
    );
}
