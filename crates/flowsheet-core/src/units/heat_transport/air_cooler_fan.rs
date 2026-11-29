//! Fixed-speed air-cooler fan on a supplied, stable total-pressure curve segment.

use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional};

const DRY_AIR_GAS_CONSTANT: f64 = 287.05;
// Conservative low-pressure bounds for the constant-density fan/system model.
const MAX_TOTAL_PRESSURE_RISE_PA: f64 = 2_000.0;
const MAX_PRESSURE_RISE_FRACTION: f64 = 0.02;

/// Inputs for one fixed-speed fan and an air path with calibrated quadratic resistance.
/// Both curve endpoints must belong to the same short, stable descending segment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AirCoolerFanRating {
    /// Operating ambient absolute pressure in Pa.
    pub ambient_pressure_pa: Option<f64>,
    /// Fan curve reference inlet density in kg/m³.
    pub reference_density_kg_m3: Option<f64>,
    /// Lower endpoint of the fan curve in actual m³/s at its reference inlet.
    pub low_flow_m3_s: Option<f64>,
    /// Fan total pressure rise in Pa at the lower flow endpoint.
    pub low_flow_total_pressure_pa: Option<f64>,
    /// Upper endpoint of the fan curve in actual m³/s at its reference inlet.
    pub high_flow_m3_s: Option<f64>,
    /// Fan total pressure rise in Pa at the upper flow endpoint.
    pub high_flow_total_pressure_pa: Option<f64>,
    /// Air path cross section in m² used as the velocity basis of the loss coefficient.
    pub reference_flow_area_m2: Option<f64>,
    /// Measured or supplier-qualified total loss coefficient of the installed air path,
    /// including exit loss, based on velocity at the reference cross section.
    pub total_loss_coefficient: Option<f64>,
    /// Representative fan total efficiency over this segment, as a fraction of shaft power.
    pub total_efficiency: Option<f64>,
}

impl AirCoolerFanRating {
    pub(super) fn check(&self, issues: &mut Vec<SpecIssue>) {
        for (field, value, sign) in [
            (
                "ambient air pressure",
                self.ambient_pressure_pa,
                Sign::Positive,
            ),
            (
                "fan reference density",
                self.reference_density_kg_m3,
                Sign::Positive,
            ),
            ("fan lower airflow", self.low_flow_m3_s, Sign::Positive),
            ("fan upper airflow", self.high_flow_m3_s, Sign::Positive),
            (
                "fan total pressure at lower flow",
                self.low_flow_total_pressure_pa,
                Sign::Positive,
            ),
            (
                "fan total pressure at upper flow",
                self.high_flow_total_pressure_pa,
                Sign::NonNegative,
            ),
            (
                "air-path reference flow area",
                self.reference_flow_area_m2,
                Sign::Positive,
            ),
            (
                "air-path total loss coefficient",
                self.total_loss_coefficient,
                Sign::Positive,
            ),
            (
                "fan total efficiency",
                self.total_efficiency,
                Sign::Efficiency,
            ),
        ] {
            check_optional(issues, field, value, sign);
        }
        for (field, endpoints) in [
            (
                "fan upper airflow (must exceed lower airflow)",
                self.high_flow_m3_s.zip(self.low_flow_m3_s),
            ),
            (
                "fan total pressure at lower flow (must exceed pressure at upper flow)",
                self.low_flow_total_pressure_pa
                    .zip(self.high_flow_total_pressure_pa),
            ),
        ] {
            if let Some((high, low)) = endpoints
                && high.is_finite()
                && low.is_finite()
                && high <= low
            {
                issues.push(SpecIssue {
                    field,
                    problem: SpecProblem::OutOfRange,
                });
            }
        }
    }

    /// Rate on a common density basis. With constant loss coefficient, the density
    /// cancels from the curve intersection. Convert the resulting head and flow
    /// to operating conditions for the energy and mass balances.
    pub(super) fn rate(&self, ambient_k: f64) -> Result<RatedFan, &'static str> {
        let (
            Some(ambient_pressure),
            Some(reference_density),
            Some(q_low),
            Some(p_low),
            Some(q_high),
            Some(p_high),
            Some(area),
            Some(loss),
            Some(efficiency),
        ) = (
            self.ambient_pressure_pa,
            self.reference_density_kg_m3,
            self.low_flow_m3_s,
            self.low_flow_total_pressure_pa,
            self.high_flow_m3_s,
            self.high_flow_total_pressure_pa,
            self.reference_flow_area_m2,
            self.total_loss_coefficient,
            self.total_efficiency,
        )
        else {
            return Err("missing fan rating input");
        };
        let density = (ambient_pressure / ambient_k) / DRY_AIR_GAS_CONSTANT;
        let pressure_scale = density / reference_density;
        if p_low > MAX_TOTAL_PRESSURE_RISE_PA
            || p_low * pressure_scale
                > MAX_TOTAL_PRESSURE_RISE_PA.min(MAX_PRESSURE_RISE_FRACTION * ambient_pressure)
        {
            return Err("fan curve exceeds the low-pressure rating range");
        }

        let system_pressure = |q: f64| (0.5 * reference_density) * loss * (q / area).powi(2);
        let fan_pressure = |q: f64| {
            let fraction = (q - q_low) / (q_high - q_low);
            (1.0 - fraction) * p_low + fraction * p_high
        };
        let system_low = system_pressure(q_low);
        let system_high = system_pressure(q_high);
        if !system_low.is_finite() || !system_high.is_finite() {
            return Err("air-path pressure loss is nonfinite");
        }
        if system_low > p_low || system_high < p_high {
            return Err("fan operating point lies outside the supplied fan curve segment");
        }

        let mut low = q_low;
        let mut high = q_high;
        for _ in 0..64 {
            let q = low.midpoint(high);
            if q == low || q == high {
                break;
            }
            if fan_pressure(q) > system_pressure(q) {
                low = q;
            } else {
                high = q;
            }
        }

        let volume_flow_m3_s = low.midpoint(high);
        let head = system_pressure(volume_flow_m3_s);
        if (head - fan_pressure(volume_flow_m3_s)).abs() > 1e-9 * head {
            return Err("fan rating did not close the pressure balance");
        }
        let total_pressure_pa = head * pressure_scale;
        let mass_flow_kg_s = density * volume_flow_m3_s;
        let shaft_power_w = (volume_flow_m3_s * total_pressure_pa) / efficiency;
        if [mass_flow_kg_s, total_pressure_pa, shaft_power_w]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(
                "fan rating requires a finite positive flow, pressure rise, and shaft power",
            );
        }
        Ok(RatedFan {
            volume_flow_m3_s,
            total_pressure_pa,
            mass_flow_kg_s,
            shaft_power_w,
        })
    }
}

pub(super) struct RatedFan {
    pub(super) volume_flow_m3_s: f64,
    pub(super) total_pressure_pa: f64,
    pub(super) mass_flow_kg_s: f64,
    pub(super) shaft_power_w: f64,
}
