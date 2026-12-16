use thermo_solvers::speciation::MeaCaptureScreen;
use thermo_types::{CalculationError, Pressure, Temperature};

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
fn wagner_molality_inputs_reproduce_independent_bubble_calculations() {
    let model = MeaCaptureScreen::new().unwrap();
    // First low-pressure point per concentration and temperature series in
    // NIST ThermoML 10.1021/je301030z, dataset 2. Last column is the baseline
    // Python result from audit-mea-wagner.py, not a measured pressure.
    for (row, t, mea, carbon, expected_pa) in [
        (55, 313.16, 2.863, 1.417, 1923.06),
        (63, 353.16, 2.872, 0.750, 1218.94),
        (72, 393.20, 2.818, 0.205, 1199.52),
        (82, 313.20, 7.055, 3.296, 1026.23),
        (90, 352.86, 7.192, 2.105, 1702.00),
        (101, 391.99, 7.109, 0.730, 1951.14),
    ] {
        let feed = [1.0 / 0.018_015_28, mea, carbon];
        let bubble = model
            .bubble_pressure(feed, Temperature::new(t).unwrap())
            .unwrap();
        let co2 = bubble.partial_pressures_pa[2];
        assert!(
            (co2 / expected_pa - 1.0).abs() < 5e-5,
            "row {row}: {co2} Pa"
        );
    }
}

#[test]
fn differential_heat_from_liquid_inventory_matches_independent_fugacity_slope() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(353.15).unwrap();
    let p = Pressure::new(102_300.0).unwrap();
    // audit-mea-wagner.py evaluates RT² d ln(f_CO2)/dT at fixed P and
    // composition. Here differentiate the extensive enthalpy departure
    // at fixed T, P, water and MEA. Positive values mean heat released.
    for (loading, reference_kj_mol) in [(0.20, 94.097), (0.40, 84.759), (0.50, 58.859)] {
        let [water, mea, carbon] = liquid_feed(0.30, loading);
        let departure = |n| {
            let liquid = model.liquid_phase([water, mea, n], t, p).unwrap();
            (water + mea + n) * liquid.enthalpy_departure_j_mol_apparent
        };
        let step = 1e-4;
        let heat = (departure(carbon - step) - departure(carbon + step)) / (2.0 * step * 1000.0);
        assert!(
            (heat / reference_kj_mol - 1.0).abs() < 5e-5,
            "loading {loading}: {heat} kJ/mol"
        );
    }
}

#[test]
fn finite_co2_doses_match_independent_equilibrium_gibbs_slopes() {
    let model = MeaCaptureScreen::new().unwrap();
    let p = Pressure::new(210_000.0).unwrap();
    // Independent Python base predictions from audit-mea-heat-species.py.
    // These are numerical references, distinct from the calorimeter readings.
    for (kelvin, lo, hi, reference) in [
        (313.15, 0.15, 0.23, 90.3124),
        (313.15, 0.31, 0.39, 95.3868),
        (313.15, 0.44, 0.51, 85.9526),
        (313.15, 0.51, 0.56, 64.7128),
        (353.15, 0.14, 0.20, 93.6787),
        (353.15, 0.28, 0.36, 92.2605),
        (353.15, 0.36, 0.45, 83.2174),
        (353.15, 0.45, 0.50, 66.5363),
        (393.15, 0.07, 0.16, 94.6413),
        (393.15, 0.16, 0.25, 89.4697),
    ] {
        let t = Temperature::new(kelvin).unwrap();
        let enthalpy = |loading| {
            let [water, mea, co2] = liquid_feed(0.30, loading);
            let stage = model.tp_stage([water, mea, co2, 0.0, 0.0], t, p).unwrap();
            assert_eq!(stage.vapor_moles, [0.0; 5]);
            (stage.enthalpy_j().unwrap(), co2)
        };
        let (initial, lean_co2) = enthalpy(lo);
        let (final_h, rich_co2) = enthalpy(hi);
        let gas_h = thermo_data::ComponentDatabase::embedded()
            .unwrap()
            .get("carbon-dioxide")
            .unwrap()
            .ideal_gas(t)
            .unwrap()
            .enthalpy;
        let released = ((initial - final_h) / (rich_co2 - lean_co2) + gas_h) / 1000.0;
        assert!(
            (released / reference - 1.0).abs() < 5e-5,
            "{kelvin} K {lo} to {hi}: {released}"
        );
    }
}

#[test]
fn grouped_species_match_independent_true_mole_fractions() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(313.15).unwrap();
    let p = Pressure::new(210_000.0).unwrap();
    // Python liquid_state at four round loadings. The NMR amine signal
    // groups free and protonated MEA, excluding carbamate.
    for (loading, expected) in [
        (0.20, [0.090008214, 0.022206957, 0.000236045, 3.217323e-8]),
        (0.46, [0.063561474, 0.048653320, 0.002962099, 3.385907e-6]),
        (0.50, [0.062152032, 0.050061552, 0.006031065, 1.417450e-5]),
        (0.66, [0.074103685, 0.038031540, 0.035265238, 7.124704e-4]),
    ] {
        let liquid = model
            .liquid_phase(liquid_feed(0.30, loading), t, p)
            .unwrap();
        let total = liquid.liquid.species_moles.iter().sum::<f64>();
        let [_, mea, co2, meah, carbamate, bicarbonate] = liquid.liquid.species_moles;
        for (n, x) in [mea + meah, carbamate, bicarbonate, co2]
            .into_iter()
            .zip(expected)
        {
            assert!(
                (n / total / x - 1.0).abs() < 5e-5,
                "loading {loading}: {} vs {x}",
                n / total
            );
        }
    }
}

#[test]
fn bubble_pressures_replay_moioli_holdout_without_extrapolation() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../validation/fixtures/aqueous-mea-moioli-v1.json"
    ))
    .unwrap();
    let model = MeaCaptureScreen::new().unwrap();
    let wt = fixture["basis"]["unloaded_mea_mass_fraction"]
        .as_f64()
        .unwrap();
    let budget = &fixture["tolerances"]["co2_partial_pressure_pa"];
    // Independent bisection from check-reduced-mea-capture.py. The numerical
    // replay allowance is separate from the fixture's experimental budget.
    let references = [
        (2, 8, 7313.54546, 809.79784),
        (2, 9, 9766.64270, 3270.05396),
        (3, 1, 90871.15292, 1575.11061),
        (3, 2, 91148.12460, 1842.28504),
        (3, 3, 91567.17198, 2250.33560),
        (3, 4, 92354.90701, 3025.52904),
        (3, 5, 92888.91532, 3554.88689),
        (3, 6, 92972.17555, 3637.62182),
        (3, 7, 99379.06986, 10063.59547),
        (3, 8, 109058.47613, 19813.17681),
        (3, 9, 110567.07313, 21332.77663),
    ];
    let mut outside = 0;
    let mut evaluated = 0;
    let mut misses = Vec::new();
    for series in fixture["series"].as_array().unwrap() {
        let t = Temperature::new(series["temperature_k"].as_f64().unwrap()).unwrap();
        let table = series["source_table"].as_u64().unwrap();
        let range = &fixture["comparison"]["source_rows"][table.to_string()];
        for row in series["rows"].as_array().unwrap() {
            let id = row[0].as_u64().unwrap();
            if !(range[0].as_u64().unwrap()..=range[1].as_u64().unwrap()).contains(&id) {
                continue;
            }
            let feed = liquid_feed(wt, row[1].as_f64().unwrap());
            let result = model.bubble_pressure(feed, t);
            let Some(&(_, _, total, co2)) = references
                .iter()
                .find(|&&(a, b, _, _)| (a, b) == (table, id))
            else {
                assert!(matches!(
                    result,
                    Err(CalculationError::OutsideValidityDomain(_))
                ));
                outside += 1;
                continue;
            };
            let bubble = result.unwrap();
            let partial = bubble.partial_pressures_pa[2];
            assert!((bubble.pressure.value() / total - 1.0).abs() < 5e-5);
            assert!((partial / co2 - 1.0).abs() < 5e-5);
            assert!(
                (bubble.partial_pressures_pa.iter().sum::<f64>() / bubble.pressure.value() - 1.0)
                    .abs()
                    < 1e-12
            );
            evaluated += 1;
            let observed = row[3].as_f64().unwrap();
            let allowance = budget[0].as_f64().unwrap() + budget[1].as_f64().unwrap() * observed;
            if (partial - observed).abs() > allowance {
                misses.push((table, id));
            }
        }
    }
    // Record the screening model's limitations. This is not qualification.
    assert_eq!((evaluated, outside), (11, 8));
    assert_eq!(misses, [(2, 8), (3, 1), (3, 2), (3, 7)]);
}

#[test]
fn bubble_point_matches_tp_phase_onset_and_zero_carbon_limit() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(373.15).unwrap();
    let [water, mea, carbon] = liquid_feed(0.30, 0.35);
    let feed = [water, mea, carbon, 0.0, 0.0];
    let bubble = model.bubble_pressure([water, mea, carbon], t).unwrap();
    let stage = |factor| {
        model
            .tp_stage(
                feed,
                t,
                Pressure::new(bubble.pressure.value() * factor).unwrap(),
            )
            .unwrap()
    };
    assert_eq!(stage(1.0001).vapor_moles, [0.0; 5]);
    let split = stage(0.9999);
    assert!(split.vapor_moles[2] > 0.0);
    assert!(split.max_ln_fugacity_residual < 1e-8);
    let unloaded = model.bubble_pressure([water, mea, 0.0], t).unwrap();
    assert_eq!(unloaded.partial_pressures_pa[2], 0.0);
    assert!(unloaded.pressure.value() < bubble.pressure.value());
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
fn boiling_lean_solvent_recovers_prescribed_liquid_and_incipient_vapor() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(373.15).unwrap();
    for loading in [0.0, 0.05] {
        let liquid = liquid_feed(0.30, loading);
        let bubble = model.bubble_pressure(liquid, t).unwrap();
        let vapor = bubble
            .partial_pressures_pa
            .map(|p| 5.0 * p / bubble.pressure.value());
        let mut feed = [0.0; 5];
        for i in 0..3 {
            feed[i] = liquid[i] + vapor[i];
        }
        let stage = model.tp_stage(feed, t, bubble.pressure).unwrap();
        assert!(stage.max_ln_fugacity_residual < 1e-8);
        for i in 0..3 {
            assert!((stage.liquid_moles[i] - liquid[i]).abs() < 1e-7);
            assert!((stage.vapor_moles[i] - vapor[i]).abs() < 1e-7);
            assert!((stage.liquid_moles[i] + stage.vapor_moles[i] - feed[i]).abs() < 1e-12);
        }
        let target = stage.enthalpy_j().unwrap();
        let bracket = [372.0, 374.0].map(|t| Temperature::new(t).unwrap());
        let ph = model
            .ph_stage(feed, bubble.pressure, target, bracket)
            .unwrap();
        assert!((ph.temperature.value() - t.value()).abs() < 1e-6);
        assert!((ph.enthalpy_j().unwrap() / target - 1.0).abs() < 2e-9);
    }
}

#[test]
fn boiling_concentrated_solvent_backtracks_large_carbon_updates() {
    let model = MeaCaptureScreen::new().unwrap();
    // At 40 wt% the first undamped CO₂ correction can lose the vapor
    // entirely, even though these known splits have 15 mol of vapor.
    for (kelvin, loading) in [(323.15, 0.40), (353.15, 0.30)] {
        let t = Temperature::new(kelvin).unwrap();
        let liquid = liquid_feed(0.40, loading);
        let bubble = model.bubble_pressure(liquid, t).unwrap();
        let mut feed = [0.0; 5];
        for i in 0..3 {
            feed[i] = liquid[i] + 15.0 * bubble.partial_pressures_pa[i] / bubble.pressure.value();
        }
        let stage = model.tp_stage(feed, t, bubble.pressure).unwrap();
        assert!(stage.max_ln_fugacity_residual <= 1e-10);
        assert!((stage.vapor_moles.iter().sum::<f64>() - 15.0).abs() < 1e-7);
        for i in 0..3 {
            assert!((stage.liquid_moles[i] - liquid[i]).abs() < 1e-7);
            assert!((stage.liquid_moles[i] + stage.vapor_moles[i] - feed[i]).abs() < 1e-12);
        }
    }
}

#[test]
#[ignore = "extended MEA split sweep, run in release mode"]
fn carrier_free_split_sweep() {
    // Construct feeds on known tie lines. Count each temperature separately
    // so a regression cannot silently remove difficult cases from the test.
    std::thread::scope(|scope| {
        for (kelvin, expected) in [(323.15, 169), (353.15, 155), (373.15, 141), (393.15, 96)] {
            scope.spawn(move || {
                let model = MeaCaptureScreen::new().unwrap();
                let t = Temperature::new(kelvin).unwrap();
                let mut count = 0;
                for wt in [0.15, 0.30, 0.40] {
                    for loading in [0.0, 0.005, 0.05, 0.10, 0.20, 0.30, 0.40, 0.46, 0.50, 0.58] {
                        let liquid = liquid_feed(wt, loading);
                        let bubble = match model.bubble_pressure(liquid, t) {
                            Ok(bubble) => bubble,
                            Err(CalculationError::OutsideValidityDomain(_)) => continue,
                            Err(error) => panic!("{kelvin} K, {wt}, {loading}: {error}"),
                        };
                        for vapor in [0.0, 0.0001, 0.1, 1.0, 5.0, 15.0] {
                            let mut feed = [0.0; 5];
                            for i in 0..3 {
                                feed[i] = liquid[i]
                                    + vapor * bubble.partial_pressures_pa[i]
                                        / bubble.pressure.value();
                            }
                            if feed[2] > feed[1] {
                                continue;
                            }
                            let case = format!("{kelvin} K, {wt}, {loading}, {vapor} mol vapor");
                            let stage = model.tp_stage(feed, t, bubble.pressure).expect(&case);
                            assert!(stage.max_ln_fugacity_residual < 1e-8, "{case}");
                            let actual: f64 = stage.vapor_moles.iter().sum();
                            assert!((actual - vapor).abs() < 1e-6, "{case}: got {actual}");
                            for i in 0..3 {
                                let sum = stage.liquid_moles[i] + stage.vapor_moles[i];
                                assert!((sum - feed[i]).abs() < 1e-10, "{case}, component {i}");
                                assert!((stage.liquid_moles[i] - liquid[i]).abs() < 1e-6, "{case}");
                            }
                            count += 1;
                        }
                    }
                }
                assert_eq!(count, expected, "{kelvin} K");
            });
        }
    });
}

#[test]
fn exhausting_solvent_pressure_on_an_intermediate_trial_keeps_tp_continuous() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(373.15).unwrap();
    let liquid = [7.91, 1.0, 0.35];
    let bubble = model.bubble_pressure(liquid, t).unwrap();
    let [water, mea, _] = bubble.partial_pressures_pa;
    let [low, high] = [-0.001, 0.001].map(|offset| {
        let p = Pressure::new(water + mea + offset).unwrap();
        let stage = model.tp_stage([7.91, 1.0, 0.35, 0.0, 0.0], t, p).unwrap();
        assert!(stage.max_ln_fugacity_residual < 1e-8);
        stage.vapor_moles[0]
    });
    assert!(low > high && low - high < 1e-6);
}

#[test]
fn ph_temperature_is_independent_of_liquid_inventory_scale() {
    let model = MeaCaptureScreen::new().unwrap();
    let t = Temperature::new(319.0).unwrap();
    let p = Pressure::new(102_300.0).unwrap();
    let [water, mea, carbon] = liquid_feed(0.31, 0.20);
    let feed = [water, mea, carbon, 0.0, 0.0];
    let target = model.tp_stage(feed, t, p).unwrap().enthalpy_j().unwrap();
    let bracket = [310.0, 330.0].map(|t| Temperature::new(t).unwrap());
    for scale in [1e-16, 1.0, 1e6] {
        let stage = model
            .ph_stage(feed.map(|n| n * scale), p, target * scale, bracket)
            .unwrap();
        assert!(
            (stage.temperature.value() - t.value()).abs() < 1e-6,
            "scale {scale}: {:?}",
            stage.temperature
        );
        assert!((stage.enthalpy_j().unwrap() / (target * scale) - 1.0).abs() < 2e-9);
    }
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
