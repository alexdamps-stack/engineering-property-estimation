//! Experimental equilibrium CO₂ partial-pressure estimate for water/MEA/CO₂
//! at nominal 30 wt% MEA on a CO₂-free water/MEA basis.
//!
//! The empirical interpolation combines simulator results on a common nominal
//! loading coordinate. See `docs/mea-pressure-estimate.md` for the feed versus
//! liquid loading distinction and the comparison budget.

use thermo_data::mea_pressure_screen::{
    CCSI_COLD_ROWS, CCSI_MEA_FEED_G_PER_HOUR, HYSYS_PRESSURES_PA, MEA_MOLAR_MASS_G_PER_MOL,
    TEMPERATURES_K,
};
use thermo_types::CalculationError;

pub use thermo_data::mea_pressure_screen::LOADING_RANGE;

/// Supported closed temperature interval, K.
pub const TEMPERATURE_RANGE_K: [f64; 2] = [TEMPERATURES_K[0], TEMPERATURES_K[2]];
/// Engineering allowance around the estimate, with no statistical interpretation.
pub const SCREENING_FACTOR: f64 = 1.5;

/// Experimental estimate and engineering screening bounds, all in Pa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeaPressureEstimate {
    pub pressure_pa: f64,
    pub screening_lower_pa: f64,
    pub screening_upper_pa: f64,
}

/// Evaluate the bounded experimental screen for temperature in K and apparent
/// loading in mol total CO₂/mol total MEA. The solvent basis is fixed.
pub fn estimate_co2_pressure(
    temperature_k: f64,
    loading: f64,
) -> Result<MeaPressureEstimate, CalculationError> {
    let [minimum_temperature, maximum_temperature] = TEMPERATURE_RANGE_K;
    let [minimum_loading, maximum_loading] = LOADING_RANGE;
    if !(minimum_temperature..=maximum_temperature).contains(&temperature_k) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "Temperature must be {minimum_temperature:.2}–{maximum_temperature:.2} K."
        )));
    }
    if !(minimum_loading..=maximum_loading).contains(&loading) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "Apparent loading must be {minimum_loading:.2}–{maximum_loading:.2} mol CO₂/mol MEA."
        )));
    }

    let left = if temperature_k < TEMPERATURES_K[1] {
        0
    } else {
        1
    };
    let right = left + 1;
    let [log_left, log_right] = [left, right].map(|i| {
        let hysys = interpolate(loading, LOADING_RANGE, HYSYS_PRESSURES_PA[i].map(f64::ln));
        if i == 0 {
            let ccsi_loadings = CCSI_COLD_ROWS
                .map(|(flow, _)| flow * MEA_MOLAR_MASS_G_PER_MOL / CCSI_MEA_FEED_G_PER_HOUR);
            let ccsi_logs = CCSI_COLD_ROWS.map(|(_, p_kpa)| (1_000.0 * p_kpa).ln());
            (hysys + interpolate(loading, ccsi_loadings, ccsi_logs)) / 2.0
        } else {
            hysys
        }
    });
    let pressure_pa = interpolate(
        1.0 / temperature_k,
        [1.0 / TEMPERATURES_K[left], 1.0 / TEMPERATURES_K[right]],
        [log_left, log_right],
    )
    .exp();
    Ok(MeaPressureEstimate {
        pressure_pa,
        screening_lower_pa: pressure_pa / SCREENING_FACTOR,
        screening_upper_pa: pressure_pa * SCREENING_FACTOR,
    })
}

fn interpolate(x: f64, [x0, x1]: [f64; 2], [y0, y1]: [f64; 2]) -> f64 {
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}
