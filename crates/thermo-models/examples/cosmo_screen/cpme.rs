use serde::Deserialize;
use thermo_data::{AlphaTerms, TauTerms};
use thermo_models::{NrtlModel, NrtlParameters};
use thermo_types::{CalculationError, ComponentId, Temperature};

use super::{contact, normalize};

#[derive(Deserialize)]
struct CpmeData {
    source: String,
    component_order: [String; 3],
    molar_masses_g_mol: [f64; 3],
    tau_temperature_k: f64,
    alpha: f64,
    tau_at_reference: [[f64; 3]; 3],
    cases: Vec<MeasuredContact>,
}

#[derive(Deserialize)]
struct MeasuredContact {
    row: usize,
    temperature_k: f64,
    raffinate_mass_fractions: [f64; 3],
    extract_mass_fractions: [f64; 3],
}

impl CpmeData {
    fn load() -> Result<Self, serde_json::Error> {
        serde_json::from_str(include_str!(
            "../../../../data/source-extracts/cpme-furfural-nrtl-v1.json"
        ))
    }

    fn model(&self) -> Result<NrtlModel, CalculationError> {
        let ids = self
            .component_order
            .iter()
            .map(ComponentId::new)
            .collect::<Result<Vec<_>, _>>()?;
        let tau = self
            .tau_at_reference
            .iter()
            .map(|row| {
                row.iter()
                    .map(|value| TauTerms {
                        t0: 0.0,
                        t1: value * self.tau_temperature_k,
                        t2: 0.0,
                        t3: 0.0,
                    })
                    .collect()
            })
            .collect();
        let alpha = (0..ids.len())
            .map(|i| {
                (0..ids.len())
                    .map(|j| AlphaTerms {
                        a0: if i == j { 0.0 } else { self.alpha },
                        a1: 0.0,
                    })
                    .collect()
            })
            .collect();
        Ok(NrtlModel::new(NrtlParameters::new(
            ids,
            tau,
            alpha,
            &self.source,
        )?))
    }

    fn contact(
        &self,
        model: &NrtlModel,
        case: &MeasuredContact,
        extract_mass_fraction: f64,
    ) -> Result<([f64; 3], [f64; 3]), CalculationError> {
        let temperature = Temperature::new(case.temperature_k)?;
        let mass = self.molar_masses_g_mol;
        let measured_extract = case
            .extract_mass_fractions
            .map(|w| w * extract_mass_fraction);
        let overall_mass = std::array::from_fn::<_, 3, _>(|i| {
            measured_extract[i] + (1.0 - extract_mass_fraction) * case.raffinate_mass_fractions[i]
        });
        let feed = normalize(std::array::from_fn(|i| overall_mass[i] / mass[i]));
        let gamma = |x: &[f64; 3]| Ok(model.excess_at(temperature, x)?.ln_activity_coefficients);
        let homogeneous_g = feed
            .iter()
            .zip(gamma(&feed)?)
            .map(|(x, lng)| x * (x.ln() + lng))
            .sum();
        let Some((_, extract, beta)) =
            contact::split_from_allocations(feed, &gamma, homogeneous_g)?
        else {
            return Err(CalculationError::NonConvergence(format!(
                "no lower-Gibbs split found for Zhang tie line {}",
                case.row
            )));
        };
        let calculated = std::array::from_fn(|i| beta * extract[i] / feed[i]);
        let measured = std::array::from_fn(|i| measured_extract[i] / overall_mass[i]);
        Ok((calculated, measured))
    }
}

pub(super) fn report() -> Result<(), Box<dyn std::error::Error>> {
    let data = CpmeData::load()?;
    let model = data.model()?;
    println!("Calibrated CPME NRTL, independent Zhang tie lines at 100.25 kPa");
    println!("  Material KPIs are furfural recovery, water carryover and CPME recovery");
    for case in &data.cases {
        let (computed, measured) = data.contact(&model, case, 0.5)?;
        let errors = std::array::from_fn::<_, 3, _>(|i| 100.0 * (computed[i] / measured[i] - 1.0));
        println!(
            "  Row {}, {:.2} K, relative errors {errors:+.2?}%",
            case.row, case.temperature_k
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpme_nrtl_reproduces_independent_recoveries() {
        let data = CpmeData::load().unwrap();
        let model = data.model().unwrap();
        assert_eq!(data.cases.len(), 16);
        for (extract_mass_fraction, expected_water_hits) in [(0.25, 9), (0.50, 12), (0.75, 13)] {
            let mut water_target_hits = 0;
            for case in &data.cases {
                let (computed, measured) =
                    data.contact(&model, case, extract_mass_fraction).unwrap();
                for i in [0, 2] {
                    assert!(
                        (computed[i] / measured[i] - 1.0).abs() <= 0.05,
                        "row {}, extract mass fraction {extract_mass_fraction}, calculated {computed:?}, measured {measured:?}",
                        case.row
                    );
                }
                water_target_hits += usize::from((computed[1] / measured[1] - 1.0).abs() <= 0.05);
            }
            assert_eq!(water_target_hits, expected_water_hits);
        }
        // Same coefficients and feed, with independent SciPy Gibbs minimization.
        let (computed, _) = data.contact(&model, &data.cases[0], 0.50).unwrap();
        let reference = [0.8625796412055112, 0.009263436263740817, 0.9932548772401752];
        for (calculated, expected) in computed.into_iter().zip(reference) {
            assert!((calculated - expected).abs() <= 2e-7);
        }
    }
}
