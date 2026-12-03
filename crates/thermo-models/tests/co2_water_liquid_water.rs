use serde_json::Value;
use thermo_models::{Co2WaterLiquidWaterStandard, IDEAL_GAS_CALORIC_REFERENCE_ID};
use thermo_types::{CalculationError, Pressure, Temperature};

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

#[test]
fn liquid_water_matches_independent_gibbs_differences() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/reactive-co2-water-standards-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["schema"], "reactive-co2-water-standards-1");
    let tolerances = &fixture["tolerances"];
    for row in fixture["matched_liquid_water"].as_array().unwrap() {
        let t = Temperature::new(number(&row["t_k"])).unwrap();
        let p = Pressure::new(number(&row["p_pa"])).unwrap();
        let water = Co2WaterLiquidWaterStandard::at(t, p).unwrap();
        assert_eq!(
            water.caloric_reference.identifier,
            IDEAL_GAS_CALORIC_REFERENCE_ID
        );
        assert_eq!(water.data.identifier, "co2-water-if97");
        let check = |quantity: &str, actual: f64, tolerance: &str| {
            let expected = number(&row[quantity]);
            assert!(
                (actual - expected).abs() <= number(&tolerances[tolerance]),
                "{quantity} at {t:?}, {p:?}: {actual:.12e} != {expected:.12e}"
            );
        };
        check(
            "gibbs_j_mol",
            water.gibbs_j_mol,
            "water_matched_gibbs_enthalpy_j_mol",
        );
        check(
            "enthalpy_j_mol",
            water.enthalpy_j_mol,
            "water_matched_gibbs_enthalpy_j_mol",
        );
        check(
            "entropy_j_mol_k",
            water.entropy_j_mol_k,
            "water_matched_entropy_cp_j_mol_k",
        );
        check(
            "heat_capacity_j_mol_k",
            water.heat_capacity_j_mol_k,
            "water_matched_entropy_cp_j_mol_k",
        );
        check(
            "volume_m3_mol",
            water.volume_m3_mol,
            "water_matched_volume_m3_mol",
        );
        check(
            "fugacity_pa",
            water.fugacity_pa,
            "water_matched_fugacity_pa",
        );
    }
}

#[test]
fn liquid_water_standard_enforces_reactive_envelope() {
    for (t, p) in [
        (298.14, 100_000.0),
        (303.21, 100_000.0),
        (300.0, 99_999.0),
        (300.0, 600_001.0),
    ] {
        let t = Temperature::new(t).unwrap();
        let p = Pressure::new(p).unwrap();
        assert!(matches!(
            Co2WaterLiquidWaterStandard::at(t, p),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}
