//! Bounded binary coexistence of low-density CO₂-rich vapor and dilute water.

use thermo_models::{
    EosCg2021, EosCg2021State,
    eos_cg_knockout::{COMPONENTS, KnockoutLiquidModel, KnockoutStandards},
};
use thermo_types::{CalculationError as Error, MOLAR_GAS_CONSTANT as R, Pressure, Temperature};

pub const TEMPERATURE_RANGE_K: [f64; 2] = [308.15, 318.15];
pub const PRESSURE_RANGE_PA: [f64; 2] = [490_000.0, 2_001_000.0];
pub const GAS_TEMPERATURE_RANGE_K: [f64; 2] = [303.15, 445.0];
pub const GAS_PRESSURE_RANGE_PA: [f64; 2] = [150_000.0, PRESSURE_RANGE_PA[1]];
pub const MAX_GAS_WATER: f64 = 0.04;
pub const MAX_LIQUID_CO2: f64 = 0.01;

pub struct KnockoutGas {
    pub density: f64,
    pub state: EosCg2021State,
}

pub struct KnockoutTieLine {
    pub vapor_water: f64,
    pub liquid_co2: f64,
    pub vapor: KnockoutGas,
    pub max_ln_fugacity_residual: f64,
    pub iterations: usize,
}

pub struct KnockoutLiquid {
    pub ln_phi: [f64; 2],
    pub enthalpy: f64,
    pub entropy: f64,
    pub cp: f64,
    pub residual_enthalpy: f64,
    pub molar_volume: f64,
}

/// Prescribed CO₂-rich gas composition. This also covers the Jensen
/// compressor path and can return metastable gas.
pub fn knockout_gas(water: f64, t: f64, p: f64) -> Result<KnockoutGas, Error> {
    if !(0.0..=MAX_GAS_WATER).contains(&water)
        || !(GAS_TEMPERATURE_RANGE_K[0]..=GAS_TEMPERATURE_RANGE_K[1]).contains(&t)
        || !(GAS_PRESSURE_RANGE_PA[0]..=GAS_PRESSURE_RANGE_PA[1]).contains(&p)
    {
        return Err(Error::OutsideValidityDomain(
            "knockout gas requires 303.15–445 K, 0.15–2.001 MPa and at most 4 mol% water".into(),
        ));
    }
    low_density_root(&EosCg2021::new(&COMPONENTS, &[1.0 - water, water])?, t, p)
}

fn low_density_root(model: &EosCg2021, t: f64, p: f64) -> Result<KnockoutGas, Error> {
    let ideal = p / (R * t);
    // This bounded density interval selects the low-density exterior.
    // It excludes the high-density EOS and all interior crossings.
    let (mut lower, mut upper) = (0.001, 1.25 * ideal);
    let (upper_p, upper_slope, _) = model.isotherm(t, upper)?;
    if upper_p < p || upper_slope <= 0.0 {
        return Err(Error::OutsideValidityDomain(
            "no low-density EOS-CG bracket".into(),
        ));
    }
    let mut density = ideal;
    for _ in 0..48 {
        let (actual_p, slope, _) = model.isotherm(t, density)?;
        if slope <= 0.0 {
            return Err(Error::OutsideValidityDomain(
                "EOS-CG gas bracket crossed a spinodal".into(),
            ));
        }
        let residual = actual_p - p;
        if residual.abs() <= 5e-12 * p {
            return Ok(KnockoutGas {
                density,
                state: model.evaluate(t, density)?,
            });
        }
        if residual < 0.0 {
            lower = density;
        } else {
            upper = density;
        }
        let trial = density - residual / slope;
        density = if lower < trial && trial < upper {
            trial
        } else {
            lower.midpoint(upper)
        };
    }
    Err(Error::NonConvergence(
        "knockout vapor density did not converge".into(),
    ))
}

fn standards(model: KnockoutLiquidModel, t: f64, p: Pressure) -> Result<KnockoutStandards, Error> {
    let t = Temperature::new(t)?;
    let saturation = model.saturation_pressure(t)?;
    let vapor = low_density_root(
        &EosCg2021::new(&[COMPONENTS[1]], &[1.0])?,
        t.value(),
        saturation.value(),
    )?;
    model.standards(t, p, saturation, &vapor.state)
}

fn check_equilibrium_domain(t: f64, p: f64) -> Result<(), Error> {
    if !(TEMPERATURE_RANGE_K[0]..=TEMPERATURE_RANGE_K[1]).contains(&t)
        || !(PRESSURE_RANGE_PA[0]..=PRESSURE_RANGE_PA[1]).contains(&p)
    {
        return Err(Error::OutsideValidityDomain(
            "CO₂–fresh-water knockout requires 308.15–318.15 K and 0.49–2.001 MPa".into(),
        ));
    }
    Ok(())
}

/// Solve sum(fᵥᵢ/f°ₗᵢ) = 1 for the binary coexistence endpoints.
/// For the ideal liquid the ratios are the liquid mole fractions. The
/// common tangent determines phase appearance and the lever rule at each T,p.
pub fn knockout_tie_line(
    model: KnockoutLiquidModel,
    t: f64,
    p: f64,
) -> Result<KnockoutTieLine, Error> {
    check_equilibrium_domain(t, p)?;
    let ln_standard = standards(model, t, Pressure::new(p)?)?.ln_fugacity_pa;
    let evaluate = |y: f64| {
        let gas = knockout_gas(y, t, p)?;
        let liquid = std::array::from_fn::<_, 2, _>(|i| {
            [1.0 - y, y][i]
                * (p.ln() + gas.state.ln_fugacity_coefficients[i] - ln_standard[i]).exp()
        });
        Ok::<_, Error>((liquid, gas))
    };
    let (mut lo, mut hi) = (0.0, MAX_GAS_WATER);
    if evaluate(lo)?.0.iter().sum::<f64>() >= 1.0 || evaluate(hi)?.0.iter().sum::<f64>() <= 1.0 {
        return Err(Error::OutsideValidityDomain(
            "knockout dew composition falls outside the gas bracket".into(),
        ));
    }
    for iterations in 1..=48 {
        let y = lo.midpoint(hi);
        let (liquid, vapor) = evaluate(y)?;
        let residual = liquid.iter().sum::<f64>() - 1.0;
        if residual.abs() <= 2e-13 {
            if liquid[0] > MAX_LIQUID_CO2 {
                return Err(Error::OutsideValidityDomain(
                    "knockout liquid exceeds 1 mol% dissolved CO₂".into(),
                ));
            }
            return Ok(KnockoutTieLine {
                vapor_water: y,
                liquid_co2: liquid[0],
                vapor,
                max_ln_fugacity_residual: (liquid[1] / (1.0 - liquid[0])).ln().abs(),
                iterations,
            });
        }
        if residual < 0.0 {
            lo = y;
        } else {
            hi = y;
        }
    }
    Err(Error::NonConvergence(
        "binary knockout tie line did not converge".into(),
    ))
}

/// Calorics and volume from derivatives of the same fugacity potential.
pub fn knockout_liquid(
    model: KnockoutLiquidModel,
    co2: f64,
    t: f64,
    p: f64,
) -> Result<KnockoutLiquid, Error> {
    check_equilibrium_domain(t, p)?;
    if !(0.0..=MAX_LIQUID_CO2).contains(&co2) {
        return Err(Error::OutsideValidityDomain(
            "knockout liquid requires at least 99 mol% water".into(),
        ));
    }
    let x = [co2, 1.0 - co2];
    let mix = |pure: [f64; 2]| x[0] * pure[0] + x[1] * pure[1];
    let pressure = Pressure::new(p)?;
    let dt = 0.01;
    let center = standards(model, t, pressure)?;
    let lower = mix(standards(model, t - dt, pressure)?.gibbs_over_rt);
    let upper = mix(standards(model, t + dt, pressure)?.gibbs_over_rt);
    let g = mix(center.gibbs_over_rt);
    let dg = (upper - lower) / (2.0 * dt);
    let d2g = (upper - 2.0 * g + lower) / dt.powi(2);
    let enthalpy = -R * t * t * dg;
    let mixing = x
        .iter()
        .filter(|&&fraction| fraction > 0.0)
        .map(|&fraction| fraction * fraction.ln())
        .sum::<f64>();
    let cp = -R * t * (2.0 * dg + t * d2g);
    if !(cp.is_finite() && cp > 0.0) {
        return Err(Error::NumericalFailure(
            "inadmissible knockout liquid heat capacity".into(),
        ));
    }
    Ok(KnockoutLiquid {
        ln_phi: center.ln_fugacity_pa.map(|ln_f| ln_f - p.ln()),
        enthalpy,
        entropy: enthalpy / t - R * (g + mixing),
        cp,
        residual_enthalpy: enthalpy - mix(center.ideal_enthalpy),
        molar_volume: mix(center.molar_volume),
    })
}
