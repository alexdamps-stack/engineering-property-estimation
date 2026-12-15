//! Local bracket search on a regular equilibrium caloric branch.

use thermo_types::CalculationError;

pub(crate) struct Sample<T> {
    pub temperature: f64,
    pub residual: f64,
    pub state: T,
}

pub(crate) enum Bracket<T> {
    Exact(Sample<T>),
    Between([Sample<T>; 2]),
}

/// Search in the direction of increasing or decreasing caloric value as needed.
/// A failed or nonmonotone sample abandons the hint. The caller retains the
/// ordinary search, including its endpoint domain checks and error reporting.
pub(crate) fn from_hint<T>(
    bounds: [f64; 2],
    hint: f64,
    evaluate: impl FnMut(f64) -> Result<(f64, T), CalculationError>,
) -> Option<Bracket<T>> {
    from_hint_with_slope(bounds, hint, |_| None, evaluate)
}

/// A single-phase equilibrium sample supplies dH/dT = Cp or dS/dT = Cp/T
/// at fixed pressure. Only use these for proposing samples. A step crossing
/// a phase boundary must still bracket the actual equilibrium residual.
pub(crate) fn from_hint_with_slope<T>(
    [lo, hi]: [f64; 2],
    hint: f64,
    slope: impl Fn(&T) -> Option<f64>,
    mut evaluate: impl FnMut(f64) -> Result<(f64, T), CalculationError>,
) -> Option<Bracket<T>> {
    if !(lo..=hi).contains(&hint) {
        return None;
    }
    let mut sample = |temperature| {
        let (residual, state) = evaluate(temperature).ok()?;
        residual.is_finite().then_some(Sample {
            temperature,
            residual,
            state,
        })
    };
    let mut current = sample(hint)?;
    if current.residual == 0.0 {
        return Some(Bracket::Exact(current));
    }
    let warming = current.residual < 0.0;
    let mut step = 0.01 * (hi - lo);
    let mut proposals = 0;
    loop {
        let distance = if proposals < 3
            && let Some(s) = slope(&current.state)
            && s.is_finite()
            && s > 0.0
            && let delta = current.residual.abs() / s
            && delta > 8.0 * f64::EPSILON * current.temperature.abs()
        {
            proposals += 1;
            delta.min(0.25 * (hi - lo))
        } else {
            step
        };
        let next = if warming {
            (current.temperature + distance).min(hi)
        } else {
            (current.temperature - distance).max(lo)
        };
        if next == current.temperature {
            return None;
        }
        let candidate = sample(next)?;
        let (low, high) = if warming {
            (current, candidate)
        } else {
            (candidate, current)
        };
        if low.residual >= high.residual {
            return None;
        }
        if low.residual <= 0.0 && high.residual >= 0.0 {
            return Some(Bracket::Between([low, high]));
        }
        current = if warming { high } else { low };
        step *= 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_slope_brackets_in_one_step_in_either_direction() {
        for target in [280.0, 320.0] {
            let mut temperatures = Vec::new();
            let bracket = from_hint_with_slope(
                [200.0, 600.0],
                300.0,
                |_| Some(35.0),
                |t| {
                    temperatures.push(t);
                    Ok((35.0 * (t - target), ()))
                },
            );
            let Some(Bracket::Between([lo, hi])) = bracket else {
                panic!("expected a verified bracket");
            };
            assert!(lo.residual <= 0.0 && hi.residual >= 0.0);
            assert_eq!(temperatures, [300.0, target]);
        }
    }

    #[test]
    fn bad_slopes_retain_geometric_search_and_nonmonotone_samples_fail() {
        for slope in [None, Some(-1.0), Some(f64::NAN), Some(f64::INFINITY)] {
            let sample = |t| Ok((t - 320.0, ()));
            let result = from_hint_with_slope([200.0, 600.0], 300.0, |_| slope, sample);
            let Some(Bracket::Between([lo, hi])) = result else {
                panic!("expected geometric bracket");
            };
            assert_eq!([lo.temperature, hi.temperature], [312.0, 328.0]);
        }
        let result = from_hint_with_slope(
            [200.0, 600.0],
            300.0,
            |_| Some(1.0),
            |t| Ok((280.0 - t, ())),
        );
        assert!(result.is_none());
    }
}
