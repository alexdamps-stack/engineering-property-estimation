//! Screening standard state for neutral CO₂* at infinite dilution in pure water.
//!
//! IAPWS G7-04 defines the Henry constant along pure-water saturation. Its
//! own saturation correlation locates the lower limit of the pressure
//! integral. The McBride-Wright et al. volume fit uses compressed-liquid
//! data from nominally 15 MPa upward. The integral segment from saturation to
//! the lesser of the requested pressure and 15 MPa uses an extrapolation.
//! Applying the fit at infinite dilution and using its temperature derivatives
//! for caloric properties also require qualification. This model does not
//! fit phase equilibria or calorimetry.

use thermo_data::{
    ComponentDatabase,
    neutral_co2_standard::{NeutralCo2Coefficients, neutral_co2_coefficients},
};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, MOLAR_GAS_CONSTANT as R,
    ModelMetadata, Pressure, Temperature, ValidityStatus,
};

const PA_PER_MPA: f64 = 1_000_000.0;
const STANDARD_PRESSURE_PA: f64 = 100_000.0;
const STANDARD_MOLALITY_MOL_KG: f64 = 1.0;

/// Henry constants at infinite dilution along pure-water saturation.
#[derive(Debug, Clone, Copy)]
pub struct Co2SaturationHenry {
    pub water_saturation_pressure: Pressure,
    /// Limit of solute fugacity divided by solute mole fraction.
    pub mole_fraction_henry_pa: f64,
    /// Limit of solute fugacity divided by dimensionless molal activity,
    /// using a standard molality of 1 mol/kg of water.
    pub molal_henry_pa: f64,
}

/// Neutral solute standard at fixed total pressure. Transfer properties are
/// liquid standard minus ideal CO₂ gas at the same T and 1 bar.
#[derive(Debug, Clone, Copy)]
pub struct NeutralCo2State {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub saturation: Co2SaturationHenry,
    /// Solute fugacity at unit molal activity.
    pub molal_henry_pa: f64,
    /// Integral of the solute partial molar volume from water saturation.
    pub pressure_correction_j_mol: f64,
    pub partial_molar_volume_m3_mol: f64,
    pub transfer_gibbs_j_mol: f64,
    pub transfer_entropy_j_mol_k: f64,
    pub transfer_enthalpy_j_mol: f64,
    /// Fixed-total-pressure derivative of transfer enthalpy.
    pub transfer_cp_j_mol_k: f64,
    pub validity: ValidityStatus,
}

#[derive(Debug, Clone, Copy)]
pub struct NeutralCo2Standard {
    data: &'static NeutralCo2Coefficients,
    molal_henry_factor: f64,
}

impl NeutralCo2Standard {
    /// Inclusive temperature bounds of the pressure-corrected screening candidate.
    pub const SCREENING_TEMPERATURE_RANGE_K: [f64; 2] = [323.1, 373.1];
    /// Inclusive absolute pressure bounds of the screening candidate.
    pub const SCREENING_PRESSURE_RANGE_PA: [f64; 2] = [2_000_000.0, 20_000_000.0];

    pub fn new() -> Result<Self, Error> {
        let water_molar_mass = ComponentDatabase::embedded()?.get("water")?.molar_mass();
        Ok(Self {
            data: neutral_co2_coefficients()?,
            // In the dilute limit, x_CO2/m_CO2 approaches the water molar mass.
            molal_henry_factor: water_molar_mass.value() * STANDARD_MOLALITY_MOL_KG,
        })
    }

    pub fn model_metadata(self) -> ModelMetadata {
        ModelMetadata {
            identifier: "neutral-co2-standard-screening".into(),
            implementation_version: "1.0.0".into(),
            formulation: "IAPWS G7-04 saturation-path Henry standard with pressure-integrated McBride-Wright et al. CO2* partial molar volume".into(),
        }
    }

    pub fn data_metadata(self) -> DataMetadata {
        self.data.metadata()
    }

    pub fn transfer_reference(self) -> CaloricReference {
        CaloricReference {
            identifier: "co2-molal-transfer-from-ideal-gas-1bar-v1".into(),
            definition: "Neutral CO2* infinite-dilution standard with dimensionless molal activity (1 mol/kg water standard), relative to ideal CO2 gas at the same temperature and 100000 Pa".into(),
        }
    }

    /// Evaluate only the published G7-04 saturation-path correlation over the
    /// CO₂-in-water source fit interval, 274.19–642.66 K.
    pub fn at_saturation(self, temperature: Temperature) -> Result<Co2SaturationHenry, Error> {
        let [minimum_t, maximum_t] = self.data.henry.temperature_range_k;
        if !(minimum_t..=maximum_t).contains(&temperature.value()) {
            return Err(Error::OutsideValidityDomain(format!(
                "IAPWS G7-04 CO₂ in water requires {minimum_t}–{maximum_t} K on the saturation path"
            )));
        }
        Ok(self.saturation_curves(temperature.value())?.state)
    }

    /// Evaluate the unqualified pressure-corrected standard for screening.
    ///
    /// This returns `ValidityStatus::Unassessed` even inside the screening
    /// bounds. The enthalpy, entropy and Cp come from fixed-P derivatives of
    /// the Gibbs transfer, including the moving saturation lower limit.
    pub fn evaluate(
        self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<NeutralCo2State, Error> {
        let t = temperature.value();
        let p = pressure.value();
        let [minimum_t, maximum_t] = Self::SCREENING_TEMPERATURE_RANGE_K;
        let [minimum_p, maximum_p] = Self::SCREENING_PRESSURE_RANGE_PA;
        if !(minimum_t..=maximum_t).contains(&t) || !(minimum_p..=maximum_p).contains(&p) {
            return Err(Error::OutsideValidityDomain(format!(
                "neutral CO₂ standard screening requires {minimum_t}–{maximum_t} K and {minimum_p}–{maximum_p} Pa absolute"
            )));
        }

        let SaturationCurves {
            state: saturation,
            log_henry_ratio,
            pressure_mpa: saturation_mpa,
        } = self.saturation_curves(t)?;
        let p_mpa = p / PA_PER_MPA;
        let q = saturation_mpa.value;
        let [intercept, slope] = self.data.volume.coefficients.map(|[a, b, c]| Curve {
            value: a + b * t + c * t * t,
            d1: b + 2.0 * c * t,
            d2: 2.0 * c,
        });

        // MPa times cm³/mol is J/mol. Differentiate the lower bound as well
        // as the integrand at fixed upper pressure (Leibniz rule).
        let width = p_mpa - q;
        let midpoint = 0.5 * (p_mpa + q);
        let volume_at_saturation = intercept.value + q * slope.value;
        let volume_t_at_saturation = intercept.d1 + q * slope.d1;
        let correction = width * (intercept.value + midpoint * slope.value);
        let correction_t =
            width * (intercept.d1 + midpoint * slope.d1) - volume_at_saturation * saturation_mpa.d1;
        let correction_tt = width * (intercept.d2 + midpoint * slope.d2)
            - 2.0 * volume_t_at_saturation * saturation_mpa.d1
            - slope.value * saturation_mpa.d1.powi(2)
            - volume_at_saturation * saturation_mpa.d2;

        let gibbs = R * t * log_henry_ratio.value + correction;
        let entropy = -R * (log_henry_ratio.value + t * log_henry_ratio.d1) - correction_t;
        let gibbs_tt = R * (2.0 * log_henry_ratio.d1 + t * log_henry_ratio.d2) + correction_tt;
        let state = NeutralCo2State {
            temperature,
            pressure,
            saturation,
            molal_henry_pa: STANDARD_PRESSURE_PA * (gibbs / (R * t)).exp(),
            pressure_correction_j_mol: correction,
            partial_molar_volume_m3_mol: (intercept.value + p_mpa * slope.value) * 1e-6,
            transfer_gibbs_j_mol: gibbs,
            transfer_entropy_j_mol_k: entropy,
            transfer_enthalpy_j_mol: gibbs + t * entropy,
            transfer_cp_j_mol_k: -t * gibbs_tt,
            validity: ValidityStatus::Unassessed,
        };
        if ![
            state.molal_henry_pa,
            state.pressure_correction_j_mol,
            state.partial_molar_volume_m3_mol,
            state.transfer_gibbs_j_mol,
            state.transfer_entropy_j_mol_k,
            state.transfer_enthalpy_j_mol,
            state.transfer_cp_j_mol_k,
        ]
        .into_iter()
        .all(f64::is_finite)
            || state.molal_henry_pa <= 0.0
            || state.partial_molar_volume_m3_mol <= 0.0
        {
            return Err(Error::NumericalFailure(
                "nonfinite or nonphysical neutral CO₂ standard screening state".into(),
            ));
        }
        Ok(state)
    }

    fn saturation_curves(self, t: f64) -> Result<SaturationCurves, Error> {
        let henry = &self.data.henry;
        let tc = henry.water_critical_temperature_k;
        let reduced_t = t / tc;
        let tau = 1.0 - reduced_t;

        // G7-04 Eq. (4). Derivatives are initially with respect to T/Tc.
        let mut saturation_sum = Curve::default();
        for [coefficient, exponent] in henry.water_saturation_terms_coefficient_exponent {
            saturation_sum.add_scaled(Curve::tau_power(tau, exponent), coefficient);
        }
        let mut log_saturation_mpa = saturation_sum.divided_by(reduced_t);
        log_saturation_mpa.value += (henry.water_critical_pressure_pa / PA_PER_MPA).ln();

        // G7-04 Eq. (3). The exponential term is Tr^(-0.41) exp(tau).
        let [a, b, c] = henry.co2_in_water_abc;
        let mut henry_numerator = Curve {
            value: a,
            ..Curve::default()
        };
        henry_numerator.add_scaled(Curve::tau_power(tau, 0.355), b);
        let exponential = Curve {
            value: tau - 0.41 * reduced_t.ln(),
            d1: -1.0 - 0.41 / reduced_t,
            d2: 0.41 / reduced_t.powi(2),
        }
        .exp();
        let mut log_molal_henry_ratio = log_saturation_mpa;
        log_molal_henry_ratio.value +=
            (PA_PER_MPA * self.molal_henry_factor / STANDARD_PRESSURE_PA).ln();
        log_molal_henry_ratio.add_scaled(henry_numerator.divided_by(reduced_t), 1.0);
        log_molal_henry_ratio.add_scaled(exponential, c);

        let saturation_mpa = log_saturation_mpa.with_kelvin_derivatives(tc).exp();
        let molal_henry_pa = STANDARD_PRESSURE_PA * log_molal_henry_ratio.value.exp();
        Ok(SaturationCurves {
            state: Co2SaturationHenry {
                water_saturation_pressure: Pressure::new(saturation_mpa.value * PA_PER_MPA)?,
                molal_henry_pa,
                mole_fraction_henry_pa: molal_henry_pa / self.molal_henry_factor,
            },
            log_henry_ratio: log_molal_henry_ratio.with_kelvin_derivatives(tc),
            pressure_mpa: saturation_mpa,
        })
    }
}

struct SaturationCurves {
    state: Co2SaturationHenry,
    log_henry_ratio: Curve,
    pressure_mpa: Curve,
}

/// Scalar curve and first two derivatives with respect to its argument.
#[derive(Clone, Copy, Default)]
struct Curve {
    value: f64,
    d1: f64,
    d2: f64,
}

impl Curve {
    /// Derivatives of (1 - Tr)^exponent with respect to Tr.
    fn tau_power(tau: f64, exponent: f64) -> Self {
        let value = tau.powf(exponent);
        Self {
            value,
            d1: -exponent * value / tau,
            d2: exponent * (exponent - 1.0) * value / tau.powi(2),
        }
    }

    fn add_scaled(&mut self, other: Self, scale: f64) {
        self.value += scale * other.value;
        self.d1 += scale * other.d1;
        self.d2 += scale * other.d2;
    }

    /// Divide a curve by its argument.
    fn divided_by(self, x: f64) -> Self {
        let value = self.value / x;
        let d1 = (self.d1 - value) / x;
        Self {
            value,
            d1,
            d2: (self.d2 - 2.0 * d1) / x,
        }
    }

    fn exp(self) -> Self {
        let value = self.value.exp();
        Self {
            value,
            d1: value * self.d1,
            d2: value * (self.d2 + self.d1.powi(2)),
        }
    }

    fn with_kelvin_derivatives(self, tc: f64) -> Self {
        Self {
            value: self.value,
            d1: self.d1 / tc,
            d2: self.d2 / tc.powi(2),
        }
    }
}
