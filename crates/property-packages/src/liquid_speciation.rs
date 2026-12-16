//! Metadata and readings for species expressed on an apparent liquid basis.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub struct LiquidSpeciesDescriptor {
    pub id: &'static str,
    pub charge: i8,
}

#[derive(Debug)]
pub struct LiquidSpeciationDescriptor {
    pub species: Vec<LiquidSpeciesDescriptor>,
    /// Species and molar mass of the reference solvent for molality.
    pub molality_solvent: Option<(&'static str, f64)>,
    pub molality_unit: &'static str,
    pub ph_unavailable_reason: Option<&'static str>,
}

impl LiquidSpeciationDescriptor {
    fn solvent_mass(&self, result: &LiquidSpeciation) -> Option<f64> {
        let (id, molar_mass) = self.molality_solvent?;
        let mass = result.amount(id)? * molar_mass;
        (mass.is_finite() && mass > 0.0).then_some(mass)
    }

    pub fn molality(&self, result: &LiquidSpeciation, id: &str) -> Option<f64> {
        let (solvent, _) = self.molality_solvent?;
        if id == solvent {
            return None;
        }
        let molality = result.amount(id)? / self.solvent_mass(result)?;
        molality.is_finite().then_some(molality)
    }

    pub fn ionic_strength(&self, result: &LiquidSpeciation) -> Option<f64> {
        Some(0.5 * self.sum_ions(result, |charge| charge * charge)?)
    }

    pub(crate) fn charge_residual(&self, result: &LiquidSpeciation) -> Option<f64> {
        self.sum_ions(result, |charge| charge)
    }

    fn sum_ions(&self, result: &LiquidSpeciation, weight: impl Fn(f64) -> f64) -> Option<f64> {
        let mass = self.solvent_mass(result)?;
        let mut sum = 0.0;
        for species in self.species.iter().filter(|species| species.charge != 0) {
            sum += result.amount(species.id)? * weight(f64::from(species.charge));
        }
        let sum = sum / mass;
        sum.is_finite().then_some(sum)
    }
}

/// True species in an equilibrium liquid. The apparent composition remains the
/// basis for stream flow and material balances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiquidSpeciation {
    pub species: Vec<LiquidSpecies>,
    /// Moles of apparent dissolved CO₂ per mole of apparent MEA.
    pub co2_loading_mol_per_mol_mea: f64,
    /// pH on the package's aqueous activity basis, when defined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ph: Option<f64>,
    /// Solver diagnostics, absent in older saved results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<LiquidSpeciationVerification>,
}

impl LiquidSpeciation {
    pub fn amount(&self, id: &str) -> Option<f64> {
        self.species
            .iter()
            .find(|species| species.id == id)
            .map(|species| species.mol_per_mol_apparent_liquid)
            .filter(|amount| amount.is_finite() && *amount >= 0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiquidSpecies {
    pub id: String,
    /// Moles of true species per mole of apparent liquid.
    pub mol_per_mol_apparent_liquid: f64,
    /// Natural log activity on the model's native standard state. Absent for
    /// species with zero inventory.
    pub ln_activity: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiquidSpeciationVerification {
    /// Maximum absolute residual of the native log mass-action equations.
    pub max_mass_action_residual: Option<f64>,
    /// Signed charge balance on the descriptor's molality basis.
    pub charge_residual: Option<f64>,
}
