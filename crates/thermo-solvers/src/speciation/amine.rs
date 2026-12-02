//! Reduction for monoethanolamine, carbonate and carbamate at fixed activity corrections.

use super::{CarbonateNetwork, Network, Trial};
use thermo_data::aqueous::AqueousSystem;
use thermo_types::{CalculationError, InputError};

pub(super) struct AmineNetwork {
    neutral: usize,
    protonated: usize,
    protonation: usize,
    // Species and reaction indices. Both are absent in unloaded solvent.
    carbamate: Option<(usize, usize)>,
    amine_target: f64,
}

impl AmineNetwork {
    pub(super) fn new(
        system: &AqueousSystem,
        index: impl Fn(&str) -> Result<usize, CalculationError>,
        reaction_index: impl Fn(&str, &[(usize, f64)]) -> Result<usize, CalculationError>,
        carbonate: Option<&CarbonateNetwork>,
    ) -> Result<Self, CalculationError> {
        let neutral = index("aqueous:monoethanolamine")?;
        let protonated = index("aqueous:monoethanolammonium")?;
        let hydrogen = index("aqueous:hydrogen-ion")?;
        let water = system.water_index();
        let protonation = reaction_index(
            "amine-protonation",
            &[(neutral, -1.0), (hydrogen, -1.0), (protonated, 1.0)],
        )?;
        let carbamate = if let Some(carbonate) = carbonate {
            let bicarbonate = carbonate.associations[0].0;
            let carbamate = index("aqueous:mea-carbamate")?;
            let reaction = reaction_index(
                "carbamate-formation",
                &[
                    (neutral, -1.0),
                    (bicarbonate, -1.0),
                    (carbamate, 1.0),
                    (water, 1.0),
                ],
            )?;
            Some((carbamate, reaction))
        } else {
            None
        };
        let amine_target = system.seed_moles()[neutral] / system.feed_water_kg();
        if amine_target <= 0.0 || !amine_target.is_finite() {
            return Err(InputError::NumericalRange.into());
        }
        Ok(Self {
            neutral,
            protonated,
            protonation,
            carbamate,
            amine_target,
        })
    }

    pub(super) fn at_hydrogen(
        &self,
        network: &Network<'_>,
        ln_hydrogen: f64,
        ln_k: &[f64],
    ) -> Result<Trial, CalculationError> {
        let water = network.system.water_index();
        let water_molar_mass = network.system.water_molar_mass_kg_per_mol();
        let hydroxide = (ln_k[network.water_dissociation] - ln_hydrogen).exp();
        let protonated_ratio = (ln_k[self.protonation] + ln_hydrogen).exp();
        let amine_denominator = 1.0 + protonated_ratio;
        // Per kg of feed water. Basic (bi)carbonate takes one oxygen from
        // water per mole, and hydroxide also participates in the O balance.
        let initial_water = 1.0 / water_molar_mass;
        let water_divisor = 1.0 + hydroxide * water_molar_mass;
        let mut amounts = vec![0.0; network.system.species().len()];
        let mut remaining_amine = self.amine_target;
        let mut water_moles = initial_water / water_divisor;
        if let (Some((carbamate, reaction)), Some(carbonate)) = (self.carbamate, &network.carbonate)
        {
            let fractions = carbonate.fractions(ln_hydrogen, ln_k);
            let bound_oxygen = fractions[0] + fractions[1];
            let ln_association = ln_k[reaction] + fractions[1].ln() - amine_denominator.ln();
            let (bound, amine, carbon) = partition_carbamate(
                self.amine_target,
                network.carbon_target,
                ln_association,
                |carbon| (initial_water - bound_oxygen * carbon) / water_divisor * water_molar_mass,
            )?;
            amounts[carbamate] = bound;
            remaining_amine = amine;
            carbonate.assign(&mut amounts, carbon, fractions);
            water_moles = (initial_water - bound_oxygen * carbon) / water_divisor;
        }
        let solvent_mass = water_moles * water_molar_mass;
        amounts[water] = water_moles;
        amounts[network.hydrogen] = ln_hydrogen.exp() * solvent_mass;
        amounts[network.hydroxide] = hydroxide * solvent_mass;
        amounts[self.neutral] = remaining_amine / amine_denominator;
        amounts[self.protonated] = remaining_amine * (protonated_ratio / amine_denominator);
        let (positive, negative) = network
            .system
            .species()
            .iter()
            .zip(&amounts)
            .map(|(species, amount)| f64::from(species.charge) * amount)
            .fold((0.0, 0.0), |(positive, negative), term| {
                (positive + term.max(0.0), negative + (-term).max(0.0))
            });
        if solvent_mass <= 0.0 || !positive.is_finite() || !negative.is_finite() {
            return Err(CalculationError::NumericalFailure(
                "aqueous amine charge balance left the numerical range".into(),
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

fn partition_carbamate(
    total_amine: f64,
    total_carbon: f64,
    ln_association: f64,
    water_mass: impl Fn(f64) -> f64,
) -> Result<(f64, f64, f64), CalculationError> {
    // Solve n_carbamate * mass_water = K_eff * fraction_bicarbonate
    // * (amine_total - n_carbamate) * (carbon_total - n_carbamate)
    // / (1 + m_protonated / m_free). Compute the bound and unbound
    // fractions separately to preserve either trace inventory.
    let limit = total_amine.min(total_carbon);
    let at = |logit: f64| {
        let carbamate = limit / (1.0 + (-logit).exp());
        let remainder = limit / (1.0 + logit.exp());
        let amine = (total_amine - limit) + remainder;
        let carbon = (total_carbon - limit) + remainder;
        let residual =
            carbamate.ln() + water_mass(carbon).ln() - ln_association - amine.ln() - carbon.ln();
        (residual, (carbamate, amine, carbon))
    };
    let (mut lo, mut hi) = (-256.0_f64, 256.0_f64);
    if !(at(lo).0 < 0.0 && at(hi).0 > 0.0) {
        return Err(CalculationError::NumericalFailure(
            "aqueous carbamate partition could not bracket positive inventories".into(),
        ));
    }
    for _ in 0..64 {
        let middle = lo.midpoint(hi);
        let (residual, partition) = at(middle);
        if residual.abs() <= 1e-12 {
            return Ok(partition);
        }
        if residual > 0.0 {
            hi = middle;
        } else {
            lo = middle;
        }
    }
    Err(CalculationError::NonConvergence(
        "aqueous carbamate partition exceeded 64 bisection steps".into(),
    ))
}
