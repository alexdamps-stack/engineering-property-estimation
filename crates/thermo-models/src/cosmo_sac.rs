//! Liquid activity screening on the frozen Kim–Kwon PySCF dataset.
//! Variant definitions and application limits are in docs/cosmo-sac-status.md.

use thermo_data::cosmo_sac::{self, BINS_PER_PROFILE, DispersionClass, PyScfProfile};
use thermo_types::{CalculationError, ComponentId, InputError, ModelMetadata, Temperature};

const EFFECTIVE_AREA_A2: f64 = 7.25;
const STANDARD_AREA_A2: f64 = 79.53;
const R_KCAL_PER_MOL_K: f64 = (1.38064903e-23 * 6.022140758e23) / 4184.0;
const TEMPERATURE_RANGE_K: std::ops::RangeInclusive<f64> = 298.10..=363.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CosmoSacVariant {
    /// Hsieh 2010 with the published Kim–Kwon symmetric exchange-energy refit.
    PyScf2010,
    /// The same refit plus Bell's binary Margules correction extended pairwise.
    PyScf2010WithDispersion,
}

/// Isothermal evaluator. The component order given at construction also orders
/// the mole fractions and the dimensionless natural logarithms of gamma.
pub struct CosmoSac {
    components: Vec<ComponentId>,
    profiles: Vec<PyScfProfile>,
    bin_areas: Vec<Vec<f64>>,
    boltzmann_weights: Vec<Vec<f64>>,
    pure_segment_logs: Vec<Vec<f64>>,
    dispersion: Option<Vec<Vec<f64>>>,
    variant: CosmoSacVariant,
}

impl CosmoSac {
    pub fn new(
        variant: CosmoSacVariant,
        temperature: Temperature,
        ids: &[ComponentId],
    ) -> Result<Self, CalculationError> {
        let t = temperature.value();
        if !TEMPERATURE_RANGE_K.contains(&t) {
            return Err(CalculationError::OutsideValidityDomain(
                "COSMO-SAC activity screening requires 298.10–363.15 K".into(),
            ));
        }
        if ids.is_empty() {
            return Err(InputError::EmptyComposition.into());
        }
        if ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
            return Err(InputError::DuplicateComponent.into());
        }
        let profiles = ids
            .iter()
            .map(|id| cosmo_sac::profile(id.as_str()))
            .collect::<Result<Vec<_>, _>>()?;
        let dispersion = match variant {
            CosmoSacVariant::PyScf2010 => None,
            CosmoSacVariant::PyScf2010WithDispersion => Some(dispersion_pairs(ids, &profiles)?),
        };
        let bins = (0..cosmo_sac::PROFILE_BINS)
            .filter(|&bin| {
                profiles
                    .iter()
                    .any(|profile| profile.area_bins_a2[bin] > 0.0)
            })
            .collect::<Vec<_>>();
        let parameters = cosmo_sac::exchange_parameters()?;
        let electrostatic = parameters.electrostatic + parameters.electrostatic_k2 / (t * t);
        let hydrogen_bond = [
            [0.0, 0.0, 0.0],
            [0.0, parameters.hydroxyl_hydroxyl, parameters.hydroxyl_other],
            [0.0, parameters.hydroxyl_other, parameters.other_other],
        ];
        let sigma = |bin| ((bin % BINS_PER_PROFILE) as f64 - 25.0) * 0.001;
        let boltzmann_weights = bins
            .iter()
            .map(|&i| {
                bins.iter()
                    .map(|&j| {
                        let (si, sj) = (sigma(i), sigma(j));
                        let mut energy = electrostatic * (si + sj).powi(2);
                        if si * sj < 0.0 {
                            energy -= hydrogen_bond[i / BINS_PER_PROFILE][j / BINS_PER_PROFILE]
                                * (si - sj).powi(2);
                        }
                        (-energy / (R_KCAL_PER_MOL_K * t)).exp()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let bin_areas = profiles
            .iter()
            .map(|profile| {
                bins.iter()
                    .map(|&bin| profile.area_bins_a2[bin])
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let pure_segment_logs = profiles
            .iter()
            .zip(&bin_areas)
            .map(|(profile, areas)| {
                let distribution = areas
                    .iter()
                    .map(|area| area / profile.area_a2)
                    .collect::<Vec<_>>();
                segment_logs(&boltzmann_weights, &distribution)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            components: ids.to_vec(),
            profiles,
            bin_areas,
            boltzmann_weights,
            pure_segment_logs,
            dispersion,
            variant,
        })
    }

    pub fn metadata(&self) -> ModelMetadata {
        let (identifier, formulation) = match self.variant {
            CosmoSacVariant::PyScf2010 => (
                "COSMO-SAC-2010-Kim-Kwon-PySCF",
                "Hsieh 2010 symmetric segment interactions, Kim–Kwon refit, 7.25 Å², pure-liquid reference",
            ),
            CosmoSacVariant::PyScf2010WithDispersion => (
                "COSMO-SAC-2010-Kim-Kwon-PySCF-additive-dsp-experimental",
                "Kim–Kwon refit plus pairwise Bell-style Margules dispersion, pure-liquid reference",
            ),
        };
        ModelMetadata {
            identifier: identifier.into(),
            implementation_version: "v1".into(),
            formulation: formulation.into(),
        }
    }

    pub fn component_ids(&self) -> &[ComponentId] {
        &self.components
    }

    pub fn ln_activity_coefficients(&self, x: &[f64]) -> Result<Vec<f64>, CalculationError> {
        if x.len() != self.profiles.len() {
            return Err(InputError::ComponentMismatch.into());
        }
        if x.iter().any(|fraction| !fraction.is_finite()) {
            return Err(InputError::NonFinite("COSMO-SAC mole fraction").into());
        }
        if x.iter().any(|&fraction| fraction < 0.0) {
            return Err(InputError::Negative("COSMO-SAC mole fraction").into());
        }
        let total: f64 = x.iter().sum();
        if (total - 1.0).abs() > thermo_types::COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        let x = x.iter().map(|&xi| xi / total).collect::<Vec<_>>();
        let mean_area: f64 = x
            .iter()
            .zip(&self.profiles)
            .map(|(xi, p)| xi * p.area_a2)
            .sum();
        let mean_volume: f64 = x
            .iter()
            .zip(&self.profiles)
            .map(|(xi, p)| xi * p.volume_a3)
            .sum();
        let mut distribution = vec![0.0; self.boltzmann_weights.len()];
        for (&xi, areas) in x.iter().zip(&self.bin_areas) {
            for (pi, area) in distribution.iter_mut().zip(areas) {
                *pi += xi * area / mean_area;
            }
        }
        let mixture_logs = segment_logs(&self.boltzmann_weights, &distribution)?;
        let mut result = Vec::with_capacity(x.len());
        for (i, profile) in self.profiles.iter().enumerate() {
            let volume_ratio = profile.volume_a3 / mean_volume;
            let area_ratio = profile.area_a2 / mean_area;
            let volume_over_area = volume_ratio / area_ratio;
            let combinatorial = volume_ratio.ln() + 1.0
                - volume_ratio
                - 5.0 * profile.area_a2 / STANDARD_AREA_A2
                    * (volume_over_area.ln() + 1.0 - volume_over_area);
            let residual = self.bin_areas[i]
                .iter()
                .zip(mixture_logs.iter().zip(&self.pure_segment_logs[i]))
                .map(|(area, (mixture, pure))| area * (mixture - pure))
                .sum::<f64>()
                / EFFECTIVE_AREA_A2;
            result.push(combinatorial + residual);
        }
        if let Some(pairs) = &self.dispersion {
            // Partial derivative of n * sum(i<j) A_ij x_i x_j in mole amounts.
            let derivatives = pairs
                .iter()
                .map(|row| row.iter().zip(&x).map(|(a, xj)| a * xj).sum::<f64>())
                .collect::<Vec<_>>();
            let ge_over_rt = 0.5
                * derivatives
                    .iter()
                    .zip(&x)
                    .map(|(d, xi)| d * xi)
                    .sum::<f64>();
            for (ln_gamma, derivative) in result.iter_mut().zip(derivatives) {
                *ln_gamma += derivative - ge_over_rt;
            }
        }
        Ok(result)
    }
}

fn dispersion_pairs(
    ids: &[ComponentId],
    profiles: &[PyScfProfile],
) -> Result<Vec<Vec<f64>>, CalculationError> {
    use DispersionClass::*;
    let molecular_epsilon = profiles
        .iter()
        .zip(ids)
        .map(|(profile, id)| {
            profile.epsilon_over_k_k.ok_or_else(|| {
                CalculationError::MissingParameter(format!(
                    "PySCF dispersion epsilon/k_B for {}",
                    id.as_str()
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut pairs = vec![vec![0.0; profiles.len()]; profiles.len()];
    for (i, pi) in profiles.iter().enumerate() {
        for (j, pj) in profiles[..i].iter().enumerate() {
            let signs = (pi.dispersion_class, pj.dispersion_class);
            let w = match signs {
                (Water, Acceptor | CarboxylicAcid)
                | (Acceptor | CarboxylicAcid, Water)
                | (CarboxylicAcid, NonHydrogenBonding | DonorAcceptor)
                | (NonHydrogenBonding | DonorAcceptor, CarboxylicAcid) => -0.27027,
                _ => 0.27027,
            };
            let difference = molecular_epsilon[i].sqrt() - molecular_epsilon[j].sqrt();
            pairs[i][j] = 0.5 * w * difference.powi(2);
            pairs[j][i] = pairs[i][j];
        }
    }
    Ok(pairs)
}

fn segment_logs(weights: &[Vec<f64>], distribution: &[f64]) -> Result<Vec<f64>, CalculationError> {
    let support = distribution
        .iter()
        .enumerate()
        .filter(|&(_, &p)| p > 0.0)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let active_weights = support
        .iter()
        .map(|&i| {
            support
                .iter()
                .map(|&j| weights[i][j] * distribution[j])
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut activity = vec![1.0; support.len()];
    let mut next = activity.clone();
    for _ in 0..2000 {
        let mut residual = 0.0_f64;
        for ((new, &old), row) in next.iter_mut().zip(&activity).zip(&active_weights) {
            let sum: f64 = row.iter().zip(&activity).map(|(w, gamma)| w * gamma).sum();
            residual = residual.max((old * sum - 1.0).abs());
            *new = 0.5 * (old + sum.recip());
        }
        if residual <= 1e-12 {
            // Evaluate infinite-dilution bins using the converged environment too.
            return Ok(weights
                .iter()
                .map(|row| {
                    -support
                        .iter()
                        .zip(&activity)
                        .map(|(&j, gamma)| row[j] * distribution[j] * gamma)
                        .sum::<f64>()
                        .ln()
                })
                .collect());
        }
        std::mem::swap(&mut activity, &mut next);
    }
    Err(CalculationError::NonConvergence(
        "COSMO-SAC segment activities".into(),
    ))
}
