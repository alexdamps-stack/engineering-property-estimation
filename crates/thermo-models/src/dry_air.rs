//! Standard dry air as a fixed-composition Helmholtz fluid.

use thermo_data::lemmon_air::{
    DRY_AIR_GAS_CONSTANT as R, DRY_AIR_IDEAL_COEFFICIENTS as IDEAL,
    DRY_AIR_MOLAR_MASS_KG_PER_MOL as MOLAR_MASS, DRY_AIR_REDUCING_DENSITY_MOL_PER_M3 as RHO_J,
    DRY_AIR_REDUCING_TEMPERATURE_K as T_J, DRY_AIR_RESIDUAL_TERMS as RESIDUAL,
};
use thermo_types::{CalculationError, Pressure, Temperature};

use crate::derivatives::Jet;

/// Bounded single-phase utility envelope, well above the maxcondentherm.
pub const DRY_AIR_TEMPERATURE_RANGE_K: [f64; 2] = [250.0, 500.0];
/// Absolute pressure range of the utility implementation.
pub const DRY_AIR_PRESSURE_RANGE_PA: [f64; 2] = [101_325.0, 1_000_000.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DryAirProperties {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub density_kg_per_m3: f64,
    pub enthalpy_j_per_kg: f64,
    pub cp_j_per_kg_k: f64,
}

/// Invert the Lemmon gas-density equation on the bounded utility range.
pub fn lemmon_dry_air(
    temperature: Temperature,
    pressure: Pressure,
) -> Result<DryAirProperties, CalculationError> {
    let t = temperature.value();
    let p = pressure.value();
    let [t_min, t_max] = DRY_AIR_TEMPERATURE_RANGE_K;
    let [p_min, p_max] = DRY_AIR_PRESSURE_RANGE_PA;
    if !(t_min..=t_max).contains(&t) || !(p_min..=p_max).contains(&p) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "Lemmon dry air: T={t} K and p={p} Pa require {t_min}..={t_max} K and {p_min}..={p_max} Pa absolute"
        )));
    }

    let tau = T_J / t;
    let rt = R * t;
    let target = p / (RHO_J * rt);
    // At these temperatures and pressures the gas root is near ideal. The
    // entire density bracket remains on the low-density single-phase branch.
    let mut lo = 0.0;
    let mut hi = 2.0 * target;
    if hi * (1.0 + residual(hi, tau).density_first) <= target {
        return Err(CalculationError::NonConvergence(
            "Lemmon dry-air density bracket".into(),
        ));
    }
    let mut delta = target;
    for _ in 0..52 {
        let ar = residual(delta, tau);
        let z = 1.0 + ar.density_first;
        let error = delta * z - target;
        let dp_drho = 1.0 + 2.0 * ar.density_first + ar.density_second;
        if error.abs() <= 1e-13 * target && dp_drho > 0.0 {
            let a0 = ideal_thermal(tau);
            let h = rt * (z + tau * a0.d + ar.temperature_first);
            let cv_over_r = -tau * tau * a0.dd - ar.temperature_second;
            let dp_dt = z - ar.mixed;
            let cp = R * (cv_over_r + dp_dt * dp_dt / dp_drho);
            return Ok(DryAirProperties {
                temperature,
                pressure,
                density_kg_per_m3: delta * RHO_J * MOLAR_MASS,
                enthalpy_j_per_kg: h / MOLAR_MASS,
                cp_j_per_kg_k: cp / MOLAR_MASS,
            });
        }
        if error > 0.0 {
            hi = delta;
        } else {
            lo = delta;
        }
        let newton = delta - error / dp_drho;
        delta = if newton > lo && newton < hi {
            newton
        } else {
            f64::midpoint(lo, hi)
        };
    }
    Err(CalculationError::NonConvergence(
        "Lemmon dry-air gas density".into(),
    ))
}

/// Temperature part of Eq. (24). The omitted ln(delta) is handled analytically
/// in the pressure and cancels from the temperature derivatives.
fn ideal_thermal(tau: f64) -> Jet {
    let [n1, n2, n3, n4, n5, n6, n7, n8, n9, n10, n11, n12, n13] = IDEAL;
    let x = Jet::variable(tau);
    let one = Jet::constant(1.0);
    let inv = one / x;
    inv * inv * inv * n1
        + inv * inv * n2
        + inv * n3
        + Jet::constant(n4)
        + x * n5
        + x * x.sqrt() * n6
        + x.ln() * n7
        + (-(x * -n11).exp()).ln_1p() * n8
        + (-(x * -n12).exp()).ln_1p() * n9
        + (x * n13 + ((x * -n13).exp() * (2.0 / 3.0)).ln_1p()) * n10
}

pub(crate) fn dry_air_ideal_enthalpy_j_per_mol(t: f64) -> f64 {
    let tau = T_J / t;
    R * t * (1.0 + tau * ideal_thermal(tau).d)
}

/// B and C in molar-density form, including temperature derivatives.
pub(crate) fn dry_air_virials(temperature_k: Jet) -> (Jet, Jet) {
    let tau = Jet::constant(T_J) / temperature_k;
    let mut b = Jet::constant(0.0);
    let mut c = Jet::constant(0.0);
    for (n, d, exponent, l) in RESIDUAL {
        let value = tau.powf(exponent) * n;
        if d == 1 {
            b = b + value;
            if l == 1 {
                c = c - value;
            }
        } else if d == 2 {
            c = c + value;
        }
    }
    (b * (1.0 / RHO_J), c * (2.0 / RHO_J.powi(2)))
}

#[derive(Default)]
struct ResidualDerivatives {
    density_first: f64,
    density_second: f64,
    temperature_first: f64,
    temperature_second: f64,
    mixed: f64,
}

/// Derivatives of Eq. (26), scaled by delta and tau to the relevant powers.
fn residual(delta: f64, tau: f64) -> ResidualDerivatives {
    let mut out = ResidualDerivatives::default();
    for (n, d, t, l) in RESIDUAL {
        let damping = if l == 0 { 0.0 } else { delta.powi(l) };
        let slope = f64::from(d) - f64::from(l) * damping;
        let value = n * delta.powi(d) * tau.powf(t) * (-damping).exp();
        out.density_first += value * slope;
        out.density_second += value * (slope * (slope - 1.0) - f64::from(l * l) * damping);
        out.temperature_first += value * t;
        out.temperature_second += value * t * (t - 1.0);
        out.mixed += value * slope * t;
    }
    out
}
