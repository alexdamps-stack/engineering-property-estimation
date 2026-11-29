use std::{error::Error, fmt, ops::RangeInclusive};

use super::valid_step_length;

/// Sampled proportional-integral controller for normalized scalar signals.
/// Each calculation uses a caller-supplied integral contribution and returns
/// its replacement alongside the bounded actuator command.
#[derive(Debug, Clone)]
pub struct PiController {
    proportional_gain: f64,
    integral_gain_per_s: f64,
    bias: f64,
    output_limits: RangeInclusive<f64>,
}

/// The result of one controller sample at the beginning of a time interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PiStep {
    /// Actuator command as a fraction of full scale, held for the interval.
    pub output: f64,
    /// Integral contribution in actuator fraction units for the next sample.
    pub integral: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PiError {
    InvalidGains,
    InvalidOutputLimits,
    InvalidBias,
    InvalidSample,
    NonFiniteResult,
}

impl fmt::Display for PiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidGains => {
                "PI gains must be finite with the same sign when both are nonzero"
            }
            Self::InvalidOutputLimits => "PI output limits must be strictly ordered within [0, 1]",
            Self::InvalidBias => "PI bias must be within the output limits",
            Self::InvalidSample => {
                "PI needs finite signals and integral state and a positive finite step in seconds"
            }
            Self::NonFiniteResult => "PI computation produced a nonfinite value",
        })
    }
}

impl Error for PiError {}

impl PiController {
    /// The proportional gain is dimensionless and the integral gain is in s⁻¹.
    /// Bias and limits are actuator fractions. Positive gains increase the
    /// command for positive error (`setpoint - measurement`), negative gains
    /// decrease it, and a zero gain disables that term's response to error.
    pub fn new(
        proportional_gain: f64,
        integral_gain_per_s: f64,
        bias: f64,
        output_limits: RangeInclusive<f64>,
    ) -> Result<Self, PiError> {
        if !proportional_gain.is_finite()
            || !integral_gain_per_s.is_finite()
            || (proportional_gain != 0.0
                && integral_gain_per_s != 0.0
                && proportional_gain.is_sign_positive() != integral_gain_per_s.is_sign_positive())
        {
            return Err(PiError::InvalidGains);
        }
        let (&lower, &upper) = (output_limits.start(), output_limits.end());
        if !((0.0..=1.0).contains(&lower) && (0.0..=1.0).contains(&upper) && lower < upper) {
            return Err(PiError::InvalidOutputLimits);
        }
        if !output_limits.contains(&bias) {
            return Err(PiError::InvalidBias);
        }
        Ok(Self {
            proportional_gain,
            integral_gain_per_s,
            bias,
            output_limits,
        })
    }

    /// With the error held constant for `step_s`, integrates that error and
    /// computes the command. Setpoint and measurement share a dimensionless
    /// scale and may be outside [0, 1]. Pass zero for no initial integral
    /// contribution, or supply an explicitly initialized value.
    pub fn step(
        &self,
        integral: f64,
        setpoint: f64,
        measurement: f64,
        step_s: f64,
    ) -> Result<PiStep, PiError> {
        if !(integral.is_finite()
            && setpoint.is_finite()
            && measurement.is_finite()
            && valid_step_length(step_s))
        {
            return Err(PiError::InvalidSample);
        }
        let error = setpoint - measurement;
        let offset = self.bias + self.proportional_gain * error;
        let baseline = offset + integral;
        let increment = self.integral_gain_per_s * error * step_s;
        if !(baseline.is_finite() && increment.is_finite()) {
            return Err(PiError::NonFiniteResult);
        }

        let (&lower, &upper) = (self.output_limits.start(), self.output_limits.end());
        // Allow integration up to the first limit in the direction of change.
        // A command already outside the limits can integrate back toward them.
        let increment = increment.clamp((lower - baseline).min(0.0), (upper - baseline).max(0.0));
        let integral = integral + increment;
        let command = offset + integral;
        if !command.is_finite() {
            return Err(PiError::NonFiniteResult);
        }
        Ok(PiStep {
            output: command.clamp(lower, upper),
            integral,
        })
    }
}
