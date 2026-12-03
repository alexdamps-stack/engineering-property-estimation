use property_packages::{AqueousGlycol, GlycolKind, GlycolState};
use serde_json::Value;
use thermo_types::{CalculationError, InputError, MassFlow, Pressure, Temperature, ValidityStatus};

const REPRODUCTION: &str =
    include_str!("../../../validation/fixtures/aqueous-glycol-reproduction-v1.json");
const QUALIFICATION: &str =
    include_str!("../../../validation/fixtures/aqueous-glycol-qualification-v1.json");
const GLYCOLS: [GlycolKind; 2] = [GlycolKind::EthyleneGlycol, GlycolKind::PropyleneGlycol];

fn kind(value: &Value) -> GlycolKind {
    match value["glycol"].as_str().unwrap() {
        "ethylene_glycol" => GlycolKind::EthyleneGlycol,
        "propylene_glycol" => GlycolKind::PropyleneGlycol,
        other => panic!("unexpected glycol: {other}"),
    }
}

fn number(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap()
}

fn values(value: &Value) -> impl Iterator<Item = f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
}

fn state(coolant: AqueousGlycol, t: f64, p: f64) -> GlycolState {
    coolant
        .state_tp(Temperature::new(t).unwrap(), Pressure::new(p).unwrap())
        .unwrap()
}

fn close(label: &str, actual: f64, expected: f64, atol: f64, rtol: f64) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= atol + rtol * expected.abs(),
        "{label}: actual={actual}, expected={expected}, atol={atol}, rtol={rtol}"
    );
}

#[test]
fn reproduces_pinned_formulations() {
    let fixture: Value = serde_json::from_str(REPRODUCTION).unwrap();
    let points = fixture["states"].as_array().unwrap();
    assert_eq!(points.len(), 75);
    for point in points {
        let glycol = kind(point);
        let w = number(point, "glycol_mass_fraction");
        let coolant = AqueousGlycol::new(glycol, w).unwrap();
        let t = number(point, "temperature_k");
        let p = number(point, "pressure_pa");
        let result = state(coolant, t, p);
        assert_eq!(result.glycol, glycol);
        assert_eq!(result.glycol_mass_fraction, w);
        assert_eq!(result.temperature.value(), t);
        assert_eq!(result.pressure.value(), p);
        assert_eq!(result.validity, ValidityStatus::WithinDeclaredDomain);
        assert_eq!(
            result.data.identifier,
            match glycol {
                GlycolKind::EthyleneGlycol => "coolprop-incomp-MEG",
                GlycolKind::PropyleneGlycol => "coolprop-incomp-MPG",
            }
        );
        for (field, actual, atol) in [
            ("density_kg_per_m3", result.density_kg_per_m3, 1e-9),
            ("enthalpy_j_per_kg", result.enthalpy_j_per_kg, 1e-6),
            ("cp_j_per_kg_k", result.cp_j_per_kg_k, 5e-6),
            (
                "dynamic_viscosity_pa_s",
                result.dynamic_viscosity_pa_s,
                1e-12,
            ),
            (
                "thermal_conductivity_w_per_m_k",
                result.thermal_conductivity_w_per_m_k,
                1e-10,
            ),
        ] {
            close(field, actual, number(point, field), atol, 2e-10);
        }
    }

    let freezing = fixture["freezing"].as_array().unwrap();
    assert_eq!(freezing.len(), 6);
    for point in freezing {
        let coolant =
            AqueousGlycol::new(kind(point), number(point, "glycol_mass_fraction")).unwrap();
        close(
            "freezing temperature",
            coolant.freezing_temperature_k(),
            number(point, "freezing_temperature_k"),
            1e-10,
            0.0,
        );
    }
}

#[test]
fn independent_measurements_and_coolant_heat_balance() {
    let f: Value = serde_json::from_str(QUALIFICATION).unwrap();
    let tsurko = &f["tsurko_2026"];
    let limits = &f["qualification_limits"];
    let p = number(tsurko, "pressure_pa");
    let mass_flow = MassFlow::new(2.5).unwrap();
    for solution in tsurko["solutions"].as_array().unwrap() {
        let mw = number(solution, "molar_mass_g_per_mol") / 1000.0;
        let glycol_mass = mw * number(solution, "molality_mol_per_kg_water");
        let glycol = AqueousGlycol::new(kind(solution), glycol_mass / (1.0 + glycol_mass));
        if solution["extension_only"].as_bool() == Some(true) {
            outside(glycol.unwrap_err(), "glycol mass fraction");
            continue;
        }
        let coolant = glycol.unwrap();
        close(
            "measured freezing point",
            coolant.freezing_temperature_k(),
            273.15 + number(solution, "freezing_temperature_c"),
            number(limits, "freezing_absolute_k"),
            0.0,
        );
        for ((t, rho), mu) in values(&tsurko["temperature_c"])
            .zip(values(&solution["density_g_per_cm3"]))
            .zip(values(&solution["viscosity_mpa_s"]))
        {
            let result = state(coolant, t + 273.15, p);
            close(
                "measured density",
                result.density_kg_per_m3,
                rho * 1000.0,
                0.0,
                number(limits, "density_relative"),
            );
            close(
                "measured viscosity",
                result.dynamic_viscosity_pa_s,
                mu * 0.001,
                0.0,
                number(limits, "viscosity_relative"),
            );
        }

        let calorimetry: Vec<_> = values(&tsurko["calorimetry_temperature_c"])
            .zip(values(&solution["cp_j_per_g_k"]))
            .map(|(t, cp)| (t, cp * 1000.0, state(coolant, t + 273.15, p)))
            .collect();
        for (_, cp, result) in &calorimetry {
            close(
                "measured Cp",
                result.cp_j_per_kg_k,
                *cp,
                0.0,
                number(limits, "cp_relative"),
            );
        }
        let mut integrated_h = 0.0;
        for pair in calorimetry.windows(2) {
            let [(t_s, cp_s, supply), (t_r, cp_r, return_state)] = pair else {
                unreachable!("window size is 2");
            };
            let integrated_delta_h = (t_r - t_s) * (cp_s + cp_r) / 2.0;
            integrated_h += integrated_delta_h;
            close(
                "enthalpy from measured Cp",
                return_state.enthalpy_j_per_kg,
                integrated_h,
                0.0,
                number(limits, "enthalpy_difference_relative"),
            );
            let duty =
                mass_flow.value() * (return_state.enthalpy_j_per_kg - supply.enthalpy_j_per_kg);
            close(
                "duty into coolant (W)",
                duty,
                mass_flow.value() * integrated_delta_h,
                0.0,
                number(limits, "duty_relative"),
            );
            assert!(duty > 0.0);
        }
    }
    for references in f["conductivity"].as_array().unwrap() {
        let coolant =
            AqueousGlycol::new(kind(references), number(references, "glycol_mass_fraction"))
                .unwrap();
        for sample in references["samples"].as_array().unwrap() {
            let t = sample[0].as_f64().unwrap();
            let k = sample[1].as_f64().unwrap();
            let result = state(coolant, t, number(references, "pressure_pa"));
            close(
                "measured conductivity",
                result.thermal_conductivity_w_per_m_k,
                k,
                0.0,
                number(limits, "conductivity_relative"),
            );
        }
    }
}

fn outside(error: CalculationError, field: &str) {
    let CalculationError::OutsideValidityDomain(message) = error else {
        panic!("expected domain error, got {error}");
    };
    assert!(message.contains(field), "{message}");
}

#[test]
fn checks_bounds_and_freezing_margin() {
    for kind in GLYCOLS {
        let [w_min, w_max] = kind.mass_fraction_range();
        for w in [w_min, w_max] {
            AqueousGlycol::new(kind, w).unwrap();
        }
        for w in [0.0, w_min - 1e-5, w_max + 1e-5, 1.0] {
            outside(
                AqueousGlycol::new(kind, w).unwrap_err(),
                "glycol mass fraction",
            );
        }
        assert_eq!(
            AqueousGlycol::new(kind, f64::NAN).unwrap_err(),
            CalculationError::InvalidInput(InputError::NonFinite("glycol mass fraction"))
        );
        let coolant = AqueousGlycol::new(kind, 0.25).unwrap();
        let p = Pressure::new(100_000.0).unwrap();
        let freeze = coolant.freezing_temperature_k();
        let margin = AqueousGlycol::FREEZING_MARGIN_K;
        for t in [freeze - 0.01, freeze, freeze + 0.01, freeze + margin] {
            outside(
                coolant
                    .state_tp(Temperature::new(t).unwrap(), p)
                    .unwrap_err(),
                "freezing limit",
            );
        }
        state(coolant, freeze + margin + 0.0001, p.value());

        let [t_min, t_max] = AqueousGlycol::TEMPERATURE_RANGE_K;
        for t in [t_min - 0.01, t_max + 0.01] {
            outside(
                coolant
                    .state_tp(Temperature::new(t).unwrap(), p)
                    .unwrap_err(),
                "temperature (K)",
            );
        }
        let [p_min, p_max] = AqueousGlycol::PRESSURE_RANGE_PA;
        for p in [p_min - 1.0, p_max + 1.0] {
            outside(
                coolant
                    .state_tp(Temperature::new(t_max).unwrap(), Pressure::new(p).unwrap())
                    .unwrap_err(),
                "absolute pressure (Pa)",
            );
        }
    }
}

#[test]
fn cp_is_the_enthalpy_derivative_at_fixed_pressure() {
    for kind in GLYCOLS {
        let coolant = AqueousGlycol::new(kind, 0.30).unwrap();
        let p_ref = AqueousGlycol::REFERENCE_PRESSURE_PA;
        let t_ref = AqueousGlycol::REFERENCE_TEMPERATURE_K;
        close(
            "enthalpy zero",
            state(coolant, t_ref, p_ref).enthalpy_j_per_kg,
            0.0,
            1e-10,
            0.0,
        );
        let p = 450_000.0;
        let t = 310.0;
        let dt = 0.005;
        let upper = state(coolant, t + dt, p);
        let lower = state(coolant, t - dt, p);
        let calculated = (upper.enthalpy_j_per_kg - lower.enthalpy_j_per_kg) / (2.0 * dt);
        close(
            "dh/dT at constant p",
            calculated,
            state(coolant, t, p).cp_j_per_kg_k,
            1e-6,
            1e-8,
        );
    }
}
