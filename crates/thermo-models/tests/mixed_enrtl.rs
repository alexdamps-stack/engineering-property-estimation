use serde::Deserialize;
use thermo_data::enrtl::mixed::{
    EnrtlElectrostatics, EnrtlInteraction, EnrtlSite, EnrtlSolventProperties, EnrtlSpecies,
    EnrtlSpeciesRole, MixedEnrtlParameters, akula_mea_water_w2,
};
use thermo_models::{MixedEnrtlModel, MixedEnrtlState};
use thermo_types::{CalculationError, ComponentId, MOLAR_GAS_CONSTANT, Pressure, Temperature};

const PRESSURE_PA: f64 = 101_325.0;
const MIXTURE: [f64; 7] = [0.55, 0.18, 0.05, 0.08, 0.02, 0.07, 0.05];

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    temperature_k: f64,
    true_mole_fractions: Vec<f64>,
    g_excess_over_rt: f64,
    ln_activity_coefficients: Vec<f64>,
    molar_excess_enthalpy: f64,
    molar_excess_cp: f64,
}

fn synthetic_parameters() -> MixedEnrtlParameters {
    use EnrtlSite::{IonPair, Molecule};
    use EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
    let mut p = akula_mea_water_w2();
    p.metadata.identifier = "synthetic-mixed-enrtl-eq-a1".into();
    p.metadata.source =
        "Synthetic interactions and solvent properties from the reference recipe".into();
    p.domain.max_ionic_strength_mole_fraction = 0.25;
    let water = Solvent(Some(EnrtlSolventProperties {
        molar_mass_kg_per_mol: 0.01802,
        dielectric: [78.0, 30_500.0, 298.0],
        density_kg_per_m3: [0.0, -0.21, 1005.0],
    }));
    let second = Solvent(Some(EnrtlSolventProperties {
        molar_mass_kg_per_mol: 0.06108,
        dielectric: [33.0, 14_500.0, 298.0],
        density_kg_per_m3: [0.0, -0.31, 1090.0],
    }));
    p.species = [water, second, HenrySolute, Ion(1), Ion(2), Ion(-1), Ion(-1)]
        .into_iter()
        .enumerate()
        .map(|(i, role)| EnrtlSpecies {
            id: ComponentId::new(format!("synthetic-{i}")).unwrap(),
            role,
        })
        .collect();
    p.electrostatics = Some(EnrtlElectrostatics {
        closest_approach: 14.9,
        born_prefactor_k: 27_850.0,
    });
    let sites = [
        Molecule(0),
        Molecule(1),
        Molecule(2),
        IonPair {
            cation: 3,
            anion: 5,
        },
        IonPair {
            cation: 3,
            anion: 6,
        },
        IonPair {
            cation: 4,
            anion: 5,
        },
        IonPair {
            cation: 4,
            anion: 6,
        },
    ];
    p.interactions.clear();
    for (i, &from) in sites.iter().enumerate() {
        for (j, &to) in sites.iter().enumerate() {
            match (from, to) {
                (Molecule(_), Molecule(_)) if i == j => continue,
                (
                    IonPair {
                        cation: ca,
                        anion: aa,
                    },
                    IonPair {
                        cation: cb,
                        anion: ab,
                    },
                ) if ca != cb && aa != ab => continue,
                _ => {}
            }
            let delta = i as f64 - j as f64;
            let sum = (i + j) as f64;
            p.interactions.push(EnrtlInteraction {
                from,
                to,
                alpha: 0.15 + 0.01 * sum,
                a: if i == j {
                    0.0
                } else {
                    0.16 * delta + 0.04 * sum
                },
                b_kelvin: if i.min(j) < 3 { 29.0 * delta } else { 0.0 },
            });
        }
    }
    p
}

fn state(model: &MixedEnrtlModel, t: f64, x: &[f64]) -> MixedEnrtlState {
    model
        .evaluate(
            Temperature::new(t).unwrap(),
            Pressure::new(PRESSURE_PA).unwrap(),
            x,
        )
        .unwrap()
}

fn near(actual: f64, expected: f64, absolute: f64) {
    assert!(
        (actual - expected).abs() <= absolute,
        "actual={actual:.15e}, expected={expected:.15e}, tolerance={absolute:.1e}"
    );
}

#[test]
fn akula_scalar_potential_matches_independent_decimal_calculations() {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../validation/fixtures/mixed-enrtl-akula-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture.cases.len(), 5);
    for case in fixture.cases {
        let parameters = match case.id.as_str() {
            "w2" => akula_mea_water_w2(),
            "synthetic" => synthetic_parameters(),
            _ => panic!("unknown fixture dataset"),
        };
        let model = MixedEnrtlModel::new(parameters).unwrap();
        let result = state(&model, case.temperature_k, &case.true_mole_fractions);
        near(result.g_excess_over_rt, case.g_excess_over_rt, 1e-12);
        near(
            result.molar_excess_enthalpy,
            case.molar_excess_enthalpy,
            1e-7,
        );
        near(result.molar_excess_cp, case.molar_excess_cp, 1e-8);
        assert_eq!(
            result.ln_activity_coefficients.len(),
            case.ln_activity_coefficients.len()
        );
        for (actual, expected) in result
            .ln_activity_coefficients
            .iter()
            .zip(case.ln_activity_coefficients)
        {
            near(actual.unwrap(), expected, 1e-11);
        }
    }
}

#[test]
fn extensive_gibbs_derivatives_close_on_electroneutral_composition_paths() {
    let model = MixedEnrtlModel::new(synthetic_parameters()).unwrap();
    let t = 323.15;
    let at = state(&model, t, &MIXTURE);
    let coefficients: Vec<_> = at
        .ln_activity_coefficients
        .iter()
        .map(|value| value.unwrap())
        .collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    near(dot(&MIXTURE, &coefficients), at.g_excess_over_rt, 1e-12);
    let step = 1e-6;
    for direction in [
        [1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, -2.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0],
    ] {
        let perturbed = |sign| {
            let n: Vec<_> = MIXTURE
                .iter()
                .zip(direction)
                .map(|(x, d)| x + sign * step * d)
                .collect();
            let total: f64 = n.iter().sum();
            let x: Vec<_> = n.into_iter().map(|n| n / total).collect();
            (total, state(&model, t, &x))
        };
        let (low_total, lower) = perturbed(-1.0);
        let (high_total, upper) = perturbed(1.0);
        let derivative = (high_total * upper.g_excess_over_rt - low_total * lower.g_excess_over_rt)
            / (2.0 * step);
        near(derivative, dot(&direction, &coefficients), 2e-8);
        let changes: Vec<_> = upper
            .ln_activity_coefficients
            .iter()
            .zip(lower.ln_activity_coefficients)
            .map(|(high, low)| (high.unwrap() - low.unwrap()) / (2.0 * step))
            .collect();
        near(dot(&MIXTURE, &changes), 0.0, 2e-8);
    }
    let step = 0.005;
    let lower = state(&model, t - step, &MIXTURE);
    let upper = state(&model, t + step, &MIXTURE);
    near(
        at.molar_excess_enthalpy,
        -MOLAR_GAS_CONSTANT * t * t * (upper.g_excess_over_rt - lower.g_excess_over_rt)
            / (2.0 * step),
        2e-6,
    );
    near(
        at.molar_excess_cp,
        (upper.molar_excess_enthalpy - lower.molar_excess_enthalpy) / (2.0 * step),
        2e-6,
    );
}

#[test]
fn pure_solvents_and_charge_balanced_dilution_have_the_declared_limits() {
    let model = MixedEnrtlModel::new(synthetic_parameters()).unwrap();
    for index in 0..2 {
        let mut pure = [0.0; 7];
        pure[index] = 1.0;
        let at = state(&model, 323.15, &pure);
        near(at.g_excess_over_rt, 0.0, 1e-15);
        near(at.molar_excess_enthalpy, 0.0, 1e-13);
        near(at.molar_excess_cp, 0.0, 1e-13);
        near(at.ln_activities[index].unwrap(), 0.0, 1e-15);
        assert!(at.ln_activity_coefficients[3..].iter().all(Option::is_none));
        if index == 0 {
            near(at.ln_activity_coefficients[2].unwrap(), 0.0, 1e-15);
        }
    }
    let salt = |m| {
        let at = state(&model, 323.15, &[1.0 - 2.0 * m, 0.0, 0.0, m, 0.0, m, 0.0]);
        let coeff = at.ln_activity_coefficients;
        let mean = 0.5 * (coeff[3].unwrap() + coeff[5].unwrap());
        assert!(at.ln_water_activity.unwrap() < 0.0);
        mean
    };
    let coarse = salt(1e-8);
    let fine = salt(1e-10);
    assert!(coarse < 0.0 && fine < 0.0);
    near(fine / coarse, 0.1, 0.002);
}

#[test]
fn out_of_domain_and_missing_interactions_are_explicit() {
    let mut missing = synthetic_parameters();
    missing.interactions.pop();
    assert!(matches!(
        MixedEnrtlModel::new(missing),
        Err(CalculationError::MissingParameter(_))
    ));
    let mut missing = synthetic_parameters();
    missing.electrostatics = None;
    assert!(matches!(
        MixedEnrtlModel::new(missing),
        Err(CalculationError::MissingParameter(_))
    ));
    let model = MixedEnrtlModel::new(synthetic_parameters()).unwrap();
    let mut unbalanced = MIXTURE;
    unbalanced[0] -= 0.001;
    unbalanced[3] += 0.001;
    let evaluate = |t, p, x: &[f64]| {
        model.evaluate(Temperature::new(t).unwrap(), Pressure::new(p).unwrap(), x)
    };
    for result in [
        evaluate(323.15, PRESSURE_PA, &unbalanced),
        evaluate(280.0, PRESSURE_PA, &MIXTURE),
        evaluate(323.15, 2.0 * PRESSURE_PA, &MIXTURE),
        evaluate(323.15, PRESSURE_PA, &[0.0, 0.0, 0.8, 0.1, 0.0, 0.1, 0.0]),
    ] {
        assert!(matches!(
            result,
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
}
