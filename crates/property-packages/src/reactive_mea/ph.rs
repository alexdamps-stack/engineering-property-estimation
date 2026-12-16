use thermo_types::{CalculationError as Error, InputError, Temperature};

use super::ReactiveMeaPackage;
use crate::EquilibriumState;

const ENERGY_TOLERANCE: f64 = 1e-10;

impl ReactiveMeaPackage {
    pub(super) fn ph_at(
        &self,
        z: [f64; 5],
        p: f64,
        target: f64,
        hint: f64,
    ) -> Result<EquilibriumState, Error> {
        if !target.is_finite() {
            return Err(InputError::NonFinite("Reactive MEA PH target").into());
        }
        let [mut lo, hi] = self.temperature;
        if z[1] > 0.0 {
            lo = lo.max(Self::LIQUID_TEMPERATURE_RANGE_K[0]);
        }
        let (_, pressure) = self.conditions(hi, p)?;
        if lo > hi {
            return Err(Error::OutsideValidityDomain(
                "Reactive MEA PH interval cannot contain a liquid-bearing state".into(),
            ));
        }
        let mut evaluations = 0;
        let scale = target.abs().max(1.0);
        let mut evaluate = |t| {
            evaluations += 1;
            let mut state = self.tp_at(z, Temperature::new(t)?, pressure)?;
            let residual = (state.enthalpy() - target) / scale;
            state.convergence.scaled_energy_residual = Some(residual);
            state.iterations += evaluations;
            Ok::<_, Error>(Sample { state, residual })
        };
        // A gas-only outlet can be arbitrarily close to dew. Invert the
        // ideal gas enthalpy first, then confirm the result with the TP test.
        // This avoids sampling the wrong side of dew to recover that outlet.
        let ideal = |t| self.vapor.at(z, Temperature::new(t)?, pressure);
        let mut gas_lo = lo;
        let mut gas_hi = hi;
        let h_lo = ideal(lo)?.enthalpy;
        let h_hi = ideal(hi)?.enthalpy;
        if (h_lo - ENERGY_TOLERANCE * scale..=h_hi + ENERGY_TOLERANCE * scale).contains(&target) {
            let weight = ((target - h_lo) / (h_hi - h_lo)).clamp(0.0, 1.0);
            let mut t = if lo == hi {
                lo
            } else {
                lo + weight * (hi - lo)
            };
            for _ in 0..24 {
                let gas = ideal(t)?;
                let residual = gas.enthalpy - target;
                if residual.abs() <= 0.1 * ENERGY_TOLERANCE * scale {
                    if let Ok(s) = evaluate(t)
                        && s.converged()
                    {
                        return Ok(s.state);
                    }
                    break;
                }
                if residual < 0.0 {
                    gas_lo = t;
                } else {
                    gas_hi = t;
                }
                let next = t - residual / gas.heat_capacity;
                t = if (gas_lo..=gas_hi).contains(&next) {
                    next
                } else {
                    gas_lo.midpoint(gas_hi)
                };
            }
        }
        let sample = |t, evaluate: &mut dyn FnMut(f64) -> Result<Sample, Error>| match evaluate(t) {
            Ok(state) => Ok(Some(state)),
            Err(
                Error::OutsideValidityDomain(_)
                | Error::UnsupportedCapability(_)
                | Error::NonConvergence(_),
            ) => Ok(None),
            Err(error) => Err(error),
        };
        let (mut lower, mut upper) = match (lo..=hi).contains(&hint) {
            true => match sample(hint, &mut evaluate)? {
                Some(s) if s.converged() => return Ok(s.state),
                Some(s) if s.residual < 0.0 => (Some(s), sample(hi, &mut evaluate)?),
                Some(s) => (sample(lo, &mut evaluate)?, Some(s)),
                None => (sample(lo, &mut evaluate)?, sample(hi, &mut evaluate)?),
            },
            false => (sample(lo, &mut evaluate)?, sample(hi, &mut evaluate)?),
        };
        if lower.is_none() && upper.is_none() {
            // Find an interior valid branch when both advertised endpoints are
            // outside the actual domain for this feed and pressure.
            'scan: for divisions in [2, 4, 8, 16, 32] {
                for i in (1..divisions).step_by(2) {
                    let t = lo + (hi - lo) * f64::from(i) / f64::from(divisions);
                    if let Some(s) = sample(t, &mut evaluate)? {
                        if s.residual <= 0.0 {
                            lower = Some(s);
                        } else {
                            upper = Some(s);
                        }
                        break 'scan;
                    }
                }
            }
        }

        for endpoint in [&mut lower, &mut upper] {
            if endpoint.as_ref().is_some_and(Sample::converged) {
                return Ok(endpoint.take().expect("converged sample").state);
            }
        }
        // Walk from a valid sample toward the invalid edge in the direction
        // of the target. An unsupported TP request never forms a PH endpoint.
        let (mut lower, mut upper) = match (lower, upper) {
            (Some(lower), Some(upper)) if lower.residual < 0.0 && upper.residual > 0.0 => {
                (lower, upper)
            }
            (Some(s), None) if s.residual < 0.0 => seek_edge(s, hi, &mut evaluate, sample)?,
            (None, Some(s)) if s.residual > 0.0 => seek_edge(s, lo, &mut evaluate, sample)?,
            _ => return Err(unbracketed()),
        };
        if lower.converged() {
            return Ok(lower.state);
        }
        if upper.converged() {
            return Ok(upper.state);
        }
        for _ in 0..56 {
            let weight = (-lower.residual / (upper.residual - lower.residual)).clamp(0.1, 0.9);
            let t0 = lower.state.temperature_k;
            let t1 = upper.state.temperature_k;
            let trial = interior_sample(t0, t1, weight, &mut evaluate)?;
            if trial.converged() {
                return Ok(trial.state);
            }
            if trial.residual < 0.0 {
                lower = trial;
            } else {
                upper = trial;
            }
        }
        Err(Error::NonConvergence(
            "Reactive MEA PH enthalpy residual".into(),
        ))
    }
}

struct Sample {
    state: EquilibriumState,
    residual: f64,
}

impl Sample {
    fn converged(&self) -> bool {
        self.residual.abs() <= ENERGY_TOLERANCE
    }
}

fn interior_sample(
    lower: f64,
    upper: f64,
    weight: f64,
    evaluate: &mut impl FnMut(f64) -> Result<Sample, Error>,
) -> Result<Sample, Error> {
    let preferred = lower + weight * (upper - lower);
    let original_error = match evaluate(preferred) {
        Err(error @ Error::NonConvergence(_)) => error,
        result => return result,
    };

    // Both endpoints are converged TP states. An isolated failed phase
    // partition should not discard that enthalpy bracket.
    let midpoint = lower.midpoint(upper);
    for temperature in [midpoint, lower.midpoint(midpoint), midpoint.midpoint(upper)] {
        if temperature == preferred || temperature <= lower || temperature >= upper {
            continue;
        }
        match evaluate(temperature) {
            Err(Error::NonConvergence(_)) => continue,
            result => return result,
        }
    }
    Err(original_error)
}

fn seek_edge(
    mut valid: Sample,
    mut edge: f64,
    evaluate: &mut dyn FnMut(f64) -> Result<Sample, Error>,
    sample: impl Fn(f64, &mut dyn FnMut(f64) -> Result<Sample, Error>) -> Result<Option<Sample>, Error>,
) -> Result<(Sample, Sample), Error> {
    for _ in 0..32 {
        let t = edge.midpoint(valid.state.temperature_k);
        let Some(next) = sample(t, evaluate)? else {
            edge = t;
            continue;
        };
        if next.converged() || next.residual.is_sign_positive() != valid.residual.is_sign_positive()
        {
            return Ok(if next.state.temperature_k < valid.state.temperature_k {
                (next, valid)
            } else {
                (valid, next)
            });
        }
        valid = next;
    }
    Err(unbracketed())
}

fn unbracketed() -> Error {
    Error::OutsideValidityDomain(
        "Reactive MEA enthalpy could not be bracketed on the supported TP branch at this pressure and composition".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FlowsheetPackage;

    #[test]
    fn retries_inside_the_bracket_after_a_failed_partition() {
        let package = ReactiveMeaPackage::new(
            ReactiveMeaPackage::COMPONENTS.map(String::from).to_vec(),
            ReactiveMeaPackage::TEMPERATURE_RANGE_K,
        )
        .unwrap();
        let mut temperatures = Vec::new();
        let mut evaluate = |t| {
            temperatures.push(t);
            if t == 362.5 {
                return Err(Error::NonConvergence("test partition".into()));
            }
            let state = package.tp(&[0.0, 0.0, 0.0, 1.0, 0.0], t, 100_000.0)?;
            Ok(Sample {
                state,
                residual: 0.0,
            })
        };
        let sample = interior_sample(350.0, 400.0, 0.25, &mut evaluate).unwrap();
        assert_eq!(temperatures, [362.5, 375.0]);
        assert_eq!(sample.state.temperature_k, 375.0);
    }
}
