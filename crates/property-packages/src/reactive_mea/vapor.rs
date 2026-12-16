use thermo_data::{
    Component, ComponentDatabase, IdealGasProperties, REFERENCE_PRESSURE, REFERENCE_TEMPERATURE,
    reactive_mea::MEA_IDEAL_CP,
};
use thermo_solvers::speciation::MeaCaptureScreen;
use thermo_types::{
    CalculationError as Error, MOLAR_GAS_CONSTANT as R, Phase, Pressure, Temperature,
};

use super::{Departures, ReactiveMeaPackage};
use crate::EquilibriumPhase;

const DATABASE_INDICES: [usize; 4] = [0, 2, 3, 4];

#[derive(Debug)]
pub(super) struct IdealVapor {
    components: [Component; 4],
    pub masses: [f64; 5],
}

impl IdealVapor {
    pub fn new() -> Result<Self, Error> {
        let db = ComponentDatabase::embedded()?;
        let mut masses = [0.0; 5];
        masses[1] = MeaCaptureScreen::MEA_MOLAR_MASS_KG_MOL;
        let mut component = |i| -> Result<Component, Error> {
            let c = db.get(ReactiveMeaPackage::COMPONENTS[i])?;
            masses[i] = c.molar_mass().value();
            Ok(c.clone())
        };
        Ok(Self {
            components: [component(0)?, component(2)?, component(3)?, component(4)?],
            masses,
        })
    }

    pub fn at(
        &self,
        x: [f64; 5],
        t: Temperature,
        p: Pressure,
    ) -> Result<IdealGasProperties, Error> {
        let mea = mea_ideal_gas(t.value());
        let mut state = IdealGasProperties {
            enthalpy: x[1] * mea.enthalpy,
            entropy: x[1] * mea.entropy,
            heat_capacity: x[1] * mea.heat_capacity,
        };
        for (&i, component) in DATABASE_INDICES.iter().zip(&self.components) {
            if x[i] > 0.0 {
                let pure = component.ideal_gas(t)?;
                state.enthalpy += x[i] * pure.enthalpy;
                state.entropy += x[i] * pure.entropy;
                state.heat_capacity += x[i] * pure.heat_capacity;
            }
        }
        let mixing: f64 = x.into_iter().filter(|&v| v > 0.0).map(|v| v * v.ln()).sum();
        state.entropy -= R * (mixing + (p.value() / REFERENCE_PRESSURE).ln());
        Ok(state)
    }

    pub fn molar_mass(&self, x: [f64; 5]) -> f64 {
        x.into_iter().zip(self.masses).map(|(x, m)| x * m).sum()
    }
}

// Reid polynomial used in the pilot screen (see the source extract).
fn mea_ideal_gas(t: f64) -> IdealGasProperties {
    let [a, b, c, d] = MEA_IDEAL_CP;
    let t0 = REFERENCE_TEMPERATURE;
    IdealGasProperties {
        enthalpy: a * (t - t0)
            + b / 2.0 * (t.powi(2) - t0.powi(2))
            + c / 3.0 * (t.powi(3) - t0.powi(3))
            + d / 4.0 * (t.powi(4) - t0.powi(4)),
        entropy: a * (t / t0).ln()
            + b * (t - t0)
            + c / 2.0 * (t.powi(2) - t0.powi(2))
            + d / 3.0 * (t.powi(3) - t0.powi(3)),
        heat_capacity: a + t * (b + t * (c + t * d)),
    }
}

impl ReactiveMeaPackage {
    pub(super) fn vapor_phase(
        &self,
        amounts: [f64; 5],
        t: Temperature,
        p: Pressure,
    ) -> Result<EquilibriumPhase, Error> {
        let total: f64 = amounts.iter().sum();
        let x = amounts.map(|n| n / total);
        let mut model = Self::model_metadata();
        model.formulation = "Ideal vapor on the five apparent components.".into();
        let state = self.phase_properties(
            x,
            t,
            p,
            model,
            Departures {
                volume: R * t.value() / p.value(),
                ..Departures::default()
            },
        )?;
        Ok(EquilibriumPhase {
            speciation: None,
            phase: Phase::Vapor,
            phase_fraction: total,
            composition: self.in_package_order(x),
            state,
        })
    }
}
