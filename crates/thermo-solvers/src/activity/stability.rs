//! Finite NRTL tangent-plane trials of a liquid (liquid–liquid split check).

use thermo_models::{ActivityModel, NrtlModel};
use thermo_types::{CalculationError as Error, Temperature};

use super::{ActivityOptions, LiquidStability, LiquidStabilityTrial, active};
use crate::stability::{TpdAcceleration, model_fractions_of, tpd_point};

/// Finite NRTL tangent-plane trials of a liquid at T: one near-pure start per active
/// component. A TPD below the threshold indicates a liquid–liquid split.
pub fn liquid_stability(
    model: &ActivityModel,
    temperature: Temperature,
    x: &[f64],
    options: ActivityOptions,
) -> Result<LiquidStability, Error> {
    nrtl_liquid_stability(model.nrtl(), temperature, x, options)
}

pub(super) fn nrtl_liquid_stability(
    nrtl: &NrtlModel,
    temperature: Temperature,
    x: &[f64],
    options: ActivityOptions,
) -> Result<LiquidStability, Error> {
    options.validate()?;
    let ex = nrtl.excess_at(temperature, x)?;
    let act = active(x);
    let n = x.len();
    let mut result = LiquidStability {
        stable_in_trials: true,
        trials: Vec::new(),
    };
    if act.len() < 2 {
        return Ok(result);
    }
    let d: Vec<f64> = act
        .iter()
        .map(|&i| x[i].ln() + ex.ln_activity_coefficients[i])
        .collect();
    let evaluate = |ln_w: &[f64]| {
        tpd_point(
            ln_w,
            &act,
            &d,
            |big, total| model_fractions_of(&act, big, total, n),
            |w| Ok((nrtl.excess_at(temperature, w)?.ln_activity_coefficients, ())),
        )
    };
    for (position, &j) in act.iter().enumerate() {
        thermo_types::performance::Work::TpdTrial.record();
        let others = (act.len() - 1) as f64;
        let mut ln_w: Vec<f64> = (0..act.len())
            .map(|q| {
                if q == position {
                    (1.0 - 1e-3f64).ln()
                } else {
                    (1e-3 / others).ln()
                }
            })
            .collect();
        let mut done = None;
        let mut acceleration = TpdAcceleration::new();
        for iteration in 1..=options.max_iterations {
            let point = acceleration.point(&ln_w, &evaluate)?;
            let w = &point.composition;
            let (tm, change) = (point.tm, point.change);
            let trivial = act.iter().all(|&i| (w[i] - x[i]).abs() <= 1e-6);
            if tm < options.tm_threshold && !trivial {
                done = Some((tm, point.composition, iteration, false));
                break;
            }
            if change <= 1e-10 {
                done = Some((tm, point.composition, iteration, trivial));
                break;
            }
            if iteration < options.max_iterations
                && iteration.is_multiple_of(5)
                && let Some(candidate) = acceleration.newton(
                    &ln_w,
                    &act,
                    &point,
                    || {
                        nrtl.excess_with_composition_derivatives(temperature, w)
                            .ok()
                            .map(|(_, jac)| jac)
                    },
                    &evaluate,
                )
            {
                ln_w = candidate;
            } else {
                ln_w = acceleration.advance(
                    iteration,
                    options.max_iterations,
                    point.next,
                    tm,
                    &evaluate,
                );
            }
        }
        let Some((tm, composition, iterations, trivial)) = done else {
            return Err(Error::NonConvergence(format!(
                "liquid TPD trial {j} exhausted {} iterations; liquid stability undetermined",
                options.max_iterations
            )));
        };
        if tm < options.tm_threshold && !trivial {
            result.stable_in_trials = false;
        }
        result.trials.push(LiquidStabilityTrial {
            component: j,
            tangent_plane_distance: tm,
            composition,
            iterations,
            trivial,
        });
    }
    Ok(result)
}
