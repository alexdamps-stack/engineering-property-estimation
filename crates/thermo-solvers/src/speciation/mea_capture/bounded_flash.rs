use thermo_types::{CalculationError as Error, Pressure, Temperature};

use super::{MeaCaptureScreen, MeaCaptureStage};

const LOG_FUGACITY_TOLERANCE: f64 = 2e-9;

impl MeaCaptureScreen {
    /// Reactive liquid or liquid/ideal-vapor TP branch of the bounded flowsheet
    /// model. The adapter handles homogeneous gas separately. Amounts are on a
    /// normalized apparent feed basis in water/MEA/CO₂/N₂/O₂ order.
    pub fn bounded_tp_stage(
        &self,
        feed: [f64; 5],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<(MeaCaptureStage, f64, usize), Error> {
        Self::validate_bounded_feed(feed)?;
        let [water, mea, carbon, nitrogen, oxygen] = feed;
        if water <= 0.0 || mea <= 0.0 {
            return Err(Error::OutsideValidityDomain(
                "Reactive MEA liquid-bearing TP requires both water and MEA".into(),
            ));
        }
        let inert = nitrogen + oxygen;
        let apparent = [water, mea, carbon];
        let at_liquid = |x| self.liquid_at_pressure_potential(x, temperature, pressure);
        let liquid_feed = if inert == 0.0 && Self::validate_bounded_liquid(apparent).is_ok() {
            let (liquid, volume) = at_liquid(apparent)?;
            let bubble_pressure: f64 = liquid
                .ln_fugacity_pa
                .iter()
                .flatten()
                .map(|f| f.exp())
                .sum();
            if bubble_pressure <= pressure.value() * (1.0 + 1e-10) {
                return Ok((
                    MeaCaptureStage {
                        temperature,
                        pressure,
                        liquid_moles: apparent,
                        vapor_moles: [0.0; 5],
                        liquid,
                        max_ln_fugacity_residual: 0.0,
                    },
                    volume,
                    0,
                ));
            }
            Some(liquid)
        } else {
            None
        };

        let active = if carbon == 0.0 { 2 } else { 3 };
        let evaluate = |log_odds: &[f64]| -> Result<_, Error> {
            let mut liquid_moles = [0.0; 3];
            let mut vapor_moles = [0.0, 0.0, 0.0, nitrogen, oxygen];
            for i in 0..active {
                let r = (-log_odds[i].abs()).exp();
                let major = feed[i] / (1.0 + r);
                let minor = major * r;
                (liquid_moles[i], vapor_moles[i]) = if log_odds[i] < 0.0 {
                    (major, minor)
                } else {
                    (minor, major)
                };
            }
            let v: f64 = vapor_moles.iter().sum();
            let (liquid, volume) = at_liquid(liquid_moles)?;
            let ln_p = pressure.value().ln();
            let gas_scale = ln_p - v.ln();
            let residual = (0..active)
                .map(|i| {
                    let f = liquid.ln_fugacity_pa[i].unwrap_or(f64::NEG_INFINITY);
                    f - (gas_scale + vapor_moles[i].ln())
                })
                .collect::<Vec<_>>();
            if residual.iter().any(|r| !r.is_finite()) {
                return Err(Error::NumericalFailure(
                    "Reactive MEA nonfinite TP residual".into(),
                ));
            }
            let norm = max_abs(&residual);
            // Dimensionless total Gibbs energy, up to feed-dependent pure
            // gas terms. The transfer residual differentiates this objective
            // with respect to the liquid inventory at fixed total feed.
            let g_liquid: f64 = liquid_moles
                .iter()
                .zip(liquid.ln_fugacity_pa)
                .filter_map(|(&n, f)| f.map(|f| n * (f - ln_p)))
                .sum();
            let g_vapor: f64 = vapor_moles
                .iter()
                .filter(|&&n| n > 0.0)
                .map(|&n| n * (n.ln() - v.ln()))
                .sum();
            Ok((
                MeaCaptureStage {
                    temperature,
                    pressure,
                    liquid_moles,
                    vapor_moles,
                    liquid,
                    max_ln_fugacity_residual: norm,
                },
                volume,
                residual,
                g_liquid + g_vapor,
            ))
        };
        let candidates = [0.50, 0.32, 0.59];
        // The overall loading can exceed the liquid domain when much of its
        // CO₂ is in the gas. Seed from a clamped liquid candidate, without
        // modifying the feed used for the material balances.
        let [min_ratio, max_ratio] = Self::UNLOADED_MEA_MASS_FRACTION
            .map(|w| Self::MEA_MOLAR_MASS_KG_MOL / Self::WATER_MOLAR_MASS_KG_MOL * (1.0 / w - 1.0));
        let reference_water = mea * (water / mea).clamp(max_ratio, min_ratio);
        let mut iterations = 0;
        let mut outside_branch = None;
        for (index, loading) in candidates.into_iter().enumerate() {
            let reference = if index == 0 && liquid_feed.is_some() {
                apparent
            } else {
                [reference_water, mea, carbon.min(loading * mea)]
            };
            let owned;
            let liquid = if let Some(liquid) = liquid_feed.as_ref().filter(|_| index == 0) {
                liquid
            } else {
                owned = at_liquid(reference)?.0;
                &owned
            };
            let n = reference.iter().sum::<f64>();
            let log_k: Vec<_> = (0..active)
                .map(|i| {
                    liquid.ln_fugacity_pa[i].unwrap_or(f64::NEG_INFINITY)
                        - (reference[i] / n).ln()
                        - pressure.value().ln()
                })
                .collect();
            let beta = frozen_vapor_fraction(&feed, &log_k);
            let log_ratio = (beta / (1.0 - beta)).ln();
            let mut point: Vec<_> = log_k
                .iter()
                .map(|k| (k + log_ratio).clamp(-100.0, 100.0))
                .collect();
            for _ in 0..36 {
                let Ok((state, volume, residual, gibbs)) = evaluate(&point) else {
                    break;
                };
                iterations += 1;
                if state.max_ln_fugacity_residual <= LOG_FUGACITY_TOLERANCE {
                    match Self::validate_bounded_liquid(state.liquid_moles) {
                        Ok(()) => return Ok((state, volume, iterations)),
                        Err(error) => outside_branch = Some(error),
                    }
                    break;
                }
                let merit = state.max_ln_fugacity_residual;
                let trial = |q: &[f64]| evaluate(q).map(|(_, _, r, g)| (r, g));
                let Some(next) = crate::flash::newton_step(&point, &residual, gibbs, trial)
                    .or_else(|| {
                        // Successive substitution on the transfer odds still
                        // provides a direction if a Newton probe leaves the domain.
                        (0..12).find_map(|i| {
                            let step = 0.5_f64.powi(i);
                            let q: Vec<_> = point
                                .iter()
                                .zip(&residual)
                                .map(|(x, d)| x + step * d.clamp(-2.0, 2.0))
                                .collect();
                            let (candidate, _, _, g) = evaluate(&q).ok()?;
                            (candidate.max_ln_fugacity_residual < merit && g <= gibbs + 1e-14)
                                .then_some(q)
                        })
                    })
                else {
                    break;
                };
                point = next;
            }
        }
        Err(outside_branch.unwrap_or_else(|| Error::NonConvergence(
            "Reactive MEA liquid/vapor partition did not converge within the reduced-model domain".into(),
        )))
    }
}

fn max_abs(values: &[f64]) -> f64 {
    values.iter().map(|v| v.abs()).fold(0.0, f64::max)
}

fn frozen_vapor_fraction(feed: &[f64; 5], log_k: &[f64]) -> f64 {
    let inert = feed[3] + feed[4];
    let k_minus_one: Vec<_> = log_k.iter().map(|k| k.exp_m1()).collect();
    let mut lo: f64 = 1e-14;
    let mut hi: f64 = 1.0 - 1e-8;
    for _ in 0..52 {
        let beta = lo.midpoint(hi);
        let r = feed
            .iter()
            .zip(&k_minus_one)
            .map(|(z, k)| z * k / (1.0 + beta * k))
            .sum::<f64>()
            + inert / beta;
        if r > 0.0 {
            lo = beta;
        } else {
            hi = beta;
        }
    }
    lo.midpoint(hi)
}
