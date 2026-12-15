use property_packages::{FlowsheetPackage, RefrigerantPackage, RootSelection, SaturationKind};
use serde::Deserialize;

#[derive(Deserialize)]
struct References {
    saturation: Vec<Row>,
    single_phase: Vec<SinglePhase>,
}
#[derive(Deserialize)]
struct SinglePhase {
    component: String,
    temperature_k: f64,
    pressure_pa: f64,
    density_kg_m3: f64,
    enthalpy_j_mol: f64,
    entropy_j_mol_k: f64,
    cp_j_mol_k: f64,
    cv_j_mol_k: f64,
    speed_m_s: f64,
}
#[derive(Deserialize)]
struct Row {
    component: String,
    temperature_k: f64,
    pressure_pa: f64,
    density_kg_m3: [f64; 2],
    cp_j_mol_k: [f64; 2],
    latent_j_mol: f64,
}

fn package(id: &str) -> RefrigerantPackage {
    RefrigerantPackage::new(&[id.into()], RefrigerantPackage::TEMPERATURE_RANGE_K).unwrap()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-7 * expected.abs().max(1.),
        "{actual} vs {expected}"
    );
}

fn references() -> References {
    serde_json::from_str(include_str!(
        "../../../validation/refrigerants/heos-v1.json"
    ))
    .unwrap()
}

// At fixed T and density, pressure and caloric quantities scale with R.
// Gao (2023) and HEOS 8.1.0 use different R for ammonia.
fn reference_scale(id: &str) -> f64 {
    match id {
        "ammonia" => 8.314_462_618 / 8.314_459_8,
        "carbon-dioxide" => 1.,
        _ => panic!("Unknown refrigerant {id}"),
    }
}

#[test]
fn heos_single_phase_and_caloric_datum() {
    for row in references().single_phase {
        let model = package(&row.component);
        let scale = reference_scale(&row.component);
        let state = model
            .tp(&[1.], row.temperature_k, row.pressure_pa * scale)
            .unwrap();
        assert_eq!(state.phases.len(), 1);
        let point = &state.phases[0].state;
        close(point.mass_density, row.density_kg_m3);
        close(point.enthalpy, row.enthalpy_j_mol * scale);
        close(point.entropy, row.entropy_j_mol_k * scale);
        close(point.cp, row.cp_j_mol_k * scale);
        close(point.cv.unwrap(), row.cv_j_mol_k * scale);
        close(point.speed_of_sound.unwrap(), row.speed_m_s * scale.sqrt());
    }
}

#[test]
fn heos_coexistence_and_quality_round_trips() {
    for row in references().saturation {
        let model = package(&row.component);
        let x = &[1.];
        let t = row.temperature_k;
        let sat = model
            .saturation_pressure(x, t, SaturationKind::Bubble)
            .unwrap();
        let p = sat.pressure_pa;
        let scale = reference_scale(&row.component);
        close(p, row.pressure_pa * scale);
        assert!(sat.max_ln_fugacity_residual < 1e-9);
        close(model.k_values(x, x, t, p).unwrap()[0], 1.);
        close(
            sat.vapor.enthalpy - sat.liquid.enthalpy,
            row.latent_j_mol * scale,
        );
        close(
            t * (sat.vapor.entropy - sat.liquid.entropy),
            row.latent_j_mol * scale,
        );
        for (i, phase) in [&sat.liquid, &sat.vapor].into_iter().enumerate() {
            close(phase.mass_density, row.density_kg_m3[i]);
            close(phase.cp, row.cp_j_mol_k[i] * scale);
        }
        close(
            model
                .saturation_temperature(x, p, SaturationKind::Dew)
                .unwrap()
                .temperature_k,
            t,
        );
        assert!(model.tp(x, t, p).is_err());
        close(
            model
                .homogeneous(x, t, p, RootSelection::LargestVolume)
                .unwrap()
                .enthalpy,
            sat.vapor.enthalpy,
        );
        close(
            model
                .homogeneous(x, t, p, RootSelection::SmallestVolume)
                .unwrap()
                .enthalpy,
            sat.liquid.enthalpy,
        );
        for q in [0., 1e-6, 0.35, 1. - 1e-6, 1.] {
            let h = (1. - q) * sat.liquid.enthalpy + q * sat.vapor.enthalpy;
            let s = (1. - q) * sat.liquid.entropy + q * sat.vapor.entropy;
            for state in [model.ph(x, p, h).unwrap(), model.ps(x, p, s).unwrap()] {
                close(state.temperature_k, t);
                close(state.vapor_fraction().unwrap(), q);
                close(state.enthalpy(), h);
                close(state.entropy(), s);
                assert_eq!(state.phases.len(), if q == 0. || q == 1. { 1 } else { 2 });
            }
        }
    }
}

#[test]
fn exterior_root_and_caloric_inversion() {
    for (id, pressures) in [
        (
            "carbon-dioxide",
            [550000., 682000., 2e6, 7.2e6, 7.6e6, 9e6, 14e6],
        ),
        (
            "ammonia",
            [30000., 182000., 290000., 1e6, 2.13e6, 4e6, 5.1e6],
        ),
    ] {
        let model = package(id);
        for p in pressures {
            for t in [
                220., 223.15, 243.15, 267., 290., 303.15, 303.9, 304.1282, 308.15, 360., 385.,
                405.56, 500.,
            ] {
                let state = model.tp(&[1.], t, p).unwrap();
                for back in [
                    model.ph(&[1.], p, state.enthalpy()),
                    model.ps(&[1.], p, state.entropy()),
                ] {
                    let result = back.unwrap_or_else(|e| panic!("{id} {p} Pa {t} K: {e}"));
                    close(result.temperature_k, t);
                    close(
                        result.phases[0].state.mass_density,
                        state.phases[0].state.mass_density,
                    );
                }
            }
        }
    }
}

#[test]
fn helmholtz_derivative_identities() {
    for (id, t, p) in [
        ("ammonia", 298.15, 1.55e6),
        ("ammonia", 268.15, 2.9e5),
        ("carbon-dioxide", 308.15, 9e6),
        ("carbon-dioxide", 240., 2e6),
    ] {
        let model = package(id);
        let phase = |t, p| {
            model
                .homogeneous(&[1.], t, p, RootSelection::MinimumGibbs)
                .unwrap()
        };
        let state = phase(t, p);
        let dt = 0.001;
        let hot = phase(t + dt, p);
        let cold = phase(t - dt, p);
        close((hot.enthalpy - cold.enthalpy) / (2. * dt), state.cp);
        close(t * (hot.entropy - cold.entropy) / (2. * dt), state.cp);
        let gas_constant = p * state.molar_volume / (t * state.compressibility);
        let derivative =
            (hot.ln_fugacity_coefficients[0] - cold.ln_fugacity_coefficients[0]) / (2. * dt);
        close(-gas_constant * t * t * derivative, state.residual_enthalpy);
        let dp = p * 1e-5;
        let plus = model.ps(&[1.], p + dp, state.entropy).unwrap();
        let minus = model.ps(&[1.], p - dp, state.entropy).unwrap();
        let density_change = plus.phases[0].state.mass_density - minus.phases[0].state.mass_density;
        let sound = (2. * dp / density_change).sqrt();
        assert!((sound / state.speed_of_sound.unwrap() - 1.).abs() < 1e-5);
    }
}

#[test]
fn rejects_unsupported_states() {
    let model = package("carbon-dioxide");
    assert!(
        RefrigerantPackage::new(&["carbon-dioxide".into(), "ammonia".into()], [220., 500.])
            .is_err()
    );
    for x in [&[][..], &[0.9], &[f64::NAN], &[1., 0.]] {
        assert!(model.tp(x, 260., 1e6).is_err());
    }
    for p in [1e5, 7.3773e6, 15e6, f64::NAN] {
        assert!(model.tp(&[1.], 310., p).is_err());
    }
    assert!(model.tp(&[1.], 215., 1e6).is_err());
    assert!(model.ph(&[1.], 2e6, 1e9).is_err());
    assert!(model.ps(&[1.], 2e6, f64::NAN).is_err());
    assert!(model.k_values(&[1.], &[1.], 308.15, 9e6).is_err());
    assert!(model.k_values(&[1.], &[1.], 240., 2e6).is_err());
    assert!(model.formation_components().is_err());
    let gas = model.tp(&[1.], 308.15, 9e6).unwrap();
    assert!(matches!(
        model.transport(&gas.phases[0]),
        Err(thermo_types::CalculationError::UnsupportedCapability(_))
    ));
    assert!(
        model
            .homogeneous(&[1.], 240., 2e6, RootSelection::LargestVolume)
            .is_err()
    );
    let warm = RefrigerantPackage::new(&["carbon-dioxide".into()], [310., 440.]).unwrap();
    assert!(warm.saturation_temperature_interval().is_err());
    assert!(
        warm.saturation_pressure(&[1.], 300., SaturationKind::Dew)
            .is_err()
    );
    assert!(warm.ph(&[1.], 9e6, gas.enthalpy()).is_err());
    assert!(
        model
            .saturation_temperature(&[1.], 9e6, SaturationKind::Dew)
            .is_err()
    );
    assert!(
        model
            .saturation_pressure(&[1.], 310., SaturationKind::Bubble)
            .is_err()
    );
}
