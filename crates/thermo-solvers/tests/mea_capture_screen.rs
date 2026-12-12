use thermo_solvers::speciation::MeaCaptureScreen;
use thermo_types::{Pressure, Temperature};

fn liquid_feed(unloaded_mea_mass_fraction: f64, loading: f64) -> [f64; 3] {
    let mea = unloaded_mea_mass_fraction / 0.061_083;
    [
        (1.0 - unloaded_mea_mass_fraction) / 0.018_015_28,
        mea,
        loading * mea,
    ]
}

#[test]
fn reduced_model_reproduces_independent_liquid_fugacities() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(313.15).unwrap();
    let p_sat = thermo_data::LiquidDatabase::embedded()
        .unwrap()
        .pure("water")
        .unwrap()
        .vapor_pressure(t)
        .unwrap()
        .pressure;
    // Independent guide-equation values from check-reduced-mea-capture.py,
    // with zero CO₂ Poynting correction for comparison.
    for (loading, reference) in [(0.20, 8.0265), (0.40, 171.8598), (0.50, 3344.7048)] {
        let state = model
            .liquid_phase(liquid_feed(0.30, loading), t, Pressure::new(p_sat).unwrap())
            .unwrap();
        let fugacity = state.ln_fugacity_pa[2].unwrap().exp();
        assert!(
            (fugacity / reference - 1.0).abs() < 5e-5,
            "loading {loading}, {fugacity} Pa"
        );
    }
}

#[test]
fn reduced_model_enthalpy_agrees_with_equilibrium_gibbs_slope() {
    let model = MeaCaptureScreen::new().unwrap();
    let pressure = Pressure::new(192_300.0).unwrap();
    let feed = liquid_feed(0.31, 0.48);
    let temperature = 383.85_f64;
    let evaluate = |t| {
        model
            .liquid_phase(feed, Temperature::new(t).unwrap(), pressure)
            .unwrap()
    };
    let state = evaluate(temperature);
    let step = 0.001;
    let lower = evaluate(temperature - step).gibbs_departure_j_mol_apparent / (temperature - step);
    let upper = evaluate(temperature + step).gibbs_departure_j_mol_apparent / (temperature + step);
    let h = -temperature.powi(2) * (upper - lower) / (2.0 * step);
    assert!((state.enthalpy_departure_j_mol_apparent - h).abs() < 0.0001);
}

#[test]
fn wet_amine_stage_closes_components_and_recovers_temperature_by_ph() {
    let model = MeaCaptureScreen::new().unwrap();
    let temperature = Temperature::new(319.0).unwrap();
    let pressure = Pressure::new(102_300.0).unwrap();
    let [water, mea, carbon] = liquid_feed(0.31, 0.20);
    let feed = [water + 1.0, mea, carbon + 2.0, 40.0, 7.0];
    let tp = model.tp_stage(feed, temperature, pressure).unwrap();
    assert!(tp.liquid_moles[2] > carbon);
    assert!(tp.max_ln_fugacity_residual < 1e-8);
    for (index, amount) in feed.into_iter().enumerate() {
        let output = tp.vapor_moles[index] + tp.liquid_moles.get(index).copied().unwrap_or(0.0);
        assert!((output - amount).abs() < 1e-12);
    }
    let bracket = [310.0, 330.0].map(|t| Temperature::new(t).unwrap());
    let target = tp.enthalpy_j().unwrap();
    let ph = model.ph_stage(feed, pressure, target, bracket).unwrap();
    assert!((ph.temperature.value() - temperature.value()).abs() < 1e-6);
    assert!((ph.enthalpy_j().unwrap() - target).abs() < 1e-8 * target.abs());
}
