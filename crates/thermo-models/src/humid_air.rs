//! Ambient-pressure liquid-water branch of the ASHRAE RP-1485 virial model.

use thermo_data::lemmon_air::DRY_AIR_COMPOSITION;
use thermo_data::rp1485::{
    B_AIR_WATER, C_AIR_AIR_WATER, HENRY_GASES_IN_WATER, IF97_REGION1, IF97_REGION4,
    IF97_WATER_GAS_CONSTANT, LOG_NEG_C_AIR_WATER_WATER,
    MOIST_AIR_DRY_MOLAR_MASS_KG_PER_MOL as M_AIR, MOIST_AIR_GAS_CONSTANT as R,
    WATER_CRITICAL_DENSITY_KG_PER_M3, WATER_CRITICAL_TEMPERATURE_K, WATER_IDEAL_EXPONENTIALS,
    WATER_IDEAL_LINEAR_TAU, WATER_IDEAL_LOG_TAU, WATER_MOLAR_MASS_KG_PER_MOL as M_WATER,
    WATER_RESIDUAL_VIRIAL_TERMS, WATER_VAPOR_GAS_CONSTANT_J_PER_KG_K,
};
use thermo_types::{CalculationError, InputError, Pressure, Temperature};

use crate::derivatives::Jet;
use crate::dry_air::{dry_air_ideal_enthalpy_j_per_mol, dry_air_virials};

pub const HUMID_AIR_TEMPERATURE_RANGE_K: [f64; 2] = [278.15, 323.15];
pub const HUMID_AIR_PRESSURE_RANGE_PA: [f64; 2] = [84_540.0, 101_325.0];
const MASS_RATIO: f64 = M_WATER / M_AIR;

/// Exactly one moisture input. The first two variants accept dimensionless SI
/// ratios, with relative humidity expressed as a fraction in 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MoistureSpec {
    RelativeHumidity(f64),
    HumidityRatio(f64),
    DewPoint(Temperature),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HumidAirDewPoint {
    LiquidWater(Temperature),
    BelowDomain,
    Dry,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HumidAirProperties {
    pub dry_bulb: Temperature,
    pub pressure: Pressure,
    pub humidity_ratio_kg_per_kg_dry_air: f64,
    pub saturation_humidity_ratio_kg_per_kg_dry_air: f64,
    pub water_mole_fraction: f64,
    pub relative_humidity: f64,
    pub dew_point: HumidAirDewPoint,
    pub saturation_enhancement_factor: f64,
    pub enthalpy_j_per_kg_dry_air: f64,
    pub volume_m3_per_kg_dry_air: f64,
    pub humid_air_density_kg_per_m3: f64,
}

pub fn rp1485_humid_air(
    dry_bulb: Temperature,
    pressure: Pressure,
    moisture: MoistureSpec,
) -> Result<HumidAirProperties, CalculationError> {
    let t = dry_bulb.value();
    let p = pressure.value();
    check_domain(t, p)?;
    let virials = Virials::new(t);
    let (ys, enhancement) = saturation(t, p, &virials)?;
    let mut y = match moisture {
        MoistureSpec::RelativeHumidity(rh) => {
            check_moisture(rh, "relative humidity")?;
            if rh > 1.0 {
                return Err(supersaturation());
            }
            let fraction = rh * ys;
            if rh > 0.0 && fraction == 0.0 {
                return Err(InputError::NumericalRange.into());
            }
            fraction
        }
        MoistureSpec::HumidityRatio(w) => {
            check_moisture(w, "humidity ratio")?;
            w / (MASS_RATIO + w)
        }
        MoistureSpec::DewPoint(dew) => {
            let td = dew.value();
            if td > t {
                return Err(supersaturation());
            }
            check_domain(td, p)?;
            saturation(td, p, &Virials::new(td))?.0
        }
    };
    if y > ys {
        // Allow only the roundoff of a humidity-ratio conversion at saturation.
        if y - ys > 8.0 * f64::EPSILON * ys {
            return Err(supersaturation());
        }
        y = ys;
    }

    let (b, c) = virials.mixture(y);
    let density = gas_molar_density(t, p, b.v, c.v)?;
    let enthalpy = (1.0 - y) * (dry_air_ideal_enthalpy_j_per_mol(t) - dry_air_enthalpy_datum()?)
        + y * water_ideal_enthalpy(t)
        + residual_enthalpy(t, density, b, c);
    let w = humidity_ratio(y);
    let dry_mass_per_mol = (1.0 - y) * M_AIR;
    let volume = 1.0 / (density * dry_mass_per_mol);

    Ok(HumidAirProperties {
        dry_bulb,
        pressure,
        humidity_ratio_kg_per_kg_dry_air: w,
        saturation_humidity_ratio_kg_per_kg_dry_air: humidity_ratio(ys),
        water_mole_fraction: y,
        relative_humidity: y / ys,
        dew_point: dew_point(t, p, y, ys)?,
        saturation_enhancement_factor: enhancement,
        enthalpy_j_per_kg_dry_air: enthalpy / dry_mass_per_mol,
        volume_m3_per_kg_dry_air: volume,
        humid_air_density_kg_per_m3: (1.0 + w) / volume,
    })
}

fn check_domain(t: f64, p: f64) -> Result<(), CalculationError> {
    let [t_min, t_max] = HUMID_AIR_TEMPERATURE_RANGE_K;
    let [p_min, p_max] = HUMID_AIR_PRESSURE_RANGE_PA;
    if !(t_min..=t_max).contains(&t) || !(p_min..=p_max).contains(&p) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "RP-1485 humid air: T={t} K and p={p} Pa require {t_min}..={t_max} K and {p_min}..={p_max} Pa absolute"
        )));
    }
    Ok(())
}

fn check_moisture(value: f64, name: &'static str) -> Result<(), CalculationError> {
    if !value.is_finite() {
        return Err(InputError::NonFinite(name).into());
    }
    if value < 0.0 {
        return Err(InputError::Negative(name).into());
    }
    Ok(())
}

fn supersaturation() -> CalculationError {
    CalculationError::OutsideValidityDomain(
        "RP-1485 gas state: moisture exceeds saturation at the dry-bulb temperature".into(),
    )
}

fn humidity_ratio(y: f64) -> f64 {
    MASS_RATIO * y / (1.0 - y)
}

fn dew_point(t: f64, p: f64, y: f64, ys: f64) -> Result<HumidAirDewPoint, CalculationError> {
    if y == 0.0 {
        return Ok(HumidAirDewPoint::Dry);
    }
    if y == ys {
        return Ok(HumidAirDewPoint::LiquidWater(Temperature::new(t)?));
    }
    let mut lo = HUMID_AIR_TEMPERATURE_RANGE_K[0];
    if y < saturation(lo, p, &Virials::new(lo))?.0 {
        return Ok(HumidAirDewPoint::BelowDomain);
    }
    let mut hi = t;
    // Saturation mole fraction is increasing throughout the ambient envelope.
    while hi - lo > 1e-10 {
        let mid = f64::midpoint(lo, hi);
        if saturation(mid, p, &Virials::new(mid))?.0 < y {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(HumidAirDewPoint::LiquidWater(Temperature::new(
        f64::midpoint(lo, hi),
    )?))
}

struct Virials {
    b_aa: Jet,
    b_aw: Jet,
    b_ww: Jet,
    c_aaa: Jet,
    c_aaw: Jet,
    c_aww: Jet,
    c_www: Jet,
}

impl Virials {
    fn new(t: f64) -> Self {
        let temperature = Jet::variable(t);
        let inverse = Jet::constant(1.0) / temperature;
        let (b_aa, c_aaa) = dry_air_virials(temperature);
        let b_aw = B_AIR_WATER.iter().fold(Jet::constant(0.0), |sum, &(n, k)| {
            sum + (temperature * 0.01).powf(k) * (n * 1e-6)
        });
        let polynomial = |coefficients: &[f64]| {
            coefficients
                .iter()
                .rev()
                .fold(Jet::constant(0.0), |sum, &n| {
                    sum * inverse + Jet::constant(n)
                })
        };
        let c_aaw = polynomial(&C_AIR_AIR_WATER) * 1e-12;
        let c_aww = polynomial(&LOG_NEG_C_AIR_WATER_WATER).exp() * -1e-6;
        let (b_ww, c_www) = water_virials(inverse);
        Self {
            b_aa,
            b_aw,
            b_ww,
            c_aaa,
            c_aaw,
            c_aww,
            c_www,
        }
    }

    fn mixture(&self, y: f64) -> (Jet, Jet) {
        let a = 1.0 - y;
        (
            self.b_aa * a.powi(2) + self.b_aw * (2.0 * a * y) + self.b_ww * y.powi(2),
            self.c_aaa * a.powi(3)
                + self.c_aaw * (3.0 * a.powi(2) * y)
                + self.c_aww * (3.0 * a * y.powi(2))
                + self.c_www * y.powi(3),
        )
    }

    fn water_log_fugacity_coefficient(&self, y: f64, q: f64) -> f64 {
        let a = 1.0 - y;
        let (b, c) = self.mixture(y);
        let partial_b = self.b_aw.v * a + self.b_ww.v * y;
        let partial_c =
            self.c_aaw.v * a.powi(2) + self.c_aww.v * (2.0 * a * y) + self.c_www.v * y.powi(2);
        // RP-1485 Eq. (3.25) groups these pressure-virial terms by coefficient.
        // This form is the water partial-molar derivative of
        // G^r/(RT) = B*q + 0.5*(C-B²)*q², with q = p/(RT).
        (2.0 * partial_b - b.v) * q
            + (1.5 * partial_c - c.v - 2.0 * partial_b * b.v + 1.5 * b.v.powi(2)) * q.powi(2)
    }
}

fn water_virials(inverse_temperature: Jet) -> (Jet, Jet) {
    let tau = inverse_temperature * WATER_CRITICAL_TEMPERATURE_K;
    let rho = WATER_CRITICAL_DENSITY_KG_PER_M3 / M_WATER;
    let mut b = Jet::constant(0.0);
    let mut c = Jet::constant(0.0);
    // IAPWS-95 Table 3. The two nonanalytic terms are below 1e-301 in
    // reduced Helmholtz derivatives over the ambient temperature interval.
    for (n, exponent, b_weight, c_weight) in WATER_RESIDUAL_VIRIAL_TERMS {
        let term = tau.powf(exponent) * n;
        b = b + term * b_weight;
        c = c + term * c_weight;
    }
    (b * (1.0 / rho), c * (2.0 / rho.powi(2)))
}

fn gas_molar_density(t: f64, p: f64, b: f64, c: f64) -> Result<f64, CalculationError> {
    let target = p / (R * t);
    let mut density = target;
    // Here |B*rho| and |C*rho^2| are small. Iterate on the low-density gas root.
    for _ in 0..16 {
        let z = 1.0 + density * (b + c * density);
        let updated = target / z;
        if (updated - density).abs() <= 1e-13 * target {
            return Ok(updated);
        }
        density = updated;
    }
    Err(CalculationError::NonConvergence(
        "RP-1485 gas density".into(),
    ))
}

fn residual_enthalpy(t: f64, rho: f64, b: Jet, c: Jet) -> f64 {
    R * t * rho * ((b.v - t * b.d) + (c.v - 0.5 * t * c.d) * rho)
}

fn dry_air_enthalpy_datum() -> Result<f64, CalculationError> {
    static DATUM: std::sync::OnceLock<Result<f64, CalculationError>> = std::sync::OnceLock::new();
    DATUM
        .get_or_init(|| {
            let t = 273.15;
            let (b, c) = dry_air_virials(Jet::variable(t));
            let rho = gas_molar_density(t, 101_325.0, b.v, c.v)?;
            Ok(dry_air_ideal_enthalpy_j_per_mol(t) + residual_enthalpy(t, rho, b, c))
        })
        .clone()
}

fn water_ideal_enthalpy(t: f64) -> f64 {
    let tau = WATER_CRITICAL_TEMPERATURE_K / t;
    let derivative = WATER_IDEAL_LINEAR_TAU
        + WATER_IDEAL_LOG_TAU / tau
        + WATER_IDEAL_EXPONENTIALS
            .iter()
            .map(|&(n, g)| n * g / (g * tau).exp_m1())
            .sum::<f64>();
    M_WATER * WATER_VAPOR_GAS_CONSTANT_J_PER_KG_K * t * (1.0 + tau * derivative)
}

fn saturation(t: f64, p: f64, virials: &Virials) -> Result<(f64, f64), CalculationError> {
    let ps = pure_water_saturation_pressure(t);
    let rt = R * t;
    let q = p / rt;
    let reference_y = ps / p;
    let pure_log_phi = virials.water_log_fugacity_coefficient(1.0, ps / rt);
    // Exact IF97 Gibbs pressure difference for the liquid Poynting integral
    // (RP-1485 uses a second-order pressure approximation to this integral).
    let poynting = (liquid_water_gibbs(t, p) - liquid_water_gibbs(t, ps)) * M_WATER / rt;
    let tr = t / WATER_CRITICAL_TEMPERATURE_K;
    let near_critical = 1.0 - tr;
    let inverse_henry = HENRY_GASES_IN_WATER
        .into_iter()
        .zip(DRY_AIR_COMPOSITION)
        .map(|([a, b, c], (_, x))| {
            let ln_ratio =
                (a + b * near_critical.powf(0.355)) / tr + c * tr.powf(-0.41) * near_critical.exp();
            x / (1.01325 * ps * ln_ratio.exp())
        })
        .sum::<f64>();
    let mut y = reference_y;
    for _ in 0..16 {
        let ln_f = pure_log_phi - virials.water_log_fugacity_coefficient(y, q)
            + poynting
            + (-inverse_henry * (1.0 - y) * p).ln_1p();
        let f = ln_f.exp();
        let updated = reference_y * f;
        if (updated - y).abs() <= 1e-13 * reference_y {
            return Ok((updated, f));
        }
        y = updated;
    }
    Err(CalculationError::NonConvergence(
        "RP-1485 saturation enhancement".into(),
    ))
}

fn pure_water_saturation_pressure(t: f64) -> f64 {
    let [n1, n2, n3, n4, n5, n6, n7, n8, n9, n10] = IF97_REGION4;
    let theta = t + n9 / (t - n10);
    let a = theta * theta + n1 * theta + n2;
    let b = n3 * theta * theta + n4 * theta + n5;
    let c = n6 * theta * theta + n7 * theta + n8;
    1e6 * (2.0 * c / (-b + (b * b - 4.0 * a * c).sqrt())).powi(4)
}

fn liquid_water_gibbs(t: f64, p: f64) -> f64 {
    liquid_water_gibbs_jet(Jet::constant(1386.0 / t), p).v * IF97_WATER_GAS_CONSTANT * t
}

fn liquid_water_gibbs_jet(tau: Jet, p: f64) -> Jet {
    let pressure_term = 7.1 - p / 16.53e6;
    let temperature_term = tau - Jet::constant(1.222);
    IF97_REGION1
        .iter()
        .fold(Jet::constant(0.0), |sum, &(i, j, n)| {
            sum + temperature_term.powf(f64::from(j)) * (n * pressure_term.powi(i))
        })
}

/// Liquid drain enthalpy on the water triple-point reference, J/kg water.
/// This restricted IF97 helper shares the humid-air operating envelope.
pub fn rp1485_condensate_enthalpy(
    temperature: Temperature,
    pressure: Pressure,
) -> Result<f64, CalculationError> {
    let t = temperature.value();
    let p = pressure.value();
    check_domain(t, p)?;
    let tau = 1386.0 / t;
    Ok(IF97_WATER_GAS_CONSTANT * t * tau * liquid_water_gibbs_jet(Jet::variable(tau), p).d)
}
