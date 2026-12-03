use property_packages::utility_air::{
    DRY_AIR_MOLAR_MASS_KG_PER_MOL, DryAirPackage, HumidAirDewPoint, HumidAirPackage,
    HumidAirProperties, MOIST_AIR_DRY_MOLAR_MASS_KG_PER_MOL, MoistureSpec,
};
use serde_json::Value;
use thermo_types::{CalculationError, InputError, Pressure, Temperature, ValidityStatus};

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../validation/fixtures/utility-humid-air-v1.json"
    ))
    .unwrap()
}

fn check(fixture: &Value, key: &str, actual: f64, expected: f64) {
    let budget = &fixture["tolerances"][key];
    let atol = budget[0].as_f64().unwrap();
    let rtol = budget[1].as_f64().unwrap();
    assert!(
        (actual - expected).abs() <= atol + rtol * expected.abs(),
        "{key}: {actual} vs {expected}"
    );
}

fn properties(t: f64, p: f64, moisture: MoistureSpec) -> HumidAirProperties {
    let state = HumidAirPackage
        .state(
            Temperature::new(t).unwrap(),
            Pressure::new(p).unwrap(),
            moisture,
        )
        .unwrap();
    assert_eq!(
        state.provenance.validity,
        ValidityStatus::WithinDeclaredDomain
    );
    assert_eq!(
        state.provenance.caloric_reference.identifier,
        "ashrae-273.15K-dry-air-iapws-water-v1"
    );
    state.properties
}

#[test]
fn ashrae_saturated_and_dry_air_table_2() {
    let reference = fixture();
    let table = &reference["table_2"];
    let p = table["p_Pa"].as_f64().unwrap();
    for row in table["rows"].as_array().unwrap() {
        let value = |i: usize| row[i].as_f64().unwrap();
        let t = value(0);
        let dry = properties(t, p, MoistureSpec::HumidityRatio(0.0));
        let sat = properties(t, p, MoistureSpec::RelativeHumidity(1.0));
        check(
            &reference,
            "table_w",
            sat.humidity_ratio_kg_per_kg_dry_air,
            value(1),
        );
        check(
            &reference,
            "table_v_m3_per_kg_dry_air",
            dry.volume_m3_per_kg_dry_air,
            value(2),
        );
        check(
            &reference,
            "table_v_m3_per_kg_dry_air",
            sat.volume_m3_per_kg_dry_air,
            value(3),
        );
        check(
            &reference,
            "table_h_J_per_kg_dry_air",
            dry.enthalpy_j_per_kg_dry_air,
            value(4),
        );
        check(
            &reference,
            "table_h_J_per_kg_dry_air",
            sat.enthalpy_j_per_kg_dry_air,
            value(5),
        );
        assert_eq!(dry.dew_point, HumidAirDewPoint::Dry);
        assert_eq!(dry.water_mole_fraction, 0.0);
        assert_eq!(dry.relative_humidity, 0.0);
        assert_eq!(sat.dew_point, HumidAirDewPoint::LiquidWater(sat.dry_bulb));
        assert_eq!(
            sat.saturation_humidity_ratio_kg_per_kg_dry_air,
            sat.humidity_ratio_kg_per_kg_dry_air
        );
        assert!(sat.saturation_enhancement_factor > 1.0);
        // Invert the independently published saturation W at a warmer dry bulb.
        // Interior rows avoid asking for dew points just beyond a domain edge
        // because of the source's printed humidity-ratio rounding.
        if t > 278.15 && t < 323.15 {
            let warmer = properties(323.15, p, MoistureSpec::HumidityRatio(value(1)));
            let HumidAirDewPoint::LiquidWater(dew) = warmer.dew_point else {
                panic!("table humidity ratio should have a qualified dew point");
            };
            check(&reference, "table_dew_K", dew.value(), t);
        }
    }
}

#[test]
fn ashrae_chart_dew_and_cross_input_agreement() {
    let reference = fixture();
    for row in reference["chart_rows"].as_array().unwrap() {
        let number = |name: &str| row[name].as_f64().unwrap();
        let (t, p) = (number("T_K"), number("p_Pa"));
        let w = number("W");
        let state = properties(t, p, MoistureSpec::HumidityRatio(w));
        let HumidAirDewPoint::LiquidWater(dew) = state.dew_point else {
            panic!("chart point should have a liquid-water dew point within the envelope");
        };
        check(
            &reference,
            "chart_rh",
            state.relative_humidity,
            number("rh"),
        );
        check(
            &reference,
            "chart_v_m3_per_kg_dry_air",
            state.volume_m3_per_kg_dry_air,
            number("v"),
        );
        if let Some(expected_h) = row["h"].as_f64() {
            check(
                &reference,
                "chart_h_J_per_kg_dry_air",
                state.enthalpy_j_per_kg_dry_air,
                expected_h,
            );
        }
        for moisture in [
            MoistureSpec::DewPoint(dew),
            MoistureSpec::RelativeHumidity(state.relative_humidity),
        ] {
            let other = properties(t, p, moisture);
            assert!((other.humidity_ratio_kg_per_kg_dry_air - w).abs() < 1e-12);
            assert!(
                (other.enthalpy_j_per_kg_dry_air - state.enthalpy_j_per_kg_dry_air).abs() < 1e-6
            );
        }
    }
}

#[test]
fn humid_dry_limit_matches_dry_air_sensible_differences() {
    let p = Pressure::new(101_325.0).unwrap();
    let t1 = 283.15;
    let t2 = 323.15;
    let native = |t| {
        DryAirPackage
            .tp(Temperature::new(t).unwrap(), p)
            .unwrap()
            .properties
    };
    let dry1 = native(t1);
    let dry2 = native(t2);
    let humid1 = properties(t1, p.value(), MoistureSpec::RelativeHumidity(0.0));
    let humid2 = properties(t2, p.value(), MoistureSpec::RelativeHumidity(0.0));
    // Compare differences on the same molar-mass basis. The humid model
    // retains only B and C of the full Helmholtz EOS and uses RP-1485's R.
    let adjust = MOIST_AIR_DRY_MOLAR_MASS_KG_PER_MOL / DRY_AIR_MOLAR_MASS_KG_PER_MOL;
    let dh_dry = dry2.enthalpy_j_per_kg - dry1.enthalpy_j_per_kg;
    let dh_humid = humid2.enthalpy_j_per_kg_dry_air - humid1.enthalpy_j_per_kg_dry_air;
    assert!((dh_dry - dh_humid * adjust).abs() < 0.5);
    assert!((dry2.density_kg_per_m3 - humid2.humid_air_density_kg_per_m3 / adjust).abs() < 2e-5);
}

#[test]
fn unchanged_temperature_preserves_the_validated_inlet() {
    let t = Temperature::new(283.15).unwrap();
    let p = Pressure::new(101_325.0).unwrap();
    let moisture = MoistureSpec::HumidityRatio(0.002331);
    let inlet = HumidAirPackage.state(t, p, moisture).unwrap();
    let cooling = HumidAirPackage
        .cool_at_constant_pressure(t, p, moisture, t)
        .unwrap();
    assert_eq!(cooling.inlet, inlet);
    assert_eq!(cooling.outlet, inlet);
    assert_eq!(cooling.heat_removed_j_per_kg_dry_air, 0.0);
    assert_eq!(cooling.condensate, None);

    for (temperature, pressure, moisture) in [
        (Temperature::new(277.15).unwrap(), p, moisture),
        (t, Pressure::new(101_326.0).unwrap(), moisture),
        (t, p, MoistureSpec::HumidityRatio(0.02)),
    ] {
        assert!(matches!(
            HumidAirPackage.cool_at_constant_pressure(temperature, pressure, moisture, temperature),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}

#[test]
fn ashrae_coil_balances_water_and_energy_through_saturation() {
    let reference = fixture();
    let case = &reference["cooling_example_3"];
    let number = |name: &str| case[name].as_f64().unwrap();
    let inlet_t = Temperature::new(number("T_in_K")).unwrap();
    let outlet_t = Temperature::new(number("T_out_K")).unwrap();
    let p = Pressure::new(number("p_Pa")).unwrap();
    let rh = MoistureSpec::RelativeHumidity(number("rh_in"));

    let sensible = HumidAirPackage
        .cool_at_constant_pressure(inlet_t, p, rh, Temperature::new(298.15).unwrap())
        .unwrap();
    assert!(sensible.condensate.is_none());
    assert!(sensible.heat_removed_j_per_kg_dry_air > 0.0);
    assert!(
        (sensible.inlet.properties.humidity_ratio_kg_per_kg_dry_air
            - sensible.outlet.properties.humidity_ratio_kg_per_kg_dry_air)
            .abs()
            < 1e-14
    );
    let coil = HumidAirPackage
        .cool_at_constant_pressure(inlet_t, p, rh, outlet_t)
        .unwrap();
    let inlet = coil.inlet.properties;
    let outlet = coil.outlet.properties;
    let drain = coil.condensate.unwrap();
    assert_eq!(outlet.relative_humidity, 1.0);
    assert_eq!(drain.temperature, outlet_t);
    assert_eq!(drain.pressure, p);
    let mdot_dry = number("volume_rate_in_m3_per_s") / inlet.volume_m3_per_kg_dry_air;
    let water_in = mdot_dry * inlet.humidity_ratio_kg_per_kg_dry_air;
    let vapor_out = mdot_dry * outlet.humidity_ratio_kg_per_kg_dry_air;
    let liquid_out = mdot_dry * drain.mass_kg_per_kg_dry_air;
    let enthalpy_in = mdot_dry * inlet.enthalpy_j_per_kg_dry_air;
    let enthalpy_out =
        mdot_dry * outlet.enthalpy_j_per_kg_dry_air + liquid_out * drain.enthalpy_j_per_kg_water;
    let q = mdot_dry * coil.heat_removed_j_per_kg_dry_air;
    assert!(liquid_out > 0.0);
    assert!((water_in - vapor_out - liquid_out).abs() <= 1e-8 * water_in);
    assert!((enthalpy_in - enthalpy_out - q).abs() <= 2e-9 * enthalpy_in);
    check(
        &reference,
        "chart_w",
        inlet.humidity_ratio_kg_per_kg_dry_air,
        number("W_in"),
    );
    check(
        &reference,
        "chart_w",
        outlet.humidity_ratio_kg_per_kg_dry_air,
        number("W_out"),
    );
    check(
        &reference,
        "chart_h_J_per_kg_dry_air",
        inlet.enthalpy_j_per_kg_dry_air,
        number("h_in"),
    );
    check(
        &reference,
        "chart_h_J_per_kg_dry_air",
        outlet.enthalpy_j_per_kg_dry_air,
        number("h_out_chart"),
    );
    check(
        &reference,
        "chart_v_m3_per_kg_dry_air",
        inlet.volume_m3_per_kg_dry_air,
        number("v_in"),
    );
    check(
        &reference,
        "drain_h_J_per_kg_water",
        drain.enthalpy_j_per_kg_water,
        reference["condensate"]["h_J_per_kg_water"]
            .as_f64()
            .unwrap(),
    );
    check(&reference, "coil_Q_W", q, number("heat_removed_W"));
}

#[test]
fn rejects_invalid_inputs_and_preserves_a_very_dry_gas_state() {
    let dry_bulb = Temperature::new(298.15).unwrap();
    let pressure = Pressure::new(101_325.0).unwrap();
    let calculate = |moisture| HumidAirPackage.state(dry_bulb, pressure, moisture);
    assert!(matches!(
        calculate(MoistureSpec::RelativeHumidity(f64::from_bits(1))),
        Err(CalculationError::InvalidInput(InputError::NumericalRange))
    ));
    for input in [
        MoistureSpec::HumidityRatio(f64::INFINITY),
        MoistureSpec::RelativeHumidity(f64::NAN),
    ] {
        assert!(matches!(
            calculate(input),
            Err(CalculationError::InvalidInput(InputError::NonFinite(_)))
        ));
    }
    for input in [
        MoistureSpec::HumidityRatio(-0.001),
        MoistureSpec::RelativeHumidity(-0.5),
    ] {
        assert!(matches!(
            calculate(input),
            Err(CalculationError::InvalidInput(InputError::Negative(_)))
        ));
    }
    for input in [
        MoistureSpec::HumidityRatio(0.2),
        MoistureSpec::RelativeHumidity(1.01),
        MoistureSpec::DewPoint(Temperature::new(299.0).unwrap()),
        MoistureSpec::DewPoint(Temperature::new(275.0).unwrap()),
    ] {
        assert!(matches!(
            calculate(input),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    for (t, p) in [
        (278.14, 101_325.0),
        (323.16, 101_325.0),
        (298.15, 84_539.0),
        (298.15, 101_326.0),
    ] {
        assert!(matches!(
            HumidAirPackage.state(
                Temperature::new(t).unwrap(),
                Pressure::new(p).unwrap(),
                MoistureSpec::RelativeHumidity(0.5)
            ),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    assert_eq!(
        calculate(MoistureSpec::HumidityRatio(1e-6))
            .unwrap()
            .properties
            .dew_point,
        HumidAirDewPoint::BelowDomain,
    );
}
