use thermo_solvers::speciation::{MeaCaptureScreen, MeaLiquidPhase};
use thermo_types::{CalculationError as Error, Phase, Pressure, Temperature, ValidityStatus};

use super::{Departures, ReactiveMeaPackage, unsupported};
use crate::{EquilibriumPhase, LiquidSpeciation, LiquidSpeciationVerification, LiquidSpecies};

impl ReactiveMeaPackage {
    pub(super) fn liquid_phase(
        &self,
        amounts: [f64; 5],
        t: Temperature,
        p: Pressure,
        evaluated: Option<(&MeaLiquidPhase, f64)>,
    ) -> Result<EquilibriumPhase, Error> {
        let [w, mea, c, nitrogen, oxygen] = amounts;
        if nitrogen > 0.0 || oxygen > 0.0 {
            return Err(unsupported("dissolved nitrogen or oxygen"));
        }
        let total = w + mea + c;
        let x = amounts.map(|n| n / total);
        let solvent = [x[0], x[1], x[2]];
        let owned;
        let (liquid, volume, apparent_moles) = if let Some((liquid, volume)) = evaluated {
            (liquid, volume, total)
        } else {
            owned = self.screen.bounded_liquid_phase(solvent, t, p)?;
            (&owned.0, owned.1, solvent.iter().sum())
        };
        let h = liquid.enthalpy_departure_j_mol_apparent;
        let cp = self.liquid_departure_cp(solvent, t, p, h)?;
        // The apparent CO₂ fugacity vanishes quadratically as its loading goes
        // to zero in the six-species model (ion-pair creation by mass action).
        // N₂/O₂ have infinite limiting ln(phi) by the insolubility assumption.
        let ln_phi = std::array::from_fn(|i| {
            if i >= 3 {
                f64::INFINITY
            } else {
                liquid.ln_fugacity_pa[i]
                    .map_or(f64::NEG_INFINITY, |ln_f| ln_f - x[i].ln() - p.value().ln())
            }
        });
        let mut model = Self::model_metadata();
        model.formulation =
            "Six-species mixed eNRTL liquid with an apparent-mole Gibbs pressure term.".into();
        let mut state = self.phase_properties(
            x,
            t,
            p,
            model,
            Departures {
                enthalpy: h,
                gibbs: liquid.gibbs_departure_j_mol_apparent,
                cp,
                volume,
                ln_phi,
            },
        )?;
        // The native reaction constants extend Bates–Pinching beyond 323 K.
        // The loaded liquid volume fit is also extended above 353.15 K.
        if c > 0.0 && t.value() > 323.0 {
            state.validity = ValidityStatus::Extrapolated;
        }
        let mut speciation = LiquidSpeciation {
            species: Self::LIQUID_SPECIES_IDS
                .into_iter()
                .enumerate()
                .map(|(i, id)| LiquidSpecies {
                    id: id.into(),
                    mol_per_mol_apparent_liquid: liquid.liquid.species_moles[i] / apparent_moles,
                    ln_activity: liquid.liquid.properties.ln_activities[i],
                })
                .collect(),
            co2_loading_mol_per_mol_mea: c / mea,
            ph: None,
            verification: None,
        };
        speciation.verification = Some(LiquidSpeciationVerification {
            max_mass_action_residual: liquid
                .liquid
                .mass_action_residuals
                .map(|residuals| residuals.into_iter().map(f64::abs).fold(0.0, f64::max)),
            charge_residual: Self::speciation_descriptor().charge_residual(&speciation),
        });
        Ok(EquilibriumPhase {
            phase: Phase::Liquid,
            speciation: Some(speciation),
            phase_fraction: total,
            composition: self.in_package_order(x),
            state,
        })
    }

    fn liquid_departure_cp(
        &self,
        x: [f64; 3],
        t: Temperature,
        p: Pressure,
        h: f64,
    ) -> Result<f64, Error> {
        let at = |t| {
            let (state, _) = self
                .screen
                .bounded_liquid_phase(x, Temperature::new(t)?, p)?;
            Ok::<_, Error>(state.enthalpy_departure_j_mol_apparent)
        };
        let t = t.value();
        let step = 0.01;
        let [lo, hi] = MeaCaptureScreen::LIQUID_TEMPERATURE_RANGE_K;
        // Fixed apparent composition with re-equilibrated internal speciation.
        // One-sided second-order differences avoid extrapolation at the bounds.
        if t - step < lo {
            Ok((-3.0 * h + 4.0 * at(t + step)? - at(t + 2.0 * step)?) / (2.0 * step))
        } else if t + step > hi {
            Ok((3.0 * h - 4.0 * at(t - step)? + at(t - 2.0 * step)?) / (2.0 * step))
        } else {
            Ok((at(t + step)? - at(t - step)?) / (2.0 * step))
        }
    }
}
