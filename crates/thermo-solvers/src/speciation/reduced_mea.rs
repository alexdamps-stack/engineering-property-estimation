//! Akula et al. Appendix D14–D21 reaction network with caller-supplied constants.

use thermo_data::enrtl::mixed::EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
use thermo_models::{MixedEnrtlModel, MixedEnrtlState};
use thermo_types::Temperature;
use thermo_types::{
    CalculationError as Error, DataMetadata, InputError, MOLAR_GAS_CONSTANT as R, ModelMetadata,
    Pressure,
};

use super::{log_reaction_quotient, solve_activity_updates};

/// True-species order for the feed prefix, liquid result and standard-state shifts.
pub const REDUCED_MEA_SPECIES_IDS: [&str; 6] = [
    "aqueous:water",
    "aqueous:monoethanolamine",
    "aqueous:carbon-dioxide",
    "aqueous:monoethanolammonium",
    "aqueous:mea-carbamate",
    "aqueous:bicarbonate",
];
const WATER: usize = 0;
const MEA: usize = 1;
const CO2: usize = 2;
const MEAH: usize = 3;
const CARBAMATE: usize = 4;
const BICARBONATE: usize = 5;
const FIXED_ACTIVITY_TOLERANCE: f64 = 1e-12;
const REACTIONS: [&[(usize, f64)]; 2] = [
    &[(MEA, -2.0), (CO2, -1.0), (MEAH, 1.0), (CARBAMATE, 1.0)],
    &[
        (WATER, -1.0),
        (MEA, -1.0),
        (CO2, -1.0),
        (MEAH, 1.0),
        (BICARBONATE, 1.0),
    ],
];

/// State-specific inputs for D14/D15. The caller attests that the constants
/// and the named activity dataset were determined on compatible conventions.
#[derive(Debug, Clone)]
pub struct MeaEquilibriumConstants {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub activity_model: ModelMetadata,
    pub activity_data: DataMetadata,
    pub reaction_data: DataMetadata,
    /// Forward ln(K), in D14/D15 order, from D22 or a matched fit.
    /// Water and MEA use their pure-liquid standards. CO₂, MEAH⁺,
    /// MEACOO⁻ and HCO₃⁻ use aqueous infinite-dilution mole-fraction standards.
    pub native_ln_k: [f64; 2],
}

/// Molecular liquid transfer standard relative to the ideal gas at the same
/// temperature. The solute uses the model's aqueous infinite-dilution standard.
#[derive(Debug, Clone, Copy)]
pub struct MeaVolatilityStandard {
    /// ln(f° / 1 Pa), where f° is the fugacity at unit liquid activity.
    pub ln_standard_fugacity_pa: f64,
    /// Temperature derivative of ln(f° / 1 Pa) at fixed total pressure, K⁻¹.
    pub d_ln_standard_fugacity_dt: f64,
}

/// State-specific standards for the two reactions and three volatile species.
/// The caller supplies mutually consistent fugacity, equilibrium constant and
/// temperature derivatives on the same eNRTL reference scales.
#[derive(Debug, Clone)]
pub struct MeaLiquidStandards {
    pub equilibrium: MeaEquilibriumConstants,
    /// Derivatives at fixed total pressure, in the same order as native_ln_k.
    pub d_ln_k_dt: [f64; 2],
    /// Order is water, MEA and molecular CO₂.
    pub volatility: [MeaVolatilityStandard; 3],
    pub volatility_data: DataMetadata,
}

/// Properties of a speciated liquid for phase transfer and energy balances.
#[derive(Debug)]
pub struct MeaLiquidPhase {
    pub liquid: MeaReducedLiquid,
    /// ln(fᵢ / 1 Pa) for apparent water, MEA and CO₂. None means zero fugacity.
    pub ln_fugacity_pa: [Option<f64>; 3],
    /// Relative to the ideal gas with the same apparent composition, T and P.
    pub gibbs_departure_j_mol_apparent: f64,
    /// Relative to the ideal gas with the same apparent composition and T.
    pub enthalpy_departure_j_mol_apparent: f64,
}

/// A mass-action stationary state of the prescribed closed liquid.
#[derive(Debug)]
pub struct MeaReducedLiquid {
    /// Species order is `REDUCED_MEA_SPECIES_IDS`. Amounts are in mol.
    pub species_moles: [f64; 6],
    /// Liquid activities in the same species order, and fixed-composition
    /// excess properties per mole of true species.
    pub properties: MixedEnrtlState,
    /// Signed ln(Q/K), in D14/D15 order. Absent for the carbon-free feed.
    pub mass_action_residuals: Option<[f64; 2]>,
    /// Number of updates to the initial fixed-activity approximation.
    pub activity_updates: usize,
}

/// Closed water-rich liquid speciation on the mixed-eNRTL native standard states.
pub struct ReducedMeaEnrtl<'a> {
    model: &'a MixedEnrtlModel,
    indices: [usize; 6],
    water_molar_mass: f64,
}

impl<'a> ReducedMeaEnrtl<'a> {
    pub fn new(model: &'a MixedEnrtlModel) -> Result<Self, Error> {
        let expected = [
            Solvent(None),
            Solvent(None),
            HenrySolute,
            Ion(1),
            Ion(-1),
            Ion(-1),
        ];
        let mut indices = [0; 6];
        for (i, (id, role)) in REDUCED_MEA_SPECIES_IDS.iter().zip(expected).enumerate() {
            indices[i] = model
                .species()
                .iter()
                .position(|species| {
                    species.id.as_str() == *id
                        && match (species.role, role) {
                            (Solvent(_), Solvent(_)) | (HenrySolute, HenrySolute) => true,
                            (Ion(a), Ion(b)) => a == b,
                            _ => false,
                        }
                })
                .ok_or_else(|| {
                    Error::MissingParameter(format!("reduced MEA eNRTL role for {id}"))
                })?;
        }
        if model.species().len() != indices.len() || model.water_index() != indices[WATER] {
            return Err(InputError::ComponentMismatch.into());
        }
        let Solvent(Some(water)) = model.species()[indices[WATER]].role else {
            return Err(Error::MissingParameter(
                "reduced MEA water properties".into(),
            ));
        };
        Ok(Self {
            model,
            indices,
            water_molar_mass: water.molar_mass_kg_per_mol,
        })
    }

    /// Add these values to native ln(a) to use pure water and aqueous
    /// infinite-dilution molal solute standards, at the same T and p.
    /// Add their stoichiometric sums to ln(K) when making the same conversion.
    /// This changes the reference scale of a matched fit.
    pub fn molal_standard_state_shifts(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<[f64; 6], Error> {
        let state = self.evaluate(temperature, pressure, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0])?;
        let gamma_inf = state.ln_activity_coefficients[MEA].ok_or(InputError::NumericalRange)?;
        // The numerical value of M_water in kg/mol multiplies m° = 1 mol/kg.
        let shift = -self.water_molar_mass.ln();
        Ok([0.0, shift - gamma_inf, shift, shift, shift, shift])
    }

    /// Feed amounts are [water, MEA, CO₂] in mol. This reduction requires
    /// n_water ≥ n_MEA > 0 and 0 ≤ n_CO₂ ≤ n_MEA. The eNRTL evaluation
    /// further bounds trial temperature, pressure and ionic strength.
    pub fn solve(
        &self,
        feed_moles: [f64; 3],
        constants: &MeaEquilibriumConstants,
    ) -> Result<MeaReducedLiquid, Error> {
        if constants.activity_model != self.model.metadata()
            || &constants.activity_data != self.model.data_metadata()
        {
            return Err(Error::UnsupportedCapability(
                "reduced MEA equilibrium constants require their declared eNRTL formulation and dataset revision"
                    .into(),
            ));
        }
        let source = &constants.reaction_data;
        if [&source.identifier, &source.version, &source.source]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(Error::MissingParameter(
                "reduced MEA equilibrium-constant provenance".into(),
            ));
        }
        let [water, amine, carbon] = feed_moles;
        if feed_moles
            .iter()
            .chain(&constants.native_ln_k)
            .any(|x| !x.is_finite())
        {
            return Err(InputError::NonFinite("MEA feed or ln(K)").into());
        }
        if water <= 0.0 || amine <= 0.0 {
            return Err(InputError::NotPositive("MEA feed water and amine").into());
        }
        if carbon < 0.0 {
            return Err(InputError::Negative("MEA feed CO2").into());
        }
        if amine > water || carbon > amine {
            return Err(Error::OutsideValidityDomain(
                "reduced MEA speciation requires water in molar excess of or equal to MEA and at most one CO2 per MEA".into(),
            ));
        }
        let inventory = [1.0, amine / water, carbon / water];
        let t = constants.temperature;
        let p = constants.pressure;
        if carbon == 0.0 {
            let fractions = mole_fractions([inventory[0], inventory[1], 0.0, 0.0, 0.0, 0.0])?;
            if fractions[MEA] <= 0.0 {
                return Err(InputError::NumericalRange.into());
            }
            return Ok(MeaReducedLiquid {
                species_moles: [water, amine, 0.0, 0.0, 0.0, 0.0],
                properties: self.evaluate(t, p, fractions)?,
                mass_action_residuals: None,
                activity_updates: 0,
            });
        }
        if inventory[CO2] == 0.0 {
            return Err(InputError::NumericalRange.into());
        }
        let ((amounts, properties), residuals, activity_updates) =
            solve_activity_updates(constants.native_ln_k, |effective_ln_k| {
                let amounts = fixed_activities(inventory, effective_ln_k)?;
                let properties = self.evaluate(t, p, mole_fractions(amounts)?)?;
                let mut ln = [0.0; 6];
                for (value, activity) in ln.iter_mut().zip(&properties.ln_activities) {
                    *value = activity.ok_or(InputError::NumericalRange)?;
                }
                let residuals: [f64; 2] = std::array::from_fn(|i| {
                    log_reaction_quotient(REACTIONS[i], &ln) - constants.native_ln_k[i]
                });
                Ok(((amounts, properties), residuals))
            })?;
        let species_moles = amounts.map(|amount| amount * water);
        if species_moles.iter().any(|&x| !x.is_finite() || x <= 0.0) {
            return Err(InputError::NumericalRange.into());
        }
        Ok(MeaReducedLiquid {
            species_moles,
            properties,
            mass_action_residuals: Some(residuals),
            activity_updates,
        })
    }

    /// Evaluate the volatile chemical potentials and enthalpy of the closed
    /// liquid. At reaction equilibrium the true molecular chemical potentials
    /// equal the derivatives with respect to the corresponding feed amounts.
    pub fn liquid_phase(
        &self,
        feed_moles: [f64; 3],
        standards: &MeaLiquidStandards,
    ) -> Result<MeaLiquidPhase, Error> {
        let source = &standards.volatility_data;
        if [&source.identifier, &source.version, &source.source]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(Error::MissingParameter(
                "reduced MEA volatility provenance".into(),
            ));
        }
        if standards.d_ln_k_dt.iter().any(|value| !value.is_finite())
            || standards.volatility.iter().any(|state| {
                !state.ln_standard_fugacity_pa.is_finite()
                    || !state.d_ln_standard_fugacity_dt.is_finite()
            })
        {
            return Err(
                InputError::NonFinite("MEA pressure standard or temperature derivative").into(),
            );
        }
        let liquid = self.solve(feed_moles, &standards.equilibrium)?;
        let t = standards.equilibrium.temperature.value();
        let p = standards.equilibrium.pressure.value();
        let apparent_total: f64 = feed_moles.iter().sum();
        if !apparent_total.is_finite() {
            return Err(InputError::NumericalRange.into());
        }
        let fractions = feed_moles.map(|amount| amount / apparent_total);
        let ln_fugacity_pa = std::array::from_fn(|index| {
            liquid.properties.ln_activities[index].map(|ln_activity| {
                ln_activity + standards.volatility[index].ln_standard_fugacity_pa
            })
        });
        let gibbs_departure_j_mol_apparent = R
            * t
            * fractions
                .iter()
                .zip(ln_fugacity_pa)
                .filter_map(|(&fraction, ln_f)| {
                    ln_f.map(|ln_f| fraction * (ln_f - fraction.ln() - p.ln()))
                })
                .sum::<f64>();
        let transfer_slope: f64 = fractions
            .iter()
            .zip(standards.volatility)
            .map(|(fraction, standard)| fraction * standard.d_ln_standard_fugacity_dt)
            .sum();
        let reaction_slope = (liquid.species_moles[CARBAMATE] * standards.d_ln_k_dt[0]
            + liquid.species_moles[BICARBONATE] * standards.d_ln_k_dt[1])
            / apparent_total;
        let true_total: f64 = liquid.species_moles.iter().sum();
        let enthalpy_departure_j_mol_apparent = R * t.powi(2) * (reaction_slope - transfer_slope)
            + (true_total / apparent_total) * liquid.properties.molar_excess_enthalpy;
        if !gibbs_departure_j_mol_apparent.is_finite()
            || !enthalpy_departure_j_mol_apparent.is_finite()
            || ln_fugacity_pa
                .iter()
                .flatten()
                .any(|value| !value.is_finite())
        {
            return Err(InputError::NumericalRange.into());
        }
        Ok(MeaLiquidPhase {
            liquid,
            ln_fugacity_pa,
            gibbs_departure_j_mol_apparent,
            enthalpy_departure_j_mol_apparent,
        })
    }

    fn evaluate(
        &self,
        t: Temperature,
        p: Pressure,
        fractions: [f64; 6],
    ) -> Result<MixedEnrtlState, Error> {
        let mut ordered = [0.0; 6];
        for (i, index) in self.indices.into_iter().enumerate() {
            ordered[index] = fractions[i];
        }
        let mut state = self.model.evaluate(t, p, &ordered)?;
        state.ln_activities = self.indices.map(|i| state.ln_activities[i]).to_vec();
        state.ln_activity_coefficients = self
            .indices
            .map(|i| state.ln_activity_coefficients[i])
            .to_vec();
        Ok(state)
    }
}

fn mole_fractions(amounts: [f64; 6]) -> Result<[f64; 6], Error> {
    let total: f64 = amounts.iter().sum();
    let fractions = amounts.map(|amount| amount / total);
    if amounts
        .iter()
        .zip(fractions)
        .any(|(&n, x)| n > 0.0 && x == 0.0)
    {
        return Err(InputError::NumericalRange.into());
    }
    Ok(fractions)
}

fn fixed_activities(inventory: [f64; 3], effective_ln_k: &[f64]) -> Result<[f64; 6], Error> {
    let [water, amine, carbon] = inventory;
    let ln_ratio = effective_ln_k[0] - effective_ln_k[1];
    // At fixed total bound CO₂, ln(Q₁/Q₂) increases with carbamate.
    // After that split equilibrates, ideal mixing Gibbs energy is
    // strictly convex in bound CO₂, so ln(Q₂/K₂) increases.
    let at = |bound: f64, free_co2: f64, amine_excess: f64| {
        if bound == 0.0 {
            return Ok((f64::NEG_INFINITY, None));
        }
        if free_co2 == 0.0 {
            return Ok((f64::INFINITY, None));
        }
        // After one MEA per bound CO₂, each carbamate requires one more
        // MEA. Rebuild the uncommitted inventories from free CO₂ so
        // they stay positive even when bound CO₂ rounds to the feed.
        let uncommitted_amine = (amine - carbon) + free_co2;
        let carbamate_limit = bound.min(uncommitted_amine);
        let minimum_water = (water - carbon) + free_co2;
        // A − 2u sets which inventory vanishes at the carbamate limit,
        // where A is feed MEA and u is bound CO₂. Resolve that signed
        // difference in the outer coordinate before splitting carbamate.
        let minimum_amine = amine_excess.max(0.0);
        let minimum_bicarbonate = (-amine_excess).max(0.0);
        let (water_free, mea_free, carbamate, bicarbonate) =
            bisect_log_ratio("carbamate partition", |log_carbamate_to_remainder| {
                let [c, remainder] = split_inventory(carbamate_limit, log_carbamate_to_remainder);
                let w = minimum_water + c;
                let a = minimum_amine + remainder;
                let b = minimum_bicarbonate + remainder;
                let residual = c.ln() + w.ln() - b.ln() - a.ln() - ln_ratio;
                Ok((residual, (w, a, c, b)))
            })?;
        let amounts = [
            water_free,
            mea_free,
            free_co2,
            bound,
            carbamate,
            bicarbonate,
        ];
        let ln_x = mole_fractions(amounts)?.map(f64::ln);
        let residual = log_reaction_quotient(REACTIONS[1], &ln_x) - effective_ln_k[1];
        Ok((residual, Some(amounts)))
    };

    let half_amine = 0.5 * amine;
    let amounts = if carbon <= half_amine {
        bisect_log_ratio("total bound CO2", |log_ratio| {
            let [bound, free_co2] = split_inventory(carbon, log_ratio);
            at(bound, free_co2, (amine - 2.0 * carbon) + 2.0 * free_co2)
        })?
    } else {
        // For higher loadings, the limiting inventory switches inside the
        // bracket at u = A/2. Test that point and use it as an endpoint,
        // resolving the root's distance from it directly.
        let free_at_half = carbon - half_amine;
        let (residual, at_half) = at(half_amine, free_at_half, 0.0)?;
        if residual.abs() <= FIXED_ACTIVITY_TOLERANCE {
            at_half
        } else if residual > 0.0 {
            bisect_log_ratio("total bound CO2 below half amine", |log_ratio| {
                let [bound, distance] = split_inventory(half_amine, log_ratio);
                at(bound, free_at_half + distance, 2.0 * distance)
            })?
        } else {
            bisect_log_ratio("total bound CO2 above half amine", |log_ratio| {
                let [distance, free_co2] = split_inventory(free_at_half, log_ratio);
                at(half_amine + distance, free_co2, -2.0 * distance)
            })?
        }
    };
    amounts.ok_or(InputError::NumericalRange.into())
}

/// Compute both sides directly to retain the smaller side near either limit.
fn split_inventory(total: f64, log_ratio: f64) -> [f64; 2] {
    let ratio = (-log_ratio.abs()).exp();
    let major = total / (1.0 + ratio);
    let minor = total * (ratio / (1.0 + ratio));
    if log_ratio < 0.0 {
        [minor, major]
    } else {
        [major, minor]
    }
}

fn bisect_log_ratio<T>(
    partition: &str,
    evaluate: impl Fn(f64) -> Result<(f64, T), Error>,
) -> Result<T, Error> {
    let limit = -f64::from_bits(1).ln();
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut trial = 0.0;
    for _ in 0..96 {
        let (residual, result) = evaluate(trial)?;
        if residual.abs() <= FIXED_ACTIVITY_TOLERANCE {
            return Ok(result);
        }
        if residual.is_nan() {
            return Err(Error::NumericalFailure(format!(
                "reduced MEA {partition} residual"
            )));
        }
        if residual > 0.0 {
            hi = trial;
        } else {
            lo = trial;
        }
        // Expand only toward the root to avoid evaluating the nested
        // partition far from its eventual representable inventories.
        let next = if lo.is_infinite() {
            (2.0 * hi).clamp(-limit, -1.0)
        } else if hi.is_infinite() {
            (2.0 * lo).clamp(1.0, limit)
        } else {
            lo.midpoint(hi)
        };
        if next == trial {
            break;
        }
        trial = next;
    }
    Err(Error::NonConvergence(format!(
        "reduced MEA {partition} could not close ln(Q/K)"
    )))
}
