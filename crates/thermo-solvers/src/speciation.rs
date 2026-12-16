//! Mass action and material closure for a single, closed aqueous liquid.

use thermo_data::aqueous::{AqueousActivityBasis, AqueousElement, AqueousSpecies, AqueousSystem};
use thermo_data::enrtl::ENRTL_NACL_V1;
use thermo_models::EnrtlModel;
use thermo_types::{CalculationError, InputError, Pressure, Temperature};

mod amine;
mod mea_capture;
mod reduced_mea;
use amine::AmineNetwork;
pub use mea_capture::{MeaCaptureBubble, MeaCaptureScreen, MeaCaptureStage};
pub use reduced_mea::{
    MeaEquilibriumConstants, MeaLiquidPhase, MeaLiquidStandards, MeaReducedLiquid,
    MeaVolatilityStandard, REDUCED_MEA_SPECIES_IDS, ReducedMeaEnrtl,
};

const RESIDUAL_TOLERANCE: f64 = 1e-10;
const MAX_ITERATIONS: usize = 100;
const LOG_HYDROGEN_MOLALITY_BRACKET: [f64; 2] = [-42.0, 3.0];

/// One composition for the caller's activity model.
pub struct AqueousLiquid<'a> {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub activity_basis: AqueousActivityBasis,
    pub species: &'a [AqueousSpecies],
    pub water_index: usize,
    /// True species amounts in species order, per kg of apparent feed water.
    /// Ratios of these amounts give true-species mole fractions.
    pub species_mol_per_kg_feed_water: &'a [f64],
    /// Solute molalities (mol per kg of *current liquid water*) in species
    /// order with the solvent omitted. These are independent of feed scale.
    pub solute_molalities: &'a [f64],
}

/// Dimensionless natural-log activities on the trial's declared standard states.
pub struct AqueousActivities {
    pub basis: AqueousActivityBasis,
    /// In the same order as the trial's solute molalities. Return ln(a), which
    /// includes the concentration term, as opposed to ln(gamma).
    pub solute_ln_activities: Vec<f64>,
    /// ln(a_water), relative to pure liquid water at the calculation T and p.
    pub water_ln_activity: f64,
}

/// One converged liquid and its numerical closure evidence.
#[derive(Debug)]
pub struct AqueousSpeciation<'a> {
    pub system: &'a AqueousSystem,
    pub temperature: Temperature,
    pub pressure: Pressure,
    /// True species amounts (mol), in the system's species order.
    pub species_moles: Vec<f64>,
    /// Solute molalities (mol/kg current liquid water), with the solvent omitted.
    pub solute_molalities: Vec<f64>,
    /// Natural log activity in species order, including water.
    pub ln_activities: Vec<f64>,
    /// ln(Q) - ln(K) in reaction order.
    pub mass_action_residuals: Vec<f64>,
    /// Largest scaled balance residual reported by the selected network.
    pub max_balance_residual: f64,
    /// Net charge per kg of apparent feed water. The carbonate path uses
    /// spectator charge from the feed to avoid subtracting nearly equal ions.
    pub charge_residual_mol_per_kg_feed_water: f64,
    pub iterations: usize,
}

/// Evaluate the true species of a feed detected by
/// `thermo_data::aqueous::recognize_aqueous_enrtl_nacl`. The catalog supplies
/// fixed inventories of water, sodium and chloride. There is no reaction solve.
pub fn speciate_aqueous_enrtl_nacl(
    system: &AqueousSystem,
    temperature: Temperature,
    pressure: Pressure,
) -> Result<AqueousSpeciation<'_>, CalculationError> {
    if !system.reactions().is_empty() {
        return Err(CalculationError::UnsupportedCapability(
            "binary NaCl eNRTL requires the fully dissociated aqueous catalog path without water dissociation or other reactions"
                .into(),
        ));
    }
    let species_ids: Vec<_> = system
        .species()
        .iter()
        .map(|species| species.id.as_str())
        .collect();
    let model = EnrtlModel::for_species(&species_ids)?;
    let water_molar_mass = ENRTL_NACL_V1.water_molar_mass_kg_per_mol;
    if system.water_molar_mass_kg_per_mol() != water_molar_mass {
        return Err(CalculationError::UnsupportedCapability(
            "aqueous catalog and eNRTL water molar masses must match for activity-scale conversion"
                .into(),
        ));
    }
    speciate_aqueous(system, temperature, pressure, |liquid| {
        let amounts = liquid.species_mol_per_kg_feed_water;
        let total: f64 = amounts.iter().sum();
        let fractions = [amounts[0] / total, amounts[1] / total, amounts[2] / total];
        let state = model.evaluate(liquid.temperature, liquid.pressure, &fractions)?;
        // a_i^m = a_i^x / (M_water * 1 mol/kg). Water retains its pure-liquid
        // reference, so only the solute activity logarithms shift.
        let ln_scale = water_molar_mass.ln();
        let solute_ln_activities = state
            .ln_activities
            .into_iter()
            .enumerate()
            .filter(|&(i, _)| i != liquid.water_index)
            .map(|(_, ln_activity)| {
                ln_activity
                    .map(|value| value - ln_scale)
                    .ok_or(InputError::NumericalRange)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AqueousActivities {
            basis: AqueousActivityBasis::MolalityInfiniteDilutionPureLiquidWater,
            solute_ln_activities,
            water_ln_activity: state.ln_water_activity,
        })
    })
}

/// Solve an assembled system using the caller's activity model. Trial liquids
/// conserve elements and charge and may be off reaction equilibrium. Return
/// activities on the catalog's basis or return an error. For a fixed inventory
/// with no reactions, the activity model is evaluated once at that composition.
pub fn speciate_aqueous<'a>(
    system: &'a AqueousSystem,
    temperature: Temperature,
    pressure: Pressure,
    activity: impl Fn(&AqueousLiquid<'_>) -> Result<AqueousActivities, CalculationError>,
) -> Result<AqueousSpeciation<'a>, CalculationError> {
    system
        .domain()
        .validate(temperature, pressure, system.apparent_solute_molality())?;
    let network = if system.reactions().is_empty() {
        None
    } else {
        Some(Network::new(system)?)
    };
    let reactions = network
        .as_ref()
        .map_or(&[][..], |network| network.reactions.as_slice());
    let water = system.water_index();
    let ln_k: Vec<_> = system
        .reactions()
        .iter()
        .map(|reaction| reaction.log10_k * std::f64::consts::LN_10)
        .collect();
    let ((trial, solute_molalities, ln_activities), residuals, iterations) =
        solve_activity_updates(ln_k.clone(), |effective_ln_k| {
            let trial = match &network {
                Some(network) => network.solve_fixed_activities(effective_ln_k)?,
                None => Trial::fixed_inventory(system),
            };
            let solvent_mass = trial.amounts[water] * system.water_molar_mass_kg_per_mol();
            let solute_molalities: Vec<_> = trial
                .amounts
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != water)
                .map(|(_, amount)| amount / solvent_mass)
                .collect();
            if solute_molalities
                .iter()
                .any(|&value| !value.is_finite() || value <= 0.0)
            {
                return Err(InputError::NumericalRange.into());
            }
            let mut activities = activity(&AqueousLiquid {
                temperature,
                pressure,
                activity_basis: system.activity_basis(),
                species: system.species(),
                water_index: water,
                species_mol_per_kg_feed_water: &trial.amounts,
                solute_molalities: &solute_molalities,
            })?;
            if activities.basis != system.activity_basis() {
                return Err(CalculationError::UnsupportedCapability(
                    "aqueous activity basis differs from the equilibrium-constant basis".into(),
                ));
            }
            if activities.solute_ln_activities.len() != solute_molalities.len() {
                return Err(InputError::ComponentMismatch.into());
            }
            activities
                .solute_ln_activities
                .insert(water, activities.water_ln_activity);
            let ln_activities = activities.solute_ln_activities;
            if ln_activities.iter().any(|value| !value.is_finite()) {
                return Err(CalculationError::NumericalFailure(
                    "activity provider returned nonfinite aqueous ln activities".into(),
                ));
            }
            let residuals: Vec<_> = reactions
                .iter()
                .zip(&ln_k)
                .map(|(reaction, constant)| {
                    log_reaction_quotient(reaction, &ln_activities) - constant
                })
                .collect();
            Ok(((trial, solute_molalities, ln_activities), residuals))
        })?;
    let species_moles: Vec<_> = if network.is_some() {
        trial
            .amounts
            .iter()
            .map(|amount| amount * system.feed_water_kg())
            .collect()
    } else {
        system.seed_moles().to_vec()
    };
    if species_moles
        .iter()
        .any(|&value| !value.is_finite() || value <= 0.0)
    {
        return Err(InputError::NumericalRange.into());
    }
    Ok(AqueousSpeciation {
        system,
        temperature,
        pressure,
        species_moles,
        solute_molalities,
        ln_activities,
        mass_action_residuals: residuals,
        max_balance_residual: trial.max_balance_residual,
        charge_residual_mol_per_kg_feed_water: trial.charge_residual(),
        iterations,
    })
}

fn log_reaction_quotient(reaction: &[(usize, f64)], ln_activities: &[f64]) -> f64 {
    reaction.iter().map(|&(i, nu)| nu * ln_activities[i]).sum()
}

/// Each trial solves mass action at fixed activity corrections. Update those
/// corrections from the actual activities and require closure before returning.
fn solve_activity_updates<T, R: AsRef<[f64]>>(
    mut effective_ln_k: impl AsMut<[f64]>,
    mut trial: impl FnMut(&[f64]) -> Result<(T, R), CalculationError>,
) -> Result<(T, R, usize), CalculationError> {
    let effective_ln_k = effective_ln_k.as_mut();
    let mut norm = f64::INFINITY;
    for iteration in 0..=MAX_ITERATIONS {
        let (state, residuals) = trial(effective_ln_k)?;
        let values = residuals.as_ref();
        if values.iter().any(|value| !value.is_finite()) {
            return Err(CalculationError::NumericalFailure(
                "nonfinite aqueous mass-action residual".into(),
            ));
        }
        norm = values.iter().map(|value| value.abs()).fold(0.0, f64::max);
        if norm <= RESIDUAL_TOLERANCE {
            return Ok((state, residuals, iteration));
        }
        for (constant, residual) in effective_ln_k.iter_mut().zip(values) {
            *constant -= 0.75 * residual;
        }
    }
    Err(CalculationError::NonConvergence(format!(
        "aqueous speciation exceeded {MAX_ITERATIONS} activity updates, ln(Q/K) residual {norm:e}"
    )))
}

struct CarbonateNetwork {
    /// (Species index, reaction index, coefficient of ln(m_H)).
    associations: [(usize, usize, f64); 2],
    free_carbonate: usize,
}

impl CarbonateNetwork {
    /// Fractions ordered as carbonate, bicarbonate, dissolved CO₂.
    fn fractions(&self, ln_hydrogen: f64, ln_k: &[f64]) -> [f64; 3] {
        let [bicarbonate, co2] = self
            .associations
            .map(|(_, reaction, proton_count)| ln_k[reaction] + proton_count * ln_hydrogen);
        let shift = 0.0_f64.max(bicarbonate).max(co2);
        let weights = [
            (-shift).exp(),
            (bicarbonate - shift).exp(),
            (co2 - shift).exp(),
        ];
        let total: f64 = weights.iter().sum();
        weights.map(|value| value / total)
    }

    fn assign(&self, amounts: &mut [f64], carbon: f64, fractions: [f64; 3]) {
        let indices = [
            self.free_carbonate,
            self.associations[0].0,
            self.associations[1].0,
        ];
        for (index, fraction) in indices.into_iter().zip(fractions) {
            amounts[index] = carbon * fraction;
        }
    }
}

struct Network<'a> {
    system: &'a AqueousSystem,
    reactions: Vec<Vec<(usize, f64)>>,
    hydrogen: usize,
    hydroxide: usize,
    water_dissociation: usize,
    carbonate: Option<CarbonateNetwork>,
    amine: Option<AmineNetwork>,
    fixed_amounts: Vec<f64>,
    oxygen: Vec<f64>,
    proton: Vec<f64>,
    oxygen_target: f64,
    carbon_target: f64,
    proton_target: f64,
}

impl<'a> Network<'a> {
    fn new(system: &'a AqueousSystem) -> Result<Self, CalculationError> {
        use AqueousElement::{Carbon, Hydrogen, Oxygen};

        let species = system.species();
        let index = |id: &str| {
            species
                .iter()
                .position(|record| record.id == id)
                .ok_or_else(|| CalculationError::MissingParameter(format!("aqueous species {id}")))
        };
        let reactions: Vec<Vec<_>> = system
            .reactions()
            .iter()
            .map(|reaction| {
                species
                    .iter()
                    .enumerate()
                    .filter_map(|(i, record)| {
                        reaction
                            .stoichiometry
                            .get(&record.id)
                            .map(|&coefficient| (i, f64::from(coefficient)))
                    })
                    .collect()
            })
            .collect();
        // Check the topology used to reduce the fixed-activity mass-action
        // problem to a scalar balance. Stoichiometry and K still come from
        // the selected records and every reaction is evaluated in the result.
        let reaction_index = |id: &str, terms: &[(usize, f64)]| {
            let i = system
                .reactions()
                .iter()
                .position(|record| record.id == id)
                .ok_or_else(|| {
                    CalculationError::MissingParameter(format!("aqueous reaction {id}"))
                })?;
            if reactions[i].len() != terms.len()
                || !terms.iter().all(|term| reactions[i].contains(term))
            {
                return Err(CalculationError::UnsupportedCapability(format!(
                    "unsupported aqueous reaction topology for {id}"
                )));
            }
            Ok(i)
        };
        let water = system.water_index();
        let hydrogen = index("aqueous:hydrogen-ion")?;
        let hydroxide = index("aqueous:hydroxide")?;
        let water_dissociation = reaction_index(
            "water-dissociation",
            &[(water, -1.0), (hydrogen, 1.0), (hydroxide, 1.0)],
        )?;
        let water_kg = system.feed_water_kg();
        let amine_present = system.element_moles(AqueousElement::Nitrogen) > 0.0;
        let carbon_target = if amine_present {
            species
                .iter()
                .zip(system.seed_moles())
                .find(|(record, _)| record.id == "aqueous:carbon-dioxide")
                .map_or(0.0, |(_, amount)| amount / water_kg)
        } else {
            system.element_moles(Carbon) / water_kg
        };
        let mut fixed_amounts: Vec<_> = system
            .seed_moles()
            .iter()
            .map(|amount| amount / water_kg)
            .collect();
        if fixed_amounts
            .iter()
            .zip(system.seed_moles())
            .any(|(&amount, &seed)| !amount.is_finite() || (seed > 0.0 && amount == 0.0))
        {
            return Err(InputError::NumericalRange.into());
        }
        let mut carbonate = None;
        if carbon_target > 0.0 {
            let free_carbonate = index("aqueous:carbonate")?;
            let bicarbonate = index("aqueous:bicarbonate")?;
            let carbon_dioxide = index("aqueous:carbon-dioxide")?;
            let association_1 = reaction_index(
                "bicarbonate-association",
                &[(free_carbonate, -1.0), (hydrogen, -1.0), (bicarbonate, 1.0)],
            )?;
            let association_2 = reaction_index(
                "carbon-dioxide-association",
                &[
                    (free_carbonate, -1.0),
                    (hydrogen, -2.0),
                    (carbon_dioxide, 1.0),
                    (water, 1.0),
                ],
            )?;
            carbonate = Some(CarbonateNetwork {
                associations: [
                    (bicarbonate, association_1, 1.0),
                    (carbon_dioxide, association_2, 2.0),
                ],
                free_carbonate,
            });
            for i in [free_carbonate, bicarbonate, carbon_dioxide] {
                fixed_amounts[i] = 0.0;
            }
        }
        let amine = if amine_present {
            Some(AmineNetwork::new(
                system,
                index,
                reaction_index,
                carbonate.as_ref(),
            )?)
        } else {
            None
        };
        let expected_reactions = 1
            + 2 * usize::from(carbonate.is_some())
            + usize::from(amine.is_some())
            + usize::from(amine.is_some() && carbonate.is_some());
        if reactions.len() != expected_reactions {
            return Err(CalculationError::UnsupportedCapability(
                "additional aqueous equilibrium reactions".into(),
            ));
        }
        for i in [water, hydrogen, hydroxide] {
            fixed_amounts[i] = 0.0;
        }
        let oxygen: Vec<_> = species
            .iter()
            .map(|record| f64::from(record.atoms(Oxygen)))
            .collect();
        let proton = species
            .iter()
            .zip(&oxygen)
            .map(|(record, o)| {
                f64::from(record.atoms(Hydrogen)) - 2.0 * o + 4.0 * f64::from(record.atoms(Carbon))
            })
            .collect();
        Ok(Self {
            system,
            reactions,
            hydrogen,
            hydroxide,
            water_dissociation,
            carbonate,
            amine,
            fixed_amounts,
            oxygen,
            proton,
            oxygen_target: system.element_moles(Oxygen) / water_kg,
            carbon_target,
            proton_target: system.proton_condition_mol() / water_kg,
        })
    }

    fn solve_fixed_activities(&self, ln_k: &[f64]) -> Result<Trial, CalculationError> {
        let [mut left, mut right] = LOG_HYDROGEN_MOLALITY_BRACKET;
        if self.at_hydrogen(left, ln_k)?.charge_residual() > 0.0
            || self.at_hydrogen(right, ln_k)?.charge_residual() < 0.0
        {
            return Err(CalculationError::OutsideValidityDomain(
                "aqueous charge balance lies outside the log hydrogen molality search interval [-42, 3]".into(),
            ));
        }
        let mut trial = self.at_hydrogen(left.midpoint(right), ln_k)?;
        for _ in 0..64 {
            let middle = left.midpoint(right);
            trial = self.at_hydrogen(middle, ln_k)?;
            let charge = trial.charge_residual();
            if charge == 0.0 || middle == left || middle == right {
                break;
            }
            if charge > 0.0 {
                right = middle;
            } else {
                left = middle;
            }
        }
        trial.max_balance_residual = (trial.positive.ln() - trial.negative.ln()).abs();
        if self.amine.is_some() {
            trial.max_balance_residual = trial
                .max_balance_residual
                .max(self.amine_balance_error(&trial));
        } else if self.carbon_target > 0.0 {
            let carbon: f64 = self
                .system
                .species()
                .iter()
                .zip(&trial.amounts)
                .map(|(species, amount)| f64::from(species.atoms(AqueousElement::Carbon)) * amount)
                .sum();
            trial.max_balance_residual = trial
                .max_balance_residual
                .max((carbon.ln() - self.carbon_target.ln()).abs());
        }
        if trial
            .amounts
            .iter()
            .any(|&value| !value.is_finite() || value <= 0.0)
        {
            return Err(InputError::NumericalRange.into());
        }
        if !trial.max_balance_residual.is_finite()
            || trial.max_balance_residual > RESIDUAL_TOLERANCE
        {
            return Err(CalculationError::NumericalFailure(
                "aqueous inventory reconstruction lost numerical closure".into(),
            ));
        }
        Ok(trial)
    }

    fn amine_balance_error(&self, trial: &Trial) -> f64 {
        use AqueousElement::{Carbon, Hydrogen, Nitrogen, Oxygen};
        [Hydrogen, Nitrogen, Carbon, Oxygen]
            .into_iter()
            .map(|element| {
                let expected = self.system.element_moles(element) / self.system.feed_water_kg();
                let actual = self
                    .system
                    .species()
                    .iter()
                    .zip(&trial.amounts)
                    .map(|(species, amount)| f64::from(species.atoms(element)) * amount)
                    .sum::<f64>();
                (actual.ln() - expected.ln()).abs()
            })
            .fold(0.0_f64, f64::max)
    }

    fn at_hydrogen(
        &self,
        ln_hydrogen_molality: f64,
        ln_k: &[f64],
    ) -> Result<Trial, CalculationError> {
        if let Some(amine) = &self.amine {
            return amine.at_hydrogen(self, ln_hydrogen_molality, ln_k);
        }
        let mut amounts = self.fixed_amounts.clone();
        if let Some(carbonate) = &self.carbonate {
            carbonate.assign(
                &mut amounts,
                self.carbon_target,
                carbonate.fractions(ln_hydrogen_molality, ln_k),
            );
        }
        let hydroxide = (ln_k[self.water_dissociation] - ln_hydrogen_molality).exp();
        let water_mass = self.system.water_molar_mass_kg_per_mol();
        let oxygen_used: f64 = self
            .oxygen
            .iter()
            .zip(&amounts)
            .map(|(count, amount)| count * amount)
            .sum();
        let water_moles = (self.oxygen_target - oxygen_used) / (1.0 + hydroxide * water_mass);
        let solvent_mass = water_moles * water_mass;
        amounts[self.system.water_index()] = water_moles;
        amounts[self.hydrogen] = ln_hydrogen_molality.exp() * solvent_mass;
        amounts[self.hydroxide] = hydroxide * solvent_mass;

        // H - 2 O + 4 C has no contribution from water, Na or Cl and is
        // equivalent to charge closure after fixing the spectator ions.
        let (positive, negative) = self
            .proton
            .iter()
            .zip(&amounts)
            .map(|(count, amount)| count * amount)
            .fold(
                ((-self.proton_target).max(0.0), self.proton_target.max(0.0)),
                |(positive, negative), term| {
                    (positive + term.max(0.0), negative + (-term).max(0.0))
                },
            );
        if !positive.is_finite()
            || !negative.is_finite()
            || !solvent_mass.is_finite()
            || solvent_mass <= 0.0
        {
            return Err(CalculationError::NumericalFailure(
                "aqueous fixed-activity solve left the numerical range".into(),
            ));
        }
        Ok(Trial {
            amounts,
            positive,
            negative,
            max_balance_residual: 0.0,
        })
    }
}

struct Trial {
    amounts: Vec<f64>,
    positive: f64,
    negative: f64,
    max_balance_residual: f64,
}

impl Trial {
    fn fixed_inventory(system: &AqueousSystem) -> Self {
        let water_kg = system.feed_water_kg();
        let amounts: Vec<_> = system
            .seed_moles()
            .iter()
            .map(|moles| moles / water_kg)
            .collect();
        let (positive, negative) = system
            .species()
            .iter()
            .zip(&amounts)
            .map(|(species, amount)| f64::from(species.charge) * amount)
            .fold((0.0, 0.0), |(positive, negative), charge| {
                (positive + charge.max(0.0), negative + (-charge).max(0.0))
            });
        Self {
            amounts,
            positive,
            negative,
            max_balance_residual: 0.0,
        }
    }

    fn charge_residual(&self) -> f64 {
        self.positive - self.negative
    }
}
