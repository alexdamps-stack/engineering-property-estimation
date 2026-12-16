//! Bubble pressure and TP flash for the bounded methanol/water NRTL-PR model.

use super::stability::nrtl_liquid_stability;
use super::{
    ActivityFlashPhase, ActivityOptions, ActivitySaturation, LiquidStability, SaturationKind,
    flag_inferred_interval,
};
use thermo_models::{NRTL_PR_PRESSURE_RANGE_PA, NrtlPrIsotherm, NrtlPrModel};
use thermo_types::{CalculationError as Error, Diagnostic, Phase, Pressure, Temperature};

const TOLERANCE: f64 = 1e-12;
const MAX_ITERATIONS: usize = 80;

struct VaporTrial {
    y: [f64; 2],
    // At equilibrium the unnormalized vapor fractions sum to one.
    log_sum: f64,
    iterations: usize,
}

fn vapor_trial(
    at: &NrtlPrIsotherm<'_>,
    pressure: Pressure,
    liquid: f64,
) -> Result<VaporTrial, Error> {
    let ln_liquid = at.liquid_ln_phi(pressure, liquid)?;
    let f_liquid_over_p = [
        liquid * ln_liquid[0].exp(),
        (1.0 - liquid) * ln_liquid[1].exp(),
    ];
    let mut y = f_liquid_over_p.map(|part| part / (f_liquid_over_p[0] + f_liquid_over_p[1]));
    for iterations in 1..=MAX_ITERATIONS {
        let ln_vapor = at.vapor_ln_phi(pressure, y)?;
        let parts = std::array::from_fn(|i| f_liquid_over_p[i] * (-ln_vapor[i]).exp());
        let sum = parts[0] + parts[1];
        // Check the incipient-phase fugacity equations relative to each active
        // composition. An absolute change in y could hide a trace-component error.
        let change = parts
            .into_iter()
            .zip(y)
            .filter(|&(part, _)| part != 0.0)
            .map(|(part, fraction)| (part.ln() - sum.ln() - fraction.ln()).abs())
            .fold(0.0, f64::max);
        if change <= TOLERANCE {
            return Ok(VaporTrial {
                y,
                log_sum: sum.ln(),
                iterations,
            });
        }
        y = parts.map(|part| part / sum);
    }
    Err(Error::NonConvergence(
        "NRTL-PR incipient vapor composition".into(),
    ))
}

fn bracketed_trial(
    mut lo: f64,
    mut hi: f64,
    mut low: VaporTrial,
    high: VaporTrial,
    trial: impl Fn(f64) -> Result<VaporTrial, Error>,
) -> Result<(f64, VaporTrial, usize), Error> {
    if low.log_sum.abs() <= TOLERANCE {
        return Ok((lo, low, 0));
    }
    if high.log_sum.abs() <= TOLERANCE {
        return Ok((hi, high, 0));
    }
    if low.log_sum.signum() == high.log_sum.signum() {
        return Err(Error::OutsideValidityDomain(
            "NRTL-PR saturation not bracketed".into(),
        ));
    }
    for iteration in 1..=MAX_ITERATIONS {
        let mid = f64::midpoint(lo, hi);
        let sample = trial(mid)?;
        if sample.log_sum.abs() <= TOLERANCE {
            return Ok((mid, sample, iteration));
        }
        if sample.log_sum.signum() == low.log_sum.signum() {
            lo = mid;
            low = sample;
        } else {
            hi = mid;
        }
    }
    Err(Error::NonConvergence("NRTL-PR saturation bracket".into()))
}

fn check_liquid(
    model: &NrtlPrModel,
    temperature: Temperature,
    methanol: f64,
) -> Result<LiquidStability, Error> {
    let stability = nrtl_liquid_stability(
        model.nrtl(),
        temperature,
        &[methanol, 1.0 - methanol],
        ActivityOptions::default(),
    )?;
    if !stability.stable_in_trials {
        return Err(Error::UnsupportedCapability(
            "NRTL-PR liquid-liquid split".into(),
        ));
    }
    Ok(stability)
}

fn fugacity_residual(
    at: &NrtlPrIsotherm<'_>,
    p: Pressure,
    x: f64,
    y: [f64; 2],
) -> Result<f64, Error> {
    let liquid = at.liquid_ln_phi(p, x)?;
    let vapor = at.vapor_ln_phi(p, y)?;
    let residual = [x, 1.0 - x]
        .into_iter()
        .zip(y)
        .enumerate()
        .filter(|&(_, (xi, _))| xi > 0.0)
        .map(|(i, (xi, yi))| (xi.ln() + liquid[i] - yi.ln() - vapor[i]).abs())
        .fold(0.0, f64::max);
    if residual > 3.0 * TOLERANCE {
        return Err(Error::NonConvergence(format!(
            "NRTL-PR fugacity residual {residual:e}"
        )));
    }
    Ok(residual)
}

/// Bubble pressure at T and a specified liquid methanol mole fraction.
pub fn nrtl_pr_bubble_pressure(
    model: &NrtlPrModel,
    temperature: Temperature,
    liquid_methanol: f64,
) -> Result<ActivitySaturation, Error> {
    let at = model.at_temperature(temperature)?;
    // Use log pressure so the bracket has comparable resolution across its range.
    let [lo, hi] = NRTL_PR_PRESSURE_RANGE_PA;
    let trial = |log_p: f64| vapor_trial(&at, Pressure::new(log_p.exp())?, liquid_methanol);
    let low = vapor_trial(&at, Pressure::new(lo)?, liquid_methanol)?;
    let high = vapor_trial(&at, Pressure::new(hi)?, liquid_methanol)?;
    let (log_p, sample, outer) = bracketed_trial(lo.ln(), hi.ln(), low, high, trial)?;
    let p = Pressure::new(log_p.exp().clamp(lo, hi))?;
    check_liquid(model, temperature, liquid_methanol)?;
    let y = sample.y;
    Ok(ActivitySaturation {
        kind: SaturationKind::Bubble,
        temperature_k: temperature.value(),
        pressure_pa: p.value(),
        liquid: vec![liquid_methanol, 1.0 - liquid_methanol],
        vapor: y.to_vec(),
        max_ln_fugacity_residual: fugacity_residual(&at, p, liquid_methanol, y)?,
        iterations: outer + sample.iterations,
    })
}

#[derive(Debug, Clone)]
pub struct NrtlPrTpFlash {
    pub phases: Vec<ActivityFlashPhase>,
    pub iterations: usize,
    pub max_ln_fugacity_residual: f64,
    pub max_component_balance_residual: f64,
    pub liquid_stability: Option<LiquidStability>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Binary TP flash. The bounded methanol/water system has one ordinary VLE
/// branch, with methanol preferentially in the vapor and no azeotrope. Pure
/// vapor trials bracket its liquid endpoint. The lever rule then classifies
/// the feed or gives its split. A pure saturation point is reported as liquid.
pub fn nrtl_pr_tp_flash(
    model: &NrtlPrModel,
    temperature: Temperature,
    pressure: Pressure,
    overall_methanol: f64,
) -> Result<NrtlPrTpFlash, Error> {
    let at = model.at_temperature(temperature)?;
    let z = overall_methanol;
    at.liquid_ln_phi(pressure, z)?;
    let trial = |x| vapor_trial(&at, pressure, x);
    let mut iterations = 0;
    let mut residual = 0.0;
    let mut phases = Vec::new();
    let mut liquid_stability = None;
    let mut liquid = |x, fraction| -> Result<ActivityFlashPhase, Error> {
        liquid_stability = Some(check_liquid(model, temperature, x)?);
        let state = at.liquid(pressure, x)?;
        Ok(ActivityFlashPhase {
            phase: Phase::Liquid,
            phase_fraction: fraction,
            composition: state.composition.clone(),
            state,
        })
    };
    let vapor = |y, fraction| -> Result<ActivityFlashPhase, Error> {
        let state = at.vapor(pressure, y)?;
        Ok(ActivityFlashPhase {
            phase: Phase::Vapor,
            phase_fraction: fraction,
            composition: state.composition.clone(),
            state,
        })
    };
    let water = trial(0.0)?;
    let methanol = trial(1.0)?;
    if methanol.log_sum <= TOLERANCE || (z == 0.0 && water.log_sum <= TOLERANCE) {
        phases.push(liquid(z, 1.0)?);
    } else if water.log_sum >= -TOLERANCE || z == 1.0 {
        phases.push(vapor([z, 1.0 - z], 1.0)?);
    } else {
        let (x, sample, outer) = bracketed_trial(0.0, 1.0, water, methanol, trial)?;
        let y = sample.y[0];
        iterations = outer + sample.iterations;
        if y <= x {
            return Err(Error::NumericalFailure(
                "NRTL-PR expected a methanol-enriched vapor".into(),
            ));
        }
        if z <= x {
            phases.push(liquid(z, 1.0)?);
        } else if z >= y {
            phases.push(vapor([z, 1.0 - z], 1.0)?);
        } else {
            residual = fugacity_residual(&at, pressure, x, sample.y)?;
            let beta = (z - x) / (y - x);
            phases.push(vapor(sample.y, beta)?);
            phases.push(liquid(x, 1.0 - beta)?);
        }
    }
    let balance = [z, 1.0 - z]
        .into_iter()
        .enumerate()
        .map(|(i, zi)| {
            (phases
                .iter()
                .map(|ph| ph.phase_fraction * ph.composition[i])
                .sum::<f64>()
                - zi)
                .abs()
        })
        .fold(0.0, f64::max);
    let mut diagnostics = Vec::new();
    flag_inferred_interval(&phases, &mut diagnostics);
    Ok(NrtlPrTpFlash {
        phases,
        iterations,
        max_ln_fugacity_residual: residual,
        max_component_balance_residual: balance,
        liquid_stability,
        diagnostics,
    })
}
