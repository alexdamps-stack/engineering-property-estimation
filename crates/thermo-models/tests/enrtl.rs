use thermo_models::{EnrtlModel, EnrtlState};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT, Pressure, Temperature};

const T: f64 = 298.15;
const P: f64 = 101_325.0;
const WATER_MASS: f64 = 0.018_015_268;
const A_PHI: f64 = 0.390_947_509_022_6;

fn evaluate(model: &EnrtlModel, fractions: &[f64]) -> Result<EnrtlState, CalculationError> {
    model.evaluate(
        Temperature::new(T).unwrap(),
        Pressure::new(P).unwrap(),
        fractions,
    )
}

fn from_molality(molality: f64) -> EnrtlState {
    let ions_per_water = molality * WATER_MASS;
    let total = 1.0 + 2.0 * ions_per_water;
    evaluate(
        &EnrtlModel::sodium_chloride(),
        &[1.0 / total, ions_per_water / total, ions_per_water / total],
    )
    .unwrap()
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual={actual:.16e}, expected={expected:.16e}, tolerance={tolerance:.1e}"
    );
}

#[test]
fn pure_water_and_dilute_limit() {
    let pure = from_molality(0.0);
    assert_eq!(pure.g_excess_over_rt, 0.0);
    assert_eq!(pure.water_activity(), 1.0);
    assert_eq!(pure.ln_activity_coefficients, [0.0; 3]);
    assert_eq!(pure.ln_activities, [Some(0.0), None, None]);
    assert_eq!(pure.ln_mean_ionic_activity_coefficient_molal, 0.0);
    let derivatives = pure.excess_temperature_derivatives().unwrap();
    assert_eq!(derivatives.d_g_over_rt_dt, 0.0);
    assert_eq!(derivatives.d2_g_over_rt_dt2, 0.0);

    let m: f64 = 1e-12;
    let dilute = from_molality(m);
    // Debye–Hückel limiting law for a 1:1 salt, and ideal osmotic limit.
    close(
        dilute.ln_mean_ionic_activity_coefficient_molal / m.sqrt(),
        -3.0 * A_PHI,
        5e-6,
    );
    close(
        -dilute.ln_water_activity / (2.0 * WATER_MASS * m),
        1.0,
        5e-6,
    );
    assert!(dilute.ln_activities[1].unwrap().is_finite());
}

#[test]
fn analytical_binary_coefficients_and_activity_scales() {
    // Evaluate the unsymmetric binary activity expressions directly. These use
    // local-cell derivatives and a separate infinite-dilution subtraction.
    let tau_w_s: f64 = 9.0234;
    let tau_s_w: f64 = -4.5916;
    let g_w_s = (-0.2 * tau_w_s).exp();
    let g_s_w = (-0.2 * tau_s_w).exp();
    let rho = 14.9;
    let a_x = A_PHI / WATER_MASS.sqrt();

    for m in [0.01, 0.1, 1.0, 3.0, 6.0] {
        let state = from_molality(m);
        let [w, i, _] = state.true_mole_fractions;
        let solvent_cell = w + 2.0 * i * g_s_w;
        let ion_cell = i + w * g_w_s;
        let dilution_reference = g_s_w * tau_s_w + tau_w_s;
        let local_water = tau_s_w * (2.0 * i * g_s_w / solvent_cell).powi(2)
            + 2.0 * tau_w_s * g_w_s * (i / ion_cell).powi(2);
        let local_ion = tau_s_w * g_s_w * (w / solvent_cell).powi(2)
            + tau_w_s * (w * g_w_s / ion_cell).powi(2)
            - dilution_reference;
        let root_i = i.sqrt();
        let pdh_water = 2.0 * a_x * i * root_i / (1.0 + rho * root_i);
        let pdh_ion = -a_x
            * (2.0 / rho * (1.0 + rho * root_i).ln()
                + (1.0 - 2.0 * i) * root_i / (1.0 + rho * root_i));
        close(
            state.ln_activity_coefficients[0],
            local_water + pdh_water,
            5e-14,
        );
        close(
            state.ln_activity_coefficients[1],
            local_ion + pdh_ion,
            5e-14,
        );
        assert_eq!(
            state.ln_activity_coefficients[1],
            state.ln_activity_coefficients[2]
        );
        close(state.salt_molality, m, 3e-15);
        close(
            state.water_activity(),
            w * (local_water + pdh_water).exp(),
            5e-14,
        );
        close(
            state.ln_activities[1].unwrap(),
            i.ln() + local_ion + pdh_ion,
            5e-14,
        );
        close(
            state.ln_mean_ionic_activity_coefficient_molal,
            w.ln() + local_ion + pdh_ion,
            5e-14,
        );
    }
}

#[test]
fn extensive_gibbs_gradients_and_gibbs_duhem() {
    let model = EnrtlModel::sodium_chloride();
    let state = |water: f64, salt: f64| {
        let total = water + 2.0 * salt;
        evaluate(&model, &[water / total, salt / total, salt / total]).unwrap()
    };
    let extensive =
        |water: f64, salt: f64| (water + 2.0 * salt) * state(water, salt).g_excess_over_rt;
    let water = 1.0;
    let step = 1e-6;
    for salt in [0.002, 0.025, 0.085] {
        let point = state(water, salt);
        let [xw, xi, _] = point.true_mole_fractions;
        let [ln_gamma_w, ln_gamma_i, _] = point.ln_activity_coefficients;
        close(
            point.g_excess_over_rt,
            xw * ln_gamma_w + 2.0 * xi * ln_gamma_i,
            5e-16,
        );
        close(
            point.molar_excess_gibbs_energy,
            MOLAR_GAS_CONSTANT * T * point.g_excess_over_rt,
            5e-13,
        );
        close(
            ln_gamma_w,
            (extensive(water + step, salt) - extensive(water - step, salt)) / (2.0 * step),
            2e-8,
        );
        close(
            2.0 * ln_gamma_i,
            (extensive(water, salt + step) - extensive(water, salt - step)) / (2.0 * step),
            2e-8,
        );
        let low = state(water, salt - step);
        let high = state(water, salt + step);
        let d_water =
            (high.ln_activity_coefficients[0] - low.ln_activity_coefficients[0]) / (2.0 * step);
        let d_ion =
            (high.ln_activity_coefficients[1] - low.ln_activity_coefficients[1]) / (2.0 * step);
        close(xw * d_water + 2.0 * xi * d_ion, 0.0, 2e-8);
    }
}

#[test]
fn pdh_temperature_derivatives_and_excess_enthalpy_identity() {
    let point = from_molality(2.0);
    let ionic_strength = point.true_mole_fractions[1];
    let pdh = |t: f64| {
        // Direct transcription of Chen et al. (1982), Eq. 29, and the PDH
        // potential. This extends the PDH term alone for the difference steps.
        let origin = 273.15;
        let a_phi = -61.44534 * ((t - origin) / origin).exp()
            + 2.864468 * (2.0 * (t - origin) / origin).exp()
            + 183.5379 * (t / origin).ln()
            - 0.6820223 * (t - origin)
            + 0.0007875695 * (t.powi(2) - origin.powi(2))
            + 58.95788 * origin / t;
        -4.0 * a_phi * ionic_strength / (14.9 * WATER_MASS.sqrt())
            * (1.0 + 14.9 * ionic_strength.sqrt()).ln()
    };
    let derivative = point.pdh_temperature_derivatives;
    close(point.pdh_g_excess_over_rt, pdh(T), 2e-14);
    let step = 0.125;
    close(
        derivative.d_g_over_rt_dt,
        (pdh(T + step) - pdh(T - step)) / (2.0 * step),
        2e-10,
    );
    close(
        derivative.d2_g_over_rt_dt2,
        (pdh(T + step) - 2.0 * pdh(T) + pdh(T - step)) / step.powi(2),
        1e-10,
    );
    let inverse_t = 1.0 / T;
    let step = 1e-7;
    let h_from_inverse_t = MOLAR_GAS_CONSTANT
        * (pdh(1.0 / (inverse_t + step)) - pdh(1.0 / (inverse_t - step)))
        / (2.0 * step);
    close(
        -MOLAR_GAS_CONSTANT * T.powi(2) * derivative.d_g_over_rt_dt,
        h_from_inverse_t,
        2e-6,
    );
    assert!(matches!(
        point.excess_temperature_derivatives(),
        Err(CalculationError::MissingParameter(_))
    ));
}

#[test]
fn canonical_species_binding_and_domain_failures() {
    let model = EnrtlModel::sodium_chloride();
    let [water, cation, anion] = model.species_ids();
    let permuted = EnrtlModel::for_species(&[anion, water, cation]).unwrap();
    assert_eq!(permuted.species_ids(), [anion, water, cation]);
    let point = from_molality(1.0);
    let [w, c, a] = point.true_mole_fractions;
    let reordered = evaluate(&permuted, &[a, w, c]).unwrap();
    let [ln_w, ln_c, ln_a] = point.ln_activities;
    assert_eq!(reordered.ln_activities, [ln_a, ln_w, ln_c]);

    assert!(matches!(
        EnrtlModel::for_species(&[water, cation, "aqueous:bicarbonate"]),
        Err(CalculationError::MissingParameter(_))
    ));
    assert!(matches!(
        EnrtlModel::for_species(&[water, cation]),
        Err(CalculationError::InvalidInput(_))
    ));
    assert!(matches!(
        EnrtlModel::for_species(&[water, water, cation, anion]),
        Err(CalculationError::InvalidInput(_))
    ));
    for excluded in [
        [0.0, 0.5, 0.5],
        [0.9, 0.06, 0.04],
        [1.0, 1e-20, 0.0],
        [0.8, 0.1, 0.1],
    ] {
        assert!(matches!(
            evaluate(&model, &excluded),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    for (t, p) in [(300.0, P), (T, 2.0 * P)] {
        assert!(matches!(
            model.evaluate(
                Temperature::new(t).unwrap(),
                Pressure::new(p).unwrap(),
                &[1.0, 0.0, 0.0]
            ),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    for invalid in [[0.9, 0.0, 0.0], [1.0, f64::NAN, 0.0], [1.0, -0.01, 0.01]] {
        assert!(matches!(
            evaluate(&model, &invalid),
            Err(CalculationError::InvalidInput(_))
        ));
    }
}
