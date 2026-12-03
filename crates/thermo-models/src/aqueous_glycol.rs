//! Bounded, single-liquid aqueous glycol utility properties on a mass basis.

use thermo_data::aqueous_glycol::{GlycolCoefficients, glycol_dataset};
use thermo_types::{
    CalculationError, CaloricReference, DataMetadata, InputError, ModelMetadata, Pressure,
    Temperature, ValidityStatus,
};

/// Glycol in a binary solution with water.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlycolKind {
    EthyleneGlycol,
    PropyleneGlycol,
}

impl GlycolKind {
    /// Inclusive glycol mass divided by total solution mass.
    pub const fn mass_fraction_range(self) -> [f64; 2] {
        match self {
            Self::EthyleneGlycol => [0.15, 0.40],
            Self::PropyleneGlycol => [0.15, 0.55],
        }
    }
}

/// A fixed-composition coolant, independent of the process property package.
#[derive(Debug, Clone, Copy)]
pub struct AqueousGlycol {
    kind: GlycolKind,
    mass_fraction: f64,
    coefficients: &'static GlycolCoefficients,
    freezing_temperature_k: f64,
}

/// Single-liquid coolant state on a total solution mass basis.
#[derive(Debug, Clone)]
pub struct GlycolState {
    pub glycol: GlycolKind,
    pub glycol_mass_fraction: f64,
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub density_kg_per_m3: f64,
    pub enthalpy_j_per_kg: f64,
    pub cp_j_per_kg_k: f64,
    pub dynamic_viscosity_pa_s: f64,
    pub thermal_conductivity_w_per_m_k: f64,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    pub validity: ValidityStatus,
}

impl AqueousGlycol {
    /// Fixed temperature bounds, inclusive, subject to the freezing margin.
    pub const TEMPERATURE_RANGE_K: [f64; 2] = [253.15, 353.15];
    /// Absolute pressure bounds, inclusive.
    pub const PRESSURE_RANGE_PA: [f64; 2] = [95_000.0, 500_000.0];
    /// The state must be strictly warmer than the freezing curve plus this margin.
    pub const FREEZING_MARGIN_K: f64 = 5.0;
    pub const REFERENCE_TEMPERATURE_K: f64 = 298.15;
    pub const REFERENCE_PRESSURE_PA: f64 = 100_000.0;

    pub fn new(kind: GlycolKind, glycol_mass_fraction: f64) -> Result<Self, CalculationError> {
        if !glycol_mass_fraction.is_finite() {
            return Err(InputError::NonFinite("glycol mass fraction").into());
        }
        check_interval(
            "glycol mass fraction (kg/kg solution)",
            glycol_mass_fraction,
            kind.mass_fraction_range(),
        )?;
        let data = glycol_dataset()?;
        let coefficients = match kind {
            GlycolKind::EthyleneGlycol => &data.ethylene_glycol,
            GlycolKind::PropyleneGlycol => &data.propylene_glycol,
        };
        let freezing_temperature_k = polynomial(
            &coefficients.freezing_temperature,
            glycol_mass_fraction - coefficients.mass_fraction_base,
        );
        Ok(Self {
            kind,
            mass_fraction: glycol_mass_fraction,
            coefficients,
            freezing_temperature_k,
        })
    }

    /// Nominal onset of freezing in K at this composition. For state evaluation
    /// add [`Self::FREEZING_MARGIN_K`] and apply the fixed temperature bounds.
    pub fn freezing_temperature_k(&self) -> f64 {
        self.freezing_temperature_k
    }

    /// Calculate a liquid state at absolute temperature and pressure.
    pub fn state_tp(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<GlycolState, CalculationError> {
        let t = temperature.value();
        let p = pressure.value();
        check_interval("temperature (K)", t, Self::TEMPERATURE_RANGE_K)?;
        check_interval("absolute pressure (Pa)", p, Self::PRESSURE_RANGE_PA)?;
        let liquid_limit = self.freezing_temperature_k + Self::FREEZING_MARGIN_K;
        if t <= liquid_limit {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "temperature {t} K for {:?} at glycol mass fraction {} must be > {liquid_limit} K \
                 (freezing limit {} K plus {} K margin) and <= {} K",
                self.kind,
                self.mass_fraction,
                self.freezing_temperature_k,
                Self::FREEZING_MARGIN_K,
                Self::TEMPERATURE_RANGE_K[1],
            )));
        }

        let data = self.coefficients;
        let delta_x = self.mass_fraction - data.mass_fraction_base;
        let delta_t = t - data.temperature_base_k;
        let delta_t_ref = Self::REFERENCE_TEMPERATURE_K - data.temperature_base_k;
        let delta_p = p - Self::REFERENCE_PRESSURE_PA;
        let density = data.density.map(|row| polynomial(&row, delta_x));
        let rho = polynomial(&density, delta_t);
        let [_, b, c, d] = density;
        let rho_t = b + delta_t * (2.0 * c + 3.0 * d * delta_t);
        let rho_tt = 2.0 * c + 6.0 * d * delta_t;
        let volume = 1.0 / rho;
        let volume_t = -rho_t * volume * volume;
        let volume_tt = (2.0 * rho_t * rho_t * volume - rho_tt) * volume * volume;
        let cp = data.specific_heat.map(|row| polynomial(&row, delta_x));
        let [a, b, c, d] = cp;
        let integral = [0.0, a, b / 2.0, c / 3.0, d / 4.0];
        let sensible_h = polynomial(&integral, delta_t) - polynomial(&integral, delta_t_ref);

        Ok(GlycolState {
            glycol: self.kind,
            glycol_mass_fraction: self.mass_fraction,
            temperature,
            pressure,
            density_kg_per_m3: rho,
            // Integrate dh/dp = v - T dv/dT using pressure-independent v(T).
            enthalpy_j_per_kg: sensible_h + delta_p * (volume - t * volume_t),
            // Differentiate the same mass enthalpy at fixed pressure and composition.
            cp_j_per_kg_k: polynomial(&cp, delta_t) - delta_p * t * volume_tt,
            dynamic_viscosity_pa_s: surface(&data.log_dynamic_viscosity, delta_x, delta_t).exp(),
            thermal_conductivity_w_per_m_k: surface(&data.thermal_conductivity, delta_x, delta_t),
            model: ModelMetadata {
                identifier: "aqueous-glycol-utility".into(),
                implementation_version: "1".into(),
                formulation: "Melinder/CoolProp polynomial liquid with incompressible caloric pressure correction".into(),
            },
            data: data.metadata(),
            caloric_reference: CaloricReference {
                identifier: "aqueous-glycol-h-zero-298.15K-100kPa-v1".into(),
                definition: "h = 0 J/kg solution at 298.15 K and 100000 Pa separately for each glycol and mass fraction".into(),
            },
            validity: ValidityStatus::WithinDeclaredDomain,
        })
    }
}

fn check_interval(field: &str, value: f64, [lo, hi]: [f64; 2]) -> Result<(), CalculationError> {
    if (lo..=hi).contains(&value) {
        Ok(())
    } else {
        Err(CalculationError::OutsideValidityDomain(format!(
            "{field} {value} is outside the inclusive range [{lo}, {hi}]"
        )))
    }
}

fn polynomial(coefficients: &[f64], x: f64) -> f64 {
    coefficients.iter().rev().fold(0.0, |sum, &c| c + sum * x)
}

fn surface(coefficients: &[[f64; 6]; 4], delta_x: f64, delta_t: f64) -> f64 {
    polynomial(&coefficients.map(|row| polynomial(&row, delta_x)), delta_t)
}
