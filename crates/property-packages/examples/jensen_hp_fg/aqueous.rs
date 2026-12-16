use thermo_models::if97::If97Water;
use thermo_models::{ActivityModel, EosCg2021, EosCg2021State};
use thermo_solvers::{RachfordRiceOutcome, rachford_rice};
use thermo_types::{CalculationError, Composition, MOLAR_GAS_CONSTANT as R, Pressure, Temperature};

use super::{GasState, RunResult, Split};

pub(super) struct AqueousKnockout {
    liquid: ActivityModel,
    water: If97Water,
}

impl AqueousKnockout {
    pub(super) fn new(composition: &Composition) -> Result<Self, CalculationError> {
        Ok(Self {
            liquid: ActivityModel::aqueous_henry(composition)?,
            water: If97Water::new()?,
        })
    }

    pub(super) fn gas(
        &self,
        fractions: &[f64],
        t: f64,
        p: f64,
    ) -> Result<GasState, CalculationError> {
        let model = EosCg2021::new(&self.liquid.component_ids(), fractions)?;
        let (density, state) = gas_state(&model, t, p)?;
        let (_, dp_drho, _) = model.isotherm(t, density)?;
        let dp_dt =
            (model.isotherm(t + 0.01, density)?.0 - model.isotherm(t - 0.01, density)?.0) / 0.02;
        Ok(GasState {
            temperature_k: t,
            pressure_pa: p,
            molar_volume: density.recip(),
            enthalpy: state.enthalpy,
            cp: state.cp,
            dh_dp_t: density.recip() - t * dp_dt / (dp_drho * density.powi(2)),
        })
    }

    /// Liquid standard fugacities on the mole-fraction basis. Henry standards
    /// omit the solute pressure correction. Water uses the Gibbs difference
    /// from saturation at fixed temperature.
    fn standards(&self, t: f64, p: f64) -> Result<Vec<f64>, CalculationError> {
        let temperature = Temperature::new(t)?;
        let saturation = self.water.saturation_pressure(temperature)?;
        let water_vapor = EosCg2021::new(&["water"], &[1.0])?;
        let (_, saturated) = gas_state(&water_vapor, t, saturation.value())?;
        let liquid_sat = self.water.region1(temperature, saturation)?;
        let liquid_p = self.water.region1(temperature, Pressure::new(p)?)?;
        let gibbs_change = (liquid_p.gibbs_energy_j_kg - liquid_sat.gibbs_energy_j_kg)
            * self.liquid.components()[1].molar_mass().value();
        let mut ln_standards: Vec<_> = self
            .liquid
            .liquid_standard_pressures(temperature)?
            .into_iter()
            .map(|state| state.ln_pressure)
            .collect();
        ln_standards[1] = saturation.value().ln()
            + saturated.ln_fugacity_coefficients[0]
            + gibbs_change / (R * t);
        Ok(ln_standards)
    }

    pub(super) fn split(&self, feed: &[f64], t: f64, p: f64) -> RunResult<Split> {
        let ids = self.liquid.component_ids();
        let standards = self.standards(t, p)?;
        let mut guess = feed.to_vec();
        for _ in 0..30 {
            let (_, vapor) = gas_state(&EosCg2021::new(&ids, &guess)?, t, p)?;
            let ratios: Vec<_> = standards
                .iter()
                .zip(vapor.ln_fugacity_coefficients)
                .map(|(ln_standard, ln_phi)| (ln_standard - ln_phi - p.ln()).exp())
                .collect();
            let RachfordRiceOutcome::TwoPhase(split) = rachford_rice(feed, &ratios, 100)? else {
                return Err(format!("expected two knockout phases at {p} Pa").into());
            };
            if split.liquid[1] < 0.99 {
                return Err(format!("liquid at {p} Pa exceeds the dilute Henry domain").into());
            }
            if split
                .vapor
                .iter()
                .zip(&guess)
                .all(|(new, old)| (new - old).abs() < 1e-12)
            {
                let (_, vapor) = gas_state(&EosCg2021::new(&ids, &split.vapor)?, t, p)?;
                let mut max_residual = 0.0_f64;
                for (index, &fraction) in feed.iter().enumerate() {
                    if fraction > 0.0 {
                        let residual = split.vapor[index].ln()
                            + p.ln()
                            + vapor.ln_fugacity_coefficients[index]
                            - split.liquid[index].ln()
                            - standards[index];
                        max_residual = max_residual.max(residual.abs());
                    }
                }
                return Ok(Split {
                    vapor_fraction: split.vapor_fraction,
                    liquid_enthalpy: self.liquid_enthalpy(&split.liquid, t, p)?,
                    vapor_enthalpy: vapor.enthalpy,
                    vapor: split.vapor,
                    liquid: split.liquid,
                    fugacity_residual: max_residual,
                });
            }
            guess = split.vapor;
        }
        Err(
            CalculationError::NonConvergence("dilute water knockout did not converge".into())
                .into(),
        )
    }

    /// Evaluate Gibbs–Helmholtz on the same standard fugacities used in TP.
    /// Subtract residual enthalpy from pure EOS-CG vapor to get its exact ideal
    /// enthalpy datum, which is independent of the evaluation pressure.
    fn liquid_enthalpy(&self, liquid: &[f64], t: f64, p: f64) -> Result<f64, CalculationError> {
        let upper = self.standards(t + 0.01, p)?;
        let lower = self.standards(t - 0.01, p)?;
        let mut enthalpy = 0.0;
        for (((id, &fraction), upper), lower) in self
            .liquid
            .component_ids()
            .into_iter()
            .zip(liquid)
            .zip(upper)
            .zip(lower)
        {
            let model = EosCg2021::new(&[id], &[1.0])?;
            let (_, pure) = gas_state(&model, t, 100.0)?;
            let ideal_h = pure.enthalpy - pure.residual_enthalpy;
            enthalpy += fraction * (ideal_h - R * t.powi(2) * (upper - lower) / 0.02);
        }
        Ok(enthalpy)
    }
}

fn gas_state(model: &EosCg2021, t: f64, p: f64) -> Result<(f64, EosCg2021State), CalculationError> {
    let ideal_density = p / (R * t);
    let mut lower = 0.001;
    let mut upper = 1.25 * ideal_density;
    let (high_pressure, high_slope, _) = model.isotherm(t, upper)?;
    if high_pressure <= p || high_slope <= 0.0 {
        return Err(CalculationError::OutsideValidityDomain(
            "no EOS-CG gas density bracket".into(),
        ));
    }
    for _ in 0..48 {
        let density = f64::midpoint(lower, upper);
        let (pressure, slope, _) = model.isotherm(t, density)?;
        if slope <= 0.0 {
            return Err(CalculationError::OutsideValidityDomain(
                "EOS-CG gas bracket crossed a spinodal".into(),
            ));
        }
        if (pressure - p).abs() <= p * 1e-11 {
            return Ok((density, model.evaluate(t, density)?));
        }
        if pressure < p {
            lower = density;
        } else {
            upper = density;
        }
    }
    Err(CalculationError::NonConvergence(
        "EOS-CG gas density did not converge".into(),
    ))
}
