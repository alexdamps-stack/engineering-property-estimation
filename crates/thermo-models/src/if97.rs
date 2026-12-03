//! Native mass-specific Gibbs properties and saturation for ordinary water.

use thermo_data::if97::{If97Parameters, if97_parameters};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, ModelMetadata, Pressure, Temperature,
};

pub const IF97_TEMPERATURE_RANGE_K: [f64; 2] = [273.16, 1073.15];
pub const IF97_PRESSURE_RANGE_PA: [f64; 2] = [1_000.0, 16_000_000.0];
/// TP points this close to saturation require a quality or an endpoint.
pub const IF97_TP_SATURATION_BAND_K: f64 = 1e-6;
const REGION1_PRESSURE_PA: f64 = 16_530_000.0;
const REGION2_PRESSURE_PA: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum If97Region {
    Liquid,
    Vapor,
}

#[derive(Debug, Clone, Copy)]
pub struct If97Properties {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub specific_volume_m3_kg: f64,
    pub enthalpy_j_kg: f64,
    pub cp_j_kg_k: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct If97Saturation {
    pub liquid: If97Properties,
    pub vapor: If97Properties,
}

#[derive(Debug, Clone, Copy)]
pub struct If97Water(&'static If97Parameters);

impl If97Water {
    pub fn new() -> Result<Self, Error> {
        Ok(Self(if97_parameters()?))
    }

    pub fn model_metadata(self) -> ModelMetadata {
        ModelMetadata {
            identifier: "iapws-if97-utility-water".into(),
            implementation_version: "1.0.0".into(),
            formulation: "IAPWS R7-97(2012), stable Regions 1, 2 and 4".into(),
        }
    }

    pub fn data_metadata(self) -> DataMetadata {
        self.0.metadata()
    }

    pub fn caloric_reference(self) -> CaloricReference {
        CaloricReference {
            identifier: "iapws-if97-native-mass-v1".into(),
            definition: "IAPWS R7-97(2012) Eqs. (8)–(10): saturated liquid u=s=0 at the triple point; h=u+pv, in J/kg".into(),
        }
    }

    pub fn isobar(self, pressure: Pressure) -> Result<If97Isobar, Error> {
        let p_mpa = check_pressure(pressure)? / REGION2_PRESSURE_PA;
        // Region 4, Eq. (31). The pressure scale is also 1 MPa.
        let [n1, n2, n3, n4, n5, n6, n7, n8, n9, n10] = self.0.region4;
        let beta = p_mpa.sqrt().sqrt();
        let e = beta * beta + n3 * beta + n6;
        let f = n1 * beta * beta + n4 * beta + n7;
        let g = n2 * beta * beta + n5 * beta + n8;
        let d = 2.0 * g / (-f - (f * f - 4.0 * e * g).sqrt());
        let sum = n10 + d;
        let saturation_temperature =
            Temperature::new(0.5 * (sum - (sum * sum - 4.0 * (n9 + n10 * d)).sqrt()))?;
        Ok(If97Isobar {
            parameters: self.0,
            pressure,
            saturation_temperature,
        })
    }

    pub fn saturation_pressure(self, temperature: Temperature) -> Result<Pressure, Error> {
        let t = temperature.value();
        let [minimum, maximum] = IF97_PRESSURE_RANGE_PA;
        let min_ts = self
            .isobar(Pressure::new(minimum)?)?
            .saturation_temperature();
        let max_ts = self
            .isobar(Pressure::new(maximum)?)?
            .saturation_temperature();
        if !(min_ts..=max_ts).contains(&temperature) {
            return Err(Error::OutsideValidityDomain(format!(
                "IAPWS-IF97 utility saturation temperature {t} K is outside {}–{} K for {minimum}–{maximum} Pa absolute",
                min_ts.value(),
                max_ts.value()
            )));
        }
        // Region 4, Eq. (30).
        let [n1, n2, n3, n4, n5, n6, n7, n8, n9, n10] = self.0.region4;
        let theta = t + n9 / (t - n10);
        let a = theta * theta + n1 * theta + n2;
        let b = n3 * theta * theta + n4 * theta + n5;
        let c = n6 * theta * theta + n7 * theta + n8;
        let p = REGION2_PRESSURE_PA * (2.0 * c / (-b + (b * b - 4.0 * a * c).sqrt())).powi(4);
        // The inverse relation checked above defines the temperature limits.
        // Clamp the roundoff from Eq. (30) when evaluating those limits.
        Ok(Pressure::new(p.clamp(minimum, maximum))?)
    }
}

fn check_pressure(pressure: Pressure) -> Result<f64, Error> {
    let p = pressure.value();
    let [minimum, maximum] = IF97_PRESSURE_RANGE_PA;
    if !(minimum..=maximum).contains(&p) {
        return Err(Error::OutsideValidityDomain(format!(
            "IAPWS-IF97 utility pressure {p} Pa is outside {minimum}–{maximum} Pa absolute"
        )));
    }
    Ok(p)
}

/// A checked pressure and its Region 4 saturation temperature.
#[derive(Debug, Clone, Copy)]
pub struct If97Isobar {
    parameters: &'static If97Parameters,
    pressure: Pressure,
    saturation_temperature: Temperature,
}

impl If97Isobar {
    pub fn saturation_temperature(self) -> Temperature {
        self.saturation_temperature
    }

    pub fn saturation(self) -> Result<If97Saturation, Error> {
        let t = self.saturation_temperature;
        Ok(If97Saturation {
            liquid: self.properties(t, If97Region::Liquid)?,
            vapor: self.properties(t, If97Region::Vapor)?,
        })
    }

    pub fn tp(self, temperature: Temperature) -> Result<(If97Region, If97Properties), Error> {
        let delta = temperature.value() - self.saturation_temperature.value();
        if delta.abs() <= IF97_TP_SATURATION_BAND_K {
            return Err(Error::UnsupportedCapability(
                "IAPWS-IF97 utility TP is ambiguous at saturation. Specify saturated liquid, saturated vapor, or a vapor mass quality".into(),
            ));
        }
        let region = if delta < 0.0 {
            If97Region::Liquid
        } else {
            If97Region::Vapor
        };
        Ok((region, self.properties(temperature, region)?))
    }

    /// Evaluate the selected stable branch up to and including its endpoint.
    /// This also lets PH bracket each branch independently of the TP ambiguity band.
    pub fn properties(
        self,
        temperature: Temperature,
        region: If97Region,
    ) -> Result<If97Properties, Error> {
        let t = temperature.value();
        let [minimum, maximum] = IF97_TEMPERATURE_RANGE_K;
        let ts = self.saturation_temperature.value();
        let (lo, hi) = match region {
            If97Region::Liquid => (minimum, ts),
            If97Region::Vapor => (ts, maximum),
        };
        if !(lo..=hi).contains(&t) {
            return Err(Error::OutsideValidityDomain(format!(
                "IAPWS-IF97 utility {region:?} temperature {t} K is outside {lo}–{hi} K at {} Pa absolute",
                self.pressure.value()
            )));
        }
        let p = self.pressure.value();
        let r = self.parameters.specific_gas_constant_j_kg_k;
        let (tau, pressure_scale, derivatives) = match region {
            If97Region::Liquid => {
                let tau = 1386.0 / t;
                let mut gamma = GibbsDerivatives::default();
                gamma.add_series(
                    7.1 - p / REGION1_PRESSURE_PA,
                    tau - 1.222,
                    &self.parameters.region1,
                );
                gamma.pi = -gamma.pi;
                (tau, REGION1_PRESSURE_PA, gamma)
            }
            If97Region::Vapor => {
                let pi = p / REGION2_PRESSURE_PA;
                let tau = 540.0 / t;
                let mut gamma = GibbsDerivatives {
                    pi: pi.recip(),
                    ..Default::default()
                };
                for &(j, n) in &self.parameters.region2_ideal {
                    gamma.add_temperature_term(n, tau, j);
                }
                gamma.add_series(pi, tau - 0.5, &self.parameters.region2_residual);
                (tau, REGION2_PRESSURE_PA, gamma)
            }
        };
        let properties = If97Properties {
            temperature,
            pressure: self.pressure,
            specific_volume_m3_kg: r * t * derivatives.pi / pressure_scale,
            enthalpy_j_kg: r * t * tau * derivatives.tau,
            cp_j_kg_k: -r * tau * tau * derivatives.tau_tau,
        };
        if !properties.enthalpy_j_kg.is_finite()
            || !properties.specific_volume_m3_kg.is_finite()
            || properties.specific_volume_m3_kg <= 0.0
            || !properties.cp_j_kg_k.is_finite()
            || properties.cp_j_kg_k <= 0.0
        {
            return Err(Error::NumericalFailure(
                "IAPWS-IF97 returned nonfinite enthalpy or nonpositive volume or heat capacity"
                    .into(),
            ));
        }
        Ok(properties)
    }
}

// R7-97 Tables 3 and 12 require these partial derivatives of g/(RT).
#[derive(Default)]
struct GibbsDerivatives {
    pi: f64,
    tau: f64,
    tau_tau: f64,
}

impl GibbsDerivatives {
    fn add_series(&mut self, pi_base: f64, tau_base: f64, coefficients: &[(i32, i32, f64)]) {
        for &(i, j, n) in coefficients {
            if i != 0 {
                self.pi += n * f64::from(i) * pi_base.powi(i - 1) * tau_base.powi(j);
            }
            self.add_temperature_term(n * pi_base.powi(i), tau_base, j);
        }
    }

    fn add_temperature_term(&mut self, n: f64, base: f64, j: i32) {
        if j != 0 {
            self.tau += n * f64::from(j) * base.powi(j - 1);
        }
        if j != 0 && j != 1 {
            self.tau_tau += n * f64::from(j * (j - 1)) * base.powi(j - 2);
        }
    }
}
