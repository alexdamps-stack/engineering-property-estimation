//! Aqueous electrolyte NRTL, Chen and Evans (1986), for one fully dissociated
//! 1:1 electrolyte and one solvent.
//!
//! The potential uses true species mole fractions and the unsymmetric convention:
//! pure liquid water and ions at infinite dilution in pure water. See
//! `docs/enrtl-status.md` for the domain, standard states and temperature limits.

use thermo_data::enrtl::{ENRTL_NACL_V1, EnrtlNaclParameters};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError as Error, DataMetadata, InputError,
    MOLAR_GAS_CONSTANT as R, ModelMetadata, Pressure, Temperature,
};

mod mixed;
pub use mixed::{MixedEnrtlModel, MixedEnrtlState};

/// Relative charge-balance tolerance on the ionic pool, including at trace levels.
const ION_BALANCE_TOLERANCE: f64 = 1e-10;

/// Fixed-composition temperature derivatives of a dimensionless excess potential.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnrtlTemperatureDerivatives {
    /// First derivative of g/(RT), in 1/K.
    pub d_g_over_rt_dt: f64,
    /// Second derivative of g/(RT), in 1/K².
    pub d2_g_over_rt_dt2: f64,
}

/// Single liquid-phase eNRTL evaluation. Arrays follow the model's species order.
#[derive(Debug, Clone, Copy)]
pub struct EnrtlState {
    pub true_mole_fractions: [f64; 3],
    pub salt_molality: f64,
    pub g_excess_over_rt: f64,
    /// J per mole of true species, on the same standard states as the activities.
    pub molar_excess_gibbs_energy: f64,
    pub ln_activity_coefficients: [f64; 3],
    /// Mole-fraction-scale ln(x_i γ_i). A zero activity is represented by `None`.
    pub ln_activities: [Option<f64>; 3],
    pub ln_water_activity: f64,
    pub ln_mean_ionic_activity_coefficient_mole_fraction: f64,
    /// Mean coefficient on the molal scale with the pure-water dilution limit.
    pub ln_mean_ionic_activity_coefficient_molal: f64,
    pub pdh_g_excess_over_rt: f64,
    /// Derivatives of the Pitzer–Debye–Hückel contribution alone.
    pub pdh_temperature_derivatives: EnrtlTemperatureDerivatives,
    full_temperature_derivatives: Option<EnrtlTemperatureDerivatives>,
}

impl EnrtlState {
    pub fn water_activity(&self) -> f64 {
        self.ln_water_activity.exp()
    }

    /// Full excess derivatives, available at the pure-water limit.
    pub fn excess_temperature_derivatives(&self) -> Result<EnrtlTemperatureDerivatives, Error> {
        self.full_temperature_derivatives.ok_or_else(|| {
            Error::MissingParameter(
                "aqueous NaCl eNRTL: local interaction temperature coefficients".into(),
            )
        })
    }
}

/// Aqueous NaCl eNRTL model with the selected true species order.
#[derive(Debug, Clone, Copy)]
pub struct EnrtlModel {
    // Positions of water, sodium ion and chloride in the caller's species vector.
    indices: [usize; 3],
}

impl EnrtlModel {
    /// Select the versioned dataset. All three canonical IDs are required, in any
    /// order, including for the pure-water limit. Other species need their own data.
    pub fn for_species(species_ids: &[&str]) -> Result<Self, Error> {
        let supported = ENRTL_NACL_V1.species_ids;
        if let Some(id) = species_ids.iter().find(|id| !supported.contains(id)) {
            return Err(Error::MissingParameter(format!(
                "aqueous NaCl eNRTL: interactions for true species {id}"
            )));
        }
        let [Some(water), Some(cation), Some(anion)] =
            supported.map(|id| species_ids.iter().position(|&candidate| candidate == id))
        else {
            return Err(InputError::ComponentMismatch.into());
        };
        if species_ids.len() != supported.len() {
            return Err(InputError::DuplicateComponent.into());
        }
        Ok(Self {
            indices: [water, cation, anion],
        })
    }

    /// The published NaCl dataset, in water, sodium ion, chloride order.
    pub const fn sodium_chloride() -> Self {
        Self { indices: [0, 1, 2] }
    }

    pub fn species_ids(&self) -> [&'static str; 3] {
        self.in_species_order(ENRTL_NACL_V1.species_ids)
    }

    pub fn metadata(&self) -> ModelMetadata {
        ModelMetadata {
            identifier: "aqueous-enrtl-chen-evans-1986-single-1-1-electrolyte".into(),
            implementation_version: "1.0.0".into(),
            formulation: concat!(
                "Chen–Evans (1986) binary aqueous eNRTL: Pitzer–Debye–Hückel + ",
                "local composition. True species mole fractions, pure water and ",
                "infinite-dilution ionic standard states"
            )
            .into(),
        }
    }

    pub fn data_metadata(&self) -> DataMetadata {
        ENRTL_NACL_V1.metadata()
    }

    /// Evaluate at the dataset isotherm and nominal ambient pressure.
    ///
    /// Supply normalized true species mole fractions in the model's order. For
    /// charge balance within relative roundoff tolerance the ionic fractions are
    /// averaged, retaining their sum. Each stoichiometric mole of dissolved NaCl
    /// contributes one mole of each ion to this input.
    pub fn evaluate(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        fractions: &[f64],
    ) -> Result<EnrtlState, Error> {
        let parameters = &ENRTL_NACL_V1;
        if temperature.value() != parameters.temperature_k
            || pressure.value() != parameters.pressure_pa
        {
            return Err(Error::OutsideValidityDomain(format!(
                "aqueous NaCl eNRTL requires {} K and {} Pa nominal ambient pressure",
                parameters.temperature_k, parameters.pressure_pa
            )));
        }
        if fractions.len() != 3 {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("true species mole fraction").into());
        }
        if fractions.iter().any(|&x| x < 0.0) {
            return Err(InputError::Negative("true species mole fraction").into());
        }
        let [water, cation, anion] = self.indices.map(|index| fractions[index]);
        let ion_sum = cation + anion;
        let total = water + ion_sum;
        if (total - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        if water == 0.0 {
            return Err(Error::OutsideValidityDomain(
                "aqueous NaCl eNRTL requires liquid water".into(),
            ));
        }
        if (cation - anion).abs() > ION_BALANCE_TOLERANCE * ion_sum {
            return Err(Error::OutsideValidityDomain(
                "aqueous NaCl eNRTL requires electroneutral true species amounts".into(),
            ));
        }
        let molality = (ion_sum / water) / (2.0 * parameters.water_molar_mass_kg_per_mol);
        // A unit-sum vector converted from the exact molality bound can round
        // a few ulps above that bound.
        if molality > parameters.max_salt_molality * (1.0 + 8.0 * f64::EPSILON) {
            return Err(Error::OutsideValidityDomain(format!(
                "aqueous NaCl eNRTL requires 0..={} mol NaCl/kg water",
                parameters.max_salt_molality
            )));
        }

        let s = ion_sum / total;
        let (pdh_shape, pdh_shape_slope) = pdh_shape_and_slope(s, parameters);
        let (a_phi, a_phi_temperature_derivatives) = water_a_phi(temperature.value(), parameters);
        let pdh = a_phi * pdh_shape;
        let pdh_temperature_derivatives = EnrtlTemperatureDerivatives {
            d_g_over_rt_dt: pdh_shape * a_phi_temperature_derivatives[0],
            d2_g_over_rt_dt2: pdh_shape * a_phi_temperature_derivatives[1],
        };
        let (local, local_slope) = local_potential_and_slope(s, parameters);
        let g = pdh + local;
        let dg_ds = a_phi * pdh_shape_slope + local_slope;

        // Derivatives of n*g on the electroneutral manifold. Varying n_water
        // gives ln γ_water; adding a NaCl pair gives twice the mean ln γ_±.
        let ln_gamma_water = g - s * dg_ds;
        let ln_gamma_ion = g + (1.0 - s) * dg_ds;
        let ln_x_water = (-s).ln_1p();
        let ln_water_activity = ln_x_water + ln_gamma_water;
        let x_ion = 0.5 * s;
        let ln_ion_activity = (x_ion > 0.0).then(|| x_ion.ln() + ln_gamma_ion);

        Ok(EnrtlState {
            true_mole_fractions: self.in_species_order([1.0 - s, x_ion, x_ion]),
            salt_molality: molality,
            g_excess_over_rt: g,
            molar_excess_gibbs_energy: R * temperature.value() * g,
            ln_activity_coefficients: self.in_species_order([
                ln_gamma_water,
                ln_gamma_ion,
                ln_gamma_ion,
            ]),
            ln_activities: self.in_species_order([
                Some(ln_water_activity),
                ln_ion_activity,
                ln_ion_activity,
            ]),
            ln_water_activity,
            ln_mean_ionic_activity_coefficient_mole_fraction: ln_gamma_ion,
            ln_mean_ionic_activity_coefficient_molal: ln_gamma_ion + ln_x_water,
            pdh_g_excess_over_rt: pdh,
            pdh_temperature_derivatives,
            full_temperature_derivatives: (s == 0.0).then_some(pdh_temperature_derivatives),
        })
    }

    fn in_species_order<T: Copy>(&self, values: [T; 3]) -> [T; 3] {
        let mut ordered = values;
        for (index, value) in self.indices.into_iter().zip(values) {
            ordered[index] = value;
        }
        ordered
    }
}

/// PDH potential divided by the molal A_phi(T), and its slope in total ion
/// mole fraction s. Ionic strength on the mole-fraction scale is s/2.
fn pdh_shape_and_slope(s: f64, parameters: &EnrtlNaclParameters) -> (f64, f64) {
    let ionic_strength = 0.5 * s;
    let rho = parameters.pdh_closest_approach;
    let u = rho * ionic_strength.sqrt();
    let scale = -4.0 / (rho * parameters.water_molar_mass_kg_per_mol.sqrt());
    (
        scale * ionic_strength * u.ln_1p(),
        0.5 * scale * (u.ln_1p() + 0.5 * u / (1.0 + u)),
    )
}

/// Infinite-dilution-referenced binary local potential and slope in s.
fn local_potential_and_slope(s: f64, parameters: &EnrtlNaclParameters) -> (f64, f64) {
    let tau_sw = parameters.tau_salt_water;
    let tau_ws = parameters.tau_water_salt;
    let g_sw = (-parameters.alpha * tau_sw).exp();
    let g_ws = (-parameters.alpha * tau_ws).exp();

    // Subtract the infinite-dilution reference analytically before evaluating
    // either term, so that both terms retain their O(s²) behavior at dilution.
    let water = quadratic_over_linear(s, -tau_sw * g_sw * g_sw, 1.0, g_sw - 1.0);
    let ions = quadratic_over_linear(s, -tau_ws, 2.0 * g_ws, 1.0 - 2.0 * g_ws);
    (water.0 + ions.0, water.1 + ions.1)
}

fn quadratic_over_linear(s: f64, coefficient: f64, a: f64, b: f64) -> (f64, f64) {
    let denominator = a + b * s;
    let scaled = coefficient * s / denominator;
    (scaled * s, scaled * (1.0 + a / denominator))
}

/// Chen et al. (1982), Eq. 29. Return the molal A_phi and its first two
/// temperature derivatives at the requested T.
fn water_a_phi(temperature_k: f64, parameters: &EnrtlNaclParameters) -> (f64, [f64; 2]) {
    let t = temperature_k;
    let t0 = parameters.water_a_phi_reference_temperature_k;
    let [a, b, c, d, e, f] = parameters.water_a_phi_coefficients;
    let u = ((t - t0) / t0).exp();
    let b_u2 = b * u * u;
    let f_ratio = f * (t0 / t);
    let value = a * u + b_u2 + c * (t / t0).ln() + d * (t - t0) + e * (t * t - t0 * t0) + f_ratio;
    let first = (a * u + 2.0 * b_u2) / t0 + (c - f_ratio) / t + d + 2.0 * e * t;
    let second = (a * u + 4.0 * b_u2) / (t0 * t0) + (2.0 * f_ratio - c) / (t * t) + 2.0 * e;
    (value, [first, second])
}
