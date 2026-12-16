//! Ideal dilute molecular solution standards for the CO₂–fresh-water knockout.

use thermo_data::EOS_CG_KNOCKOUT_CO2_VOLUME_M3_MOL;
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT as R, Pressure, Temperature};

use crate::{EosCg2021, EosCg2021State, if97::If97Water, neutral_co2_standard::NeutralCo2Standard};

pub const COMPONENTS: [&str; 2] = ["carbon-dioxide", "water"];
// Use the water molar mass of the IF97 reference when converting mass-specific
// Gibbs energies. This is the same water mass used by the package.
pub const MOLAR_MASSES: [f64; 2] = [0.044_009_8, 0.018_015_268];

#[derive(Debug, Clone, Copy)]
pub struct KnockoutLiquidModel {
    water: If97Water,
    carbon: NeutralCo2Standard,
}

pub struct KnockoutStandards {
    pub ln_fugacity_pa: [f64; 2],
    pub gibbs_over_rt: [f64; 2],
    pub ideal_enthalpy: [f64; 2],
    pub molar_volume: [f64; 2],
}

impl KnockoutLiquidModel {
    pub fn new() -> Result<Self, CalculationError> {
        Ok(Self {
            water: If97Water::new()?,
            carbon: NeutralCo2Standard::new()?,
        })
    }

    pub fn saturation_pressure(self, t: Temperature) -> Result<Pressure, CalculationError> {
        self.water.saturation_pressure(t)
    }

    /// Standard fugacities and Gibbs energies on the EOS-CG vapor datum.
    /// The caller supplies pure-water vapor at IF97 saturation pressure.
    pub fn standards(
        self,
        t: Temperature,
        p: Pressure,
        saturation: Pressure,
        water_vapor: &EosCg2021State,
    ) -> Result<KnockoutStandards, CalculationError> {
        let water_sat = self.water.region1(t, saturation)?;
        let water_p = self.water.region1(t, p)?;
        let carbon = self.carbon.at_saturation(t)?;
        let rt = R * t.value();
        let water_correction =
            MOLAR_MASSES[1] * (water_p.gibbs_energy_j_kg - water_sat.gibbs_energy_j_kg);
        let carbon_correction = EOS_CG_KNOCKOUT_CO2_VOLUME_M3_MOL
            * (p.value() - carbon.water_saturation_pressure.value());
        let ln_fugacity_pa = [
            carbon.mole_fraction_henry_pa.ln() + carbon_correction / rt,
            saturation.value().ln()
                + water_vapor.ln_fugacity_coefficients[0]
                + water_correction / rt,
        ];
        let carbon_vapor = EosCg2021::new(&[COMPONENTS[0]], &[1.0])?.evaluate(t.value(), 0.001)?;
        let pure = [&carbon_vapor, water_vapor];
        let gibbs_over_rt = std::array::from_fn(|i| {
            (pure[i].enthalpy - t.value() * pure[i].entropy) / rt + ln_fugacity_pa[i]
                - pure[i].pressure.ln()
                - pure[i].ln_fugacity_coefficients[0]
        });
        Ok(KnockoutStandards {
            ln_fugacity_pa,
            gibbs_over_rt,
            ideal_enthalpy: pure.map(|state| state.enthalpy - state.residual_enthalpy),
            molar_volume: [
                EOS_CG_KNOCKOUT_CO2_VOLUME_M3_MOL,
                MOLAR_MASSES[1] * water_p.properties.specific_volume_m3_kg,
            ],
        })
    }
}
