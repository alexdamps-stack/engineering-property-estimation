//! Bounded reactive CO₂–water equilibrium at 101325 Pa.
//!
//! The fixed 298.15 K TP path uses the embedded carbonate catalog for
//! aqueous reactions and their molality standard states. Solute activity
//! coefficients and water activity are unity. The vapor is ideal and contains
//! only water and molecular CO₂.
//! Phase transfer uses fixed water saturation pressure and a fixed Henry
//! coefficient for molecular aqueous CO₂. This is a reduced model for the
//! binary at one state point.
//!
//! The thermal TP and PH paths use a separate temperature-dependent
//! formulation over 288–313 K. Both formulations describe numerical model
//! equilibria for salt-free water and CO₂; experimental accuracy and broader
//! electrolyte or amine chemistry are outside their scope.

use thermo_data::aqueous::{AqueousSystem, assemble_reactive_aqueous_system};
use thermo_types::{CalculationError, ComponentId, InputError, Pressure, Temperature};

use crate::speciation::{AqueousActivities, AqueousSpeciation, speciate_aqueous};

mod thermal;
pub use thermal::{
    ReactiveCo2WaterPhaseEnthalpies, ReactiveCo2WaterPhaseProperties, ReactiveCo2WaterPhaseStates,
    ReactiveCo2WaterThermalState, reactive_co2_water_ph, reactive_co2_water_thermal_tp,
};

const TEMPERATURE_K: f64 = 298.15;
const PRESSURE_PA: f64 = 101_325.0;
const WATER_SATURATION_PRESSURE_PA: f64 = 3169.8;
// Sander's Hcp (0.00033 mol/(m³ Pa), aqueous-henry-flue-gas-v1) divided
// by 997.0474 kg/m³, the fixed water density for this conversion.
const CO2_HENRY_MOL_PER_KG_PA: f64 = 0.00033 / 997.0474;
const CO2_SPECIES: &str = "aqueous:carbon-dioxide";
const HYDROGEN_ION: &str = "aqueous:hydrogen-ion";
const WATER_SPECIES: &str = "aqueous:water";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactiveCo2WaterPhase {
    LiquidOnly,
    VaporLiquid,
    VaporOnly,
}

/// Apparent component amounts in mol, before accounting for aqueous reactions.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReactiveCo2WaterInventory {
    pub water_mol: f64,
    pub carbon_dioxide_mol: f64,
}

#[derive(Debug, Clone)]
pub struct ReactiveCo2WaterSpecies {
    /// Full species ID from the aqueous catalog.
    pub id: String,
    /// True species amount in mol.
    pub moles: f64,
    /// Mol per kg of current true liquid water. The solvent has no entry.
    pub molality: Option<f64>,
    /// Natural log of the dimensionless activity.
    pub ln_activity: f64,
}

#[derive(Debug, Clone)]
pub struct ReactiveCo2WaterTp {
    pub phase: ReactiveCo2WaterPhase,
    pub liquid: ReactiveCo2WaterInventory,
    pub vapor: ReactiveCo2WaterInventory,
    /// In catalog order, empty in the absence of liquid.
    pub liquid_species: Vec<ReactiveCo2WaterSpecies>,
    /// Liquid pH, defined by the catalog hydrogen-ion activity.
    pub ph: Option<f64>,
    /// Largest absolute ln(Q/K) in the liquid.
    pub max_mass_action_residual: Option<f64>,
    /// Largest scaled liquid balance residual from the aqueous speciation solve.
    pub max_liquid_balance_residual: Option<f64>,
    /// Liquid charge residual in mol of charge per kg of apparent liquid water.
    pub charge_residual_mol_per_kg_feed_water: Option<f64>,
}

/// Equilibrate a finite, nonnegative apparent water/CO₂ feed in mol.
///
/// The liquid composition, when present, stays within the aqueous catalog's
/// domain. Overall feed ratios can exceed the liquid domain because the vapor
/// carries the excess. At a phase boundary, a phase with zero inventory is
/// omitted. The returned apparent water in the liquid includes the water
/// consumed by aqueous reactions.
pub fn reactive_co2_water_tp(
    temperature_k: f64,
    pressure_pa: f64,
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<ReactiveCo2WaterTp, CalculationError> {
    let temperature = Temperature::new(temperature_k)?;
    let pressure = Pressure::new(pressure_pa)?;
    let feed = validated_feed(water_mol, carbon_dioxide_mol)?;
    if temperature_k != TEMPERATURE_K || pressure_pa != PRESSURE_PA {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "reactive CO₂–water TP requires {TEMPERATURE_K} K and {PRESSURE_PA} Pa"
        )));
    }

    // At dew, the feed vapor reaches the saturation partial pressure of water.
    let saturated_co2_pressure = pressure_pa - WATER_SATURATION_PRESSURE_PA;
    let vapor_water_per_co2 = WATER_SATURATION_PRESSURE_PA / saturated_co2_pressure;
    let water_at_dew = carbon_dioxide_mol * vapor_water_per_co2;
    if water_mol <= water_at_dew {
        return Ok(vapor_only(feed));
    }

    // At bubble, molecular CO₂ obeys Henry's law at the CO₂ partial pressure
    // left by saturated water vapor. The catalog partitions the liquid's
    // total apparent CO₂ between molecular CO₂, bicarbonate and carbonate.
    let (phase, liquid, vapor) = if carbon_dioxide_mol == 0.0 {
        (
            ReactiveCo2WaterPhase::LiquidOnly,
            feed,
            ReactiveCo2WaterInventory::default(),
        )
    } else {
        let liquid_co2_per_water = saturated_liquid_co2_per_water(
            temperature,
            pressure,
            CO2_HENRY_MOL_PER_KG_PA * saturated_co2_pressure,
        )?;
        let co2_at_bubble = water_mol * liquid_co2_per_water;
        if carbon_dioxide_mol <= co2_at_bubble {
            (
                ReactiveCo2WaterPhase::LiquidOnly,
                feed,
                ReactiveCo2WaterInventory::default(),
            )
        } else {
            // Solve the two apparent balances using both saturated phase ratios.
            // Compute each major inventory directly to retain small phases.
            let determinant = 1.0 - liquid_co2_per_water * vapor_water_per_co2;
            let liquid_water = (water_mol - water_at_dew) / determinant;
            let vapor_co2 = (carbon_dioxide_mol - co2_at_bubble) / determinant;
            let liquid_co2 = liquid_water * liquid_co2_per_water;
            let vapor_water = vapor_co2 * vapor_water_per_co2;
            if liquid_co2 == 0.0 || vapor_water == 0.0 {
                return Err(InputError::NumericalRange.into());
            }
            (
                ReactiveCo2WaterPhase::VaporLiquid,
                ReactiveCo2WaterInventory {
                    water_mol: liquid_water,
                    carbon_dioxide_mol: liquid_co2,
                },
                ReactiveCo2WaterInventory {
                    water_mol: vapor_water,
                    carbon_dioxide_mol: vapor_co2,
                },
            )
        }
    };

    let system = assemble_liquid(liquid.water_mol, liquid.carbon_dioxide_mol)?;
    let speciated = speciate_ideal_dilute(&system, temperature, pressure)?;
    with_liquid(phase, liquid, vapor, speciated)
}

fn validated_feed(
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<ReactiveCo2WaterInventory, CalculationError> {
    for (name, amount) in [
        ("water moles", water_mol),
        ("carbon dioxide moles", carbon_dioxide_mol),
    ] {
        if !amount.is_finite() {
            return Err(InputError::NonFinite(name).into());
        }
        if amount < 0.0 {
            return Err(InputError::Negative(name).into());
        }
    }
    let feed_total = water_mol + carbon_dioxide_mol;
    if !feed_total.is_finite() {
        return Err(InputError::NonFinite("total feed moles").into());
    }
    if feed_total == 0.0 {
        return Err(InputError::ZeroTotal.into());
    }
    Ok(ReactiveCo2WaterInventory {
        water_mol,
        carbon_dioxide_mol,
    })
}

fn vapor_only(feed: ReactiveCo2WaterInventory) -> ReactiveCo2WaterTp {
    ReactiveCo2WaterTp {
        phase: ReactiveCo2WaterPhase::VaporOnly,
        liquid: ReactiveCo2WaterInventory::default(),
        vapor: feed,
        liquid_species: Vec::new(),
        ph: None,
        max_mass_action_residual: None,
        max_liquid_balance_residual: None,
        charge_residual_mol_per_kg_feed_water: None,
    }
}

fn with_liquid(
    phase: ReactiveCo2WaterPhase,
    liquid: ReactiveCo2WaterInventory,
    vapor: ReactiveCo2WaterInventory,
    speciated: AqueousSpeciation<'_>,
) -> Result<ReactiveCo2WaterTp, CalculationError> {
    let ph = -ln_activity(&speciated, HYDROGEN_ION)? / std::f64::consts::LN_10;
    let mut solute_molalities = speciated.solute_molalities.into_iter();
    let liquid_species = speciated
        .system
        .species()
        .iter()
        .zip(
            speciated
                .species_moles
                .into_iter()
                .zip(speciated.ln_activities),
        )
        .map(|(species, (moles, ln_activity))| ReactiveCo2WaterSpecies {
            id: species.id.clone(),
            moles,
            molality: if species.solvent {
                None
            } else {
                solute_molalities.next()
            },
            ln_activity,
        })
        .collect();
    Ok(ReactiveCo2WaterTp {
        phase,
        liquid,
        vapor,
        liquid_species,
        ph: Some(ph),
        max_mass_action_residual: Some(
            speciated
                .mass_action_residuals
                .iter()
                .map(|residual| residual.abs())
                .fold(0.0, f64::max),
        ),
        max_liquid_balance_residual: Some(speciated.max_balance_residual),
        charge_residual_mol_per_kg_feed_water: Some(
            speciated.charge_residual_mol_per_kg_feed_water,
        ),
    })
}

fn assemble_liquid(
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<AqueousSystem, CalculationError> {
    assemble_reactive_aqueous_system(&[
        (ComponentId::new("water")?, water_mol),
        (ComponentId::new("carbon-dioxide")?, carbon_dioxide_mol),
    ])
}

fn speciate_ideal_dilute(
    system: &AqueousSystem,
    temperature: Temperature,
    pressure: Pressure,
) -> Result<AqueousSpeciation<'_>, CalculationError> {
    speciate_aqueous(system, temperature, pressure, |liquid| {
        Ok(AqueousActivities {
            basis: liquid.activity_basis,
            solute_ln_activities: liquid.solute_molalities.iter().map(|m| m.ln()).collect(),
            water_ln_activity: 0.0,
        })
    })
}

fn ln_activity(state: &AqueousSpeciation<'_>, species_id: &str) -> Result<f64, CalculationError> {
    state
        .system
        .species()
        .iter()
        .position(|species| species.id == species_id)
        .map(|index| state.ln_activities[index])
        .ok_or_else(|| CalculationError::MissingParameter(species_id.into()))
}

fn saturated_liquid_co2_per_water(
    temperature: Temperature,
    pressure: Pressure,
    target_co2_molality: f64,
) -> Result<f64, CalculationError> {
    // Fix one apparent mole of water so the bracket is independent of feed size.
    let pure_water = assemble_liquid(1.0, 0.0)?;
    let mut lower = 0.0;
    let mut upper = pure_water.domain().max_apparent_solute_mol_per_kg_water
        * pure_water.water_molar_mass_kg_per_mol();
    let target = target_co2_molality.ln();
    let ln_molecular_co2 = |carbon_dioxide_mol| {
        let system = assemble_liquid(1.0, carbon_dioxide_mol)?;
        ln_activity(
            &speciate_ideal_dilute(&system, temperature, pressure)?,
            CO2_SPECIES,
        )
    };
    if ln_molecular_co2(upper)? < target {
        return Err(CalculationError::OutsideValidityDomain(
            "water-saturated vapor requires liquid CO₂ above the aqueous catalog molality limit"
                .into(),
        ));
    }
    for _ in 0..64 {
        let midpoint = f64::midpoint(lower, upper);
        let residual = ln_molecular_co2(midpoint)? - target;
        if residual.abs() < 1e-13 {
            return Ok(midpoint);
        }
        if residual < 0.0 {
            lower = midpoint;
        } else {
            upper = midpoint;
        }
    }
    Err(CalculationError::NonConvergence(
        "reactive CO₂–water bubble composition did not close the Henry relation".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solve(water_mol: f64, carbon_dioxide_mol: f64) -> ReactiveCo2WaterTp {
        reactive_co2_water_tp(TEMPERATURE_K, PRESSURE_PA, water_mol, carbon_dioxide_mol).unwrap()
    }

    fn species<'a>(state: &'a ReactiveCo2WaterTp, id: &str) -> &'a ReactiveCo2WaterSpecies {
        state
            .liquid_species
            .iter()
            .find(|species| species.id == id)
            .unwrap()
    }

    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} differs from {expected}"
        );
    }

    #[test]
    fn pure_feed_limits_and_dilute_liquid() {
        let water = solve(10.0, 0.0);
        assert_eq!(water.phase, ReactiveCo2WaterPhase::LiquidOnly);
        assert_eq!(water.liquid.water_mol, 10.0);
        assert_eq!(water.liquid_species.len(), 3);
        assert_close(water.ph.unwrap(), 7.0, 1e-10);
        assert_eq!(species(&water, "aqueous:water").ln_activity, 0.0);
        assert!(species(&water, "aqueous:water").moles < water.liquid.water_mol);

        let co2 = solve(0.0, 10.0);
        assert_eq!(co2.phase, ReactiveCo2WaterPhase::VaporOnly);
        assert_eq!(co2.vapor.carbon_dioxide_mol, 10.0);
        assert!(co2.liquid_species.is_empty());
        assert!(co2.ph.is_none());

        let liquid = solve(10.0, 1e-4);
        assert_eq!(liquid.phase, ReactiveCo2WaterPhase::LiquidOnly);
        assert_eq!(liquid.liquid.carbon_dioxide_mol, 1e-4);
        assert_eq!(liquid.vapor.carbon_dioxide_mol, 0.0);
        let molecular_co2 = species(&liquid, CO2_SPECIES);
        assert!(molecular_co2.moles < liquid.liquid.carbon_dioxide_mol);
        assert!(
            molecular_co2.molality.unwrap() / CO2_HENRY_MOL_PER_KG_PA
                + WATER_SATURATION_PRESSURE_PA
                < PRESSURE_PA
        );
    }

    #[test]
    fn two_phase_equilibrium_closes_transfer_elements_and_charge() {
        // The overall feed far exceeds the aqueous catalog's solute limit.
        let water = 1.0;
        let co2 = 2.0;
        let state = solve(water, co2);
        assert_eq!(state.phase, ReactiveCo2WaterPhase::VaporLiquid);
        let vapor = state.vapor;
        let vapor_total = vapor.water_mol + vapor.carbon_dioxide_mol;
        let water_partial_pressure = PRESSURE_PA * (vapor.water_mol / vapor_total);
        let co2_partial_pressure = PRESSURE_PA * (vapor.carbon_dioxide_mol / vapor_total);
        assert_close(water_partial_pressure, WATER_SATURATION_PRESSURE_PA, 1e-9);
        let molecular_co2 = species(&state, CO2_SPECIES);
        assert_close(
            molecular_co2.molality.unwrap(),
            CO2_HENRY_MOL_PER_KG_PA * co2_partial_pressure,
            1e-12,
        );
        assert_close(state.liquid.water_mol + vapor.water_mol, water, 1e-14);
        assert_close(
            state.liquid.carbon_dioxide_mol + vapor.carbon_dioxide_mol,
            co2,
            1e-14,
        );

        let water_true = species(&state, "aqueous:water").moles;
        let hydrogen = species(&state, HYDROGEN_ION).moles;
        let hydroxide = species(&state, "aqueous:hydroxide").moles;
        let bicarbonate = species(&state, "aqueous:bicarbonate").moles;
        let carbonate = species(&state, "aqueous:carbonate").moles;
        assert_close(
            2.0 * (water_true + vapor.water_mol) + hydrogen + hydroxide + bicarbonate,
            2.0 * water,
            1e-12,
        );
        assert_close(
            water_true
                + vapor.water_mol
                + 2.0 * (molecular_co2.moles + vapor.carbon_dioxide_mol)
                + hydroxide
                + 3.0 * (bicarbonate + carbonate),
            water + 2.0 * co2,
            1e-12,
        );
        assert_close(
            molecular_co2.moles + bicarbonate + carbonate,
            state.liquid.carbon_dioxide_mol,
            1e-14,
        );
        assert_close(
            hydrogen - hydroxide - bicarbonate - 2.0 * carbonate,
            0.0,
            1e-12,
        );
        assert!(state.max_mass_action_residual.unwrap() <= 1e-10);
        assert!(state.max_liquid_balance_residual.unwrap() <= 1e-10);
    }

    #[test]
    fn phase_boundaries_omit_only_vanishing_phases() {
        let co2_at_bubble = saturated_liquid_co2_per_water(
            Temperature::new(TEMPERATURE_K).unwrap(),
            Pressure::new(PRESSURE_PA).unwrap(),
            CO2_HENRY_MOL_PER_KG_PA * (PRESSURE_PA - WATER_SATURATION_PRESSURE_PA),
        )
        .unwrap();
        let bubble = solve(1.0, co2_at_bubble);
        assert_eq!(bubble.phase, ReactiveCo2WaterPhase::LiquidOnly);
        let just_above_bubble = solve(1.0, co2_at_bubble.next_up());
        assert_eq!(just_above_bubble.phase, ReactiveCo2WaterPhase::VaporLiquid);
        assert!(just_above_bubble.vapor.water_mol > 0.0);

        let water_at_dew =
            WATER_SATURATION_PRESSURE_PA / (PRESSURE_PA - WATER_SATURATION_PRESSURE_PA);
        let dew = solve(water_at_dew, 1.0);
        assert_eq!(dew.phase, ReactiveCo2WaterPhase::VaporOnly);
        let just_above_dew = solve(water_at_dew.next_up(), 1.0);
        assert_eq!(just_above_dew.phase, ReactiveCo2WaterPhase::VaporLiquid);
        assert!(just_above_dew.liquid.carbon_dioxide_mol > 0.0);
        let below_dew = solve(0.01, 1.0);
        assert_eq!(below_dew.phase, ReactiveCo2WaterPhase::VaporOnly);
        assert_eq!(below_dew.vapor.water_mol, 0.01);
    }

    #[test]
    fn invalid_feeds_and_outside_domain_are_typed() {
        for (t, p) in [
            (TEMPERATURE_K.next_up(), PRESSURE_PA),
            (TEMPERATURE_K, 100_000.0),
        ] {
            assert!(matches!(
                reactive_co2_water_tp(t, p, 1.0, 0.0),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
        }
        for (water, co2, error) in [
            (0.0, 0.0, InputError::ZeroTotal),
            (-1.0, 0.0, InputError::Negative("water moles")),
            (
                0.0,
                f64::INFINITY,
                InputError::NonFinite("carbon dioxide moles"),
            ),
            (
                f64::MAX,
                f64::MAX,
                InputError::NonFinite("total feed moles"),
            ),
        ] {
            assert_eq!(
                reactive_co2_water_tp(TEMPERATURE_K, PRESSURE_PA, water, co2).unwrap_err(),
                CalculationError::InvalidInput(error)
            );
        }
    }
}
