use property_packages::utility_air::{
    DRY_AIR_COMPOSITION, DRY_AIR_MOLAR_MASS_KG_PER_MOL as MOLAR_MASS, DryAirPackage,
    DryAirProperties,
};
use serde_json::Value;
use thermo_types::{CalculationError, Pressure, Temperature, ValidityStatus};

fn properties(t: f64, p: f64) -> DryAirProperties {
    let state = DryAirPackage
        .tp(Temperature::new(t).unwrap(), Pressure::new(p).unwrap())
        .unwrap();
    assert_eq!(
        state.provenance.validity,
        ValidityStatus::WithinDeclaredDomain
    );
    assert_eq!(
        state.provenance.caloric_reference.identifier,
        "lemmon-standard-air-native-v1"
    );
    state.properties
}

#[test]
fn lemmon_table_a2_h_density_and_cp() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/utility-dry-air-v1.json"
    ))
    .unwrap();
    let tolerances = &fixture["tolerances"];
    for row in fixture["points"].as_array().unwrap() {
        let value = |i: usize| row[i].as_f64().unwrap();
        let (t, p) = (value(0), value(1));
        let state = properties(t, p);
        for (name, actual, expected) in [
            (
                "molar_density_mol_per_dm3",
                state.density_kg_per_m3 / MOLAR_MASS / 1000.0,
                value(2),
            ),
            (
                "h_J_per_mol",
                state.enthalpy_j_per_kg * MOLAR_MASS,
                value(3),
            ),
            ("cp_J_per_mol_K", state.cp_j_per_kg_k * MOLAR_MASS, value(4)),
        ] {
            let atol = tolerances[name][0].as_f64().unwrap();
            let rtol = tolerances[name][1].as_f64().unwrap();
            assert!(
                (actual - expected).abs() <= atol + rtol * expected.abs(),
                "{name} at {t} K and {p} Pa: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn sensible_air_balance_matches_integrated_cp() {
    let p = 101_325.0;
    let (t_in, t_out) = (300.0, 400.0);
    let mass_flow_kg_per_s = 2.0;
    let segments = 100;
    let dt = (t_out - t_in) / f64::from(segments);
    let inlet = properties(t_in, p);
    let outlet = properties(t_out, p);
    let q_w = mass_flow_kg_per_s * (outlet.enthalpy_j_per_kg - inlet.enthalpy_j_per_kg);
    let integrated_cp = (1..segments)
        .map(|i| {
            let weight = if i % 2 == 0 { 2.0 } else { 4.0 };
            weight * properties(t_in + f64::from(i) * dt, p).cp_j_per_kg_k
        })
        .sum::<f64>();
    let expected_w = mass_flow_kg_per_s * dt / 3.0
        * (inlet.cp_j_per_kg_k + outlet.cp_j_per_kg_k + integrated_cp);
    assert!((q_w - expected_w).abs() <= 2e-9 * q_w);
    // Independent enthalpy rise from the same two published isobar rows.
    let table_duty_w = mass_flow_kg_per_s * (11621.0 - 8696.5) / MOLAR_MASS;
    assert!((q_w - table_duty_w).abs() <= mass_flow_kg_per_s * 1.2 / MOLAR_MASS);
}

#[test]
fn fixed_composition_and_domain() {
    assert_eq!(
        DRY_AIR_COMPOSITION,
        [("nitrogen", 0.7812), ("oxygen", 0.2096), ("argon", 0.0092)]
    );
    for (t, p) in [
        (249.9, 101_325.0),
        (500.1, 101_325.0),
        (300.0, 101_324.0),
        (300.0, 1_000_001.0),
    ] {
        assert!(matches!(
            DryAirPackage.tp(Temperature::new(t).unwrap(), Pressure::new(p).unwrap()),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}
