//! Native mass-specific Gibbs properties and saturation for ordinary water.

use thermo_data::if97::{If97Parameters, if97_parameters};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, ModelMetadata, Pressure, Temperature,
};

pub const IF97_TEMPERATURE_RANGE_K: [f64; 2] = [273.16, 1073.15];
pub const IF97_PRESSURE_RANGE_PA: [f64; 2] = [1_000.0, 16_000_000.0];
/// Region 1 starts at the triple point to keep the state on the stable liquid branch.
pub const IF97_REGION1_TEMPERATURE_RANGE_K: [f64; 2] = [273.16, 623.15];
pub const IF97_REGION1_MAX_PRESSURE_PA: f64 = 100_000_000.0;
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

/// Mass-specific Region 1 properties on the native IF97 caloric reference.
#[derive(Debug, Clone, Copy)]
pub struct If97Region1Properties {
    pub properties: If97Properties,
    pub gibbs_energy_j_kg: f64,
    pub entropy_j_kg_k: f64,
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

    /// Evaluate ordinary liquid water from IAPWS R7-97(2012) Eq. (7).
    ///
    /// Accepts 273.16–623.15 K and absolute total pressure from the Region 4
    /// saturation pressure at this temperature through 100 MPa, inclusive.
    /// At the saturation endpoint this selects the liquid branch.
    pub fn region1(
        self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<If97Region1Properties, Error> {
        let t = temperature.value();
        let p = pressure.value();
        let [minimum_t, maximum_t] = IF97_REGION1_TEMPERATURE_RANGE_K;
        if !(minimum_t..=maximum_t).contains(&t) || p > IF97_REGION1_MAX_PRESSURE_PA {
            return Err(Error::OutsideValidityDomain(format!(
                "IAPWS-IF97 Region 1 requires {minimum_t}–{maximum_t} K and at most {IF97_REGION1_MAX_PRESSURE_PA} Pa absolute"
            )));
        }
        let saturation_pa = self.saturation_pressure_pa(t);
        if p < saturation_pa {
            return Err(Error::OutsideValidityDomain(format!(
                "IAPWS-IF97 Region 1 pressure {p} Pa is below saturation ({saturation_pa} Pa) at {t} K"
            )));
        }
        self.region1_properties(temperature, pressure)
    }

    fn region1_properties(
        self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<If97Region1Properties, Error> {
        let t = temperature.value();
        let r = self.0.specific_gas_constant_j_kg_k;
        let tau = 1386.0 / t;
        let mut gamma = GibbsDerivatives::default();
        gamma.add_series(
            7.1 - pressure.value() / REGION1_PRESSURE_PA,
            tau - 1.222,
            &self.0.region1,
        );
        gamma.pi = -gamma.pi;
        let properties = gamma.properties(temperature, pressure, r, tau, REGION1_PRESSURE_PA)?;
        let gibbs_energy_j_kg = r * t * gamma.value;
        let entropy_j_kg_k = r * (tau * gamma.tau - gamma.value);
        if !gibbs_energy_j_kg.is_finite() || !entropy_j_kg_k.is_finite() {
            return Err(Error::NumericalFailure(
                "IAPWS-IF97 Region 1 returned nonfinite Gibbs energy or entropy".into(),
            ));
        }
        Ok(If97Region1Properties {
            properties,
            gibbs_energy_j_kg,
            entropy_j_kg_k,
        })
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
        // The inverse relation checked above defines the temperature limits.
        // Clamp the roundoff from Eq. (30) when evaluating those limits.
        Ok(Pressure::new(
            self.saturation_pressure_pa(t).clamp(minimum, maximum),
        )?)
    }

    // Region 4, Eq. (30). Callers check their temperature domain first.
    fn saturation_pressure_pa(self, t: f64) -> f64 {
        let [n1, n2, n3, n4, n5, n6, n7, n8, n9, n10] = self.0.region4;
        let theta = t + n9 / (t - n10);
        let a = theta * theta + n1 * theta + n2;
        let b = n3 * theta * theta + n4 * theta + n5;
        let c = n6 * theta * theta + n7 * theta + n8;
        REGION2_PRESSURE_PA * (2.0 * c / (-b + (b * b - 4.0 * a * c).sqrt())).powi(4)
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
        if region == If97Region::Liquid {
            return Ok(If97Water(self.parameters)
                .region1_properties(temperature, self.pressure)?
                .properties);
        }

        let pi = self.pressure.value() / REGION2_PRESSURE_PA;
        let tau = 540.0 / t;
        let mut gamma = GibbsDerivatives {
            value: pi.ln(),
            pi: pi.recip(),
            ..Default::default()
        };
        for &(j, n) in &self.parameters.region2_ideal {
            gamma.add_temperature_term(n, tau, j);
        }
        gamma.add_series(pi, tau - 0.5, &self.parameters.region2_residual);
        gamma.properties(
            temperature,
            self.pressure,
            self.parameters.specific_gas_constant_j_kg_k,
            tau,
            REGION2_PRESSURE_PA,
        )
    }
}

// R7-97 Tables 3 and 12 use the dimensionless Gibbs energy g/(RT) and its derivatives.
#[derive(Default)]
struct GibbsDerivatives {
    value: f64,
    pi: f64,
    tau: f64,
    tau_tau: f64,
}

impl GibbsDerivatives {
    fn properties(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        r: f64,
        tau: f64,
        pressure_scale: f64,
    ) -> Result<If97Properties, Error> {
        let t = temperature.value();
        let properties = If97Properties {
            temperature,
            pressure,
            specific_volume_m3_kg: r * t * self.pi / pressure_scale,
            enthalpy_j_kg: r * t * tau * self.tau,
            cp_j_kg_k: -r * tau * tau * self.tau_tau,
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

    fn add_series(&mut self, pi_base: f64, tau_base: f64, coefficients: &[(i32, i32, f64)]) {
        for &(i, j, n) in coefficients {
            if i != 0 {
                self.pi += n * f64::from(i) * pi_base.powi(i - 1) * tau_base.powi(j);
            }
            self.add_temperature_term(n * pi_base.powi(i), tau_base, j);
        }
    }

    fn add_temperature_term(&mut self, n: f64, base: f64, j: i32) {
        self.value += n * base.powi(j);
        if j != 0 {
            self.tau += n * f64::from(j) * base.powi(j - 1);
        }
        if j != 0 && j != 1 {
            self.tau_tau += n * f64::from(j * (j - 1)) * base.powi(j - 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_relative(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance * expected.abs(),
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn region1_matches_all_three_iapws_check_points() {
        let water = If97Water::new().unwrap();
        // IAPWS R7-97(2012) Table 5, in its printed units (MPa and kJ).
        // https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf#page=9
        let cases = [
            (
                300.0,
                3.0,
                0.001_002_151_68,
                115.331_273,
                0.392_294_792,
                4.173_012_18,
            ),
            (
                300.0,
                80.0,
                0.000_971_180_894,
                184.142_828,
                0.368_563_852,
                4.010_089_87,
            ),
            (
                500.0,
                3.0,
                0.001_202_418_00,
                975.542_239,
                2.580_419_12,
                4.655_806_82,
            ),
        ];
        let relative_tolerance = 5.1e-9;
        // Gibbs energy is derived from the printed h and s, whose rounding
        // can contribute up to 0.003 J/kg at 500 K.
        let gibbs_tolerance_j_kg = 0.005;
        for (t, p_mpa, v, h_kj_kg, s_kj_kg_k, cp_kj_kg_k) in cases {
            let liquid = water
                .region1(
                    Temperature::new(t).unwrap(),
                    Pressure::new(p_mpa * 1e6).unwrap(),
                )
                .unwrap();
            assert_relative(
                liquid.properties.specific_volume_m3_kg,
                v,
                relative_tolerance,
            );
            assert_relative(
                liquid.properties.enthalpy_j_kg,
                1e3 * h_kj_kg,
                relative_tolerance,
            );
            assert_relative(liquid.entropy_j_kg_k, 1e3 * s_kj_kg_k, relative_tolerance);
            assert_relative(
                liquid.properties.cp_j_kg_k,
                1e3 * cp_kj_kg_k,
                relative_tolerance,
            );
            let expected_gibbs = 1e3 * (h_kj_kg - t * s_kj_kg_k);
            assert!((liquid.gibbs_energy_j_kg - expected_gibbs).abs() <= gibbs_tolerance_j_kg);
        }
    }

    #[test]
    fn region1_gibbs_derivatives_close_on_atmospheric_and_compressed_states() {
        let water = If97Water::new().unwrap();
        let evaluate = |t, p| {
            water
                .region1(Temperature::new(t).unwrap(), Pressure::new(p).unwrap())
                .unwrap()
        };
        let dt = 0.025;
        let dp = 1000.0;
        for (t, p) in [
            (298.15, 101_325.0),
            (323.1, 20e6),
            (373.1, 30e6),
            (500.0, 80e6),
        ] {
            let center = evaluate(t, p);
            let (cold, hot) = (evaluate(t - dt, p), evaluate(t + dt, p));
            let (low_p, high_p) = (evaluate(t, p - dp), evaluate(t, p + dp));
            let dg_dp = (high_p.gibbs_energy_j_kg - low_p.gibbs_energy_j_kg) / (2.0 * dp);
            let dg_dt = (hot.gibbs_energy_j_kg - cold.gibbs_energy_j_kg) / (2.0 * dt);
            let d2g_dt2 = (hot.gibbs_energy_j_kg - 2.0 * center.gibbs_energy_j_kg
                + cold.gibbs_energy_j_kg)
                / (dt * dt);
            let dh_dp =
                (high_p.properties.enthalpy_j_kg - low_p.properties.enthalpy_j_kg) / (2.0 * dp);
            let dv_dt = (hot.properties.specific_volume_m3_kg
                - cold.properties.specific_volume_m3_kg)
                / (2.0 * dt);
            assert_relative(dg_dp, center.properties.specific_volume_m3_kg, 1e-7);
            assert_relative(-dg_dt, center.entropy_j_kg_k, 1e-7);
            assert_relative(-t * d2g_dt2, center.properties.cp_j_kg_k, 1e-6);
            assert_relative(
                dh_dp,
                center.properties.specific_volume_m3_kg - t * dv_dt,
                1e-6,
            );
            assert_relative(
                center.gibbs_energy_j_kg + t * center.entropy_j_kg_k,
                center.properties.enthalpy_j_kg,
                1e-14,
            );
        }
    }

    #[test]
    fn region1_bounds_include_saturated_liquid_and_preserve_utility_limits() {
        let water = If97Water::new().unwrap();
        let check = |t, p| water.region1(Temperature::new(t).unwrap(), Pressure::new(p).unwrap());
        let [minimum_t, maximum_t] = IF97_REGION1_TEMPERATURE_RANGE_K;
        for t in [minimum_t, 300.0, maximum_t] {
            let p_sat = water.saturation_pressure_pa(t);
            assert!(check(t, p_sat.next_down()).is_err());
            assert!(check(t, p_sat).is_ok());
            assert!(check(t, p_sat.next_up()).is_ok());
        }
        assert!(check(maximum_t, IF97_REGION1_MAX_PRESSURE_PA).is_ok());
        for (t, p) in [
            (minimum_t.next_down(), 3e6),
            (maximum_t.next_up(), 30e6),
            (300.0, IF97_REGION1_MAX_PRESSURE_PA.next_up()),
        ] {
            assert!(matches!(check(t, p), Err(Error::OutsideValidityDomain(_))));
        }

        assert!(check(323.1, 20e6).is_ok());
        assert!(water.isobar(Pressure::new(20e6).unwrap()).is_err());
        assert!(water.isobar(Pressure::new(16e6).unwrap()).is_ok());
        assert!(
            water
                .isobar(Pressure::new(water.saturation_pressure_pa(minimum_t)).unwrap())
                .is_err()
        );
        assert!(
            water
                .saturation_pressure(Temperature::new(maximum_t).unwrap())
                .is_err()
        );
    }
}
