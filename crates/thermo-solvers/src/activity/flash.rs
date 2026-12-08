//! Gamma–phi TP flash with the NRTL liquid tangent-plane check.

use thermo_models::{ActivityModel, ActivityPhaseState};
use thermo_types::{
    CalculationError as Error, Diagnostic, DiagnosticSeverity, Phase, Pressure, Temperature,
};

use super::saturation::{bubble_at, dew_at};
use super::stability::liquid_stability;
use super::{
    ActivityFlashPhase, ActivityOptions, ActivityTpFlash, LiquidStability, active, diagnostic,
    excess, flag_inferred_interval, standard_pressures,
};
use crate::flash::dominant_eigenvalue_step;
use crate::rachford_rice::{RACHFORD_RICE_MAX_ITERATIONS, rachford_rice_negative};
use crate::stability::normalized as normalize;

pub(super) fn phase_state(
    model: &ActivityModel,
    phase: Phase,
    t: f64,
    p: f64,
    composition: &[f64],
) -> Result<ActivityPhaseState, Error> {
    let m = model.with_fractions(composition)?;
    let (t, p) = (Temperature::new(t)?, Pressure::new(p)?);
    match phase {
        Phase::Liquid => m.liquid(t, p),
        _ => m.vapor(t, p),
    }
}

pub(super) fn require_stable_liquid(
    model: &ActivityModel,
    t: f64,
    x: &[f64],
    options: ActivityOptions,
) -> Result<LiquidStability, Error> {
    let s = liquid_stability(model, Temperature::new(t)?, x, options)?;
    if !s.stable_in_trials {
        return Err(Error::UnsupportedCapability(
            "NRTL liquid fails tangent-plane trials: liquid-liquid split (VLLE/LLE) is not supported".into(),
        ));
    }
    Ok(s)
}

/// Isothermal–isobaric gamma–phi flash of the model composition (at most one liquid).
pub fn activity_tp_flash(
    model: &ActivityModel,
    temperature: Temperature,
    pressure: Pressure,
    options: ActivityOptions,
) -> Result<ActivityTpFlash, Error> {
    options.validate()?;
    tp_flash(model, temperature, pressure, options, true)
}

/// Largest excursion of a converged vapor fraction outside (0, 1) accepted as
/// roundoff at a saturation boundary.
const SATURATION_BETA_ROUNDOFF: f64 = 1e-10;

struct SplitSample {
    beta: f64,
    x: Vec<f64>,
    y: Vec<f64>,
    residual: f64,
    next_ln_k: Vec<f64>,
}

fn extrapolated_split(
    history: &[Vec<f64>],
    current_residual: f64,
    evaluate: impl FnOnce(&[f64]) -> Result<SplitSample, Error>,
) -> Option<SplitSample> {
    let trial = dominant_eigenvalue_step(history)?;
    let sample = evaluate(&trial).ok()?;
    (sample.beta > 0.0 && sample.beta < 1.0 && sample.residual < current_residual).then_some(sample)
}

/// TP flash; `check_stability = false` skips the liquid TPD trials (used inside the
/// PH search, whose accepted result is re-flashed with the trials).
pub(super) fn tp_flash(
    model: &ActivityModel,
    temperature: Temperature,
    pressure: Pressure,
    options: ActivityOptions,
    check_stability: bool,
) -> Result<ActivityTpFlash, Error> {
    thermo_types::performance::Work::TpSample.record();
    model.check_domain(temperature, pressure)?;
    let (t, p) = (temperature.value(), pressure.value());
    let z = model.fractions().to_vec();
    let n = z.len();
    let act = active(&z);
    let pure = standard_pressures(model, t)?;
    let (p_bubble, _) = bubble_at(model, t, &z, &pure)?;
    let p_dew = if act.len() == 1 {
        p_bubble
    } else {
        dew_at(model, t, &z, &pure, options)?.pressure
    };
    let stability = |x: &[f64]| -> Result<Option<LiquidStability>, Error> {
        if check_stability {
            Ok(Some(require_stable_liquid(model, t, x, options)?))
        } else {
            Ok(None)
        }
    };
    let mut diagnostics = vec![diagnostic(
        if model.is_aqueous_henry() {
            "AQUEOUS-HENRY"
        } else {
            "A7-GAMMA-PHI"
        },
        if model.is_aqueous_henry() {
            "Molecular Henry partitioning in dilute water. Chemical reaction and dissociation are excluded."
        } else {
            "Modified Raoult with ideal-gas vapor; single-phase classification from exact bubble/dew pressures of the feed; at most one liquid phase."
        },
        DiagnosticSeverity::Information,
    )];
    let single = |phase: Phase,
                  stability: Option<LiquidStability>,
                  mut diagnostics: Vec<Diagnostic>|
     -> Result<ActivityTpFlash, Error> {
        let phases = vec![ActivityFlashPhase {
            phase,
            phase_fraction: 1.0,
            composition: z.clone(),
            state: phase_state(model, phase, t, p, &z)?,
        }];
        let inferred_regression_interval = flag_inferred_interval(&phases, &mut diagnostics);
        Ok(ActivityTpFlash {
            temperature_k: t,
            pressure_pa: p,
            phases,
            bubble_pressure_pa: p_bubble,
            dew_pressure_pa: p_dew,
            iterations: 0,
            max_ln_fugacity_residual: 0.0,
            max_component_balance_residual: 0.0,
            liquid_stability: stability,
            inferred_regression_interval,
            diagnostics,
        })
    };
    if p >= p_bubble {
        return single(Phase::Liquid, stability(&z)?, diagnostics);
    }
    if p <= p_dew {
        return single(Phase::Vapor, None, diagnostics);
    }
    let z_active: Vec<f64> = act.iter().map(|&i| z[i]).collect();
    let ln_ps: Vec<f64> = pure.iter().map(|s| s.pressure.ln()).collect();
    let ln_p = p.ln();
    let to_ln_k = |mut gamma: Vec<f64>| {
        // Active indices are ascending, so the compaction can reuse gamma's buffer.
        for (q, &i) in act.iter().enumerate() {
            gamma[q] = gamma[i] + ln_ps[i] - ln_p;
        }
        gamma.truncate(act.len());
        gamma
    };
    let mut ln_k = to_ln_k(excess(model, t, &z)?.ln_activity_coefficients);
    let evaluate = |ln_k: &[f64]| -> Result<SplitSample, Error> {
        let k: Vec<f64> = ln_k.iter().map(|value| value.exp()).collect();
        let rr = rachford_rice_negative(&z_active, &k, RACHFORD_RICE_MAX_ITERATIONS)?;
        let mut x = vec![0.0; n];
        let mut y = vec![0.0; n];
        for (q, &i) in act.iter().enumerate() {
            x[i] = rr.liquid[q];
            y[i] = rr.vapor[q];
        }
        let (x, y) = (normalize(x), normalize(y));
        let next = excess(model, t, &x)?.ln_activity_coefficients;
        let mut residual: f64 = 0.0;
        for &i in &act {
            let mismatch = y[i].ln() + ln_p - x[i].ln() - next[i] - ln_ps[i];
            if !mismatch.is_finite() {
                return Err(Error::NumericalFailure("nonfinite TP residual".into()));
            }
            residual = residual.max(mismatch.abs());
        }
        Ok(SplitSample {
            beta: rr.vapor_fraction,
            x,
            y,
            residual,
            next_ln_k: to_ln_k(next),
        })
    };
    let mut history = Vec::new();
    let mut converged = None;
    let mut accelerated = None;
    for iteration in 1..=options.max_iterations {
        let sample = match accelerated.take() {
            Some(sample) => sample,
            None => evaluate(&ln_k)?,
        };
        if sample.residual <= options.tolerance {
            converged = Some((iteration, sample));
            break;
        }
        ln_k = sample.next_ln_k;
        // Use three consecutive substitution updates at the end of each cycle.
        // A rejected trial leaves the next substitution and its budget intact.
        if matches!(iteration % 5, 3 | 4 | 0) && iteration < options.max_iterations {
            history.push(ln_k.clone());
            if history.len() == 3 {
                accelerated = extrapolated_split(&history, sample.residual, evaluate);
                history.clear();
            }
        }
    }
    let Some((
        iterations,
        SplitSample {
            beta,
            x,
            y,
            residual: r,
            ..
        },
    )) = converged
    else {
        return Err(Error::NonConvergence(format!(
            "gamma-phi TP split exhausted {} iterations",
            options.max_iterations
        )));
    };
    // Within roundoff of p_dew or p_bubble the split can converge to β marginally
    // outside (0, 1); that is the saturated single phase. Larger excursions fail.
    if !(beta > 0.0 && beta < 1.0) && (beta.min(1.0 - beta)).abs() <= SATURATION_BETA_ROUNDOFF {
        diagnostics.push(diagnostic(
            "A7-SPLIT-AT-SATURATION-BOUNDARY",
            format!("Converged vapor fraction {beta:e} lies within {SATURATION_BETA_ROUNDOFF:e} of a saturation boundary; reported as the saturated single phase."),
            DiagnosticSeverity::Information,
        ));
        return if beta >= 1.0 {
            single(Phase::Vapor, None, diagnostics)
        } else {
            single(Phase::Liquid, stability(&z)?, diagnostics)
        };
    }
    if !(beta > 0.0 && beta < 1.0) {
        return Err(Error::NumericalFailure(format!(
            "converged split has vapor fraction {beta} outside (0, 1) between dew and bubble pressure"
        )));
    }
    let balance = (0..n)
        .map(|i| (beta * y[i] + (1.0 - beta) * x[i] - z[i]).abs())
        .fold(0.0, f64::max);
    let liquid_stability = stability(&x)?;
    if check_stability {
        diagnostics.push(diagnostic(
            "A7-LIQUID-TPD-FINITE-TRIALS",
            "Liquid stability from near-pure NRTL tangent-plane trials; finite trials do not prove global stability.",
            DiagnosticSeverity::Information,
        ));
    }
    let phases = vec![
        ActivityFlashPhase {
            phase: Phase::Vapor,
            phase_fraction: beta,
            state: phase_state(model, Phase::Vapor, t, p, &y)?,
            composition: y,
        },
        ActivityFlashPhase {
            phase: Phase::Liquid,
            phase_fraction: 1.0 - beta,
            state: phase_state(model, Phase::Liquid, t, p, &x)?,
            composition: x,
        },
    ];
    let inferred_regression_interval = flag_inferred_interval(&phases, &mut diagnostics);
    Ok(ActivityTpFlash {
        temperature_k: t,
        pressure_pa: p,
        phases,
        bubble_pressure_pa: p_bubble,
        dew_pressure_pa: p_dew,
        iterations,
        max_ln_fugacity_residual: r,
        max_component_balance_residual: balance,
        liquid_stability,
        inferred_regression_interval,
        diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrapolation_requires_a_physical_split_with_strictly_lower_residual() {
        let history = [vec![0.0], vec![1.0], vec![1.5]];
        let evaluate = |beta, residual| {
            move |ln_k: &[f64]| {
                assert_eq!(ln_k, [2.0]);
                Ok(SplitSample {
                    beta,
                    residual,
                    x: vec![1.0],
                    y: vec![1.0],
                    next_ln_k: vec![2.0],
                })
            }
        };
        assert!(extrapolated_split(&history, 1.0, evaluate(0.5, 0.5)).is_some());
        assert!(extrapolated_split(&history, 1.0, evaluate(0.5, 1.0)).is_none());
        assert!(extrapolated_split(&history, 1.0, evaluate(0.5, 1.5)).is_none());
        assert!(extrapolated_split(&history, 1.0, evaluate(1.1, 0.5)).is_none());
        assert!(
            extrapolated_split(&history, 1.0, |_| {
                Err(Error::NumericalFailure("invalid trial".into()))
            })
            .is_none()
        );
    }
}
