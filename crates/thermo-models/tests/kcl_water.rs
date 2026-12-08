use thermo_models::kcl_water::{
    CrystalSizeClass, allocate_seed_growth, cooling_yield, isothermal_precipitation_duty_298k,
    saturation_mass_fraction,
};

#[test]
fn equilibrium_yield_reconciles_solute_against_held_out_measurements() {
    // IUPAC-NIST SDS 47 Table 2, measurements from reference 3, excluded from model knots.
    for (temperature, observed) in [(313.15, 0.2860), (333.15, 0.3130)] {
        assert!((saturation_mass_fraction(temperature).unwrap() - observed).abs() < 0.0015);
    }
    let crystals = cooling_yield(1.0, 0.43, 333.15, 313.15).unwrap();
    let expected_liquid = 28.6 / 71.4;
    assert!((crystals.dissolved_kcl_kg_s - expected_liquid).abs() < 0.003);
    assert!((crystals.dry_crystal_kg_s - (0.43 - expected_liquid)).abs() < 0.003);
    assert!((crystals.dissolved_kcl_kg_s + crystals.dry_crystal_kg_s - 0.43).abs() < 1e-14);
    assert_eq!(
        cooling_yield(1.0, 0.1, 333.15, 313.15)
            .unwrap()
            .dry_crystal_kg_s,
        0.0
    );
    assert!(cooling_yield(1.0, 0.50, 333.15, 313.15).is_err());
    assert!(saturation_mass_fraction(298.14).is_err());
    assert!(saturation_mass_fraction(356.34).is_err());
}

#[test]
fn growth_partitions_crystal_yield_by_volume_at_fixed_seed_count() {
    let seeds = [
        CrystalSizeClass {
            diameter_m: 100e-6,
            mass_kg_s: 1.0,
        },
        CrystalSizeClass {
            diameter_m: 200e-6,
            mass_kg_s: 8.0,
        },
    ];
    // Equal particle counts and diameters growing from (1, 2) to (2, 3)
    // give dry masses (8, 27) in the same mass units.
    let grown = allocate_seed_growth(&seeds, 26.0).unwrap();
    assert!((grown[0].mass_kg_s - 8.0).abs() < 1e-12);
    assert!((grown[1].mass_kg_s - 27.0).abs() < 1e-12);
    assert!((grown[0].diameter_m - 200e-6).abs() < 1e-15);
    assert!((grown[1].diameter_m - 300e-6).abs() < 1e-15);
    assert!(allocate_seed_growth(&[], 26.0).is_err());
}

#[test]
fn isothermal_precipitation_heat_has_calorimetric_sign_and_magnitude() {
    // Separate arithmetic using Parker's 4.6255 and 5 mol/kg nodes,
    // Kilday's standard-state solution enthalpy and the measured saturation.
    let saturation = 26.46 / 73.54 / 0.074551;
    let phi_sat = -450.0 - 30.0 * (saturation - 4.6255) / (5.0 - 4.6255);
    let expected = 17_241.0 * (saturation - 5.0) + 4.184 * (saturation * phi_sat + 2400.0);
    let duty = isothermal_precipitation_duty_298k(1.0, 0.372755).unwrap();
    assert!(duty < 0.0);
    assert!((duty - expected).abs() < 1e-9);
    let yield_at_298k = cooling_yield(1.0, 0.372755, 313.09, 298.15).unwrap();
    assert!((yield_at_298k.dissolved_kcl_kg_s - saturation * 0.074551).abs() < 1e-14);
    assert!((yield_at_298k.dry_crystal_kg_s - 0.012_950_811_803_100_37).abs() < 1e-14);
    assert!(isothermal_precipitation_duty_298k(1.0, 0.38).is_err());
}
