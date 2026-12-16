use property_packages::{EosCgKnockoutPackage, FlowsheetPackage, RootSelection};
use serde_json::Value;
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT, Phase};

fn reference() -> Value {
    serde_json::from_str(include_str!(
        "../../../validation/eos-cg/knockout-reference-v1.json"
    ))
    .unwrap()
}

fn package(components: [&str; 2]) -> EosCgKnockoutPackage {
    EosCgKnockoutPackage::new(
        components.map(String::from).to_vec(),
        EosCgKnockoutPackage::TEMPERATURE_RANGE_K,
    )
    .unwrap()
}

#[test]
fn native_tie_lines_and_calorics_match_independent_potential() {
    let package = package(EosCgKnockoutPackage::COMPONENTS);
    let reference = reference();
    let near = |budget: &str, actual: f64, expected: &Value| {
        let expected = expected.as_f64().unwrap();
        let tolerance = reference["comparison_budgets"][budget].as_f64().unwrap();
        assert!(
            (actual - expected).abs() <= tolerance,
            "{budget}: {actual} vs {expected}"
        );
    };
    for row in reference["tie_lines"].as_array().unwrap() {
        let t = row["temperature_k"].as_f64().unwrap();
        let p = row["pressure_pa"].as_f64().unwrap();
        let z = [0.96, 0.04];
        let state = package.tp(&z, t, p).unwrap();
        let [vapor, liquid] = state.phases.as_slice() else {
            panic!("expected water knockout")
        };
        assert_eq!(vapor.phase, Phase::Vapor);
        assert_eq!(liquid.phase, Phase::Liquid);
        near("mole_fraction", vapor.composition[1], &row["vapor_water"]);
        near("mole_fraction", liquid.composition[0], &row["liquid_co2"]);
        near(
            "density_mol_m3",
            vapor.state.molar_volume.recip(),
            &row["vapor_density_mol_m3"],
        );
        near(
            "gas_enthalpy_j_mol",
            vapor.state.enthalpy,
            &row["vapor_enthalpy_j_mol"],
        );
        near(
            "liquid_enthalpy_j_mol",
            liquid.state.enthalpy,
            &row["liquid_enthalpy_j_mol"],
        );
        near(
            "liquid_entropy_j_mol_k",
            liquid.state.entropy,
            &row["liquid_entropy_j_mol_k"],
        );
        near(
            "liquid_cp_j_mol_k",
            liquid.state.cp,
            &row["liquid_cp_j_mol_k"],
        );
        for i in 0..2 {
            let ln_phi = vapor.state.ln_fugacity_coefficients[i];
            near("ln_phi", ln_phi, &row["vapor_ln_phi"][i]);
            let ln_fv = vapor.composition[i].ln() + ln_phi;
            let ln_fl = liquid.composition[i].ln() + liquid.state.ln_fugacity_coefficients[i];
            assert!((ln_fv - ln_fl).abs() < 1e-10);
        }
        assert!(liquid.state.molar_volume < vapor.state.molar_volume);
        assert!(state.convergence.max_component_balance_residual.unwrap() <= 1e-12);
        let recovered = package.ph(&z, p, state.enthalpy()).unwrap();
        assert!((recovered.temperature_k - t).abs() < 1e-6);
        assert!(recovered.convergence.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }
}

#[test]
fn phase_appearance_preserves_roster_order_and_pure_limits() {
    let package = package(["water", "carbon-dioxide"]);
    let t = 313.15;
    let p = 1_700_000.0;
    let wet = package.tp(&[0.015, 0.985], t, p).unwrap();
    let [vapor, liquid] = wet.phases.as_slice() else {
        panic!("expected two phases")
    };

    for (phase, sign) in [(vapor, 1.0), (liquid, -1.0)] {
        let boundary = phase.composition[0];
        assert_eq!(
            package.tp(&phase.composition, t, p).unwrap().phases.len(),
            1
        );
        let into_split = boundary + sign * 1e-8;
        assert_eq!(
            package
                .tp(&[into_split, 1.0 - into_split], t, p)
                .unwrap()
                .phases
                .len(),
            2
        );
        let outside_split = boundary - sign * 1e-8;
        let one = package
            .tp(&[outside_split, 1.0 - outside_split], t, p)
            .unwrap();
        assert_eq!(one.phases.len(), 1);
        assert_eq!(one.phases[0].phase, phase.phase);
    }
    for (phase, z) in [(Phase::Vapor, [0.0, 1.0]), (Phase::Liquid, [1.0, 0.0])] {
        let pure = package.tp(&z, t, p).unwrap();
        assert_eq!(pure.phases[0].phase, phase);
        let recovered = package.ph(&z, p, pure.enthalpy()).unwrap();
        assert!((recovered.temperature_k - t).abs() < 1e-6);
    }
    assert!(matches!(
        package.tp(&[0.015, 0.985], t, 2.1e6),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert!(package.tp(&[0.015, 0.985], 303.15, p).is_err());
    assert!(package.tp(&[0.015, 0.995], t, p).is_err());
    assert!(package.ph(&[0.015, 0.985], p, 1e6).is_err());
    assert!(
        package
            .homogeneous(&[0.05, 0.95], t, p, RootSelection::LargestVolume)
            .is_err()
    );
    assert!(matches!(
        package.ps(&[0.015, 0.985], p, wet.entropy()),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.transport(vapor),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    assert!(
        package
            .homogeneous(&[0.015, 0.985], t, p, RootSelection::MinimumGibbs)
            .is_err()
    );
    let gas = package
        .homogeneous(
            &[0.028693, 0.971307],
            430.0,
            1.75e6,
            RootSelection::LargestVolume,
        )
        .unwrap();
    assert!(
        (gas.compressibility - 1.75e6 * gas.molar_volume / (MOLAR_GAS_CONSTANT * 430.0)).abs()
            < 1e-12
    );
}

#[test]
fn report_dew_and_dissolved_co2_against_measurements() {
    let package = package(EosCgKnockoutPackage::COMPONENTS);
    let reference = reference();
    for (group, column, phase_index, component_index, screening_tolerance) in [
        ("dew_data", "rows_T_P_ywater", 0, 1, 0.05),
        ("uptake_data", "rows_T_P_xco2", 1, 0, 0.08),
    ] {
        for row in reference[group][column].as_array().unwrap() {
            let t = row[0].as_f64().unwrap();
            let p = row[1].as_f64().unwrap();
            let measured = row[2].as_f64().unwrap();
            let measured = if component_index == 1 {
                measured * 1e-6
            } else {
                measured
            };
            let calculated = package.tp(&[0.96, 0.04], t, p).unwrap().phases[phase_index]
                .composition[component_index];
            let delta = calculated / measured - 1.0;
            println!(
                "{group} {t} K {p} Pa: {calculated:.8} vs {measured:.8} ({:+.3}%)",
                100.0 * delta
            );
            assert!(delta.abs() < screening_tolerance);
        }
    }
}
