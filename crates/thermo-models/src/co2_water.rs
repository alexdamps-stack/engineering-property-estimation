//! Standard-state fugacities for the bounded dilute reactive CO₂–water model.

use thermo_data::aqueous::co2_water::co2_water_parameters;
use thermo_types::{CalculationError, Pressure, Temperature};

/// Liquid reference fugacities on the true mole-fraction basis.
/// The corresponding gas model is ideal, fᵥ = y p.
#[derive(Debug, Clone, Copy)]
pub struct Co2WaterVolatility {
    pub water_saturation_pressure_pa: f64,
    pub molecular_co2_henry_pa: f64,
}

impl Co2WaterVolatility {
    /// IAPWS G7-04 equations (3) and (4), with dilute-phase pressure corrections
    /// neglected over the authored TP range.
    pub fn at(temperature: Temperature, pressure: Pressure) -> Result<Self, CalculationError> {
        let parameters = co2_water_parameters()?;
        parameters.validate_state(temperature, pressure)?;
        let t_r = temperature.value() / parameters.water_critical_temperature_k;
        let tau = 1.0 - t_r;
        let log_p_r: f64 = parameters
            .water_vapor_pressure_terms
            .iter()
            .map(|&[a, b]| a * tau.powf(b) / t_r)
            .sum();
        let psat = parameters.water_critical_pressure_pa * log_p_r.exp();
        let [a, b, c] = parameters.co2_henry_terms;
        let log_h_over_psat = a / t_r + b * tau.powf(0.355) / t_r + c * t_r.powf(-0.41) * tau.exp();
        Ok(Self {
            water_saturation_pressure_pa: psat,
            molecular_co2_henry_pa: psat * log_h_over_psat.exp(),
        })
    }
}
