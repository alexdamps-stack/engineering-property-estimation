//! Reactive TP flash of the dilute binary CO₂–water system.

use thermo_data::aqueous::co2_water::{Co2WaterParameters, co2_water_parameters};
use thermo_models::Co2WaterVolatility;
use thermo_types::{
    CalculationError, DataMetadata, InputError, ModelMetadata, Pressure, Temperature,
    ValidityStatus,
};

use crate::speciation::{AqueousActivities, speciate_aqueous};

pub use thermo_data::aqueous::co2_water::CO2_WATER_COMPONENT_IDS;

const PRESSURE_RESIDUAL_TOLERANCE: f64 = 1e-12;
const MAX_TIE_LINE_ITERATIONS: usize = 64;
const MOLECULAR_CO2_ID: &str = "aqueous:carbon-dioxide";

#[derive(Debug, Clone)]
pub struct Co2WaterSpeciesAmount {
    pub id: String,
    pub moles: f64,
    pub ln_activity: f64,
}

#[derive(Debug, Clone)]
pub struct Co2WaterLiquid {
    /// Apparent moles in [water, CO₂] order. CO₂ is total dissolved carbon.
    pub apparent_moles: [f64; 2],
    pub species: Vec<Co2WaterSpeciesAmount>,
    pub fugacities_pa: [f64; 2],
    pub charge_residual_mol_per_kg_feed_water: f64,
    pub max_chemical_balance_residual: f64,
    pub max_ln_mass_action_residual: f64,
}

impl Co2WaterLiquid {
    /// Neutral dissolved CO₂ in the reduced carbonate convention (CO₂*).
    pub fn molecular_co2_moles(&self) -> f64 {
        self.species
            .iter()
            .find(|species| species.id == MOLECULAR_CO2_ID)
            .map_or(0.0, |species| species.moles)
    }

    fn with_inventory(mut self, amounts: [f64; 2]) -> Result<Self, CalculationError> {
        for species in &mut self.species {
            // Trial speciation is on a one mol apparent water basis.
            species.moles *= amounts[0];
            if !species.moles.is_finite() || species.moles <= 0.0 {
                return Err(InputError::NumericalRange.into());
            }
        }
        self.apparent_moles = amounts;
        Ok(self)
    }
}

#[derive(Debug, Clone)]
pub struct Co2WaterVapor {
    /// Apparent moles in [water, CO₂] order.
    pub apparent_moles: [f64; 2],
    pub mole_fractions: [f64; 2],
    pub fugacities_pa: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Co2WaterTp {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub liquid: Option<Co2WaterLiquid>,
    pub vapor: Option<Co2WaterVapor>,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub validity: ValidityStatus,
    pub tie_line_iterations: usize,
    /// Maximum absolute apparent balance error divided by feed moles.
    pub max_component_balance_residual: f64,
    /// Present only when material vapor and liquid coexist.
    pub max_ln_fugacity_residual: Option<f64>,
}

/// Solve at T and p from apparent [water, CO₂] moles. The computed binary tie
/// line partitions the feed by the lever rule. Single-phase states retain the
/// original apparent inventory, and an incipient phase has no material moles.
pub fn co2_water_tp(
    feed_moles: [f64; 2],
    temperature: Temperature,
    pressure: Pressure,
) -> Result<Co2WaterTp, CalculationError> {
    let [water, co2] = feed_moles;
    let total = water + co2;
    if !water.is_finite() || !co2.is_finite() || !total.is_finite() {
        return Err(InputError::NonFinite("reactive CO2-water feed moles").into());
    }
    if water < 0.0 || co2 < 0.0 {
        return Err(InputError::Negative("reactive CO2-water feed moles").into());
    }
    if total == 0.0 {
        return Err(InputError::ZeroTotal.into());
    }

    let parameters = co2_water_parameters()?;
    let flash = Flash {
        parameters,
        volatility: Co2WaterVolatility::at(temperature, pressure)?,
        temperature,
        pressure,
    };
    let p = pressure.value();
    let (saturated, data, tie_line_iterations) = flash.tie_line()?;
    let [fw, fc] = saturated.fugacities_pa;
    let y = [fw / (fw + fc), fc / (fw + fc)];
    let r = saturated.apparent_moles[1];
    let x = [1.0 / (1.0 + r), r / (1.0 + r)];
    let determinant = x[0] * y[1] - x[1] * y[0];
    let liquid_numerator = water * y[1] - co2 * y[0];
    let vapor_numerator = co2 * x[0] - water * x[1];

    let (liquid, vapor) = if vapor_numerator <= 0.0 {
        let ratio = co2 / water;
        if co2 > 0.0 && ratio == 0.0 {
            return Err(InputError::NumericalRange.into());
        }
        let (liquid, _) = flash.liquid(ratio)?;
        (Some(liquid.with_inventory(feed_moles)?), None)
    } else if liquid_numerator <= 0.0 {
        let fractions = [water / total, co2 / total];
        if feed_moles
            .into_iter()
            .zip(fractions)
            .any(|(amount, fraction)| amount > 0.0 && fraction == 0.0)
        {
            return Err(InputError::NumericalRange.into());
        }
        (None, Some(vapor_state(feed_moles, fractions, p)))
    } else {
        let liquid_amounts = x.map(|fraction| (fraction / determinant) * liquid_numerator);
        let vapor_amounts = y.map(|fraction| (fraction / determinant) * vapor_numerator);
        if liquid_amounts
            .into_iter()
            .chain(vapor_amounts)
            .any(|amount| !amount.is_finite() || amount <= 0.0)
        {
            return Err(InputError::NumericalRange.into());
        }
        let liquid = saturated.with_inventory(liquid_amounts)?;
        (Some(liquid), Some(vapor_state(vapor_amounts, y, p)))
    };
    let liquid_amounts = liquid
        .as_ref()
        .map_or([0.0; 2], |phase| phase.apparent_moles);
    let vapor_amounts = vapor
        .as_ref()
        .map_or([0.0; 2], |phase| phase.apparent_moles);
    let max_component_balance_residual = (0..2)
        .map(|i| (((liquid_amounts[i] - feed_moles[i]) + vapor_amounts[i]) / total).abs())
        .fold(0.0, f64::max);
    let max_ln_fugacity_residual = liquid.as_ref().zip(vapor.as_ref()).map(|(l, v)| {
        (0..2)
            .map(|i| (l.fugacities_pa[i] / v.fugacities_pa[i]).ln().abs())
            .fold(0.0, f64::max)
    });

    Ok(Co2WaterTp {
        temperature,
        pressure,
        liquid,
        vapor,
        model: ModelMetadata {
            identifier: "reactive-co2-water-tp".into(),
            implementation_version: "1.0.0".into(),
            formulation: "Ideal true-species aqueous mixing, IAPWS Henry and water vapor-pressure references, ideal vapor, pressure-independent carbonate constants".into(),
        },
        data,
        validity: ValidityStatus::WithinDeclaredDomain,
        tie_line_iterations,
        max_component_balance_residual,
        max_ln_fugacity_residual,
    })
}

fn vapor_state(apparent_moles: [f64; 2], mole_fractions: [f64; 2], pressure: f64) -> Co2WaterVapor {
    Co2WaterVapor {
        apparent_moles,
        mole_fractions,
        fugacities_pa: mole_fractions.map(|fraction| fraction * pressure),
    }
}

struct Flash<'a> {
    parameters: &'a Co2WaterParameters,
    volatility: Co2WaterVolatility,
    temperature: Temperature,
    pressure: Pressure,
}

impl Flash<'_> {
    fn liquid(
        &self,
        co2_per_water: f64,
    ) -> Result<(Co2WaterLiquid, DataMetadata), CalculationError> {
        let apparent_moles = [1.0, co2_per_water];
        let system =
            self.parameters
                .assemble_liquid(apparent_moles, self.temperature, self.pressure)?;
        let water_molar_mass = system.water_molar_mass_kg_per_mol();
        let result = speciate_aqueous(&system, self.temperature, self.pressure, |trial| {
            let total: f64 = trial.species_mol_per_kg_feed_water.iter().sum();
            let x_water = trial.species_mol_per_kg_feed_water[trial.water_index] / total;
            Ok(AqueousActivities {
                basis: trial.activity_basis,
                water_ln_activity: x_water.ln(),
                solute_ln_activities: trial
                    .species_mol_per_kg_feed_water
                    .iter()
                    .enumerate()
                    .filter(|&(index, _)| index != trial.water_index)
                    .map(|(_, moles)| (moles / (total * water_molar_mass)).ln())
                    .collect(),
            })
        })?;

        let total: f64 = result.species_moles.iter().sum();
        let species = system
            .species()
            .iter()
            .zip(&result.species_moles)
            .zip(&result.ln_activities)
            .map(|((species, &moles), &ln_activity)| Co2WaterSpeciesAmount {
                id: species.id.clone(),
                moles,
                ln_activity,
            })
            .collect();
        let mut liquid = Co2WaterLiquid {
            apparent_moles,
            species,
            fugacities_pa: [0.0; 2],
            charge_residual_mol_per_kg_feed_water: result.charge_residual_mol_per_kg_feed_water,
            max_chemical_balance_residual: result.max_balance_residual,
            max_ln_mass_action_residual: result
                .mass_action_residuals
                .iter()
                .map(|residual| residual.abs())
                .fold(0.0, f64::max),
        };
        liquid.fugacities_pa = [
            self.volatility.water_saturation_pressure_pa
                * (result.species_moles[system.water_index()] / total),
            self.volatility.molecular_co2_henry_pa * (liquid.molecular_co2_moles() / total),
        ];
        Ok((liquid, system.metadata().clone()))
    }

    fn tie_line(&self) -> Result<(Co2WaterLiquid, DataMetadata, usize), CalculationError> {
        let (pure_water, _) = self.liquid(0.0)?;
        let upper = self.parameters.max_co2_moles_per_mol_water()?;
        let (rich_liquid, _) = self.liquid(upper)?;
        let p = self.pressure.value();
        if pure_water.fugacities_pa[0] >= p || rich_liquid.fugacities_pa.iter().sum::<f64>() <= p {
            return Err(CalculationError::OutsideValidityDomain(
                "reactive CO2-water tie line lies outside the dilute liquid model".into(),
            ));
        }
        let mut lo = 0.0;
        let mut hi = upper;
        for iteration in 1..=MAX_TIE_LINE_ITERATIONS {
            let mid = f64::midpoint(lo, hi);
            let (liquid, data) = self.liquid(mid)?;
            let residual = liquid.fugacities_pa.iter().sum::<f64>() / p - 1.0;
            if residual.abs() <= PRESSURE_RESIDUAL_TOLERANCE {
                return Ok((liquid, data, iteration));
            }
            if residual < 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Err(CalculationError::NonConvergence(
            "reactive CO2-water tie line pressure residual".into(),
        ))
    }
}
