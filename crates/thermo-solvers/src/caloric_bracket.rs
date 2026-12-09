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
    [lo, hi]: [f64; 2],
    hint: f64,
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
    loop {
        let next = if warming {
            (current.temperature + step).min(hi)
        } else {
            (current.temperature - step).max(lo)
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
