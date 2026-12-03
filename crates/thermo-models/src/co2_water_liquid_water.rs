//! Compressed pure-water standard for a prospective reactive CO₂–water package.

use thermo_data::aqueous::co2_water::{co2_water_if97_parameters, co2_water_parameters};
use thermo_data::{ComponentDatabase, REFERENCE_PRESSURE};
use thermo_types::{
    CalculationError, CaloricReference, DataMetadata, MOLAR_GAS_CONSTANT, Pressure, Temperature,
};

const REGION1_PRESSURE_PA: f64 = 16_530_000.0;
const REGION1_TEMPERATURE_K: f64 = 1386.0;
const REGION2_PRESSURE_PA: f64 = 1_000_000.0;
const REGION2_TEMPERATURE_K: f64 = 540.0;

/// IF97 liquid properties mapped onto the engine's pure ideal-water reference.
/// The water transfer Gibbs energy and volume come from the same potential.
#[derive(Debug, Clone)]
pub struct Co2WaterLiquidWaterStandard {
    pub gibbs_j_mol: f64,
    pub enthalpy_j_mol: f64,
    pub entropy_j_mol_k: f64,
    pub heat_capacity_j_mol_k: f64,
    pub volume_m3_mol: f64,
    pub fugacity_pa: f64,
    pub caloric_reference: CaloricReference,
    pub data: DataMetadata,
}

impl Co2WaterLiquidWaterStandard {
    /// Pure liquid water at 298.15–303.2 K and 100–600 kPa, before mixing and
    /// reaction. Region 2 contributes only its ideal-gas reference function.
    pub fn at(temperature: Temperature, pressure: Pressure) -> Result<Self, CalculationError> {
        co2_water_parameters()?.validate_state(temperature, pressure)?;
        let parameters = co2_water_if97_parameters()?;
        let components = ComponentDatabase::embedded()?;
        let water = components.get("water")?;
        let ideal = water.ideal_gas(temperature)?;

        let t = temperature.value();
        let if97_r = parameters.specific_gas_constant_j_kg_k * water.molar_mass().value();
        let tau_liquid = REGION1_TEMPERATURE_K / t;
        let tau_ideal = REGION2_TEMPERATURE_K / t;
        let xi = 7.1 - pressure.value() / REGION1_PRESSURE_PA;
        let eta = tau_liquid - 1.222;
        let mut liquid = Gamma::default();
        let mut gamma_pi = 0.0;
        for &(i, j, n) in &parameters.region1 {
            liquid.add(n * xi.powi(i), eta, j);
            gamma_pi -= n * f64::from(i) * xi.powi(i - 1) * eta.powi(j);
        }
        let mut reference = Gamma {
            value: (REFERENCE_PRESSURE / REGION2_PRESSURE_PA).ln(),
            ..Gamma::default()
        };
        for &(j, n) in &parameters.region2_ideal {
            reference.add(n, tau_ideal, j);
        }

        // Remove the IF97 ideal Gibbs function at p°, then restore the
        // engine's NASA7 ideal Gibbs function at the same p° and T.
        let transfer_g = if97_r * t * (liquid.value - reference.value);
        let transfer_h = if97_r * t * (tau_liquid * liquid.d1 - tau_ideal * reference.d1);
        let transfer_cp =
            -if97_r * (tau_liquid.powi(2) * liquid.d2 - tau_ideal.powi(2) * reference.d2);
        Ok(Self {
            gibbs_j_mol: ideal.enthalpy - t * ideal.entropy + transfer_g,
            enthalpy_j_mol: ideal.enthalpy + transfer_h,
            entropy_j_mol_k: ideal.entropy + (transfer_h - transfer_g) / t,
            heat_capacity_j_mol_k: ideal.heat_capacity + transfer_cp,
            volume_m3_mol: if97_r * t * gamma_pi / REGION1_PRESSURE_PA,
            fugacity_pa: REFERENCE_PRESSURE * (transfer_g / (MOLAR_GAS_CONSTANT * t)).exp(),
            caloric_reference: crate::ideal_gas_caloric_reference(),
            data: parameters.metadata(),
        })
    }
}

#[derive(Default)]
struct Gamma {
    value: f64,
    d1: f64,
    d2: f64,
}

impl Gamma {
    fn add(&mut self, coefficient: f64, base: f64, exponent: i32) {
        let term = coefficient * base.powi(exponent);
        let j = f64::from(exponent);
        self.value += term;
        self.d1 += term * j / base;
        self.d2 += term * j * (j - 1.0) / base.powi(2);
    }
}
