//! Carrier-free bubble point and solvent boiling for the standalone screen.

use thermo_types::{CalculationError, InputError, Pressure, Temperature};

use super::{MeaCaptureScreen, MeaCaptureStage, MeaLiquidPhase, ideal_partials};

/// Incipient ideal vapor above a specified reactive liquid, without carrier gas.
#[derive(Debug)]
pub struct MeaCaptureBubble {
    pub pressure: Pressure,
    /// Water, MEA and CO₂ in Pa, evaluated at the returned total pressure.
    pub partial_pressures_pa: [f64; 3],
    pub liquid: MeaLiquidPhase,
}

impl MeaCaptureScreen {
    /// Solve P = Σ fᵢ(T,P) for apparent liquid moles of water, MEA and CO₂.
    /// Only the CO₂ Poynting correction depends on P in this screen. At a
    /// supported root the fixed-point slope V_CO₂ f_CO₂ / RT is below 0.003.
    pub fn bubble_pressure(
        &self,
        liquid_moles: [f64; 3],
        temperature: Temperature,
    ) -> Result<MeaCaptureBubble, CalculationError> {
        let [lo, hi] = self.pressure_bounds_pa;
        let mut p = hi;
        for _ in 0..12 {
            let pressure = Pressure::new(p)?;
            let liquid = self.liquid_phase(liquid_moles, temperature, pressure)?;
            let partial_pressures_pa = ideal_partials(&liquid);
            let sum = partial_pressures_pa.iter().sum::<f64>();
            if !sum.is_finite() {
                return Err(InputError::NumericalRange.into());
            }
            if (sum - p).abs() <= 1e-12 * p {
                return Ok(MeaCaptureBubble {
                    pressure,
                    partial_pressures_pa,
                    liquid,
                });
            }
            // Verify a crossing at the actual limit before refusing the state.
            if (p == hi && sum > hi) || (p == lo && sum < lo) {
                return Err(CalculationError::OutsideValidityDomain(format!(
                    "MEA bubble pressure outside {lo}–{hi} Pa"
                )));
            }
            p = sum.clamp(lo, hi);
        }
        Err(CalculationError::NonConvergence(
            "MEA bubble pressure".into(),
        ))
    }

    // The solvent alone can exceed the imposed pressure at the initial
    // composition or an intermediate trial. There is then no pressure left
    // for the carbon partition iteration. Solve the coupled solvent split
    // with apparent K values, re-speciating after each Rachford–Rice step.
    pub(super) fn boiling_solvent(
        &self,
        feed: [f64; 3],
        temperature: Temperature,
        pressure: Pressure,
        partials: [f64; 3],
    ) -> Result<MeaCaptureStage, CalculationError> {
        use crate::{RACHFORD_RICE_MAX_ITERATIONS, RachfordRiceOutcome, rachford_rice};

        let total = feed.iter().sum::<f64>();
        let z = feed.map(|n| n / total);
        let active = if feed[2] == 0.0 { 2 } else { 3 };
        let mut log_k: Vec<_> = (0..active)
            .map(|i| (partials[i] / (pressure.value() * z[i])).ln())
            .collect();
        let evaluate = |point: &[f64]| -> Result<_, CalculationError> {
            let ratios: Vec<_> = point.iter().map(|k| k.exp()).collect();
            let split = match rachford_rice(&z[..active], &ratios, RACHFORD_RICE_MAX_ITERATIONS)? {
                RachfordRiceOutcome::TwoPhase(split) => split,
                RachfordRiceOutcome::VaporOnly => {
                    return Err(CalculationError::OutsideValidityDomain(
                        "MEA stage requires a water-rich liquid".into(),
                    ));
                }
                RachfordRiceOutcome::LiquidOnly => {
                    return Err(CalculationError::NonConvergence(
                        "MEA boiling trial lost its vapor phase".into(),
                    ));
                }
            };
            let mut liquid_moles = [0.0; 3];
            let mut vapor_moles = [0.0; 5];
            for i in 0..active {
                liquid_moles[i] = total * (1.0 - split.vapor_fraction) * split.liquid[i];
                vapor_moles[i] = total * split.vapor_fraction * split.vapor[i];
            }
            let liquid = self.liquid_phase(liquid_moles, temperature, pressure)?;
            // Dimensionless Gibbs energy per mole of apparent feed relative
            // to the pure ideal gases at T,P. Use this same reference for
            // both phases when safeguarding the Newton step.
            let mut gibbs = 0.0;
            let mut residuals = vec![0.0; active];
            for (i, residual) in residuals.iter_mut().enumerate() {
                let ln_f = liquid.ln_fugacity_pa[i].ok_or(InputError::NumericalRange)?;
                let ln_liquid = ln_f - pressure.value().ln();
                let ln_vapor = split.vapor[i].ln();
                *residual = ln_liquid - ln_vapor;
                gibbs +=
                    (liquid_moles[i] / total) * ln_liquid + (vapor_moles[i] / total) * ln_vapor;
                if !residual.is_finite() {
                    return Err(InputError::NumericalRange.into());
                }
            }
            let stage = MeaCaptureStage {
                temperature,
                pressure,
                liquid_moles,
                vapor_moles,
                liquid,
                max_ln_fugacity_residual: residuals.iter().map(|r| r.abs()).fold(0.0, f64::max),
            };
            Ok((stage, residuals, gibbs))
        };
        for _ in 0..80 {
            let (stage, residuals, gibbs) = evaluate(&log_k)?;
            if stage.max_ln_fugacity_residual <= 1e-10 {
                return Ok(stage);
            }
            // Near phase onset a finite-difference probe can lose the vapor.
            // Retain damped substitution when the Newton step is unavailable.
            let trial = |q: &[f64]| evaluate(q).map(|(_, r, g)| (r, g));
            if let Some(next) = crate::flash::newton_step(&log_k, &residuals, gibbs, trial) {
                log_k = next;
            } else {
                for (k, r) in log_k.iter_mut().zip(residuals) {
                    *k += 0.5 * r;
                }
            }
        }
        Err(CalculationError::NonConvergence(
            "MEA boiling solvent partition".into(),
        ))
    }
}
