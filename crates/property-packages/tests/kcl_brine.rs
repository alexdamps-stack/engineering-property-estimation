use property_packages::{FlowsheetPackage, KclBrinePackage, RootSelection, SaturationKind};
use thermo_data::kcl_water::{KCL_MOLAR_MASS_KG_MOL, WATER_MOLAR_MASS_KG_MOL};
use thermo_types::{CalculationError, Phase, ValidityStatus};

const PRESSURE_PA: f64 = 100_000.0;
const WATER_MOLES: f64 = 1.0 / WATER_MOLAR_MASS_KG_MOL;

fn brine(reversed: bool) -> KclBrinePackage {
    let mut ids = KclBrinePackage::COMPONENTS.map(String::from);
    if reversed {
        ids.reverse();
    }
    KclBrinePackage::new(ids.to_vec(), KclBrinePackage::TEMPERATURE_RANGE_K).unwrap()
}

fn fractions(molality: f64, reversed: bool) -> [f64; 2] {
    let salt = molality / (WATER_MOLES + molality);
    if reversed {
        [salt, 1.0 - salt]
    } else {
        [1.0 - salt, salt]
    }
}

#[test]
fn component_resolved_tp_ph_round_trip_covers_both_rosters_and_endpoints() {
    for reversed in [false, true] {
        let package = brine(reversed);
        let masses = package.component_molar_masses_kg_mol().unwrap();
        let salt_index = usize::from(!reversed);
        assert_eq!(masses[salt_index], KCL_MOLAR_MASS_KG_MOL);
        assert_eq!(masses[1 - salt_index], WATER_MOLAR_MASS_KG_MOL);
        for molality in [4.5, 4.825, 5.0] {
            let x = fractions(molality, reversed);
            for temperature in [298.15, 303.15, 308.15] {
                let tp = package.tp(&x, temperature, PRESSURE_PA).unwrap();
                let ph = package.ph(&x, PRESSURE_PA, tp.enthalpy()).unwrap();
                assert_eq!(tp.phases.len(), 1);
                assert_eq!(ph.phases[0].phase, Phase::Liquid);
                assert_eq!(ph.phases[0].phase_fraction, 1.0);
                assert_eq!(ph.phases[0].composition, x);
                assert!((ph.temperature_k - temperature).abs() < 5e-10);
                assert!(ph.convergence.scaled_energy_residual.unwrap().abs() <= 1e-12);
                assert_eq!(
                    tp.phases[0].state.caloric_reference.identifier,
                    KclBrinePackage::REFERENCE
                );
                let expected_mass = x[0] * masses[0] + x[1] * masses[1];
                assert!((tp.molar_mass_kg_mol() - expected_mass).abs() < 1e-15);
            }
        }
    }
}

#[test]
fn checks_liquid_and_crystal_properties_against_independent_measurements() {
    let package = brine(false);
    // IUPAC-NIST SDS 47 Table 2, references 142 and 175. These rows are excluded
    // from the solubility interpolation knots.
    for (temperature, observed) in [(298.15, 0.2642), (303.15, 0.2716)] {
        let calculated = package
            .kcl_saturation_mass_fraction(temperature, PRESSURE_PA)
            .unwrap();
        assert!((calculated - observed).abs() < 0.0015);
    }

    // Toner and Catling Table 6, 3.00 J/(g solution K) at 4.62 mol/kg and 298.15 K.
    // ThermoML reports the equivalent 67.0777 J/(mol mixture K).
    let x = fractions(4.62, false);
    let liquid = package.tp(&x, 298.15, PRESSURE_PA).unwrap();
    assert!((liquid.phases[0].state.cp / 67.0777 - 1.0).abs() < 0.003);
    let state = |t| package.tp(&x, t, PRESSURE_PA).unwrap();
    let center = state(303.15);
    let cp_by_difference = (state(303.151).enthalpy() - state(303.149).enthalpy()) / 0.002;
    assert!((cp_by_difference - center.phases[0].state.cp).abs() < 1e-6);
    // USGS OFR 84-253, Table 6 saturated solution density at 25 °C.
    let m_sat = 0.2646 / (1.0 - 0.2646) / KCL_MOLAR_MASS_KG_MOL;
    let saturated = package
        .tp(&fractions(m_sat, false), 298.15, PRESSURE_PA)
        .unwrap();
    assert!((saturated.phases[0].state.mass_density / 1179.4 - 1.0).abs() < 0.003);
    let solid = |t| {
        package
            .solid_properties("potassium_chloride", None, t)
            .unwrap()
    };
    assert_eq!(solid(298.15).sensible_enthalpy_j_kg, 0.0);
    // Archer Table 2, rounded solid enthalpies at 300 and 298.15 K.
    assert!((solid(300.0).sensible_enthalpy_j_kg * KCL_MOLAR_MASS_KG_MOL - 95.0).abs() < 1.0);
}

#[test]
fn isothermal_duty_agrees_with_independent_hess_calculation_at_matched_states() {
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../../validation/solids/crystal-evidence/expected.json"
    ))
    .unwrap();
    let expected = reference["cooling_cases"]["isothermal_precipitation"]["duty_j_per_kg_water"]
        .as_f64()
        .unwrap();
    let package = brine(false);
    let enthalpy_per_kg_water = |molality| {
        let stream = package
            .tp(&fractions(molality, false), 298.15, PRESSURE_PA)
            .unwrap();
        stream.enthalpy() * (WATER_MOLES + molality)
    };
    // The dry crystal contribution vanishes at the common reference temperature.
    // The independently stipulated outlet molality differs slightly from the runtime saturation fit.
    let duty = enthalpy_per_kg_water(4.825) - enthalpy_per_kg_water(5.0);
    assert!(duty < 0.0);
    assert!((duty / expected - 1.0).abs() < 0.02, "{duty} vs {expected}");
}

#[test]
fn distinguishes_metastable_liquid_from_out_of_domain_and_unsupported_operations() {
    use CalculationError::{OutsideValidityDomain, UnsupportedCapability};

    let package = brine(false);
    let x = fractions(5.0, false);
    let feed = package.tp(&x, 298.15, PRESSURE_PA).unwrap();
    assert_eq!(feed.phases[0].state.validity, ValidityStatus::Unassessed);
    for code in ["KCL-BRINE-SUPERSATURATED", "KCL-BRINE-DENSITY-EXTRAPOLATED"] {
        assert!(feed.diagnostics.iter().any(|d| d.code == code));
    }
    let warm = package.tp(&x, 308.15, PRESSURE_PA).unwrap();
    assert!(
        !warm
            .diagnostics
            .iter()
            .any(|d| d.code == "KCL-BRINE-SUPERSATURATED")
    );
    for invalid in [
        package.tp(&x, 308.16, PRESSURE_PA),
        package.tp(&x, 298.14, PRESSURE_PA),
        package.tp(&x, 298.15, 105_001.0),
        package.tp(&x, 298.15, f64::NAN),
        package.tp(&fractions(0.9, false), 298.15, PRESSURE_PA),
        package.tp(&fractions(5.01, false), 298.15, PRESSURE_PA),
        package.ph(&x, PRESSURE_PA, feed.enthalpy() - 1.0),
        package.ph(&x, PRESSURE_PA, warm.enthalpy() + 1.0),
    ] {
        assert!(matches!(invalid, Err(OutsideValidityDomain(_))));
    }
    assert!(matches!(
        package.ps(&x, PRESSURE_PA, 0.0),
        Err(UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.homogeneous(&x, 298.15, PRESSURE_PA, RootSelection::SmallestVolume),
        Err(UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.ln_fugacity_coefficients(&x, 298.15, PRESSURE_PA, RootSelection::SmallestVolume),
        Err(UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.saturation_pressure(&x, 298.15, SaturationKind::Bubble),
        Err(UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.transport(&feed.phases[0]),
        Err(UnsupportedCapability(_))
    ));
    assert!(matches!(
        package.formation_components(),
        Err(UnsupportedCapability(_))
    ));
}
