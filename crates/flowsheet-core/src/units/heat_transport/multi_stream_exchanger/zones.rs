//! Feasibility of an assumed full-span heat allocation, independent of how
//! the pass outlet states were specified.

use property_packages::EquilibriumState;
use thermo_types::Phase;

use super::{
    CalcContext, ExchangerPassDirection, MAX_PASSES, MaterialStream, MultiStreamExchangerSpec,
};

const ZONE_COUNT: u16 = 32;
const MAX_PHASE_BRACKET_WIDTH: f64 = 1.0 / 8192.0;
const MAX_REFINEMENT_PLANES: usize = 192;
// Interior temperatures come from PH inversions. Terminal checks retain
// their existing tolerance on the solved end states.
pub(super) const INTERIOR_TOLERANCE_K: f64 = 1e-6;

/// Tightest sampled hot/cold separation in the full-span zone profiles.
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

// Count active phases by label, including multiple phases with the same label.
// Phase ordering can vary, and a pure-fluid PH endpoint may list a zero fraction.
type PhaseCounts = [usize; 3];

#[derive(Debug)]
pub(super) struct ZonePlane {
    pub pinch: ExchangerZonePinch,
    phases: [PhaseCounts; MAX_PASSES as usize],
}

impl FullSpanPass<'_> {
    fn sample(&self, fraction: f64, ctx: &CalcContext) -> Result<(f64, PhaseCounts), String> {
        let cold = self.cold_end;
        let hot = self.hot_end;
        let h_cold = cold.enthalpy();
        let h_hot = hot.enthalpy();
        let flashed;
        let state = if fraction == 1.0 {
            hot
        } else if fraction == 0.0 || (cold.pressure_pa == hot.pressure_pa && h_cold == h_hot) {
            cold
        } else {
            let interpolate = |a, b| (1.0 - fraction) * a + fraction * b;
            flashed = ctx
                .ph_from(
                    &cold.mole_fractions,
                    interpolate(cold.pressure_pa, hot.pressure_pa),
                    interpolate(h_cold, h_hot),
                    interpolate(cold.temperature_k, hot.temperature_k),
                )
                .map_err(|error| format!("PH flash failed ({error})"))?;
            &flashed
        };
        let temperature = state.temperature_k;
        if !temperature.is_finite() || temperature <= 0.0 {
            return Err("requires a finite, positive temperature".into());
        }
        let mut phases = [0; 3];
        for phase in state
            .phases
            .iter()
            .filter(|phase| phase.phase_fraction > 0.0)
        {
            let index = match phase.phase {
                Phase::Vapor => 0,
                Phase::Liquid => 1,
                Phase::Supercritical => 2,
            };
            phases[index] += 1;
        }
        Ok((temperature, phases))
    }
}

pub(super) fn check(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    outlets: &[MaterialStream],
    ctx: &CalcContext,
) -> Result<Option<ExchangerZonePinch>, String> {
    let Some(assessment) = assess(spec, inlets, outlets, ctx)? else {
        return Ok(None);
    };
    let pinch = assessment.pinch;
    if !meets_minimum(pinch, spec.minimum_approach_k) {
        return Err(format!(
            "hot pass {} and cold pass {} violate the minimum internal zone approach of {} K: {:.6} K at {:.4}% duty from the cold end",
            pinch.hot_pass,
            pinch.cold_pass,
            spec.minimum_approach_k,
            pinch.temperature_difference_k,
            pinch.duty_fraction * 100.0,
        ));
    }
    Ok(Some(pinch))
}

pub(super) fn meets_minimum(pinch: ExchangerZonePinch, minimum_approach_k: f64) -> bool {
    pinch.temperature_difference_k >= minimum_approach_k - INTERIOR_TOLERANCE_K
}

#[derive(Debug)]
pub(super) struct ZoneAssessment {
    pub pinch: ExchangerZonePinch,
    pub planes: Vec<ZonePlane>,
}

pub(super) fn assess(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    outlets: &[MaterialStream],
    ctx: &CalcContext,
) -> Result<Option<ZoneAssessment>, String> {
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
    let assessment = assess_planes(
        |fraction| sample_plane(&passes, fraction, ctx),
        MAX_REFINEMENT_PLANES,
    )?;
    Ok(Some(assessment))
}

fn sample_plane(
    passes: &[FullSpanPass<'_>],
    fraction: f64,
    ctx: &CalcContext,
) -> Result<ZonePlane, String> {
    use ExchangerPassDirection::{Cold, Hot};

    let mut coolest_hot = (f64::INFINITY, 0);
    let mut warmest_cold = (f64::NEG_INFINITY, 0);
    let mut phases = [[0; 3]; MAX_PASSES as usize];
    for pass in passes {
        let (temperature, counts) = pass.sample(fraction, ctx).map_err(|error| {
            format!(
                "internal zone analysis on pass {} at {:.4}% duty from the cold end: {error}",
                pass.number,
                fraction * 100.0,
            )
        })?;
        phases[usize::from(pass.number - 1)] = counts;
        match pass.direction {
            Hot if temperature < coolest_hot.0 => coolest_hot = (temperature, pass.number),
            Cold if temperature > warmest_cold.0 => warmest_cold = (temperature, pass.number),
            _ => {}
        }
    }
    Ok(ZonePlane {
        pinch: ExchangerZonePinch {
            temperature_difference_k: coolest_hot.0 - warmest_cold.0,
            duty_fraction: fraction,
            hot_pass: coolest_hot.1,
            cold_pass: warmest_cold.1,
        },
        phases,
    })
}

fn assess_planes(
    mut sample: impl FnMut(f64) -> Result<ZonePlane, String>,
    refinement_limit: usize,
) -> Result<ZoneAssessment, String> {
    let mut planes = (0..=ZONE_COUNT)
        .map(|i| sample(f64::from(i) / f64::from(ZONE_COUNT)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut refinements = 0;
    let mut left = 0;
    while left + 1 < planes.len() {
        let a = &planes[left];
        let b = &planes[left + 1];
        let lo = a.pinch.duty_fraction;
        let hi = b.pinch.duty_fraction;
        if hi - lo > MAX_PHASE_BRACKET_WIDTH
            && let Some(pass) = a.phases.iter().zip(&b.phases).position(|(a, b)| a != b)
        {
            if refinements == refinement_limit {
                return Err(format!(
                    "internal zone analysis reached its {refinement_limit}-plane refinement limit with an unresolved phase change on pass {} between {:.4}% and {:.4}% duty from the cold end",
                    pass + 1,
                    lo * 100.0,
                    hi * 100.0,
                ));
            }
            // Reuse both endpoints and test both halves for changes. The same
            // additional plane participates in the approach check for every pass.
            planes.insert(left + 1, sample(lo.midpoint(hi))?);
            refinements += 1;
        } else {
            left += 1;
        }
    }
    let pinch = planes
        .iter()
        .map(|plane| plane.pinch)
        .min_by(|a, b| {
            a.temperature_difference_k
                .total_cmp(&b.temperature_difference_k)
        })
        .expect("the terminal planes are always sampled");
    Ok(ZoneAssessment { pinch, planes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refinement_limit_reports_unresolved_pass_and_bracket() {
        let mut evaluations = 0;
        let error = assess_planes(
            |fraction| {
                evaluations += 1;
                let mut phases = [[0; 3]; MAX_PASSES as usize];
                phases[3] = if fraction < 0.321 {
                    [1, 0, 0]
                } else {
                    [1, 1, 0]
                };
                Ok(ZonePlane {
                    pinch: ExchangerZonePinch {
                        temperature_difference_k: 5.0,
                        duty_fraction: fraction,
                        hot_pass: 4,
                        cold_pass: 2,
                    },
                    phases,
                })
            },
            1,
        )
        .unwrap_err();
        assert_eq!(evaluations, usize::from(ZONE_COUNT) + 2);
        assert!(error.contains("1-plane refinement limit"), "{error}");
        assert!(
            error.contains("pass 4 between 31.2500% and 32.8125%"),
            "{error}"
        );
    }
}
