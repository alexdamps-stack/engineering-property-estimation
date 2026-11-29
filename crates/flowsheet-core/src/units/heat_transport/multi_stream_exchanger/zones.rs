//! Feasibility of an assumed full-span heat allocation, independent of how
//! the pass outlet states were specified.

use property_packages::EquilibriumState;

use super::{CalcContext, ExchangerPassDirection, MaterialStream, MultiStreamExchangerSpec};

const ZONE_COUNT: u16 = 32;
// Interior temperatures come from PH inversions. Terminal checks retain
// their existing tolerance on the solved end states.
const INTERIOR_TOLERANCE_K: f64 = 1e-6;

/// Tightest hot/cold separation in the piecewise-linear full-span zone profiles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExchangerZonePinch {
    pub temperature_difference_k: f64,
    /// Fraction of total duty from the cold end (0) to the hot end (1).
    pub duty_fraction: f64,
    /// One-based pass numbers.
    pub hot_pass: u16,
    pub cold_pass: u16,
}

struct FullSpanPass<'a> {
    number: u16,
    direction: ExchangerPassDirection,
    cold_end: &'a EquilibriumState,
    hot_end: &'a EquilibriumState,
}

impl FullSpanPass<'_> {
    fn temperature(&self, fraction: f64, ctx: &CalcContext) -> Result<f64, String> {
        let cold = self.cold_end;
        let hot = self.hot_end;
        let h_cold = cold.enthalpy();
        let h_hot = hot.enthalpy();
        let temperature = if fraction == 1.0 {
            hot.temperature_k
        } else if fraction == 0.0 || (cold.pressure_pa == hot.pressure_pa && h_cold == h_hot) {
            cold.temperature_k
        } else {
            let interpolate = |a, b| (1.0 - fraction) * a + fraction * b;
            ctx.ph(
                &cold.mole_fractions,
                interpolate(cold.pressure_pa, hot.pressure_pa),
                interpolate(h_cold, h_hot),
            )
            .map_err(|error| format!("PH flash failed ({error})"))?
            .temperature_k
        };
        if temperature.is_finite() && temperature > 0.0 {
            Ok(temperature)
        } else {
            Err("requires a finite, positive temperature".into())
        }
    }
}

pub(super) fn check(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    outlets: &[MaterialStream],
    ctx: &CalcContext,
) -> Result<Option<ExchangerZonePinch>, String> {
    use ExchangerPassDirection::{Cold, Hot};

    let passes: Vec<_> = spec
        .passes
        .iter()
        .zip(inlets)
        .zip(outlets)
        .enumerate()
        .filter_map(|(i, ((pass, inlet), outlet))| {
            let inlet = inlet.state.as_ref()?;
            let outlet = outlet.state.as_ref()?;
            let (cold_end, hot_end) = match pass.direction {
                Hot => (outlet, inlet),
                Cold => (inlet, outlet),
            };
            Some(FullSpanPass {
                number: (i + 1) as u16,
                direction: pass.direction,
                cold_end,
                hot_end,
            })
        })
        .collect();
    if !passes.iter().any(|pass| pass.direction == Hot)
        || !passes.iter().any(|pass| pass.direction == Cold)
    {
        return Ok(None);
    }

    // Each pass takes the same fraction of its endpoint duty in each zone.
    // Hence every zone inherits the overall endpoint heat balance. The
    // fraction is a duty coordinate, with no mapping to length or area.
    let mut pinch: Option<ExchangerZonePinch> = None;
    for i in 0..=ZONE_COUNT {
        let fraction = f64::from(i) / f64::from(ZONE_COUNT);
        let mut coolest_hot = (f64::INFINITY, 0);
        let mut warmest_cold = (f64::NEG_INFINITY, 0);
        for pass in &passes {
            let temperature = pass.temperature(fraction, ctx).map_err(|error| {
                format!(
                    "internal zone analysis on pass {} at {:.2}% duty from the cold end: {error}",
                    pass.number,
                    fraction * 100.0,
                )
            })?;
            match pass.direction {
                Hot if temperature < coolest_hot.0 => coolest_hot = (temperature, pass.number),
                Cold if temperature > warmest_cold.0 => warmest_cold = (temperature, pass.number),
                _ => {}
            }
        }
        // Within each zone the difference for every pair is linear, so its
        // minimum lies on a zone boundary even if the limiting pair changes.
        let temperature_difference_k = coolest_hot.0 - warmest_cold.0;
        if pinch.is_none_or(|p| temperature_difference_k < p.temperature_difference_k) {
            pinch = Some(ExchangerZonePinch {
                temperature_difference_k,
                duty_fraction: fraction,
                hot_pass: coolest_hot.1,
                cold_pass: warmest_cold.1,
            });
        }
    }
    if let Some(p) = pinch
        && p.temperature_difference_k < spec.minimum_approach_k - INTERIOR_TOLERANCE_K
    {
        return Err(format!(
            "hot pass {} and cold pass {} violate the minimum internal zone approach of {} K: {:.6} K at {:.2}% duty from the cold end",
            p.hot_pass,
            p.cold_pass,
            spec.minimum_approach_k,
            p.temperature_difference_k,
            p.duty_fraction * 100.0,
        ));
    }
    Ok(pinch)
}
