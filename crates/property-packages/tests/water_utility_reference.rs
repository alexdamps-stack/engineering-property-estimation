use property_packages::water_utility::{
    IF97_PRESSURE_RANGE_PA, IF97_TEMPERATURE_RANGE_K, IF97_TP_SATURATION_BAND_K, SaturationInput,
    WaterPhase, WaterStateSpec, WaterUtilityPackage, WaterUtilityState,
};
use serde_json::Value;
use std::collections::BTreeMap;
use thermo_types::{CalculationError, MassFlow, Pressure, SpecificEnthalpy, Temperature};

const REFERENCE: &str = include_str!("../../../validation/fixtures/utility-if97-v1.json");

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn close(label: &str, actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: actual={actual:.12e}, expected={expected:.12e}, tolerance={tolerance:.3e}"
    );
}

fn check_tp(
    state: WaterUtilityState,
    (volume, enthalpy, cp): (f64, f64, f64),
    (relative_volume, abs_enthalpy, abs_cp): (f64, f64, f64),
) {
    let density = volume.recip();
    close(
        "density",
        state.density_kg_m3(),
        density,
        relative_volume * density,
    );
    close("enthalpy", state.enthalpy().value(), enthalpy, abs_enthalpy);
    close("Cp", state.cp_j_kg_k().unwrap(), cp, abs_cp);
}

#[test]
fn if97_release_verification_points() {
    let fixture: Value = serde_json::from_str(REFERENCE).unwrap();
    let release = &fixture["release"];
    let rtol = number(&fixture["tolerances"]["release_relative"]);
    let package = WaterUtilityPackage::new().unwrap();
    for row in rows(&release["table_5_and_15"]) {
        let [region, p, t, volume, h, cp] =
            <[f64; 6]>::try_from(rows(row).iter().map(number).collect::<Vec<_>>()).unwrap();
        let p = Pressure::new(1e6 * p).unwrap();
        let t = Temperature::new(t).unwrap();
        let state = package.evaluate(p, WaterStateSpec::Tp(t)).unwrap();
        assert_eq!(
            state.phase(),
            if region == 1.0 {
                WaterPhase::Liquid
            } else {
                WaterPhase::Vapor
            }
        );
        check_tp(
            state,
            (volume, 1e3 * h, 1e3 * cp),
            (rtol, rtol * 1e3 * h, rtol * 1e3 * cp),
        );
    }
    for row in rows(&release["table_35"]) {
        let t = Temperature::new(number(&row[0])).unwrap();
        let p_pa = 1e6 * number(&row[1]);
        close(
            "Eq. (30) pressure",
            package.saturation_pressure(t).unwrap().value(),
            p_pa,
            rtol * p_pa,
        );
    }
    for row in rows(&release["table_36"]) {
        let t = number(&row[0]);
        let p = Pressure::new(1e6 * number(&row[1])).unwrap();
        close(
            "Eq. (31) temperature",
            package.saturation_temperature(p).unwrap().value(),
            t,
            rtol * t,
        );
    }
}

#[test]
fn independently_published_water_steam_and_duties() {
    let fixture: Value = serde_json::from_str(REFERENCE).unwrap();
    let table = &fixture["published_steam_tables"];
    let budget = |key| number(&fixture["tolerances"][key]);
    let package = WaterUtilityPackage::new().unwrap();
    let mut states = BTreeMap::new();
    for row in rows(&table["table_3"]) {
        let id = row[0].as_str().unwrap();
        let p = Pressure::from_bar_absolute(number(&row[3])).unwrap();
        let t = Temperature::from_celsius(number(&row[4])).unwrap();
        let h = 1e3 * number(&row[6]);
        let tp = if number(&row[2]) == 1.0 {
            package.liquid_water(p, WaterStateSpec::Tp(t)).unwrap()
        } else {
            package.steam_supply(p, WaterStateSpec::Tp(t)).unwrap()
        };
        check_tp(
            tp,
            (number(&row[5]), h, 1e3 * number(&row[7])),
            (
                budget("table_volume_relative"),
                budget("table_enthalpy_j_kg"),
                budget("table_cp_j_kg_k"),
            ),
        );
        let ph = package
            .evaluate(p, WaterStateSpec::Ph(SpecificEnthalpy::new(h).unwrap()))
            .unwrap();
        assert_eq!(ph.phase(), tp.phase(), "{id}");
        close(
            id,
            ph.temperature().value(),
            t.value(),
            budget("table_ph_temperature_k"),
        );
        states.insert(id, tp);
    }
    for row in rows(&table["table_2"]) {
        let p = Pressure::from_bar_absolute(number(&row[1])).unwrap();
        let t = Temperature::from_celsius(number(&row[2])).unwrap();
        let (vl, vv) = (number(&row[3]), number(&row[4]));
        let (hl, hv, latent_heat) = (
            1e3 * number(&row[5]),
            1e3 * number(&row[6]),
            1e3 * number(&row[7]),
        );
        let liquid = package
            .liquid_water(
                p,
                WaterStateSpec::Saturated(SaturationInput::SaturatedLiquid),
            )
            .unwrap();
        let vapor = package
            .steam_supply(
                p,
                WaterStateSpec::Saturated(SaturationInput::SaturatedVapor),
            )
            .unwrap();
        close(
            "saturation T",
            liquid.temperature().value(),
            t.value(),
            budget("table_temperature_k"),
        );
        assert_eq!(vapor.temperature(), liquid.temperature());
        assert_eq!(liquid.quality(), Some(0.0));
        assert_eq!(vapor.quality(), Some(1.0));
        assert!(liquid.cp_j_kg_k().is_some() && vapor.cp_j_kg_k().is_some());
        for (state, volume, h) in [(liquid, vl, hl), (vapor, vv, hv)] {
            close(
                "saturation density",
                state.density_kg_m3(),
                volume.recip(),
                budget("table_volume_relative") / volume,
            );
            close(
                "saturation h",
                state.enthalpy().value(),
                h,
                budget("table_enthalpy_j_kg"),
            );
        }
        close(
            "latent heat",
            vapor.enthalpy().value() - liquid.enthalpy().value(),
            latent_heat,
            budget("table_enthalpy_j_kg"),
        );
        let x = number(&table["wet_steam_qualification_quality"]);
        let expected_h = (1.0 - x) * hl + x * hv;
        let expected_density = ((1.0 - x) * vl + x * vv).recip();
        let wet = package
            .steam_supply(p, WaterStateSpec::Saturated(SaturationInput::Quality(x)))
            .unwrap();
        assert_eq!(wet.phase(), WaterPhase::WetSteam);
        assert_eq!(wet.quality(), Some(x));
        assert!(wet.cp_j_kg_k().is_none());
        close(
            "wet enthalpy",
            wet.enthalpy().value(),
            expected_h,
            budget("table_enthalpy_j_kg"),
        );
        close(
            "wet density",
            wet.density_kg_m3(),
            expected_density,
            budget("table_volume_relative") * expected_density,
        );
        let wet_ph = package
            .steam_supply(
                p,
                WaterStateSpec::Ph(SpecificEnthalpy::new(expected_h).unwrap()),
            )
            .unwrap();
        assert_eq!(wet_ph.phase(), WaterPhase::WetSteam);
        assert_eq!(wet_ph.temperature(), liquid.temperature());
        close(
            "wet PH quality",
            wet_ph.quality().unwrap(),
            x,
            budget("table_ph_quality_absolute"),
        );
    }
    for row in rows(&table["duties_from_table_3"]) {
        let supply = states[row[0].as_str().unwrap()];
        let return_state = states[row[1].as_str().unwrap()];
        let flow = MassFlow::new(number(&row[2])).unwrap();
        let duty = package
            .duty_to_process_w(supply, return_state, flow)
            .unwrap();
        close(
            "table duty",
            duty,
            number(&row[3]),
            flow.value() * 2.0 * budget("table_enthalpy_j_kg"),
        );
        // Reconstruct return h from duty and the independent supply specification,
        // then invert PH and close the balance with the computed return state.
        let return_h =
            SpecificEnthalpy::new(supply.enthalpy().value() - duty / flow.value()).unwrap();
        let solved = package
            .liquid_water(return_state.pressure(), WaterStateSpec::Ph(return_h))
            .unwrap();
        close(
            "return T from duty",
            solved.temperature().value(),
            return_state.temperature().value(),
            budget("round_trip_temperature_k"),
        );
        let utility_gain = flow.value() * (solved.enthalpy().value() - supply.enthalpy().value());
        close(
            "scaled energy balance",
            (duty + utility_gain) / duty.abs().max(1.0),
            0.0,
            budget("scaled_energy_balance"),
        );
    }
}

#[test]
fn ph_round_trips_cover_saturation_and_envelope_edges() {
    let fixture: Value = serde_json::from_str(REFERENCE).unwrap();
    let budget = |key| number(&fixture["tolerances"][key]);
    let package = WaterUtilityPackage::new().unwrap();
    assert_eq!(
        package.caloric_reference().identifier,
        "iapws-if97-native-mass-v1"
    );
    let [minimum_t, maximum_t] = IF97_TEMPERATURE_RANGE_K;
    let [minimum_p, maximum_p] = IF97_PRESSURE_RANGE_PA;
    for p in [minimum_p, 135_000.0, 680_000.0, 9_750_000.0, maximum_p] {
        let p = Pressure::new(p).unwrap();
        let sat_t = package.saturation_temperature(p).unwrap();
        let sat_p = package.saturation_pressure(sat_t).unwrap();
        close(
            "saturation inversion",
            sat_p.value(),
            p.value(),
            budget("saturation_inverse_relative") * p.value(),
        );
        let sat = sat_t.value();
        for spec in [
            WaterStateSpec::Tp(Temperature::new(minimum_t).unwrap()),
            WaterStateSpec::Tp(Temperature::new(sat - 1e-5).unwrap()),
            WaterStateSpec::Saturated(SaturationInput::SaturatedLiquid),
            WaterStateSpec::Saturated(SaturationInput::Quality(0.35)),
            WaterStateSpec::Saturated(SaturationInput::SaturatedVapor),
            WaterStateSpec::Tp(Temperature::new(sat + 1e-5).unwrap()),
            WaterStateSpec::Tp(Temperature::new(maximum_t).unwrap()),
        ] {
            let original = package.evaluate(p, spec).unwrap();
            let inverse = package
                .evaluate(p, WaterStateSpec::Ph(original.enthalpy()))
                .unwrap();
            assert_eq!(inverse.phase(), original.phase());
            assert_eq!(inverse.pressure(), p);
            close(
                "PH round-trip temperature",
                inverse.temperature().value(),
                original.temperature().value(),
                budget("round_trip_temperature_k"),
            );
            close(
                "PH round-trip h residual",
                inverse.ph_convergence().unwrap().enthalpy_residual_j_kg,
                0.0,
                budget("round_trip_enthalpy_j_kg"),
            );
            if let Some(x) = original.quality() {
                close(
                    "PH round-trip quality",
                    inverse.quality().unwrap(),
                    x,
                    budget("round_trip_quality_absolute"),
                );
                assert_eq!(inverse.ph_convergence().unwrap().iterations, 0);
            } else {
                assert!(inverse.quality().is_none());
            }
        }
    }
}

#[test]
fn rejects_ambiguous_and_unsupported_utility_states() {
    let package = WaterUtilityPackage::new().unwrap();
    let p = Pressure::new(100_000.0).unwrap();
    let saturation = package.saturation_temperature(p).unwrap();
    for t in [
        saturation,
        Temperature::new(saturation.value() + 0.5 * IF97_TP_SATURATION_BAND_K).unwrap(),
    ] {
        assert!(matches!(
            package.evaluate(p, WaterStateSpec::Tp(t)),
            Err(CalculationError::UnsupportedCapability(message)) if message.contains("vapor mass quality")
        ));
    }
    let tp = |t| WaterStateSpec::Tp(Temperature::new(t).unwrap());
    for (p, spec) in [
        (Pressure::new(999.0).unwrap(), tp(300.0)),
        (Pressure::new(16_000_001.0).unwrap(), tp(700.0)),
        (p, tp(273.15)),
        (p, tp(1073.16)),
        (p, WaterStateSpec::Ph(SpecificEnthalpy::new(-1e6).unwrap())),
        (p, WaterStateSpec::Ph(SpecificEnthalpy::new(5e6).unwrap())),
        (p, WaterStateSpec::Saturated(SaturationInput::Quality(-0.1))),
        (p, WaterStateSpec::Saturated(SaturationInput::Quality(1.1))),
    ] {
        assert!(matches!(
            package.evaluate(p, spec),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    assert!(matches!(
        package.evaluate(
            p,
            WaterStateSpec::Saturated(SaturationInput::Quality(f64::NAN))
        ),
        Err(CalculationError::InvalidInput(_))
    ));
    for spec in [
        tp(600.0),
        WaterStateSpec::Saturated(SaturationInput::Quality(0.5)),
    ] {
        assert!(matches!(
            package.liquid_water(p, spec),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    assert!(matches!(
        package.steam_supply(p, tp(300.0)),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
}
