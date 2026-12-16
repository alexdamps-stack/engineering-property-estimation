use thermo_data::aqueous::AqueousSystem;
use thermo_data::aqueous::reactive_co2_water::{
    PRESSURE_PA, TEMPERATURE_RANGE_K, assemble_co2_water_at, reaction_enthalpy_j_per_mol,
};
use thermo_data::{
    ComponentDatabase, IdealGasProperties, LiquidDatabase, REFERENCE_TEMPERATURE, VaporPressure,
};
use thermo_types::{CalculationError, InputError, MOLAR_GAS_CONSTANT as R, Pressure, Temperature};

use super::{
    CO2_HENRY_MOL_PER_KG_PA, CO2_SPECIES, HYDROGEN_ION, ReactiveCo2WaterInventory,
    ReactiveCo2WaterPhase, ReactiveCo2WaterTp, WATER_SPECIES, ln_activity, validated_feed,
    vapor_only, with_liquid,
};
use crate::speciation::{AqueousActivities, AqueousSpeciation, speciate_aqueous};

mod phase_properties;
pub use phase_properties::{ReactiveCo2WaterPhaseProperties, ReactiveCo2WaterPhaseStates};

const CO2_SOLUBILITY_SLOPE_K: f64 = 2300.0;
const ENTHALPY_TOLERANCE_J_PER_MOL: f64 = 1e-8;
const MAX_BRACKET_ITERATIONS: usize = 76;

/// Extensive enthalpy in J on the original feed scale. Absent phases have zero
/// enthalpy. The gas standards are zero at 298.15 K and the H⁺ gauge is zero.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReactiveCo2WaterPhaseEnthalpies {
    pub liquid_j: f64,
    pub vapor_j: f64,
}

/// State on the temperature-dependent reactive CO₂–water formulation.
#[derive(Debug, Clone)]
pub struct ReactiveCo2WaterThermalState {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub equilibrium: ReactiveCo2WaterTp,
    pub phase_enthalpies: ReactiveCo2WaterPhaseEnthalpies,
    pub enthalpy_j_per_mol_apparent_feed: f64,
    /// Largest absolute partial-pressure mismatch between coexisting phases.
    pub max_phase_equilibrium_residual_pa: Option<f64>,
    /// Number of interior TP evaluations in the PH inversion, zero for TP.
    pub ph_iterations: usize,
    /// Calculated enthalpy minus the PH target. Absent for TP.
    pub enthalpy_residual_j_per_mol_apparent_feed: Option<f64>,
}

/// Equilibrate a salt-free apparent H₂O/CO₂ feed at 288–313 K and 101325 Pa.
///
/// The model uses an ideal gas and ideal molal solutes with the corresponding
/// solvent activity. It evaluates a bounded numerical formulation for this
/// binary. Phase enthalpies use the same equilibrium standard states.
/// Phase appearance is resolved to the numerical precision of the tie line.
pub fn reactive_co2_water_thermal_tp(
    temperature_k: f64,
    pressure_pa: f64,
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<ReactiveCo2WaterThermalState, CalculationError> {
    let temperature = Temperature::new(temperature_k)?;
    let pressure = thermal_pressure(pressure_pa)?;
    let feed = validated_feed(water_mol, carbon_dioxide_mol)?;
    thermal_tp(temperature, pressure, feed)
}

/// Recover a thermal equilibrium state at 101325 Pa from enthalpy in J/mol
/// apparent feed, on the same reference as [reactive_co2_water_thermal_tp].
/// The target must lie between the feed's equilibrium enthalpies at 288 and
/// 313 K inclusive, within numerical roundoff at an endpoint. The isobaric
/// enthalpy is continuous and increases with T on the liquid, two-phase and
/// vapor branches in this bounded formulation.
pub fn reactive_co2_water_ph(
    pressure_pa: f64,
    enthalpy_j_per_mol_apparent_feed: f64,
    water_mol: f64,
    carbon_dioxide_mol: f64,
) -> Result<ReactiveCo2WaterThermalState, CalculationError> {
    let pressure = thermal_pressure(pressure_pa)?;
    let feed = validated_feed(water_mol, carbon_dioxide_mol)?;
    let target = enthalpy_j_per_mol_apparent_feed;
    if !target.is_finite() {
        return Err(InputError::NonFinite("enthalpy per mole of apparent feed").into());
    }

    let [minimum_t, maximum_t] = TEMPERATURE_RANGE_K;
    let mut lower = thermal_tp(Temperature::new(minimum_t)?, pressure, feed)?;
    let mut upper = thermal_tp(Temperature::new(maximum_t)?, pressure, feed)?;
    let minimum_h = lower.enthalpy_j_per_mol_apparent_feed;
    let maximum_h = upper.enthalpy_j_per_mol_apparent_feed;
    for (endpoint, h) in [(&mut lower, minimum_h), (&mut upper, maximum_h)] {
        let residual = h - target;
        // The NASA7 integral subtracts its value at the reference temperature.
        // Allow roundoff on that subtraction scale even when sensible h is small.
        let roundoff = 32.0 * f64::EPSILON * h.abs().max(1000.0);
        if residual.abs() <= roundoff {
            endpoint.enthalpy_residual_j_per_mol_apparent_feed = Some(residual);
            return Ok(endpoint.clone());
        }
    }
    if !(minimum_h..=maximum_h).contains(&target) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "reactive CO₂–water PH requires enthalpy within {minimum_h}..={maximum_h} J/mol apparent feed"
        )));
    }
    let mut iterations = 0;
    for iteration in 1..=MAX_BRACKET_ITERATIONS {
        let Some(t) = bracket_trial(
            lower.temperature_k,
            upper.temperature_k,
            target - lower.enthalpy_j_per_mol_apparent_feed,
            upper.enthalpy_j_per_mol_apparent_feed - target,
            iteration,
        ) else {
            break;
        };
        iterations = iteration;
        let mut trial = thermal_tp(Temperature::new(t)?, pressure, feed)?;
        let residual = trial.enthalpy_j_per_mol_apparent_feed - target;
        if residual == 0.0 {
            trial.ph_iterations = iteration;
            trial.enthalpy_residual_j_per_mol_apparent_feed = Some(0.0);
            return Ok(trial);
        }
        if residual < 0.0 {
            lower = trial;
        } else {
            upper = trial;
        }
    }
    let lower_error = target - lower.enthalpy_j_per_mol_apparent_feed;
    let upper_error = upper.enthalpy_j_per_mol_apparent_feed - target;
    let (mut closest, residual) = if lower_error < upper_error {
        (lower, -lower_error)
    } else {
        (upper, upper_error)
    };
    if residual.abs() <= ENTHALPY_TOLERANCE_J_PER_MOL {
        closest.ph_iterations = iterations;
        closest.enthalpy_residual_j_per_mol_apparent_feed = Some(residual);
        return Ok(closest);
    }
    Err(CalculationError::NonConvergence(
        "reactive CO₂–water PH did not close the enthalpy balance".into(),
    ))
}

// Try interpolation first for the near-linear bubble residual and each smooth
// enthalpy branch. Bisection guarantees contraction if interpolation stalls.
fn bracket_trial(
    lower: f64,
    upper: f64,
    lower_error: f64,
    upper_error: f64,
    iteration: usize,
) -> Option<f64> {
    let first = lower.next_up();
    let last = upper.next_down();
    if first > last {
        return None;
    }
    if iteration > 12 {
        return Some(f64::midpoint(lower, upper));
    }
    let span = upper - lower;
    let error = lower_error + upper_error;
    let estimate = if lower_error <= upper_error {
        lower + span * (lower_error / error)
    } else {
        upper - span * (upper_error / error)
    };
    Some(estimate.clamp(first, last))
}

fn thermal_pressure(pressure_pa: f64) -> Result<Pressure, CalculationError> {
    let pressure = Pressure::new(pressure_pa)?;
    if pressure.value() != PRESSURE_PA {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "thermal reactive CO₂–water equilibrium requires {PRESSURE_PA} Pa"
        )));
    }
    Ok(pressure)
}

struct LiquidTransfer {
    water_saturation: VaporPressure,
    co2_solubility_mol_per_kg_pa: f64,
}

impl LiquidTransfer {
    fn at(temperature: Temperature) -> Result<Self, CalculationError> {
        let water_saturation = LiquidDatabase::embedded()?
            .pure("water")?
            .vapor_pressure(temperature)?;
        Ok(Self {
            water_saturation,
            co2_solubility_mol_per_kg_pa: CO2_HENRY_MOL_PER_KG_PA
                * (CO2_SOLUBILITY_SLOPE_K
                    * (1.0 / temperature.value() - 1.0 / REFERENCE_TEMPERATURE))
                    .exp(),
        })
    }

    fn partial_pressures(
        &self,
        state: &AqueousSpeciation<'_>,
    ) -> Result<[f64; 2], CalculationError> {
        Ok([
            self.water_saturation.pressure * state.ln_activities[state.system.water_index()].exp(),
            ln_activity(state, CO2_SPECIES)?.exp() / self.co2_solubility_mol_per_kg_pa,
        ])
    }

    fn saturated_ratios(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<[f64; 2], CalculationError> {
        // At fixed T and p, a single pair of saturated phase compositions
        // serves all overall feeds that lie on the two-phase tie line.
        let pure = assemble_co2_water_at(temperature, pressure, 1.0, 0.0)?;
        let mut lower = 0.0;
        let mut upper =
            pure.domain().max_apparent_solute_mol_per_kg_water * pure.water_molar_mass_kg_per_mol();
        let water_pressure_and_residual = |liquid_co2_per_water| {
            let system = assemble_co2_water_at(temperature, pressure, 1.0, liquid_co2_per_water)?;
            let state = speciate_thermal(&system, temperature, pressure)?;
            let [p_water, p_co2] = self.partial_pressures(&state)?;
            Ok::<_, CalculationError>((p_water, p_co2 - (pressure.value() - p_water)))
        };
        let (mut upper_water_pressure, mut upper_residual) = water_pressure_and_residual(upper)?;
        if upper_residual < 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "reactive CO₂–water saturation exceeds the liquid molality limit".into(),
            ));
        }
        let mut lower_water_pressure = self.water_saturation.pressure
            * speciate_thermal(&pure, temperature, pressure)?.ln_activities[pure.water_index()]
                .exp();
        let mut lower_residual = lower_water_pressure - pressure.value();
        // Refine each tie-line composition to a representable edge.
        for iteration in 1..=MAX_BRACKET_ITERATIONS {
            let Some(ratio) =
                bracket_trial(lower, upper, -lower_residual, upper_residual, iteration)
            else {
                let (ratio, p_water) = if lower_residual.abs() < upper_residual.abs() {
                    (lower, lower_water_pressure)
                } else {
                    (upper, upper_water_pressure)
                };
                return Ok([ratio, p_water / (pressure.value() - p_water)]);
            };
            let (p_water, residual) = water_pressure_and_residual(ratio)?;
            if residual == 0.0 {
                return Ok([ratio, p_water / (pressure.value() - p_water)]);
            }
            if residual < 0.0 {
                (lower, lower_water_pressure, lower_residual) = (ratio, p_water, residual);
            } else {
                (upper, upper_water_pressure, upper_residual) = (ratio, p_water, residual);
            }
        }
        Err(CalculationError::NonConvergence(
            "reactive CO₂–water saturation did not close the phase-transfer equations".into(),
        ))
    }
}

fn phase_amounts(
    feed: ReactiveCo2WaterInventory,
    transfer: &LiquidTransfer,
    temperature: Temperature,
    pressure: Pressure,
) -> Result<
    (
        ReactiveCo2WaterPhase,
        ReactiveCo2WaterInventory,
        ReactiveCo2WaterInventory,
    ),
    CalculationError,
> {
    use ReactiveCo2WaterPhase::{LiquidOnly, VaporLiquid, VaporOnly};
    let absent = ReactiveCo2WaterInventory::default();
    if feed.water_mol == 0.0 {
        return Ok((VaporOnly, absent, feed));
    }
    if feed.carbon_dioxide_mol == 0.0 {
        return Ok((LiquidOnly, feed, absent));
    }

    let [liquid_co2_per_water, vapor_water_per_co2] =
        transfer.saturated_ratios(temperature, pressure)?;
    let co2_at_bubble = feed.water_mol * liquid_co2_per_water;
    let water_at_dew = feed.carbon_dioxide_mol * vapor_water_per_co2;
    // At bubble, aqueous mass-action convergence limits the accuracy of the
    // saturated carbon inventory. At dew, roundoff in the vapor pressure
    // limits the much less speciation-sensitive saturated vapor inventory.
    // Compare each balance on its own component scale.
    if feed.carbon_dioxide_mol - co2_at_bubble <= 1e-12 * co2_at_bubble {
        return Ok((LiquidOnly, feed, absent));
    }
    if feed.water_mol - water_at_dew <= 32.0 * f64::EPSILON * water_at_dew {
        return Ok((VaporOnly, absent, feed));
    }

    // The apparent liquid inventory is O−2C for water and total C for CO₂.
    // Calculate each phase from its own distance to the edge to retain traces.
    let determinant = 1.0 - liquid_co2_per_water * vapor_water_per_co2;
    let liquid_water = (feed.water_mol - water_at_dew) / determinant;
    let vapor_co2 = (feed.carbon_dioxide_mol - co2_at_bubble) / determinant;
    let liquid_co2 = liquid_water * liquid_co2_per_water;
    let vapor_water = vapor_co2 * vapor_water_per_co2;
    if liquid_co2 == 0.0 || vapor_water == 0.0 {
        return Err(InputError::NumericalRange.into());
    }
    Ok((
        VaporLiquid,
        ReactiveCo2WaterInventory {
            water_mol: liquid_water,
            carbon_dioxide_mol: liquid_co2,
        },
        ReactiveCo2WaterInventory {
            water_mol: vapor_water,
            carbon_dioxide_mol: vapor_co2,
        },
    ))
}

fn speciate_thermal(
    system: &AqueousSystem,
    temperature: Temperature,
    pressure: Pressure,
) -> Result<AqueousSpeciation<'_>, CalculationError> {
    speciate_aqueous(system, temperature, pressure, |liquid| {
        Ok(AqueousActivities {
            basis: liquid.activity_basis,
            solute_ln_activities: liquid.solute_molalities.iter().map(|m| m.ln()).collect(),
            water_ln_activity: -system.water_molar_mass_kg_per_mol()
                * liquid.solute_molalities.iter().sum::<f64>(),
        })
    })
}

fn liquid_enthalpy_j(
    state: &AqueousSpeciation<'_>,
    transfer: &LiquidTransfer,
    [water_ig, co2_ig]: [IdealGasProperties; 2],
) -> Result<f64, CalculationError> {
    let t = state.temperature.value();
    let water_h = water_ig.enthalpy - R * t * t * transfer.water_saturation.d_ln_pressure_dt;
    let co2_h = co2_ig.enthalpy - R * CO2_SOLUBILITY_SLOPE_K;
    let reaction_h = |id| reaction_enthalpy_j_per_mol(id, state.temperature);
    // With h(H⁺) = 0, the catalog reactions give:
    // H₂O → H⁺ + OH⁻
    // CO₃²⁻ + 2H⁺ → CO₂* + H₂O
    // CO₃²⁻ + H⁺ → HCO₃⁻
    let hydroxide_h = water_h + reaction_h("water-dissociation")?;
    let carbonate_h = co2_h + water_h - reaction_h("carbon-dioxide-association")?;
    let bicarbonate_h = carbonate_h + reaction_h("bicarbonate-association")?;
    // The activity terms contain no enthalpy at fixed true composition.
    state
        .system
        .species()
        .iter()
        .zip(&state.species_moles)
        .map(|(species, &amount)| {
            let standard_h = match species.id.as_str() {
                WATER_SPECIES => water_h,
                CO2_SPECIES => co2_h,
                HYDROGEN_ION => 0.0,
                "aqueous:hydroxide" => hydroxide_h,
                "aqueous:carbonate" => carbonate_h,
                "aqueous:bicarbonate" => bicarbonate_h,
                id => {
                    return Err(CalculationError::MissingParameter(format!(
                        "enthalpy for {id}"
                    )));
                }
            };
            Ok(amount * standard_h)
        })
        .sum()
}

fn ideal_gas(temperature: Temperature) -> Result<[IdealGasProperties; 2], CalculationError> {
    let components = ComponentDatabase::embedded()?;
    Ok([
        components.get("water")?.ideal_gas(temperature)?,
        components.get("carbon-dioxide")?.ideal_gas(temperature)?,
    ])
}

fn thermal_tp(
    temperature: Temperature,
    pressure: Pressure,
    feed: ReactiveCo2WaterInventory,
) -> Result<ReactiveCo2WaterThermalState, CalculationError> {
    let t = temperature.value();
    let [minimum_t, maximum_t] = TEMPERATURE_RANGE_K;
    if !(minimum_t..=maximum_t).contains(&t) {
        return Err(CalculationError::OutsideValidityDomain(format!(
            "thermal reactive CO₂–water equilibrium requires {minimum_t}..={maximum_t} K"
        )));
    }

    let transfer = LiquidTransfer::at(temperature)?;
    let [water_ig, co2_ig] = ideal_gas(temperature)?;
    let (phase, liquid, vapor) = phase_amounts(feed, &transfer, temperature, pressure)?;
    let vapor_j = vapor.water_mol * water_ig.enthalpy + vapor.carbon_dioxide_mol * co2_ig.enthalpy;
    let (equilibrium, liquid_j, max_phase_equilibrium_residual_pa) = if liquid.water_mol > 0.0 {
        let system = assemble_co2_water_at(
            temperature,
            pressure,
            liquid.water_mol,
            liquid.carbon_dioxide_mol,
        )?;
        let state = speciate_thermal(&system, temperature, pressure)?;
        let liquid_j = liquid_enthalpy_j(&state, &transfer, [water_ig, co2_ig])?;
        let imbalance = if phase == ReactiveCo2WaterPhase::VaporLiquid {
            let [p_water, p_co2] = transfer.partial_pressures(&state)?;
            let vapor_total = vapor.water_mol + vapor.carbon_dioxide_mol;
            Some(
                (p_water - pressure.value() * (vapor.water_mol / vapor_total))
                    .abs()
                    .max(
                        (p_co2 - pressure.value() * (vapor.carbon_dioxide_mol / vapor_total)).abs(),
                    ),
            )
        } else {
            None
        };
        (
            with_liquid(phase, liquid, vapor, state)?,
            liquid_j,
            imbalance,
        )
    } else {
        (vapor_only(feed), 0.0, None)
    };
    let enthalpy_j_per_mol_apparent_feed =
        (liquid_j + vapor_j) / (feed.water_mol + feed.carbon_dioxide_mol);
    if !enthalpy_j_per_mol_apparent_feed.is_finite() {
        return Err(InputError::NumericalRange.into());
    }
    Ok(ReactiveCo2WaterThermalState {
        temperature_k: t,
        pressure_pa: pressure.value(),
        equilibrium,
        phase_enthalpies: ReactiveCo2WaterPhaseEnthalpies { liquid_j, vapor_j },
        enthalpy_j_per_mol_apparent_feed,
        max_phase_equilibrium_residual_pa,
        ph_iterations: 0,
        enthalpy_residual_j_per_mol_apparent_feed: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReactiveCo2WaterPhase::{LiquidOnly, VaporLiquid, VaporOnly};

    fn solve(t: f64, water: f64, co2: f64) -> ReactiveCo2WaterThermalState {
        reactive_co2_water_thermal_tp(t, PRESSURE_PA, water, co2).unwrap()
    }

    fn transfer(t: f64) -> LiquidTransfer {
        LiquidTransfer::at(Temperature::new(t).unwrap()).unwrap()
    }

    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual:.16e} differs from {expected:.16e} by more than {tolerance:e}"
        );
    }

    #[test]
    fn thermal_split_closes_true_species_charge_and_both_phase_transfers() {
        for t in [288.0, 302.5, 313.0] {
            let state = solve(t, 1.0, 2.0);
            let eq = &state.equilibrium;
            assert_eq!(eq.phase, VaporLiquid);
            assert_eq!(state.pressure_pa, PRESSURE_PA);
            let species = |id| {
                eq.liquid_species
                    .iter()
                    .find(|species| species.id == id)
                    .unwrap()
            };
            let [water, co2, hydrogen, hydroxide, bicarbonate, carbonate] = [
                WATER_SPECIES,
                CO2_SPECIES,
                HYDROGEN_ION,
                "aqueous:hydroxide",
                "aqueous:bicarbonate",
                "aqueous:carbonate",
            ]
            .map(|id| species(id).moles);
            let liquid_carbon = co2 + bicarbonate + carbonate;
            let liquid_oxygen = water + 2.0 * co2 + hydroxide + 3.0 * (bicarbonate + carbonate);
            assert_close(
                liquid_oxygen - 2.0 * liquid_carbon,
                eq.liquid.water_mol,
                1e-14,
            );
            assert_close(liquid_carbon, eq.liquid.carbon_dioxide_mol, 1e-14);
            assert_close(liquid_carbon + eq.vapor.carbon_dioxide_mol, 2.0, 1e-14);
            assert_close(
                2.0 * (water + eq.vapor.water_mol) + hydrogen + hydroxide + bicarbonate,
                2.0,
                1e-13,
            );
            assert_close(
                liquid_oxygen + eq.vapor.water_mol + 2.0 * eq.vapor.carbon_dioxide_mol,
                5.0,
                1e-13,
            );
            assert_close(
                hydrogen - hydroxide - bicarbonate - 2.0 * carbonate,
                0.0,
                1e-14,
            );
            assert!(eq.charge_residual_mol_per_kg_feed_water.unwrap().abs() < 1e-12);
            assert!(eq.max_mass_action_residual.unwrap() <= 1e-10);

            let water_activity = species(WATER_SPECIES).ln_activity;
            let solute_mol: f64 = eq
                .liquid_species
                .iter()
                .filter(|s| s.molality.is_some())
                .map(|s| s.moles)
                .sum();
            assert_close(water_activity, -solute_mol / water, 1e-16);
            let transfer = transfer(t);
            let vapor_total = eq.vapor.water_mol + eq.vapor.carbon_dioxide_mol;
            assert_close(
                transfer.water_saturation.pressure * water_activity.exp(),
                PRESSURE_PA * eq.vapor.water_mol / vapor_total,
                1e-8,
            );
            assert_close(
                species(CO2_SPECIES).molality.unwrap() / transfer.co2_solubility_mol_per_kg_pa,
                PRESSURE_PA * eq.vapor.carbon_dioxide_mol / vapor_total,
                1e-8,
            );
            assert!(state.max_phase_equilibrium_residual_pa.unwrap() <= 1e-8);
        }
    }

    #[test]
    fn thermal_homogeneous_states_and_phase_edges() {
        let t = 303.0;
        let transfer = transfer(t);
        let [bubble_co2, dew_water] = transfer
            .saturated_ratios(
                Temperature::new(t).unwrap(),
                Pressure::new(PRESSURE_PA).unwrap(),
            )
            .unwrap();
        let bubble = solve(t, 1.0, bubble_co2);
        assert_eq!(bubble.equilibrium.phase, LiquidOnly);
        assert_eq!(bubble.phase_enthalpies.vapor_j, 0.0);
        let dew = solve(t, dew_water, 1.0);
        assert_eq!(dew.equilibrium.phase, VaporOnly);
        assert_eq!(dew.phase_enthalpies.liquid_j, 0.0);
        assert!(dew.equilibrium.liquid_species.is_empty());

        let rounded_bubble = solve(t, 1.0, bubble_co2.next_up());
        assert_eq!(rounded_bubble.equilibrium.phase, LiquidOnly);
        let rounded_dew = solve(t, dew_water.next_up(), 1.0);
        assert_eq!(rounded_dew.equilibrium.phase, VaporOnly);

        let near_bubble = solve(t, 1.0, bubble_co2 + 1e-13);
        assert_eq!(near_bubble.equilibrium.phase, VaporLiquid);
        assert!(near_bubble.equilibrium.vapor.water_mol > 0.0);
        let near_dew = solve(t, dew_water + 1e-13, 1.0);
        assert_eq!(near_dew.equilibrium.phase, VaporLiquid);
        assert!(near_dew.equilibrium.liquid.carbon_dioxide_mol > 0.0);

        let liquid = solve(t, 1.0, bubble_co2 * 0.5);
        assert_eq!(liquid.equilibrium.phase, LiquidOnly);
        let trial_bubble_pressure: f64 = liquid
            .equilibrium
            .liquid_species
            .iter()
            .map(|species| match species.id.as_str() {
                WATER_SPECIES => species.ln_activity.exp() * transfer.water_saturation.pressure,
                CO2_SPECIES => species.molality.unwrap() / transfer.co2_solubility_mol_per_kg_pa,
                _ => 0.0,
            })
            .sum();
        assert!(trial_bubble_pressure < PRESSURE_PA);
        let vapor = solve(t, dew_water * 0.5, 1.0);
        assert_eq!(vapor.equilibrium.phase, VaporOnly);
        assert!(
            vapor.equilibrium.vapor.water_mol / vapor.equilibrium.vapor.carbon_dioxide_mol
                < dew_water
        );
        assert_eq!(solve(t, 1.0, 0.0).equilibrium.phase, LiquidOnly);
        let pure_co2 = solve(REFERENCE_TEMPERATURE, 0.0, 1.0);
        assert_eq!(pure_co2.equilibrium.phase, VaporOnly);
        assert_eq!(pure_co2.enthalpy_j_per_mol_apparent_feed, 0.0);
    }

    #[test]
    fn ph_round_trip_closes_energy_across_both_phase_boundaries() {
        let t = 300.0;
        let [bubble_co2, dew_water] = transfer(t)
            .saturated_ratios(
                Temperature::new(t).unwrap(),
                Pressure::new(PRESSURE_PA).unwrap(),
            )
            .unwrap();
        for (t, water, co2, phase) in [
            (t - 1e-5, 1.0, bubble_co2, LiquidOnly),
            (t + 1e-5, 1.0, bubble_co2, VaporLiquid),
            (t - 1e-5, dew_water, 1.0, VaporLiquid),
            (t + 1e-5, dew_water, 1.0, VaporOnly),
            (t, 3.0, 0.0, LiquidOnly),
            (t, 0.0, 5.0, VaporOnly),
        ] {
            let tp = solve(t, water, co2);
            let h = tp.enthalpy_j_per_mol_apparent_feed;
            let ph = reactive_co2_water_ph(PRESSURE_PA, h, water, co2).unwrap();
            assert_eq!(tp.equilibrium.phase, phase);
            assert_eq!(ph.equilibrium.phase, phase);
            assert_close(ph.temperature_k, t, 1e-9);
            assert!(ph.ph_iterations > 0);
            let residual = ph.enthalpy_residual_j_per_mol_apparent_feed.unwrap();
            assert_close(residual, 0.0, ENTHALPY_TOLERANCE_J_PER_MOL);
            assert_eq!(residual, ph.enthalpy_j_per_mol_apparent_feed - h);
            for state in [tp, ph] {
                let phase_h = state.phase_enthalpies;
                assert_eq!(
                    state.enthalpy_j_per_mol_apparent_feed,
                    (phase_h.liquid_j + phase_h.vapor_j) / (water + co2)
                );
            }
        }
    }

    #[test]
    fn ph_preserves_temperature_endpoints_and_rejects_outside_targets() {
        let [lo, hi] = TEMPERATURE_RANGE_K;
        for (water, co2) in [(1.0, 0.0), (1.0, 0.2), (0.0, 1.0)] {
            for (endpoint_t, outside_t, h_increment) in
                [(lo, lo.next_down(), -1e-7), (hi, hi.next_up(), 1e-7)]
            {
                let h = solve(endpoint_t, water, co2).enthalpy_j_per_mol_apparent_feed;
                let endpoint = reactive_co2_water_ph(PRESSURE_PA, h, water, co2).unwrap();
                assert_eq!(endpoint.temperature_k, endpoint_t);
                assert_eq!(
                    endpoint.enthalpy_residual_j_per_mol_apparent_feed,
                    Some(0.0)
                );
                let rounded_h = if h_increment < 0.0 {
                    h.next_down()
                } else {
                    h.next_up()
                };
                let rounded = reactive_co2_water_ph(PRESSURE_PA, rounded_h, water, co2).unwrap();
                assert_eq!(rounded.temperature_k, endpoint_t);
                assert_eq!(
                    rounded.enthalpy_residual_j_per_mol_apparent_feed,
                    Some(h - rounded_h)
                );
                assert!(matches!(
                    reactive_co2_water_ph(PRESSURE_PA, h + h_increment, water, co2),
                    Err(CalculationError::OutsideValidityDomain(_))
                ));
                assert!(matches!(
                    reactive_co2_water_thermal_tp(outside_t, PRESSURE_PA, water, co2),
                    Err(CalculationError::OutsideValidityDomain(_))
                ));
            }
        }
        assert!(matches!(
            reactive_co2_water_ph(PRESSURE_PA.next_up(), 0.0, 1.0, 2.0),
            Err(CalculationError::OutsideValidityDomain(_))
        ));
        assert!(matches!(
            reactive_co2_water_ph(PRESSURE_PA, f64::NAN, 1.0, 2.0),
            Err(CalculationError::InvalidInput(InputError::NonFinite(_)))
        ));
    }
}
