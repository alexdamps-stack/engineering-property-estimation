use std::ops::ControlFlow;

use flowsheet_core::StreamId;
use flowsheet_project::{Currency, PackageChoice, Project, solve_project};
use property_packages::ReactiveMeaPackage;
use thermo_types::{MOLAR_GAS_CONSTANT, Phase};

#[test]
fn reactive_mea_solvent_valve_solves_and_reloads() {
    let mut project = Project::from_json(include_str!(
        "../../../examples/reactive-mea-valve.flowsheet.json"
    ))
    .unwrap();
    assert!(PackageChoice::ALL.contains(&PackageChoice::ReactiveMea));
    assert_eq!(project.package.variant, PackageChoice::ReactiveMea);
    let solve = |project: &Project| {
        let package = project.package.prepare().unwrap();
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let result = solve(&project);
    assert_eq!(
        result.provenance.caloric_reference.as_deref(),
        Some(ReactiveMeaPackage::REFERENCE),
    );
    let inlet = StreamId(1);
    let outlet = StreamId(2);
    let incoming = &result.streams[&inlet];
    let outgoing = &result.streams[&outlet];
    let state_in = incoming.state.as_ref().unwrap();
    let state_out = outgoing.state.as_ref().unwrap();
    assert_eq!(state_out.pressure_pa, 100_000.0);
    let liquid = &state_out.phases[0];
    let speciation = liquid.speciation.as_ref().unwrap();
    assert!(
        speciation
            .species
            .iter()
            .map(|species| species.id.as_str())
            .eq(ReactiveMeaPackage::LIQUID_SPECIES_IDS)
    );
    assert!((speciation.co2_loading_mol_per_mol_mea - 0.20).abs() < 1e-12);
    assert!(speciation.ph.is_none());
    let verification = speciation.verification.as_ref().unwrap();
    assert!(verification.max_mass_action_residual.unwrap() < 1e-9);
    assert!(verification.charge_residual.unwrap().abs() < 1e-12);
    let descriptor = PackageChoice::ReactiveMea
        .descriptor()
        .liquid_speciation
        .unwrap()();
    assert!(descriptor.ionic_strength(speciation).unwrap() > 0.0);
    let mut without_water = speciation.clone();
    without_water
        .species
        .retain(|species| species.id != "aqueous:water");
    assert!(
        descriptor
            .molality(&without_water, "aqueous:bicarbonate")
            .is_none()
    );
    assert!(descriptor.ionic_strength(&without_water).is_none());
    let mut without_ion = speciation.clone();
    without_ion
        .species
        .retain(|species| species.id != "aqueous:bicarbonate");
    assert!(descriptor.ionic_strength(&without_ion).is_none());
    let amount = |id| {
        speciation
            .species
            .iter()
            .find(|species| species.id == id)
            .unwrap()
            .mol_per_mol_apparent_liquid
    };
    let carbamate = amount("aqueous:mea-carbamate");
    let bicarbonate = amount("aqueous:bicarbonate");
    assert!(carbamate > 0.0 && bicarbonate > 0.0);
    assert!((amount("aqueous:monoethanolammonium") - carbamate - bicarbonate).abs() < 1e-12);
    assert!(
        (amount("aqueous:carbon-dioxide") + carbamate + bicarbonate - liquid.mole_fractions[0])
            .abs()
            < 1e-12
    );
    for (x, y) in state_out
        .mole_fractions
        .iter()
        .zip(&state_in.mole_fractions)
    {
        let out = x * outgoing.molar_flow_mol_s;
        let input = y * incoming.molar_flow_mol_s;
        assert!((out - input).abs() / incoming.molar_flow_mol_s < 1e-8);
    }
    let h_in = incoming.molar_flow_mol_s * state_in.enthalpy_j_mol;
    let h_out = outgoing.molar_flow_mol_s * state_out.enthalpy_j_mol;
    assert!((h_in - h_out).abs() / h_in.abs().max(1.0) < 2e-9);

    project.results = Some(result.clone());
    let saved = project.to_json().unwrap();
    assert!(saved.contains(r#""variant": "Reactive-MEA""#));
    let reloaded = Project::from_json(&saved).unwrap();
    assert_eq!(reloaded.package, project.package);
    let stored = reloaded.results.as_ref().unwrap();
    assert_eq!(
        stored.stream_currency(&reloaded.flowsheet, outlet, &reloaded.fingerprints()),
        Currency::Current,
    );
    assert_eq!(stored.streams[&outlet], result.streams[&outlet]);
    assert_eq!(solve(&reloaded).streams[&outlet], result.streams[&outlet]);

    // Results saved before verification was recorded still supply species.
    let mut legacy: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let legacy_speciation = legacy["results"]["streams"]["2"]["state"]["phases"][0]["speciation"]
        .as_object_mut()
        .unwrap();
    legacy_speciation.remove("verification");
    let legacy = Project::from_json(&legacy.to_string()).unwrap();
    let legacy_results = legacy.results.unwrap();
    let legacy_speciation = legacy_results.streams[&outlet]
        .state
        .as_ref()
        .unwrap()
        .phases[0]
        .speciation
        .as_ref()
        .unwrap();
    assert_eq!(legacy_speciation.species, speciation.species);
    assert!(legacy_speciation.verification.is_none());
}

#[test]
fn selected_package_replays_mongstad_absorber_operating_point() {
    let project = Project::from_json(include_str!(
        "../../../examples/reactive-mea-valve.flowsheet.json"
    ))
    .unwrap();
    let prepared = project.package.prepare().unwrap();
    let package = prepared.package();
    let ids = package.component_ids();
    let masses = package.component_molar_masses_kg_mol().unwrap();
    let index = |id| ids.iter().position(|name| *name == id).unwrap();
    let gas_flow = 59_430.0 * 101_300.0 / (MOLAR_GAS_CONSTANT * 288.15);
    let gas_carbon = 0.037 * (1.0 - 0.037) * gas_flow;
    let solvent_mass = 57_434.0;
    let amine = 0.30 * solvent_mass / masses[index("monoethanolamine")];
    let lean_carbon = 0.20 * amine;
    let water = (0.70 * solvent_mass - lean_carbon * masses[index("carbon-dioxide")])
        / masses[index("water")];
    let mut flows = [0.0; 5];
    flows[index("water")] = water + 0.037 * gas_flow;
    flows[index("monoethanolamine")] = amine;
    flows[index("carbon-dioxide")] = lean_carbon + gas_carbon;
    flows[index("nitrogen")] = 0.781_369 * gas_flow;
    flows[index("oxygen")] = 0.146 * gas_flow;
    let total = flows.iter().sum::<f64>();
    let state = package
        .tp(&flows.map(|amount| amount / total), 310.15, 102_300.0)
        .unwrap();
    let vapor = state
        .phases
        .iter()
        .find(|p| p.phase == Phase::Vapor)
        .unwrap();
    let capture = 1.0
        - total * vapor.phase_fraction * vapor.composition[index("carbon-dioxide")] / gas_carbon;
    println!("Mongstad C3-4 gas-side capture: {:.3}%", 100.0 * capture);
    assert!(
        (capture - 0.837).abs() <= 0.05,
        "gas-side capture {capture}"
    );
}
