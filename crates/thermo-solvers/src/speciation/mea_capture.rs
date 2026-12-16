use thermo_data::enrtl::mixed::{
    reduced_mea_reaction_terms, reduced_mea_volatility_terms, reduced_mea_water_pdh,
};
use thermo_data::{
    ComponentDatabase, LiquidDatabase, PureLiquid, REFERENCE_TEMPERATURE,
    reactive_mea::MEA_IDEAL_CP,
};
use thermo_models::MixedEnrtlModel;
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError, DataMetadata, InputError, MOLAR_GAS_CONSTANT,
    Pressure, Temperature,
};

use super::{
    MeaEquilibriumConstants, MeaLiquidPhase, MeaLiquidStandards, MeaVolatilityStandard,
    ReducedMeaEnrtl,
};

mod bounded_flash;
mod dew;
mod pressure_potential;

use pressure_potential::LiquidPressurePotential;

/// Reduced, unqualified liquid equilibrium and caloric screen for loaded MEA.
/// The calculator returns fugacity rather than vapor composition or pressure.
#[derive(Debug)]
pub struct MeaCaptureScreen {
    model: MixedEnrtlModel,
    water: PureLiquid,
}

/// One equilibrium stage on an apparent inventory basis.
#[derive(Debug)]
pub struct MeaCaptureStage {
    pub temperature: Temperature,
    pub pressure: Pressure,
    /// Water, MEA and CO₂ in mol.
    pub liquid_moles: [f64; 3],
    /// Water, MEA, CO₂, nitrogen and oxygen in mol.
    pub vapor_moles: [f64; 5],
    pub liquid: MeaLiquidPhase,
    pub max_ln_fugacity_residual: f64,
}

impl MeaCaptureStage {
    /// Total enthalpy in J on the ideal-gas sensible datum at 298.15 K.
    pub fn enthalpy_j(&self) -> Result<f64, CalculationError> {
        let liquid_total = self.liquid_moles.iter().sum::<f64>();
        let mut h = liquid_total * self.liquid.enthalpy_departure_j_mol_apparent;
        let database = ComponentDatabase::embedded()?;
        for (index, id) in [
            (0, "water"),
            (2, "carbon-dioxide"),
            (3, "nitrogen"),
            (4, "oxygen"),
        ] {
            let moles =
                self.vapor_moles[index] + self.liquid_moles.get(index).copied().unwrap_or(0.0);
            if moles > 0.0 {
                h += moles * database.get(id)?.ideal_gas(self.temperature)?.enthalpy;
            }
        }
        let t = self.temperature.value();
        let datum = REFERENCE_TEMPERATURE;
        let [a, b, c, d] = MEA_IDEAL_CP;
        let mea_h = a * (t - datum)
            + b / 2.0 * (t.powi(2) - datum.powi(2))
            + c / 3.0 * (t.powi(3) - datum.powi(3))
            + d / 4.0 * (t.powi(4) - datum.powi(4));
        Ok(h + (self.vapor_moles[1] + self.liquid_moles[1]) * mea_h)
    }
}

impl MeaCaptureScreen {
    pub fn new() -> Result<Self, CalculationError> {
        Ok(Self {
            model: MixedEnrtlModel::chen_song_water_pdh(reduced_mea_water_pdh())?,
            water: LiquidDatabase::embedded()?.pure("water")?.clone(),
        })
    }

    /// Apparent feed order is water, MEA and CO₂, in mol.
    pub fn liquid_phase(
        &self,
        feed_moles: [f64; 3],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<MeaLiquidPhase, CalculationError> {
        self.liquid_with_standard(feed_moles, temperature, pressure, true)
    }

    fn liquid_with_standard(
        &self,
        feed_moles: [f64; 3],
        temperature: Temperature,
        pressure: Pressure,
        pilot_poynting: bool,
    ) -> Result<MeaLiquidPhase, CalculationError> {
        let water = self.water.vapor_pressure(temperature)?;
        let [mea, mut co2] = reduced_mea_volatility_terms(temperature);
        let t = temperature.value();
        if pilot_poynting {
            let multiplier = 34.0e-6 / (MOLAR_GAS_CONSTANT * t);
            let pressure_shift = pressure.value() - water.pressure;
            co2[0] += multiplier * pressure_shift;
            co2[1] -= multiplier * (water.pressure * water.d_ln_pressure_dt + pressure_shift / t);
        }
        let reactions = reduced_mea_reaction_terms(temperature);
        let standards = MeaLiquidStandards {
            equilibrium: MeaEquilibriumConstants {
                temperature,
                pressure,
                activity_model: self.model.metadata(),
                activity_data: self.model.data_metadata().clone(),
                reaction_data: DataMetadata {
                    identifier: "reduced-mea-composite-reactions".into(),
                    version: "1.0.0".into(),
                    source: "DWSIM Plus guide Table 12, reactions 15−17−18 and 15−17 on the native standards".into(),
                },
                native_ln_k: reactions.map(|term| term[0]),
            },
            d_ln_k_dt: reactions.map(|term| term[1]),
            volatility: [[water.ln_pressure, water.d_ln_pressure_dt], mea, co2]
                .map(|term| MeaVolatilityStandard {
                    ln_standard_fugacity_pa: term[0],
                    d_ln_standard_fugacity_dt: term[1],
                }),
            volatility_data: DataMetadata {
                identifier: "reduced-mea-molecular-transfer".into(),
                version: "1.0.0".into(),
                    source: if pilot_poynting {
                        "Embedded water saturation, Wanderley et al. (2021) Table A1 MEA, Carroll CO₂ Henry with DWSIM guide Poynting correction"
                    } else {
                        "Embedded water saturation, Wanderley et al. (2021) Table A1 MEA, and Carroll CO₂ Henry on the base pressure standard"
                    }.into(),
            },
        };
        ReducedMeaEnrtl::new(&self.model)?.liquid_phase(feed_moles, &standards)
    }

    pub const LIQUID_TEMPERATURE_RANGE_K: [f64; 2] = [303.15, 403.15];
    pub const LIQUID_PRESSURE_RANGE_PA: [f64; 2] = [7_000.0, 210_000.0];
    pub const UNLOADED_MEA_MASS_FRACTION: [f64; 2] = [0.20, 0.40];
    pub const LIQUID_CO2_LOADING: [f64; 2] = [0.0, 0.60];
    pub const MEA_MOLAR_MASS_KG_MOL: f64 = 0.061_083;
    const WATER_MOLAR_MASS_KG_MOL: f64 = 0.018_015_28;

    /// Apparent water/MEA/CO₂ liquid on the bounded flowsheet pressure potential.
    /// The returned volume is in m³ per apparent mole.
    pub fn bounded_liquid_phase(
        &self,
        amounts: [f64; 3],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<(MeaLiquidPhase, f64), CalculationError> {
        Self::validate_bounded_liquid(amounts)?;
        self.liquid_at_pressure_potential(amounts, temperature, pressure)
    }

    pub fn validate_bounded_liquid(amounts: [f64; 3]) -> Result<(), CalculationError> {
        if amounts.iter().any(|n| !n.is_finite()) {
            return Err(InputError::NonFinite("Reactive MEA liquid amount").into());
        }
        if amounts.iter().any(|&n| n < 0.0) {
            return Err(InputError::Negative("Reactive MEA liquid amount").into());
        }
        let [water, mea, carbon] = amounts;
        let water_mass = water * Self::WATER_MOLAR_MASS_KG_MOL;
        let mea_mass = mea * Self::MEA_MOLAR_MASS_KG_MOL;
        let mass_fraction = mea_mass / (water_mass + mea_mass);
        let [lo, hi] = Self::UNLOADED_MEA_MASS_FRACTION;
        let max_loading = Self::LIQUID_CO2_LOADING[1];
        if !(lo - 1e-12..=hi + 1e-12).contains(&mass_fraction)
            || !(0.0..=max_loading + 1e-12).contains(&(carbon / mea))
        {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "Reactive MEA liquid requires {:.0}–{:.0} wt% unloaded MEA and 0–{max_loading:.2} mol CO₂/mol MEA. Trial liquid: {:.3} wt%, {:.5} mol/mol",
                100.0 * lo,
                100.0 * hi,
                100.0 * mass_fraction,
                carbon / mea,
            )));
        }
        Ok(())
    }

    fn liquid_at_pressure_potential(
        &self,
        amounts: [f64; 3],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<(MeaLiquidPhase, f64), CalculationError> {
        let mut liquid = self.liquid_with_standard(amounts, temperature, pressure, false)?;
        let water = self.water.vapor_pressure(temperature)?;
        let t = temperature.value();
        let potential = LiquidPressurePotential::new(temperature, amounts);
        let delta_p = pressure.value() - water.pressure;
        let dp_sat_dt = water.pressure * water.d_ln_pressure_dt;
        for (fugacity, partial_volume) in liquid
            .ln_fugacity_pa
            .iter_mut()
            .zip(potential.partial_molar_volume)
        {
            if let Some(ln_f) = fugacity {
                *ln_f += delta_p * partial_volume / (MOLAR_GAS_CONSTANT * t);
            }
        }
        let gibbs = delta_p * potential.volume;
        liquid.gibbs_departure_j_mol_apparent += gibbs;
        liquid.enthalpy_departure_j_mol_apparent +=
            gibbs - t * (delta_p * potential.d_volume_dt - dp_sat_dt * potential.volume);
        Ok((liquid, potential.volume))
    }

    pub fn water_saturation_pressure(
        &self,
        temperature: Temperature,
    ) -> Result<f64, CalculationError> {
        Ok(self.water.vapor_pressure(temperature)?.pressure)
    }

    fn validate_bounded_feed(feed: [f64; 5]) -> Result<(), CalculationError> {
        if feed.iter().any(|n| !n.is_finite()) {
            return Err(InputError::NonFinite("Reactive MEA apparent mole fraction").into());
        }
        if feed.iter().any(|&n| n < 0.0) {
            return Err(InputError::Negative("Reactive MEA apparent mole fraction").into());
        }
        if (feed.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        Ok(())
    }

    /// Bounded water-rich TP stage. N₂ and O₂ are insoluble, and the vapor
    /// uses ideal-gas fugacity. A carbon-free or all-vapor feed is outside this
    /// stage calculation. A solvent-only feed can give a single liquid.
    pub fn tp_stage(
        &self,
        feed_moles: [f64; 5],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<MeaCaptureStage, CalculationError> {
        let [water, mea, carbon, nitrogen, oxygen] = feed_moles;
        if feed_moles.iter().any(|moles| !moles.is_finite()) {
            return Err(InputError::NonFinite("MEA stage feed amount").into());
        }
        if feed_moles.iter().any(|moles| *moles < 0.0) {
            return Err(InputError::Negative("MEA stage feed amount").into());
        }
        let total: f64 = feed_moles.iter().sum();
        if !total.is_finite() {
            return Err(InputError::NumericalRange.into());
        }
        if water == 0.0 || mea == 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "MEA equilibrium stage requires both water and MEA".into(),
            ));
        }
        let inert = nitrogen + oxygen;
        if inert == 0.0 && carbon <= mea {
            let liquid = self.liquid_phase([water, mea, carbon], temperature, pressure)?;
            let bubble_pressure = liquid
                .ln_fugacity_pa
                .iter()
                .flatten()
                .map(|value| value.exp())
                .sum::<f64>();
            if bubble_pressure <= pressure.value() {
                return Ok(MeaCaptureStage {
                    temperature,
                    pressure,
                    liquid_moles: [water, mea, carbon],
                    vapor_moles: [0.0; 5],
                    liquid,
                    max_ln_fugacity_residual: 0.0,
                });
            }
        }

        let feed = feed_moles.map(|amount| amount / total);
        let upper = feed[2].min(0.95 * feed[1]);
        let evaluate = |carbon_liquid: f64| {
            let carbon_vapor = feed[2] - carbon_liquid;
            let carrier = feed[3] + feed[4] + carbon_vapor;
            let mut liquid_moles = [feed[0], feed[1], carbon_liquid];
            for _ in 0..60 {
                let liquid = self.liquid_phase(liquid_moles, temperature, pressure)?;
                let partials = liquid
                    .ln_fugacity_pa
                    .map(|value| value.map_or(0.0, f64::exp));
                let remaining_pressure = pressure.value() - partials[0] - partials[1];
                if remaining_pressure <= 0.0 {
                    return Err(CalculationError::OutsideValidityDomain(
                        "MEA stage requires gas pressure above the water and MEA partial pressures"
                            .into(),
                    ));
                }
                let vapor_total = carrier * pressure.value() / remaining_pressure;
                let vapor_moles = [
                    carrier * partials[0] / remaining_pressure,
                    carrier * partials[1] / remaining_pressure,
                    carbon_vapor,
                    feed[3],
                    feed[4],
                ];
                let next = [
                    feed[0] - vapor_moles[0],
                    feed[1] - vapor_moles[1],
                    carbon_liquid,
                ];
                let solvent_residual = (next[0] - liquid_moles[0])
                    .abs()
                    .max((next[1] - liquid_moles[1]).abs());
                if solvent_residual < 2e-13 && next[0] >= next[1] && next[1] > carbon_liquid {
                    let carbon_partial_pressure = if carrier == 0.0 {
                        remaining_pressure
                    } else {
                        pressure.value() * carbon_vapor / vapor_total
                    };
                    let carbon_residual = (partials[2] - carbon_partial_pressure)
                        / (partials[2] + carbon_partial_pressure);
                    return Ok((carbon_residual, next, vapor_moles));
                }
                let water_vapor_fraction = partials[0] / pressure.value();
                let mut relaxation = if water_vapor_fraction > 0.6 { 0.5 } else { 1.0 };
                let mut update = std::array::from_fn(|i| {
                    liquid_moles[i] + relaxation * (next[i] - liquid_moles[i])
                });
                while update[0] < update[1] || update[1] <= carbon_liquid {
                    relaxation *= 0.5;
                    if relaxation < 1e-8 {
                        return Err(CalculationError::OutsideValidityDomain(
                            "MEA stage would leave the water-rich liquid domain".into(),
                        ));
                    }
                    update = std::array::from_fn(|i| {
                        liquid_moles[i] + relaxation * (next[i] - liquid_moles[i])
                    });
                }
                liquid_moles = update;
            }
            Err(CalculationError::NonConvergence(
                "MEA stage solvent partition".into(),
            ))
        };
        if upper <= 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "MEA two-phase stage requires positive apparent CO₂".into(),
            ));
        }
        let mut high_residual = evaluate(upper)?.0;
        if high_residual < 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "MEA stage CO₂ partition is outside the loading bracket".into(),
            ));
        }
        let (mut lower, mut upper) = (0.0, upper);
        let mut low_residual = -1.0;
        for _ in 0..52 {
            let weight = (-low_residual / (high_residual - low_residual)).clamp(0.1, 0.9);
            let trial = lower + (upper - lower) * weight;
            let (residual, liquid_moles, vapor_moles) = evaluate(trial)?;
            if residual.abs() <= 5e-10 {
                let liquid_moles = liquid_moles.map(|amount| amount * total);
                let vapor_moles = vapor_moles.map(|amount| amount * total);
                let liquid = self.liquid_phase(liquid_moles, temperature, pressure)?;
                let vapor_total = vapor_moles.iter().sum::<f64>();
                let max_ln_fugacity_residual = (0..3)
                    .map(|i| {
                        let vapor_pressure = pressure.value() * vapor_moles[i] / vapor_total;
                        (liquid.ln_fugacity_pa[i].unwrap_or(f64::NEG_INFINITY)
                            - vapor_pressure.ln())
                        .abs()
                    })
                    .fold(0.0, f64::max);
                return Ok(MeaCaptureStage {
                    temperature,
                    pressure,
                    liquid_moles,
                    vapor_moles,
                    liquid,
                    max_ln_fugacity_residual,
                });
            }
            if residual < 0.0 {
                lower = trial;
                low_residual = residual;
            } else {
                upper = trial;
                high_residual = residual;
            }
        }
        Err(CalculationError::NonConvergence(
            "MEA stage CO₂ partition".into(),
        ))
    }

    /// Invert an enthalpy in J within the supplied temperature bracket.
    pub fn ph_stage(
        &self,
        feed_moles: [f64; 5],
        pressure: Pressure,
        enthalpy_j: f64,
        bracket: [Temperature; 2],
    ) -> Result<MeaCaptureStage, CalculationError> {
        let [mut lower, mut upper] = bracket.map(Temperature::value);
        if !enthalpy_j.is_finite() || lower >= upper {
            return Err(InputError::NumericalRange.into());
        }
        let evaluate = |t| self.tp_stage(feed_moles, Temperature::new(t)?, pressure);
        let goal_tolerance = 1e-10 * enthalpy_j.abs().max(1.0);
        let low_state = evaluate(lower)?;
        let high_state = evaluate(upper)?;
        let mut low_h = low_state.enthalpy_j()?;
        let mut high_h = high_state.enthalpy_j()?;
        if (enthalpy_j - low_h).abs() <= goal_tolerance {
            return Ok(low_state);
        }
        if (enthalpy_j - high_h).abs() <= goal_tolerance {
            return Ok(high_state);
        }
        if !(low_h..=high_h).contains(&enthalpy_j) {
            return Err(CalculationError::OutsideValidityDomain(
                "MEA stage enthalpy is outside the temperature bracket".into(),
            ));
        }
        for _ in 0..48 {
            let weight = ((enthalpy_j - low_h) / (high_h - low_h)).clamp(0.1, 0.9);
            let trial = lower + (upper - lower) * weight;
            let state = evaluate(trial)?;
            let enthalpy = state.enthalpy_j()?;
            let residual = enthalpy - enthalpy_j;
            if residual.abs() <= goal_tolerance {
                return Ok(state);
            }
            if residual < 0.0 {
                lower = trial;
                low_h = enthalpy;
            } else {
                upper = trial;
                high_h = enthalpy;
            }
        }
        Err(CalculationError::NonConvergence(
            "MEA stage enthalpy".into(),
        ))
    }
}
