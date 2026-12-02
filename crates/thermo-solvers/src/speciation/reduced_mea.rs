//! Akula et al. Appendix D14–D21 reaction network with caller-supplied constants.

use thermo_data::enrtl::mixed::EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
use thermo_models::{MixedEnrtlModel, MixedEnrtlState};
use thermo_types::Temperature;
use thermo_types::{CalculationError as Error, DataMetadata, InputError, ModelMetadata, Pressure};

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
                            (Solvent(Some(_)), Solvent(_)) | (HenrySolute, HenrySolute) => true,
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
    let ln_ratio = effective_ln_k[1] - effective_ln_k[0];
    // At fixed total bound CO₂, use Q₂/Q₁ to split bicarbonate and
    // carbamate. Its log increases with bicarbonate throughout the
    // feasible interval. Then solve the D15 quotient for the total bound
    // fraction. After the split equilibrates, the ideal mixing Gibbs
    // energy is strictly convex in total bound CO₂, so ln(Q₂/K₂) increases.
    bisect(0.0, carbon, "total bound CO2", |bound| {
        let minimum_bicarbonate = (2.0 * bound - amine).max(0.0);
        let (water_free, mea_free, carbamate, bicarbonate) =
            bisect(minimum_bicarbonate, bound, "bicarbonate partition", |b| {
                let w = water - b;
                let a = if minimum_bicarbonate > 0.0 {
                    b - minimum_bicarbonate
                } else {
                    amine - 2.0 * bound + b
                };
                let c = bound - b;
                let residual = b.ln() + a.ln() - c.ln() - w.ln() - ln_ratio;
                Ok((residual, (w, a, c, b)))
            })?;
        let amounts = [
            water_free,
            mea_free,
            carbon - bound,
            bound,
            carbamate,
            bicarbonate,
        ];
        let ln_x = mole_fractions(amounts)?.map(f64::ln);
        let residual = log_reaction_quotient(REACTIONS[1], &ln_x) - effective_ln_k[1];
        Ok((residual, amounts))
    })
}

fn bisect<T>(
    mut lo: f64,
    mut hi: f64,
    partition: &str,
    evaluate: impl Fn(f64) -> Result<(f64, T), Error>,
) -> Result<T, Error> {
    for _ in 0..96 {
        let middle = lo.midpoint(hi);
        if middle <= lo || middle >= hi {
            break;
        }
        let (residual, result) = evaluate(middle)?;
        if residual.abs() <= 1e-12 {
            return Ok(result);
        }
        if residual.is_nan() {
            return Err(Error::NumericalFailure(format!(
                "reduced MEA {partition} residual"
            )));
        }
        if residual > 0.0 {
            hi = middle;
        } else {
            lo = middle;
        }
    }
    Err(Error::NonConvergence(format!(
        "reduced MEA {partition} could not close ln(Q/K)"
    )))
}
