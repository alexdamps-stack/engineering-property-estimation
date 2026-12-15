//! Pure-fluid limit with the source EOS gas constant and caloric datum.
use super::{Component, EosCg2021State, Error, Jet, parameters};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refrigerant {
    R744,
    R717,
}

/// Derivatives for exterior-root inversion and liquid/vapor coexistence.
/// The chemical potential omits a common, temperature-only contribution.
pub struct Isotherm {
    pub pressure: f64,
    pub dp_drho: f64,
    pub chemical_potential: f64,
}

impl Refrigerant {
    pub const TEMPERATURE_RANGE_K: [f64; 2] = [220.0, 500.0];

    fn component(self) -> &'static Component {
        let index = match self {
            Self::R744 => 0,
            Self::R717 => 14,
        };
        &parameters().components[index]
    }

    pub fn molar_mass(self) -> f64 {
        self.component().molar_mass
    }

    pub fn critical_temperature(self) -> f64 {
        self.component().critical_temperature
    }

    pub fn critical_pressure(self) -> f64 {
        self.component().critical_pressure
    }

    pub fn critical_density(self) -> f64 {
        self.component().critical_density
    }

    pub fn maximum_density(self) -> f64 {
        match self {
            Self::R744 => 29_000.0,
            Self::R717 => 44_000.0,
        }
    }

    fn derivatives(self, temperature: f64, density: f64) -> Result<(Jet, Jet, Jet), Error> {
        let [lo, hi] = Self::TEMPERATURE_RANGE_K;
        if !(lo..=hi).contains(&temperature) || !(0.001..=self.maximum_density()).contains(&density)
        {
            return Err(Error::OutsideValidityDomain(format!(
                "{self:?} requires {lo}–{hi} K and 0.001–{} mol/m³",
                self.maximum_density()
            )));
        }
        let fluid = self.component();
        // Differentiate in log density and log inverse temperature, as in EOS-CG.
        let d = density / fluid.critical_density;
        let t = fluid.critical_temperature / temperature;
        let delta = Jet {
            value: d,
            d,
            dd: d,
            ..Jet::default()
        };
        let tau = Jet {
            value: t,
            t,
            tt: t,
            ..Jet::default()
        };
        let residual = fluid
            .residual
            .iter()
            .fold(Jet::default(), |sum, term| sum + term.evaluate(delta, tau));
        Ok((delta, tau, residual))
    }

    pub fn isotherm(self, temperature: f64, density: f64) -> Result<Isotherm, Error> {
        let (delta, _, ar) = self.derivatives(temperature, density)?;
        let rt = self.component().source_gas_constant * temperature;
        let pressure = density * rt * (1.0 + ar.d);
        let dp_drho = rt * (1.0 + ar.d + ar.dd);
        let chemical_potential = rt * (delta.value.ln() + ar.value + ar.d);
        if ![pressure, dp_drho, chemical_potential]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err(Error::NumericalFailure(
                "Singular refrigerant isotherm".into(),
            ));
        }
        Ok(Isotherm {
            pressure,
            dp_drho,
            chemical_potential,
        })
    }

    pub fn evaluate(self, temperature: f64, density: f64) -> Result<EosCg2021State, Error> {
        let (delta, tau, ar) = self.derivatives(temperature, density)?;
        let fluid = self.component();
        let ideal = fluid
            .ideal
            .iter()
            .fold(Jet::default(), |sum, term| sum + term.evaluate(delta, tau));
        let ln_phi = ar.value + ar.d - ar.d.ln_1p();
        EosCg2021State::from_helmholtz(
            temperature,
            density,
            fluid.molar_mass,
            fluid.source_gas_constant,
            ideal,
            ar,
            vec![ln_phi],
        )
    }
}
