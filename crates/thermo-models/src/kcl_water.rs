//! Binary KCl/water solubility, concentrated liquid calorimetry and seed growth.

use thermo_data::{
    REFERENCE_PRESSURE, REFERENCE_TEMPERATURE,
    kcl_water::{
        KCL_BRINE_DENSITY_COEFFICIENTS, KCL_BRINE_DENSITY_FIT_MAX_MASS_FRACTION,
        KCL_BRINE_HEAT_CAPACITY_COEFFICIENTS, KCL_BRINE_MOLALITY_RANGE,
        KCL_BRINE_PRESSURE_RANGE_PA, KCL_BRINE_TEMPERATURE_RANGE_K, KCL_MOLAR_MASS_KG_MOL,
        KCL_WATER_CONCENTRATED_ENTHALPY, KCL_WATER_INFINITE_DILUTION_ENTHALPY,
        KCL_WATER_SATURATION, WATER_MOLAR_MASS_KG_MOL,
    },
};
use thermo_types::{CalculationError, Pressure, Temperature};

use crate::if97::If97Water;

fn interpolate(table: &[(f64, f64)], x: f64) -> Option<f64> {
    table.windows(2).find_map(|pair| {
        let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
        (x0..=x1)
            .contains(&x)
            .then(|| y0 + (y1 - y0) * (x - x0) / (x1 - x0))
    })
}

/// KCl mass fraction in a near-ambient-pressure saturated binary solution.
pub fn saturation_mass_fraction(temperature_k: f64) -> Result<f64, CalculationError> {
    interpolate(&KCL_WATER_SATURATION, temperature_k).ok_or_else(|| {
        CalculationError::OutsideValidityDomain(
            "binary KCl/water solubility, 298.15–356.33 K".into(),
        )
    })
}

/// Pressure is checked explicitly. The ambient-pressure correlations omit pressure corrections.
pub fn validate_brine_conditions(
    temperature_k: f64,
    pressure_pa: f64,
) -> Result<(), CalculationError> {
    let [t_min, t_max] = KCL_BRINE_TEMPERATURE_RANGE_K;
    let [p_min, p_max] = KCL_BRINE_PRESSURE_RANGE_PA;
    if !(t_min..=t_max).contains(&temperature_k) || !(p_min..=p_max).contains(&pressure_pa) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "KCl brine requires {t_min}–{t_max} K and {p_min}–{p_max} Pa absolute (got {temperature_k} K, {pressure_pa} Pa)"
        )));
    }
    Ok(())
}

/// Apparent moles of KCl per kg water. Allow roundoff when converting mole fractions.
pub fn validate_brine_molality(molality: f64) -> Result<f64, CalculationError> {
    let [min, max] = KCL_BRINE_MOLALITY_RANGE;
    if !(min - 1e-12..=max + 1e-12).contains(&molality) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "KCl brine requires {min}–{max} mol KCl/kg water (got {molality})"
        )));
    }
    Ok(molality.clamp(min, max))
}

fn solution_enthalpy_298k_j_kg_water(molality: f64) -> Result<f64, CalculationError> {
    interpolate(&KCL_WATER_CONCENTRATED_ENTHALPY, molality)
        .map(|phi| molality * (KCL_WATER_INFINITE_DILUTION_ENTHALPY + phi * 4.184))
        .ok_or_else(|| {
            CalculationError::OutsideValidityDomain(
                "298.15 K KCl solution calorimetry, 4.5–5.0 mol/kg water".into(),
            )
        })
}

#[derive(Debug, Clone, Copy)]
pub struct BrineLiquid {
    pub temperature_k: f64,
    pub molar_mass_kg_mol: f64,
    pub density_kg_m3: f64,
    pub density_extrapolated: bool,
    pub enthalpy_j_mol: f64,
    pub sensible_entropy_j_mol_k: f64,
    pub cp_j_mol_k: f64,
    pub supersaturated: bool,
}

/// Prepared homogeneous liquid correlation on an apparent water/KCl formula-unit basis.
#[derive(Debug, Clone, Copy)]
pub struct BrineIsobar {
    water_reference_isobar: crate::if97::If97Isobar,
    moles_per_kg_water: f64,
    kcl_mass_fraction: f64,
    molar_mass_kg_mol: f64,
    enthalpy_298k_j_kg_water: f64,
}

impl BrineIsobar {
    pub fn new(molality: f64, pressure_pa: f64) -> Result<Self, CalculationError> {
        let molality = validate_brine_molality(molality)?;
        validate_brine_conditions(REFERENCE_TEMPERATURE, pressure_pa)?;
        let moles_per_kg_water = WATER_MOLAR_MASS_KG_MOL.recip() + molality;
        let salt_mass = molality * KCL_MOLAR_MASS_KG_MOL;
        let total_mass = 1.0 + salt_mass;
        Ok(Self {
            water_reference_isobar: If97Water::new()?.isobar(Pressure::new(REFERENCE_PRESSURE)?)?,
            moles_per_kg_water,
            kcl_mass_fraction: salt_mass / total_mass,
            molar_mass_kg_mol: total_mass / moles_per_kg_water,
            enthalpy_298k_j_kg_water: solution_enthalpy_298k_j_kg_water(molality)?,
        })
    }

    pub fn at(self, temperature_k: f64) -> Result<BrineLiquid, CalculationError> {
        thermo_types::performance::Work::TpSample.record();
        validate_brine_conditions(temperature_k, REFERENCE_PRESSURE)?;
        let (w, t) = (self.kcl_mass_fraction, temperature_k);
        let water_volume = self
            .water_reference_isobar
            .properties(Temperature::new(t)?, crate::if97::If97Region::Liquid)?
            .specific_volume_m3_kg;
        let [c0, c1, c2, c3, c4] = KCL_BRINE_DENSITY_COEFFICIENTS;
        let celsius = t - 273.15;
        let salt_density =
            (c0 * w + c1) * (1e-6 * (celsius + c4).powi(2)).exp() / (w + c2 + c3 * celsius);
        // Archer's 5 mol/kg curve on the kg-water basis approximates the
        // heat capacity over the narrow 4.5–5 mol/kg interval.
        let [a, b, c] = KCL_BRINE_HEAT_CAPACITY_COEFFICIENTS;
        let t_ref = REFERENCE_TEMPERATURE;
        let delta = t - t_ref;
        let squared_factor = t + t_ref;
        let sensible_h =
            delta * (a + b * squared_factor / 2.0 + c * (t * t + t * t_ref + t_ref * t_ref) / 3.0);
        let sensible_s = a * (delta / t_ref).ln_1p() + delta * (b + c * squared_factor / 2.0);
        Ok(BrineLiquid {
            temperature_k: t,
            molar_mass_kg_mol: self.molar_mass_kg_mol,
            density_kg_m3: ((1.0 - w) * water_volume + w / salt_density).recip(),
            density_extrapolated: w > KCL_BRINE_DENSITY_FIT_MAX_MASS_FRACTION,
            enthalpy_j_mol: (self.enthalpy_298k_j_kg_water + sensible_h) / self.moles_per_kg_water,
            sensible_entropy_j_mol_k: sensible_s / self.moles_per_kg_water,
            cp_j_mol_k: (a + b * t + c * t * t) / self.moles_per_kg_water,
            supersaturated: w > saturation_mass_fraction(t)? + 1e-12,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CrystalYield {
    pub dissolved_kcl_kg_s: f64,
    pub dry_crystal_kg_s: f64,
}

/// Equilibrium cooling yield with conserved water, no evaporation and initially
/// dissolved KCl. The feed must be unsaturated or saturated at its inlet temperature.
pub fn cooling_yield(
    water_kg_s: f64,
    inlet_kcl_kg_s: f64,
    inlet_temperature_k: f64,
    outlet_temperature_k: f64,
) -> Result<CrystalYield, CalculationError> {
    let inlet = saturation_mass_fraction(inlet_temperature_k)?;
    let outlet = saturation_mass_fraction(outlet_temperature_k)?;
    if !water_kg_s.is_finite()
        || water_kg_s <= 0.0
        || !inlet_kcl_kg_s.is_finite()
        || inlet_kcl_kg_s < 0.0
        || inlet_kcl_kg_s / water_kg_s > inlet / (1.0 - inlet) + 1e-12
        || outlet_temperature_k > inlet_temperature_k
    {
        return Err(CalculationError::OutsideValidityDomain(
            "KCl/water cooling yield requires an initially dissolved feed and positive water flow"
                .into(),
        ));
    }
    let dissolved = inlet_kcl_kg_s.min(water_kg_s * (outlet / (1.0 - outlet)));
    Ok(CrystalYield {
        dissolved_kcl_kg_s: dissolved,
        dry_crystal_kg_s: inlet_kcl_kg_s - dissolved,
    })
}

/// Energy flow into the solution/solid boundary in W for isothermal precipitation
/// at 298.15 K. The supersaturated inlet is already at 298.15 K.
pub fn isothermal_precipitation_duty_298k(
    water_kg_s: f64,
    inlet_kcl_kg_s: f64,
) -> Result<f64, CalculationError> {
    let w = saturation_mass_fraction(298.15)?;
    let saturated_molality = (w / (1.0 - w)) / KCL_MOLAR_MASS_KG_MOL;
    let inlet_molality = (inlet_kcl_kg_s / water_kg_s) / KCL_MOLAR_MASS_KG_MOL;
    if !water_kg_s.is_finite() || water_kg_s <= 0.0 || inlet_molality < saturated_molality {
        return Err(CalculationError::OutsideValidityDomain("isothermal KCl precipitation requires supersaturated KCl solution and positive water flow".into()));
    }
    let duty = water_kg_s
        * (solution_enthalpy_298k_j_kg_water(saturated_molality)?
            - solution_enthalpy_298k_j_kg_water(inlet_molality)?);
    if !duty.is_finite() {
        return Err(CalculationError::OutsideValidityDomain(
            "KCl precipitation duty exceeds numerical range".into(),
        ));
    }
    Ok(duty)
}

#[derive(Debug, Clone, Copy)]
pub struct CrystalSizeClass {
    pub diameter_m: f64,
    pub mass_kg_s: f64,
}

/// Distribute a specified equilibrium yield on compact KCl seeds of the same
/// shape and density. Particle count is conserved and each seed grows by the
/// same absolute diameter. This geometrical allocation supplies no growth rate.
pub fn allocate_seed_growth(
    seeds: &[CrystalSizeClass],
    new_crystals_kg_s: f64,
) -> Result<Vec<CrystalSizeClass>, CalculationError> {
    let seed_mass = seeds.iter().map(|seed| seed.mass_kg_s).sum::<f64>();
    let domain_error = || {
        CalculationError::OutsideValidityDomain(
        "seed growth requires positive seed sizes and flow and a finite nonnegative crystal yield".into(),
    )
    };
    if !new_crystals_kg_s.is_finite()
        || new_crystals_kg_s < 0.0
        || !seed_mass.is_finite()
        || seed_mass <= 0.0
        || seeds.iter().any(|seed| {
            !seed.diameter_m.is_finite()
                || seed.diameter_m <= 0.0
                || !seed.mass_kg_s.is_finite()
                || seed.mass_kg_s < 0.0
        })
    {
        return Err(domain_error());
    }
    if new_crystals_kg_s == 0.0 {
        return Ok(seeds.to_vec());
    }
    let largest = seeds.iter().map(|seed| seed.diameter_m).fold(0.0, f64::max);
    let relative_mass_increase = new_crystals_kg_s / seed_mass;
    let mut upper = largest * (relative_mass_increase.ln_1p() / 3.0).exp_m1();
    if !upper.is_finite() || upper <= 0.0 {
        return Err(domain_error());
    }
    let deposition = |seed: &CrystalSizeClass, delta: f64| {
        let relative = delta / seed.diameter_m;
        // (1 + relative)^3 - 1, expressed without cancellation near zero.
        seed.mass_kg_s * relative * (3.0 + relative * (3.0 + relative))
    };
    let total_deposition = |delta| {
        seeds
            .iter()
            .filter(|seed| seed.mass_kg_s > 0.0)
            .map(|seed| deposition(seed, delta))
            .sum::<f64>()
    };
    let mut lower = 0.0;
    for _ in 0..100 {
        let midpoint = lower + (upper - lower) / 2.0;
        if total_deposition(midpoint) > new_crystals_kg_s {
            upper = midpoint;
        } else {
            lower = midpoint;
        }
    }
    let delta = lower + (upper - lower) / 2.0;
    let deposited = total_deposition(delta);
    if !deposited.is_finite() || (deposited / new_crystals_kg_s - 1.0).abs() > 1e-10 {
        return Err(domain_error());
    }
    seeds
        .iter()
        .map(|seed| {
            let grown = if seed.mass_kg_s > 0.0 {
                CrystalSizeClass {
                    diameter_m: seed.diameter_m + delta,
                    mass_kg_s: seed.mass_kg_s + deposition(seed, delta),
                }
            } else {
                *seed
            };
            if grown.diameter_m.is_finite() && grown.mass_kg_s.is_finite() {
                Ok(grown)
            } else {
                Err(domain_error())
            }
        })
        .collect()
}
