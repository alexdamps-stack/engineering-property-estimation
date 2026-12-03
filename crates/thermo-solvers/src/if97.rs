//! Pressure-enthalpy inversion on the stable branches of an IF97 isobar.

use thermo_models::if97::{
    IF97_TEMPERATURE_RANGE_K, If97Isobar, If97Properties, If97Region, If97Saturation,
};
use thermo_types::{CalculationError as Error, SpecificEnthalpy, Temperature};

const ENERGY_TOLERANCE_J_KG: f64 = 1e-7;
const MAX_ITERATIONS: usize = 64;

#[derive(Debug, Clone, Copy)]
pub enum If97PhState {
    SinglePhase(If97Region, If97Properties),
    Saturated(If97Saturation, f64),
}

#[derive(Debug, Clone, Copy)]
pub struct If97Ph {
    pub state: If97PhState,
    /// Outer temperature iterations. Zero for analytic coexistence or a domain endpoint.
    pub iterations: usize,
}

pub fn if97_ph(isobar: If97Isobar, enthalpy: SpecificEnthalpy) -> Result<If97Ph, Error> {
    let target = enthalpy.value();
    let saturation = isobar.saturation()?;
    let h_liquid = saturation.liquid.enthalpy_j_kg;
    let h_vapor = saturation.vapor.enthalpy_j_kg;
    if h_vapor <= h_liquid {
        return Err(Error::NumericalFailure(
            "IAPWS-IF97 saturation returned nonpositive latent heat".into(),
        ));
    }
    if (h_liquid..=h_vapor).contains(&target) {
        // Splitting on h before searching prevents a root across the enthalpy jump.
        let quality = (target - h_liquid) / (h_vapor - h_liquid);
        return Ok(If97Ph {
            state: If97PhState::Saturated(saturation, quality),
            iterations: 0,
        });
    }
    let [minimum, maximum] = IF97_TEMPERATURE_RANGE_K;
    let (region, mut low, mut high) = if target < h_liquid {
        (
            If97Region::Liquid,
            isobar.properties(Temperature::new(minimum)?, If97Region::Liquid)?,
            saturation.liquid,
        )
    } else {
        (
            If97Region::Vapor,
            saturation.vapor,
            isobar.properties(Temperature::new(maximum)?, If97Region::Vapor)?,
        )
    };
    if !(low.enthalpy_j_kg..=high.enthalpy_j_kg).contains(&target) {
        return Err(Error::OutsideValidityDomain(format!(
            "IAPWS-IF97 utility PH enthalpy {target} J/kg is outside {}–{} J/kg for {region:?} at {} Pa absolute. Use native IF97 enthalpy and check the pressure and temperature limits",
            low.enthalpy_j_kg,
            high.enthalpy_j_kg,
            low.pressure.value()
        )));
    }
    for endpoint in [low, high] {
        if target == endpoint.enthalpy_j_kg {
            return Ok(If97Ph {
                state: If97PhState::SinglePhase(region, endpoint),
                iterations: 0,
            });
        }
    }
    // On either fixed-pressure stable branch dh/dT is positive (cp).
    for iterations in 1..=MAX_ITERATIONS {
        let t = Temperature::new(low.temperature.value().midpoint(high.temperature.value()))?;
        let state = isobar.properties(t, region)?;
        let residual = state.enthalpy_j_kg - target;
        if residual.abs() <= ENERGY_TOLERANCE_J_KG {
            return Ok(If97Ph {
                state: If97PhState::SinglePhase(region, state),
                iterations,
            });
        }
        if residual < 0.0 {
            low = state;
        } else {
            high = state;
        }
    }
    Err(Error::NonConvergence(format!(
        "IAPWS-IF97 utility PH did not reach {ENERGY_TOLERANCE_J_KG} J/kg in {MAX_ITERATIONS} iterations"
    )))
}
