use serde_json::Value;

use super::super::{
    PRESSURE_PA, reaction_enthalpy_j_per_mol, reactive_co2_water_ph, reactive_co2_water_thermal_tp,
};
use super::*;

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.16e} differs from {expected:.16e} by more than {tolerance:e}"
    );
}

fn solve(t: f64, water: f64, co2: f64) -> ReactiveCo2WaterThermalState {
    reactive_co2_water_thermal_tp(t, PRESSURE_PA, water, co2).unwrap()
}

#[test]
fn pure_limits_preserve_the_gas_reference_and_the_dilute_liquid_co2_coefficient() {
    let t_ref = thermo_data::REFERENCE_TEMPERATURE;
    let co2 = solve(t_ref, 0.0, 1.0).phase_properties().unwrap();
    assert!(co2.liquid.is_none());
    let co2 = co2.vapor.unwrap();
    assert_eq!(co2.mole_fractions, [0.0, 1.0]);
    assert_eq!(co2.ln_fugacity_coefficients, [0.0, 0.0]);
    assert_eq!(co2.enthalpy_j_per_mol, 0.0);
    assert_eq!(co2.residual_enthalpy_j_per_mol, 0.0);
    assert_eq!(
        co2.entropy_j_per_mol_k,
        -R * (PRESSURE_PA / REFERENCE_PRESSURE).ln()
    );

    for t in [288.0, t_ref, 313.0] {
        let water_state = solve(t, 1.0, 0.0);
        let water = water_state.phase_properties().unwrap();
        assert!(water.vapor.is_none());
        let water = water.liquid.unwrap();
        assert_eq!(water.mole_fractions, [1.0, 0.0]);
        let temperature = Temperature::new(t).unwrap();
        let saturation = LiquidTransfer::at(temperature).unwrap().water_saturation;
        let ln_aw = water_state
            .equilibrium
            .liquid_species
            .iter()
            .find(|species| species.id == WATER_SPECIES)
            .unwrap()
            .ln_activity;
        assert_close(
            water.ln_fugacity_coefficients[0],
            (saturation.pressure / PRESSURE_PA).ln() + ln_aw,
            3e-15,
        );
        let [ideal_water, _] = ideal_gas(temperature).unwrap();
        let water_standard_cp = ideal_water.heat_capacity
            - R * t * (2.0 * saturation.d_ln_pressure_dt + t * saturation.d2_ln_pressure_dt2);
        // For pure apparent water, K_w = m_H² exp(2 M_w m_H).
        // The ionized fraction is ξ = M_w m_H / (1 + M_w m_H).
        let water_mass_times_molality = -ln_aw / 2.0;
        let solvent_ratio = 1.0 + water_mass_times_molality;
        let xi = water_mass_times_molality / solvent_ratio;
        let reaction_h = |t| {
            reaction_enthalpy_j_per_mol("water-dissociation", Temperature::new(t).unwrap()).unwrap()
        };
        let h = reaction_h(t);
        let dxi_dt = xi * h / (2.0 * R * t * t * solvent_ratio.powi(2));
        let lo = (t - 0.01).max(TEMPERATURE_RANGE_K[0]);
        let hi = (t + 0.01).min(TEMPERATURE_RANGE_K[1]);
        let reaction_cp = (reaction_h(hi) - reaction_h(lo)) / (hi - lo);
        assert_close(
            water.cp_j_per_mol_k,
            water_standard_cp + xi * reaction_cp + dxi_dt * h,
            1e-7,
        );
        let dilute = solve(t, 1.0, 1e-15)
            .phase_properties()
            .unwrap()
            .liquid
            .unwrap();
        assert_close(
            water.ln_fugacity_coefficients[1],
            dilute.ln_fugacity_coefficients[1],
            5e-7,
        );
    }
}

#[test]
fn ideal_vapor_cp_matches_both_caloric_derivatives_at_fixed_composition() {
    let t = 302.5;
    let step = 0.05;
    let vapor = |t| {
        let phases = solve(t, 0.005, 1.0).phase_properties().unwrap();
        assert!(phases.liquid.is_none());
        phases.vapor.unwrap()
    };
    let current = vapor(t);
    let lo = vapor(t - step);
    let hi = vapor(t + step);
    assert_eq!(current.ln_fugacity_coefficients, [0.0, 0.0]);
    assert_eq!(current.residual_enthalpy_j_per_mol, 0.0);
    assert_close(
        current.cp_j_per_mol_k,
        (hi.enthalpy_j_per_mol - lo.enthalpy_j_per_mol) / (2.0 * step),
        1e-6,
    );
    assert_close(
        current.cp_j_per_mol_k,
        t * (hi.entropy_j_per_mol_k - lo.entropy_j_per_mol_k) / (2.0 * step),
        1e-6,
    );
}

// Evaluate the true-species Gibbs potential from the independent standards
// and the ideal-molal solvent/solute mixing term, without using phase ln φ.
fn liquid_gibbs(t: f64, x_co2: f64) -> f64 {
    let temperature = Temperature::new(t).unwrap();
    let pressure = Pressure::new(PRESSURE_PA).unwrap();
    let system = assemble_co2_water_at(temperature, pressure, 1.0 - x_co2, x_co2).unwrap();
    let state = speciate_thermal(&system, temperature, pressure).unwrap();
    let transfer = LiquidTransfer::at(temperature).unwrap();
    let [water, co2] = ideal_gas(temperature).unwrap();
    let rt = R * t;
    let water_g = water.enthalpy - t * water.entropy
        + rt * (transfer.water_saturation.pressure / REFERENCE_PRESSURE).ln();
    let co2_g = co2.enthalpy
        - t * co2.entropy
        - rt * (transfer.co2_solubility_mol_per_kg_pa * REFERENCE_PRESSURE).ln();
    let reaction_g = |id| {
        -rt * LN_10
            * system
                .reactions()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .log10_k
    };
    system
        .species()
        .iter()
        .zip(state.species_moles.iter().zip(state.ln_activities))
        .map(|(species, (&n, ln_a))| {
            let g = match species.id.as_str() {
                WATER_SPECIES => water_g,
                CO2_SPECIES => co2_g,
                HYDROGEN_ION => 0.0,
                "aqueous:hydroxide" => water_g + reaction_g("water-dissociation"),
                "aqueous:carbonate" => water_g + co2_g - reaction_g("carbon-dioxide-association"),
                "aqueous:bicarbonate" => {
                    water_g + co2_g - reaction_g("carbon-dioxide-association")
                        + reaction_g("bicarbonate-association")
                }
                id => panic!("unexpected aqueous species {id}"),
            };
            n * (g + rt * ln_a)
        })
        .sum()
}

#[test]
fn liquid_properties_match_the_minimized_gibbs_potential() {
    let dt = 0.05;
    let dx = 1e-7;
    for (t, feed_co2) in [(288.1, 0.0), (298.15, 0.0002), (312.9, 0.1)] {
        let state = solve(t, 1.0, feed_co2);
        let liquid = state.phase_properties().unwrap().liquid.unwrap();
        let [x_water, x_co2] = liquid.mole_fractions;
        let g = liquid_gibbs(t, x_co2);
        assert_close(
            liquid.enthalpy_j_per_mol - t * liquid.entropy_j_per_mol_k,
            g,
            2e-6,
        );
        let lo = liquid_gibbs(t - dt, x_co2);
        let hi = liquid_gibbs(t + dt, x_co2);
        assert_close(liquid.entropy_j_per_mol_k, -(hi - lo) / (2.0 * dt), 1e-5);
        assert_close(
            liquid.cp_j_per_mol_k,
            -t * (hi - 2.0 * g + lo) / (dt * dt),
            3e-4,
        );

        if feed_co2 == 0.0002 {
            // d(g)/d(x_CO₂) = μ_CO₂ - μ_H₂O at fixed T and p.
            let [water, co2] = ideal_gas(Temperature::new(t).unwrap()).unwrap();
            let [ln_phi_water, ln_phi_co2] = liquid.ln_fugacity_coefficients;
            let mu_difference = co2.enthalpy - water.enthalpy - t * (co2.entropy - water.entropy)
                + R * t * ((x_co2 / x_water).ln() + ln_phi_co2 - ln_phi_water);
            assert_close(
                (liquid_gibbs(t, x_co2 + dx) - liquid_gibbs(t, x_co2 - dx)) / (2.0 * dx),
                mu_difference,
                2e-4,
            );
            let ln_phi_at = |x| {
                solve(t, 1.0 - x, x)
                    .phase_properties()
                    .unwrap()
                    .liquid
                    .unwrap()
                    .ln_fugacity_coefficients
            };
            let [lo_w, lo_c] = ln_phi_at(x_co2 - dx);
            let [hi_w, hi_c] = ln_phi_at(x_co2 + dx);
            let gibbs_duhem = (x_water * (hi_w - lo_w) + x_co2 * (hi_c - lo_c)) / (2.0 * dx);
            assert_close(gibbs_duhem, 0.0, 3e-6);
        }
    }
}

#[test]
fn phase_states_preserve_reference_flash_enthalpy_and_transfer_equilibrium() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../validation/fixtures/reactive-co2-water-ph-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let water = case["feed_apparent_mol"]["water"].as_f64().unwrap();
        let co2 = case["feed_apparent_mol"]["carbon-dioxide"]
            .as_f64()
            .unwrap();
        let t = case["expected"]["temperature_k"].as_f64().unwrap();
        let h = case["target_enthalpy_j_per_mol_apparent_feed"]
            .as_f64()
            .unwrap();
        for state in [
            solve(t, water, co2),
            reactive_co2_water_ph(PRESSURE_PA, h, water, co2).unwrap(),
        ] {
            let phases = state.phase_properties().unwrap();
            let weighted_h = |phase: Option<ReactiveCo2WaterPhaseProperties>,
                              inventory: ReactiveCo2WaterInventory| {
                let total = inventory.water_mol + inventory.carbon_dioxide_mol;
                assert_eq!(phase.is_some(), total > 0.0);
                phase.map_or(0.0, |phase| {
                    assert!(phase.cp_j_per_mol_k.is_finite() && phase.cp_j_per_mol_k > 0.0);
                    assert!(phase.entropy_j_per_mol_k.is_finite());
                    assert!(phase.ln_fugacity_coefficients.iter().all(|v| v.is_finite()));
                    total * phase.enthalpy_j_per_mol
                })
            };
            let phase_sum = weighted_h(phases.liquid, state.equilibrium.liquid)
                + weighted_h(phases.vapor, state.equilibrium.vapor);
            assert_close(
                phase_sum / (water + co2),
                state.enthalpy_j_per_mol_apparent_feed,
                1e-8,
            );
            if let (Some(liquid), Some(vapor)) = (phases.liquid, phases.vapor) {
                for ((x, ln_phi), y) in liquid
                    .mole_fractions
                    .into_iter()
                    .zip(liquid.ln_fugacity_coefficients)
                    .zip(vapor.mole_fractions)
                {
                    assert_close(x.ln() + ln_phi, y.ln(), 2e-9);
                }
            }
        }
    }
}
