//! Run with cargo run --release -p thermo-models --example cosmo_screen.
//! Bounded equilibrium comparisons, with an explicit two-liquid assumption.

use serde::Deserialize;
use std::collections::BTreeMap;
use thermo_data::LiquidDatabase;
use thermo_models::cosmo_sac::{CosmoSac, CosmoSacVariant};
use thermo_models::{NrtlModel, NrtlParameters};
use thermo_types::{CalculationError, ComponentId, Temperature, ValidityStatus};

#[path = "cosmo_screen/contact.rs"]
mod contact;
#[path = "cosmo_screen/cpme.rs"]
mod cpme;

#[derive(Deserialize)]
struct Measurements {
    cases: Vec<Extraction>,
}

#[derive(Deserialize)]
struct Extraction {
    solvent: String,
    temperature_k: f64,
    solvent_molar_mass_g_mol: f64,
    extract_benzene: f64,
    extract_solvent: f64,
    raffinate_benzene: f64,
    raffinate_solvent: f64,
}

#[derive(Deserialize)]
struct FurfuralMeasurements {
    solute_molar_mass_g_mol: f64,
    water_molar_mass_g_mol: f64,
    cases: Vec<FurfuralContact>,
}

#[derive(Deserialize)]
struct FurfuralContact {
    solvent: String,
    temperature_k: f64,
    solvent_molar_mass_g_mol: f64,
    extract_mass_fractions: [f64; 3],
    raffinate_mass_fractions: [f64; 3],
}

const VARIANTS: [CosmoSacVariant; 2] = [
    CosmoSacVariant::PyScf2010,
    CosmoSacVariant::PyScf2010WithDispersion,
];

fn normalize<const N: usize>(values: [f64; N]) -> [f64; N] {
    let sum: f64 = values.iter().sum();
    values.map(|value| value / sum)
}

fn extract_metrics(raffinate: [f64; 3], extract: [f64; 3], split: f64, feed: [f64; 3]) -> [f64; 4] {
    [
        split * extract[0] / feed[0],
        (extract[0] / raffinate[0]) / (extract[1] / raffinate[1]),
        split * extract[1] / feed[1],
        split,
    ]
}

fn contact_metrics(
    model: &CosmoSac,
    masses: [f64; 3],
    feed: [f64; 3],
) -> Result<[f64; 4], CalculationError> {
    let z = normalize(std::array::from_fn(|i| feed[i] / masses[i]));
    let (raffinate, extract, beta) = two_liquids(model, z)?;
    let raffinate_mass = std::array::from_fn(|i| raffinate[i] * masses[i]);
    let extract_mass = std::array::from_fn(|i| extract[i] * masses[i]);
    let split = beta * extract_mass.iter().sum::<f64>()
        / z.iter().zip(masses).map(|(zi, mi)| zi * mi).sum::<f64>();
    Ok(extract_metrics(
        normalize(raffinate_mass),
        normalize(extract_mass),
        split,
        feed,
    ))
}

fn phase_fraction<const N: usize>(feed: [f64; N], ratios: [f64; N]) -> Option<f64> {
    let residual = |beta: f64| {
        feed.iter()
            .zip(ratios)
            .map(|(z, k)| z * (k - 1.0) / (1.0 + beta * (k - 1.0)))
            .sum::<f64>()
    };
    if residual(0.0) <= 0.0 || residual(1.0) >= 0.0 {
        return None;
    }
    let (mut lower, mut upper) = (0.0, 1.0);
    for _ in 0..45 {
        let midpoint = 0.5 * (lower + upper);
        if residual(midpoint) > 0.0 {
            lower = midpoint;
        } else {
            upper = midpoint;
        }
    }
    Some(0.5 * (lower + upper))
}

fn two_liquids(
    model: &CosmoSac,
    z: [f64; 3],
) -> Result<([f64; 3], [f64; 3], f64), CalculationError> {
    let gibbs = |x: [f64; 3]| -> Result<f64, CalculationError> {
        Ok(x.iter()
            .zip(model.ln_activity_coefficients(&x)?)
            .map(|(xi, gamma)| xi * (xi.ln() + gamma))
            .sum())
    };
    // Generic solvent-rich seeds. Measured endpoints define only the feed.
    let seeds = if model.component_ids()[1].as_str() == "water" {
        [[4.0, 0.03, 80.0], [7.0, 0.1, 140.0], [10.0, 0.4, 50.0]]
    } else {
        [[0.7, 0.08, 12.0], [1.0, 0.15, 8.0], [0.5, 0.025, 20.0]]
    };
    let homogeneous_g = gibbs(z)?;
    for mut ratios in seeds {
        for _ in 0..150 {
            let Some(beta) = phase_fraction(z, ratios) else {
                break;
            };
            let raffinate = std::array::from_fn(|i| z[i] / (1.0 + beta * (ratios[i] - 1.0)));
            let extract = std::array::from_fn(|i| ratios[i] * raffinate[i]);
            let ln_raf = model.ln_activity_coefficients(&raffinate)?;
            let ln_ext = model.ln_activity_coefficients(&extract)?;
            let log_error =
                std::array::from_fn::<_, 3, _>(|i| ln_raf[i] - ln_ext[i] - ratios[i].ln());
            if log_error.iter().all(|err| err.abs() < 1e-9) {
                let split_g = (1.0 - beta) * gibbs(raffinate)? + beta * gibbs(extract)?;
                if extract[2] > raffinate[2] && split_g < homogeneous_g - 1e-8 {
                    return Ok((raffinate, extract, beta));
                }
                break;
            }
            for (ratio, error) in ratios.iter_mut().zip(log_error) {
                *ratio *= (0.7 * error).exp();
            }
        }
    }
    if let Some(split) =
        contact::split_from_allocations(z, &|x| model.ln_activity_coefficients(x), homogeneous_g)?
    {
        return Ok(split);
    }
    Err(CalculationError::NonConvergence(
        "no distinct lower-Gibbs liquid split found".into(),
    ))
}

fn report_contact(
    ids: &[ComponentId; 3],
    temperature: Temperature,
    masses: [f64; 3],
    feed: [f64; 3],
    observed: [f64; 4],
) {
    println!(
        "{} {:.2} K measured basis: {observed:.5?}",
        ids[2].as_str(),
        temperature.value()
    );
    for variant in VARIANTS {
        let result = CosmoSac::new(variant, temperature, ids)
            .and_then(|model| contact_metrics(&model, masses, feed));
        match result {
            Ok(metrics) => {
                let errors =
                    std::array::from_fn::<_, 4, _>(|i| 100.0 * (metrics[i] / observed[i] - 1.0));
                println!(
                    "  {variant:?} two liquids: {metrics:.5?}, relative errors (%) {errors:+.2?}"
                );
            }
            Err(error) => println!("  {variant:?}: {error}"),
        }
    }
}

fn extraction_cases() -> Result<(), Box<dyn std::error::Error>> {
    let measurements: Measurements = serde_json::from_str(include_str!(
        "../../../data/source-extracts/cosmo-extraction-v1.json"
    ))?;
    println!(
        "Liquid contact metrics: benzene recovery, benzene/hexane selectivity, hexane carryover, extract mass fraction"
    );
    for case in measurements.cases {
        let masses = [78.11184, 86.17536, case.solvent_molar_mass_g_mol];
        let ids =
            ["benzene", "n-hexane", case.solvent.as_str()].map(|id| ComponentId::new(id).unwrap());
        let measured_extract = [
            case.extract_benzene,
            1.0 - case.extract_benzene - case.extract_solvent,
            case.extract_solvent,
        ];
        let measured_raffinate = [
            case.raffinate_benzene,
            1.0 - case.raffinate_benzene - case.raffinate_solvent,
            case.raffinate_solvent,
        ];
        let feed = std::array::from_fn(|i| 0.5 * (measured_extract[i] + measured_raffinate[i]));
        let observed = extract_metrics(measured_raffinate, measured_extract, 0.5, feed);
        report_contact(
            &ids,
            Temperature::new(case.temperature_k)?,
            masses,
            feed,
            observed,
        );
    }
    Ok(())
}

fn furfural_extraction_cases() -> Result<(), Box<dyn std::error::Error>> {
    let measurements: FurfuralMeasurements = serde_json::from_str(include_str!(
        "../../../data/source-extracts/cosmo-furfural-extraction-v1.json"
    ))?;
    let ids_for = |solvent| ["furfural", "water", solvent].map(|id| ComponentId::new(id).unwrap());
    let mut solvent_masses = BTreeMap::new();
    println!(
        "Furfural contact metrics: furfural recovery, furfural/water selectivity, water carryover, extract mass fraction"
    );
    for case in &measurements.cases {
        let masses = [
            measurements.solute_molar_mass_g_mol,
            measurements.water_molar_mass_g_mol,
            case.solvent_molar_mass_g_mol,
        ];
        solvent_masses.insert(case.solvent.as_str(), masses);
        let feed = std::array::from_fn(|i| {
            0.5 * (case.extract_mass_fractions[i] + case.raffinate_mass_fractions[i])
        });
        let observed = extract_metrics(
            case.raffinate_mass_fractions,
            case.extract_mass_fractions,
            0.5,
            feed,
        );
        report_contact(
            &ids_for(&case.solvent),
            Temperature::new(case.temperature_k)?,
            masses,
            feed,
            observed,
        );
    }

    println!("Common feed at 298.15 K: 1 kg of 5 wt% aqueous furfural and 1 kg of pure solvent");
    let temperature = Temperature::new(298.15)?;
    let feed = [0.025, 0.475, 0.5];
    for (solvent, masses) in solvent_masses {
        let ids = ids_for(solvent);
        println!("  {solvent}");
        for variant in VARIANTS {
            let model = CosmoSac::new(variant, temperature, &ids)?;
            let [recovery, _, water_carryover, extract_fraction] =
                contact_metrics(&model, masses, feed)?;
            let furfural_in_extract_kg = 0.05 * recovery;
            let water_in_extract_kg = 0.95 * water_carryover;
            let solvent_in_raffinate_kg =
                1.0 - (2.0 * extract_fraction - furfural_in_extract_kg - water_in_extract_kg);
            println!(
                "    {variant:?}: recovery {:.2}%, water in extract {:.2} g, solvent in raffinate {:.2} g",
                100.0 * recovery,
                1000.0 * water_in_extract_kg,
                1000.0 * solvent_in_raffinate_kg
            );
        }
    }
    Ok(())
}

fn vle_case(t: f64, x1: f64, measured_p_pa: f64, measured_y: f64) -> Result<(), CalculationError> {
    let temperature = Temperature::new(t)?;
    let x = [x1, 1.0 - x1];
    let ids = ["methanol", "water"].map(|id| ComponentId::new(id).unwrap());
    let database = LiquidDatabase::embedded()?;
    let psat = ids
        .iter()
        .map(|id| {
            Ok(database
                .pure(id.as_str())?
                .vapor_pressure(temperature)?
                .pressure)
        })
        .collect::<Result<Vec<_>, CalculationError>>()?;
    let report = |name, ln_gamma: Vec<f64>| {
        let p_methanol = x[0] * ln_gamma[0].exp() * psat[0];
        let p = p_methanol + x[1] * ln_gamma[1].exp() * psat[1];
        let y = p_methanol / p;
        println!(
            "  {name}: P={p:.1} Pa ({:+.2}%), y_methanol={y:.5} ({:+.2}%)",
            100.0 * (p / measured_p_pa - 1.0),
            100.0 * (y / measured_y - 1.0)
        );
    };
    println!(
        "Methanol/water bubble at {t:.2} K, x_methanol={}: measured P={measured_p_pa} Pa, y_methanol={measured_y}",
        x[0]
    );
    for variant in VARIANTS {
        let model = CosmoSac::new(variant, temperature, &ids)?;
        report(
            model.metadata().identifier,
            model.ln_activity_coefficients(&x)?,
        );
    }
    let nrtl = NrtlModel::new(NrtlParameters::from_database(&database, &ids)?);
    let baseline = nrtl.excess_at(temperature, &x)?;
    let label = if baseline.validity == ValidityStatus::Extrapolated {
        "ChemSep NRTL with ideal vapor (extrapolated)"
    } else {
        "ChemSep NRTL with ideal vapor"
    };
    report(label.into(), baseline.ln_activity_coefficients);
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    extraction_cases()?;
    furfural_extraction_cases()?;
    cpme::report()?;
    // Kurihara et al. (1995), Table 2, DOI 10.1021/je00019a033.
    vle_case(323.15, 0.2842, 30_620.0, 0.7029)?;
    // Kurihara et al. (1993), Table II, DOI 10.1021/je00011a031.
    vle_case(346.38, 0.501, 101_300.0, 0.787)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct ContactReference {
        ids: [String; 3],
        temperature_k: f64,
        z: [f64; 3],
        dsp: bool,
        split: Option<SplitReference>,
    }

    #[derive(Deserialize)]
    struct SplitReference {
        raffinate: [f64; 3],
        extract: [f64; 3],
        extract_mole_fraction: f64,
    }

    #[test]
    fn allocation_search_finds_weak_formylmorpholine_split() {
        // Julia audit_contacts.jl, contact 5, PySCF with additive dispersion.
        // The reconstructed feed has equal measured phase masses. The model
        // predicts a very different split with a small decrease in Gibbs energy.
        let feed = [0.3328799698445733, 0.34513664599148114, 0.32198338416394545];
        let ids = ["benzene", "n-hexane", "n-formylmorpholine"]
            .map(|name| ComponentId::new(name).unwrap());
        let model = CosmoSac::new(
            CosmoSacVariant::PyScf2010WithDispersion,
            Temperature::new(303.15).unwrap(),
            &ids,
        )
        .unwrap();
        let (raffinate, extract, beta) = two_liquids(&model, feed).unwrap();
        let reference_raf = [0.3177809631297252, 0.5157310544443447, 0.16648798242593002];
        let reference_ext = [0.3347741060126638, 0.32373596413028294, 0.34148992985705334];
        let ln_raf = model.ln_activity_coefficients(&raffinate).unwrap();
        let ln_ext = model.ln_activity_coefficients(&extract).unwrap();
        assert!((beta - 0.888535265010207).abs() <= 2e-7);
        for i in 0..3 {
            assert!((raffinate[i] - reference_raf[i]).abs() <= 2e-7);
            assert!((extract[i] - reference_ext[i]).abs() <= 2e-7);
            assert!(((1.0 - beta) * raffinate[i] + beta * extract[i] - feed[i]).abs() <= 1e-10);
            assert!((ln_raf[i] + raffinate[i].ln() - ln_ext[i] - extract[i].ln()).abs() <= 1e-9);
        }
    }

    #[test]
    fn liquid_contact_matches_independent_gibbs_minimization() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../validation/fixtures/cosmo-sac-pyscf-v1.json"
        ))
        .unwrap();
        let tolerance = fixture["tolerances"]["contact_mole_fraction"]
            .as_f64()
            .unwrap();
        let contacts: Vec<ContactReference> =
            serde_json::from_value(fixture["contact"].clone()).unwrap();
        for case in contacts {
            let ids = case.ids.map(|id| ComponentId::new(id).unwrap());
            let model = CosmoSac::new(
                VARIANTS[usize::from(case.dsp)],
                Temperature::new(case.temperature_k).unwrap(),
                &ids,
            )
            .unwrap();
            let Some(expected) = case.split else {
                // The old finite-start reference found no root here. That
                // result did not establish stability against another liquid.
                continue;
            };
            let actual = two_liquids(&model, case.z);
            let (raffinate, extract, beta) = actual.unwrap_or_else(|error| {
                panic!(
                    "{ids:?}, temperature {}, dsp {}: {error}",
                    case.temperature_k, case.dsp
                )
            });
            assert!((beta - expected.extract_mole_fraction).abs() <= tolerance);
            for i in 0..3 {
                assert!((raffinate[i] - expected.raffinate[i]).abs() <= tolerance);
                assert!((extract[i] - expected.extract[i]).abs() <= tolerance);
                assert!(
                    ((1.0 - beta) * raffinate[i] + beta * extract[i] - case.z[i]).abs() < 1e-10
                );
            }
        }
    }
}
