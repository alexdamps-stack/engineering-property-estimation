use std::f64::consts::LN_10;

use thermo_data::REFERENCE_PRESSURE;

use super::{
    CO2_SPECIES, HYDROGEN_ION, IdealGasProperties, InputError, LiquidTransfer, R,
    ReactiveCo2WaterInventory, ReactiveCo2WaterThermalState, TEMPERATURE_RANGE_K, WATER_SPECIES,
    assemble_co2_water_at, ideal_gas, liquid_enthalpy_j, speciate_thermal, thermal_pressure,
};
use thermo_types::{CalculationError, Pressure, Temperature};

#[cfg(test)]
mod tests;

/// Properties per mole of apparent phase inventory. Component order is
/// [water, CO₂]. The reference sets each pure ideal gas to h = s = 0 at
/// 298.15 K and 100000 Pa. Liquid species standards share this reference,
/// with the H⁺ gauge set to zero.
#[derive(Debug, Clone, Copy)]
pub struct ReactiveCo2WaterPhaseProperties {
    pub mole_fractions: [f64; 2],
    pub enthalpy_j_per_mol: f64,
    pub entropy_j_per_mol_k: f64,
    /// Isobaric derivative at fixed apparent phase composition, with aqueous
    /// reactions allowed to re-equilibrate.
    pub cp_j_per_mol_k: f64,
    /// Relative to the ideal gas at the same T, p and apparent composition.
    pub residual_enthalpy_j_per_mol: f64,
    /// Apparent fugacity coefficients on the mole-fraction basis
    /// fᵢ = xᵢ p φᵢ. A zero mole fraction returns the infinite-dilution limit.
    pub ln_fugacity_coefficients: [f64; 2],
}

/// Properties of the material phases returned by a thermal TP or PH solve.
#[derive(Debug, Clone, Copy)]
pub struct ReactiveCo2WaterPhaseStates {
    pub liquid: Option<ReactiveCo2WaterPhaseProperties>,
    pub vapor: Option<ReactiveCo2WaterPhaseProperties>,
}

impl ReactiveCo2WaterThermalState {
    /// Evaluate the properties of the phases retained by this thermal solve.
    /// Liquid heat capacity re-equilibrates only the aqueous reactions and
    /// uses the existing model temperature interval, including its endpoints.
    ///
    /// The liquid Gibbs potential adds RT Σ nᵢ(ln aᵢ − 1), summed over the
    /// ideal molal solutes, to the true-species standard-state Gibbs energies.
    /// Its solvent derivative supplies ln a_water = −M_water Σ mᵢ.
    pub fn phase_properties(&self) -> Result<ReactiveCo2WaterPhaseStates, CalculationError> {
        let temperature = Temperature::new(self.temperature_k)?;
        let pressure = thermal_pressure(self.pressure_pa)?;
        let ideal = ideal_gas(temperature)?;
        let liquid = self.equilibrium.liquid;
        let liquid = if liquid.water_mol > 0.0 {
            let total = liquid.water_mol + liquid.carbon_dioxide_mol;
            let x = mole_fractions(liquid, total);
            let enthalpy = self.phase_enthalpies.liquid_j / total;
            let ln_phi = self.liquid_ln_phi(temperature, pressure, x)?;
            let residual_enthalpy = enthalpy - weighted_sum(x, ideal.map(|i| i.enthalpy));

            // In the minimized ideal-molal Gibbs potential, the apparent
            // chemical potentials are those of true H₂O and molecular CO₂.
            // Their difference from the apparent ideal gas is RT ln φᵢ.
            // Euler's relation gives g_res/(RT) = sum(xᵢ ln φᵢ).
            let entropy = ideal_entropy(x, ideal, pressure)
                + residual_enthalpy / temperature.value()
                - R * weighted_sum(x, ln_phi);
            let cp = liquid_heat_capacity(
                temperature,
                pressure,
                liquid.carbon_dioxide_mol / liquid.water_mol,
            )?;
            Some(ReactiveCo2WaterPhaseProperties {
                mole_fractions: x,
                enthalpy_j_per_mol: enthalpy,
                entropy_j_per_mol_k: entropy,
                cp_j_per_mol_k: cp,
                residual_enthalpy_j_per_mol: residual_enthalpy,
                ln_fugacity_coefficients: ln_phi,
            })
        } else {
            None
        };
        let vapor = self.equilibrium.vapor;
        let vapor_total = vapor.water_mol + vapor.carbon_dioxide_mol;
        let vapor = (vapor_total > 0.0).then(|| {
            let y = mole_fractions(vapor, vapor_total);
            ReactiveCo2WaterPhaseProperties {
                mole_fractions: y,
                enthalpy_j_per_mol: self.phase_enthalpies.vapor_j / vapor_total,
                entropy_j_per_mol_k: ideal_entropy(y, ideal, pressure),
                cp_j_per_mol_k: weighted_sum(y, ideal.map(|i| i.heat_capacity)),
                residual_enthalpy_j_per_mol: 0.0,
                ln_fugacity_coefficients: [0.0; 2],
            }
        });
        Ok(ReactiveCo2WaterPhaseStates { liquid, vapor })
    }

    fn liquid_ln_phi(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        x: [f64; 2],
    ) -> Result<[f64; 2], CalculationError> {
        let transfer = LiquidTransfer::at(temperature)?;
        let ln_p = pressure.value().ln();
        let species = |id| {
            self.equilibrium
                .liquid_species
                .iter()
                .find(|species| species.id == id)
                .ok_or_else(|| CalculationError::MissingParameter(format!("liquid species {id}")))
        };
        let water = species(WATER_SPECIES)?;
        let water_ln_phi =
            transfer.water_saturation.ln_pressure + water.ln_activity - x[0].ln() - ln_p;
        let liquid = self.equilibrium.liquid;
        let co2_ln_activity_per_x = if liquid.carbon_dioxide_mol > 0.0 {
            let ln_x_co2 = if x[1] > 0.0 {
                x[1].ln()
            } else {
                liquid.carbon_dioxide_mol.ln() - (liquid.water_mol + liquid.carbon_dioxide_mol).ln()
            };
            species(CO2_SPECIES)?.ln_activity - ln_x_co2
        } else {
            // The zero-carbon assembly omits the carbon reactions. Retrieve
            // their standards from the same catalog without solving a trace feed.
            let system = assemble_co2_water_at(temperature, pressure, 1.0, 0.001)?;
            let ln_k = |id| {
                system
                    .reactions()
                    .iter()
                    .find(|r| r.id == id)
                    .map(|r| r.log10_k * LN_10)
                    .ok_or_else(|| CalculationError::MissingParameter(format!("reaction {id}")))
            };
            let ln_h = species(HYDROGEN_ION)?.ln_activity;
            let ln_carbonate_per_co2 =
                water.ln_activity - 2.0 * ln_h - ln_k("carbon-dioxide-association")?;
            let ln_bicarbonate_per_co2 =
                ln_carbonate_per_co2 + ln_h + ln_k("bicarbonate-association")?;
            // x_CO₂ counts all true carbon species. Convert their total
            // molality to the apparent mole fraction using the actual
            // solvent inventory of the water autoionization equilibrium.
            (liquid.water_mol / water.moles).ln()
                - system.water_molar_mass_kg_per_mol().ln()
                - (ln_carbonate_per_co2.exp() + ln_bicarbonate_per_co2.exp()).ln_1p()
        };
        let co2_ln_phi = co2_ln_activity_per_x - transfer.co2_solubility_mol_per_kg_pa.ln() - ln_p;
        Ok([water_ln_phi, co2_ln_phi])
    }
}

fn mole_fractions(inventory: ReactiveCo2WaterInventory, total: f64) -> [f64; 2] {
    [
        inventory.water_mol / total,
        inventory.carbon_dioxide_mol / total,
    ]
}

fn weighted_sum(x: [f64; 2], values: [f64; 2]) -> f64 {
    x[0] * values[0] + x[1] * values[1]
}

fn ideal_entropy(x: [f64; 2], ideal: [IdealGasProperties; 2], pressure: Pressure) -> f64 {
    let sum_x_ln_x: f64 = x.into_iter().filter(|&x| x > 0.0).map(|x| x * x.ln()).sum();
    weighted_sum(x, ideal.map(|i| i.entropy))
        - R * ((pressure.value() / REFERENCE_PRESSURE).ln() + sum_x_ln_x)
}

fn liquid_heat_capacity(
    temperature: Temperature,
    pressure: Pressure,
    co2_per_water: f64,
) -> Result<f64, CalculationError> {
    // Differentiate the equilibrated enthalpy at fixed apparent composition.
    // A fourth-order stencil keeps cancellation and truncation small on the
    // smooth caloric branch. One-sided stencils stay in domain at the edges.
    const STEP_K: f64 = 0.02;
    let t = temperature.value();
    let [minimum_t, maximum_t] = TEMPERATURE_RANGE_K;
    let sample = |offset: f64| {
        let temperature = Temperature::new(t + offset * STEP_K)?;
        let system = assemble_co2_water_at(temperature, pressure, 1.0, co2_per_water)?;
        let state = speciate_thermal(&system, temperature, pressure)?;
        let transfer = LiquidTransfer::at(temperature)?;
        Ok::<_, CalculationError>(
            liquid_enthalpy_j(&state, &transfer, ideal_gas(temperature)?)? / (1.0 + co2_per_water),
        )
    };
    let numerator = if t - 2.0 * STEP_K >= minimum_t && t + 2.0 * STEP_K <= maximum_t {
        8.0 * (sample(1.0)? - sample(-1.0)?) - (sample(2.0)? - sample(-2.0)?)
    } else {
        let sign = if t - 2.0 * STEP_K < minimum_t {
            1.0
        } else {
            -1.0
        };
        let center_h = sample(0.0)?;
        sign * (48.0 * (sample(sign)? - center_h) - 36.0 * (sample(2.0 * sign)? - center_h)
            + 16.0 * (sample(3.0 * sign)? - center_h)
            - 3.0 * (sample(4.0 * sign)? - center_h))
    };
    let cp = numerator / (12.0 * STEP_K);
    if !cp.is_finite() {
        return Err(InputError::NumericalRange.into());
    }
    Ok(cp)
}
