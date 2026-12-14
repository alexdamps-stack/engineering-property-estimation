use serde::Deserialize;
use thermo_models::cosmo_sac::{CosmoSac, CosmoSacVariant};
use thermo_types::{CalculationError, ComponentId, Temperature};

#[derive(Deserialize)]
struct Fixture {
    tolerances: Tolerances,
    activity: Vec<Point>,
}

#[derive(Deserialize)]
struct Tolerances {
    ln_gamma: f64,
    h_e_j_mol: f64,
}

#[derive(Deserialize)]
struct Point {
    ids: Vec<String>,
    temperature_k: f64,
    x: Vec<f64>,
    dsp: bool,
    ln_gamma: Vec<f64>,
    h_e_j_mol: f64,
}

fn ids(names: &[&str]) -> Vec<ComponentId> {
    names
        .iter()
        .map(|name| ComponentId::new(*name).unwrap())
        .collect()
}

#[test]
fn matches_independent_ccosmo_and_excess_gibbs_temperature_derivative() {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../validation/fixtures/cosmo-sac-pyscf-v1.json"
    ))
    .unwrap();
    for point in fixture.activity {
        let variant = if point.dsp {
            CosmoSacVariant::PyScf2010WithDispersion
        } else {
            CosmoSacVariant::PyScf2010
        };
        let ids = ids(&point.ids.iter().map(String::as_str).collect::<Vec<_>>());
        let evaluate = |t| {
            CosmoSac::new(variant, Temperature::new(t).unwrap(), &ids)
                .unwrap()
                .ln_activity_coefficients(&point.x)
                .unwrap()
        };
        let actual = evaluate(point.temperature_k);
        for (&a, &b) in actual.iter().zip(&point.ln_gamma) {
            assert!(
                (a - b).abs() <= fixture.tolerances.ln_gamma,
                "{variant:?}, {:?}, T={}, x={:?}: {a} versus {b}",
                point.ids,
                point.temperature_k,
                point.x
            );
        }
        // Use a fourth-order one-sided derivative in 1/T, directed into the
        // supported range at the warm endpoint. The fixture uses a centered
        // derivative of the independently implemented excess Gibbs energy.
        let u = 1.0 / point.temperature_k;
        let du = 2e-7;
        let reduced_g = |logs: &[f64]| point.x.iter().zip(logs).map(|(x, lg)| x * lg).sum::<f64>();
        let mut slope = -25.0 * reduced_g(&actual);
        for (i, coefficient) in [48.0, -36.0, 16.0, -3.0].into_iter().enumerate() {
            slope += coefficient * reduced_g(&evaluate((u + (i + 1) as f64 * du).recip()));
        }
        let h_e = 8.314_462_618_153_24 * slope / (12.0 * du);
        assert!(
            (h_e - point.h_e_j_mol).abs() <= fixture.tolerances.h_e_j_mol,
            "{variant:?}, {:?}: h^E {h_e} versus {}",
            point.ids,
            point.h_e_j_mol
        );
    }
}

#[test]
fn pure_limits_component_order_and_gibbs_duhem() {
    let t = Temperature::new(308.15).unwrap();
    for variant in [
        CosmoSacVariant::PyScf2010,
        CosmoSacVariant::PyScf2010WithDispersion,
    ] {
        let selected = ["methanol", "water", "n-formylmorpholine"];
        let model = CosmoSac::new(variant, t, &ids(&selected)).unwrap();
        let reverse =
            CosmoSac::new(variant, t, &ids(&[selected[2], selected[1], selected[0]])).unwrap();
        let x = [0.2, 0.3, 0.5];
        let dx = 1e-5;
        let eval = |x: [f64; 3]| model.ln_activity_coefficients(&x).unwrap();
        let actual = eval(x);
        let other_order = reverse
            .ln_activity_coefficients(&[x[2], x[1], x[0]])
            .unwrap();
        for i in 0..3 {
            let mut pure = [0.0; 3];
            pure[i] = 1.0;
            assert!(eval(pure)[i].abs() < 1e-10);
            assert!((actual[i] - other_order[2 - i]).abs() < 1e-10);
        }
        let plus = eval([x[0] + dx, x[1] - dx, x[2]]);
        let minus = eval([x[0] - dx, x[1] + dx, x[2]]);
        let gibbs_duhem = (0..3)
            .map(|i| x[i] * (plus[i] - minus[i]) / (2.0 * dx))
            .sum::<f64>();
        assert!(gibbs_duhem.abs() < 1e-8, "{variant:?}: {gibbs_duhem}");
    }
}

#[test]
fn rejects_unknown_profiles_missing_dispersion_and_out_of_scope_inputs() {
    let t = Temperature::new(308.15).unwrap();
    let base = CosmoSacVariant::PyScf2010;
    let dsp = CosmoSacVariant::PyScf2010WithDispersion;
    assert!(
        matches!(CosmoSac::new(dsp, t, &ids(&["benzene", "sulfolane"])),
        Err(CalculationError::MissingParameter(message)) if message.contains("sulfolane"))
    );
    assert!(matches!(
        CosmoSac::new(base, t, &ids(&["toluene"])),
        Err(CalculationError::MissingParameter(_))
    ));
    assert!(matches!(
        CosmoSac::new(base, Temperature::new(380.0).unwrap(), &ids(&["water"])),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    let model = CosmoSac::new(base, t, &ids(&["water", "methanol"])).unwrap();
    for invalid in [&[][..], &[0.2, 0.2], &[-0.1, 1.1], &[f64::NAN, 0.0]] {
        assert!(matches!(
            model.ln_activity_coefficients(invalid),
            Err(CalculationError::InvalidInput(_))
        ));
    }
}
