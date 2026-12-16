//! Gamma–phi (modified Raoult) phase model: NRTL liquid with pure-liquid
//! vapor-pressure standard states and an explicitly selected vapor model.
//!
//! Equilibrium: y_i φ_i^V p = x_i γ_i p_i^sat (no Poynting factor, no φ^sat).
//! With the ideal-gas vapor model (φ^V = 1, liquid volume neglected in the Gibbs
//! energy), the consistent pure-liquid Gibbs energy is
//! g_i^L(T) = g_i^ig(T, p0) + RT ln(p_i^sat/p0), giving
//! h_i^L = h_i^ig − R T² dln p^sat/dT (Clausius–Clapeyron),
//! s_i^L = s_i^ig° − R ln(p^sat/p0) − R T dln p^sat/dT, and
//! c_p,i^L = c_p,i^ig − R (2T L' + T² L''). Liquid h, s, g are pressure independent.
//! Saturated-liquid density is a separately labelled correlation, combined by ideal
//! (Amagat) mixing, and is not coupled into fugacities or caloric properties.
mod nrtl_pr;
pub use nrtl_pr::{
    NRTL_PR_PRESSURE_RANGE_PA, NRTL_PR_TEMPERATURE_RANGE_K, NrtlPrIsotherm, NrtlPrModel,
};

use crate::nrtl::{ExcessState, NrtlModel, NrtlParameters};
use thermo_data::{
    AqueousHenryDatabase, AqueousHenryRecord, Component, ComponentDatabase, LiquidDatabase,
    PureLiquid, REFERENCE_PRESSURE,
};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError as Error, CaloricReference, ComponentId,
    Composition, CompositionBasis, DataMetadata, InputError, MOLAR_GAS_CONSTANT as R,
    ModelMetadata, Phase, Pressure, Temperature, ValidityStatus,
};

/// Computational envelope of the gamma–phi package (K, Pa). The ideal-gas vapor
/// assumption restricts it to low pressure; it is not an accuracy statement.
///
/// Known limitation near the upper temperature bound: the pure-liquid enthalpy uses
/// Clausius–Clapeyron with an ideal-gas saturated vapour and negligible liquid
/// volume (h^L = h^ig − R T² dln p^sat/dT). Where p^sat is high this drops the real
/// vapour's departure and the Δv correction, and h^L can be off by a few kJ/mol
/// (methanol near 450 K, p^sat ≈ 4 MPa). Liquid caloric results there are a model
/// consequence, not validated data; the envelope is left unchanged so that existing
/// gamma–phi flash results are not altered.
pub const ACTIVITY_TEMPERATURE_RANGE_K: [f64; 2] = [273.16, 450.0];
pub const ACTIVITY_PRESSURE_RANGE_PA: [f64; 2] = [100.0, 500_000.0];

/// Vapor-phase model. Selected explicitly: there is no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaporModel {
    /// φ_i^V = 1; NASA7 ideal-gas caloric properties.
    IdealGas,
}

/// Pure-liquid quantities at T. Units: Pa, 1/K, J/mol, J/(mol K).
#[derive(Debug, Clone, Copy)]
pub struct PureLiquidState {
    pub vapor_pressure: f64,
    pub d_ln_vapor_pressure_dt: f64,
    pub d2_ln_vapor_pressure_dt2: f64,
    /// Clausius–Clapeyron enthalpy of vaporization implied by the model, R T² L'.
    pub enthalpy_of_vaporization: f64,
    pub enthalpy: f64,
    pub entropy: f64,
    pub heat_capacity: f64,
}

/// Homogeneous phase state of the gamma–phi package. Vector order matches the model.
#[derive(Debug, Clone)]
pub struct ActivityPhaseState {
    pub phase: Phase,
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub composition: Vec<f64>,
    /// ln φ_i in the convention f_i = z_i φ_i p.
    pub ln_fugacity_coefficients: Vec<f64>,
    pub enthalpy: f64,
    pub entropy: f64,
    pub gibbs_energy: f64,
    pub cp: f64,
    /// Vapor: volume from the selected vapor model. Liquid: uncoupled Σ x_i/ρ_i^sat(T).
    pub molar_volume: f64,
    pub mass_density: f64,
    /// Liquid only.
    pub excess: Option<ExcessState>,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    /// Liquid: NRTL regression-interval status. Vapor: unassessed.
    pub validity: ValidityStatus,
    /// Liquid: `validity` rests on at least one inferred (not source-reported) NRTL
    /// regression interval, copied from [`ExcessState::inferred_regression_interval`].
    /// Vapor: false. Does not change `validity`.
    pub inferred_regression_interval: bool,
}

#[derive(Debug, Clone)]
pub struct ActivityModel {
    vapor: VaporModel,
    components: Vec<Component>,
    standards: Vec<LiquidStandard>,
    water_index: Option<usize>,
    nrtl: NrtlModel,
    fractions: Vec<f64>,
    data: DataMetadata,
}

#[derive(Debug, Clone)]
enum LiquidStandard {
    Pure(Box<PureLiquid>),
    Henry(AqueousHenryRecord),
}

#[derive(Debug, Clone, Copy)]
pub struct LiquidStandardPressure {
    pub pressure: f64,
    pub ln_pressure: f64,
    pub d_ln_pressure_dt: f64,
    d2_ln_pressure_dt2: f64,
}

/// Bounded molecular dilute-water model, with the ideal-gas vapor convention.
pub const HENRY_TEMPERATURE_RANGE_K: [f64; 2] = [300.0, 320.0];
pub const HENRY_PRESSURE_RANGE_PA: [f64; 2] = [1_000.0, 120_000.0];
const MAX_HENRY_SOLUTE_FRACTION: f64 = 0.01;
// Fixed 298.15 K water molar concentration for the local concentration-to-x
// conversion. Density for the reported liquid volume is evaluated separately.
const HENRY_WATER_MOLAR_CONCENTRATION: f64 = 997.047 / 0.018_015_28;

impl ActivityModel {
    /// Parameter component order must equal the composition order exactly.
    pub fn new(
        database: &ComponentDatabase,
        liquids: &LiquidDatabase,
        composition: &Composition,
        vapor: VaporModel,
        parameters: NrtlParameters,
    ) -> Result<Self, Error> {
        if composition.basis() != CompositionBasis::Mole {
            return Err(Error::UnsupportedCapability(
                "convert mass composition explicitly before activity evaluation".into(),
            ));
        }
        let ids: Vec<&ComponentId> = composition.entries().iter().map(|(id, _)| id).collect();
        if parameters.component_ids().len() != ids.len()
            || parameters
                .component_ids()
                .iter()
                .zip(&ids)
                .any(|(a, b)| a != *b)
        {
            return Err(InputError::ComponentMismatch.into());
        }
        let components = ids
            .iter()
            .map(|id| database.get(id.as_str()).cloned())
            .collect::<Result<Vec<_>, _>>()?;
        let pure = ids
            .iter()
            .map(|id| {
                liquids
                    .pure(id.as_str())
                    .map(|liquid| LiquidStandard::Pure(Box::new(liquid.clone())))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let names: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
        let (d, l) = (
            database.metadata_for(names.iter().copied()),
            liquids.metadata_for(names.iter().copied()),
        );
        Ok(Self {
            vapor,
            components,
            standards: pure,
            water_index: None,
            nrtl: NrtlModel::new(parameters),
            fractions: composition.entries().iter().map(|(_, x)| *x).collect(),
            data: DataMetadata {
                identifier: format!("{}+{}", d.identifier, l.identifier),
                version: format!("{}+{}", d.version, l.version),
                source: format!("{}; {}", d.source, l.source),
            },
        })
    }

    /// NRTL interactions for every pair from the embedded dataset; missing pairs fail.
    pub fn from_databases(
        database: &ComponentDatabase,
        liquids: &LiquidDatabase,
        composition: &Composition,
        vapor: VaporModel,
    ) -> Result<Self, Error> {
        let ids: Vec<ComponentId> = composition
            .entries()
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        let parameters = NrtlParameters::from_database(liquids, &ids)?;
        Self::new(database, liquids, composition, vapor, parameters)
    }

    /// Ideal dilute molecular solutes in pure water, with water on the Raoult
    /// standard and all solutes on their freshwater Henry standards.
    pub fn aqueous_henry(composition: &Composition) -> Result<Self, Error> {
        if composition.basis() != CompositionBasis::Mole {
            return Err(Error::UnsupportedCapability(
                "aqueous Henry requires mole fractions".into(),
            ));
        }
        let db = ComponentDatabase::embedded()?;
        let liquids = LiquidDatabase::embedded()?;
        let henry = AqueousHenryDatabase::embedded()?;
        let ids: Vec<_> = composition
            .entries()
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        let water_index = ids
            .iter()
            .position(|id| id.as_str() == "water")
            .ok_or_else(|| {
                Error::UnsupportedCapability(
                    "aqueous Henry equilibrium requires water in the component roster".into(),
                )
            })?;
        let components = ids
            .iter()
            .map(|id| db.get(id.as_str()).cloned())
            .collect::<Result<Vec<_>, _>>()?;
        let standards = ids.iter().map(|id| {
            if id.as_str() == "water" {
                return Ok(LiquidStandard::Pure(Box::new(liquids.pure("water")?.clone())));
            }
            let record = henry.get(id.as_str())?;
            if !record.phase_equilibrium() {
                return Err(Error::UnsupportedCapability(format!(
                    "{} has reference Henry data only. Aqueous equilibrium requires a matched reactive electrolyte model",
                    id.as_str()
                )));
            }
            Ok(LiquidStandard::Henry(record.clone()))
        }).collect::<Result<Vec<_>, Error>>()?;
        let component_data = db.metadata_for(ids.iter().map(ComponentId::as_str));
        let liquid_data = liquids.metadata_for(["water"]);
        let henry_data = henry.metadata();
        let parameters = NrtlParameters::ideal_dilute(ids)?;
        Ok(Self {
            vapor: VaporModel::IdealGas,
            components,
            standards,
            water_index: Some(water_index),
            nrtl: NrtlModel::new(parameters),
            fractions: composition.entries().iter().map(|(_, x)| *x).collect(),
            data: DataMetadata {
                identifier: format!(
                    "{}+{}+{}",
                    component_data.identifier, liquid_data.identifier, henry_data.identifier
                ),
                version: format!(
                    "{}+{}+{}",
                    component_data.version, liquid_data.version, henry_data.version
                ),
                source: format!(
                    "{}; {}; {}",
                    component_data.source, liquid_data.source, henry_data.source
                ),
            },
        })
    }

    pub fn is_aqueous_henry(&self) -> bool {
        self.water_index.is_some()
    }

    pub fn data_metadata(&self) -> &DataMetadata {
        &self.data
    }

    pub fn validate_liquid_fractions(&self, fractions: &[f64]) -> Result<(), Error> {
        if let Some(water) = self.water_index
            && fractions.get(water).ok_or(InputError::ComponentMismatch)?
                < &(1.0 - MAX_HENRY_SOLUTE_FRACTION)
        {
            return Err(Error::OutsideValidityDomain(
                "molecular Henry liquid requires at least 0.99 mole fraction water".into(),
            ));
        }
        Ok(())
    }

    /// Same model at another mole-fraction vector in model order (finite, ≥ 0, Σ = 1 ± 1e-10).
    pub fn with_fractions(&self, fractions: &[f64]) -> Result<Self, Error> {
        if fractions.len() != self.components.len() {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("mole fraction").into());
        }
        if fractions.iter().any(|x| *x < 0.0) {
            return Err(InputError::Negative("mole fraction").into());
        }
        if (fractions.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        Ok(Self {
            fractions: fractions.to_vec(),
            ..self.clone()
        })
    }

    pub fn fractions(&self) -> &[f64] {
        &self.fractions
    }
    pub fn components(&self) -> &[Component] {
        &self.components
    }
    pub fn component_ids(&self) -> Vec<&str> {
        self.components.iter().map(Component::id).collect()
    }
    pub fn nrtl(&self) -> &NrtlModel {
        &self.nrtl
    }
    pub fn vapor_model(&self) -> VaporModel {
        self.vapor
    }

    pub fn metadata(&self) -> ModelMetadata {
        if self.is_aqueous_henry() {
            return ModelMetadata {
                identifier: "aqueous-henry/IdealGas".into(),
                implementation_version: "aqueous-henry-v1".into(),
                formulation: "Ideal dilute molecular solutes in water: y p = x H, water y p = x psat; no reaction, dissociation, or pressure corrections. Caloric properties use the temperature derivative of the same liquid standards. Liquid volume follows saturated water.".into(),
            };
        }
        let nrtl = self.nrtl.metadata();
        ModelMetadata {
            identifier: format!("gamma-phi/{}/{:?}", nrtl.identifier, self.vapor),
            implementation_version: "a7-v1".into(),
            formulation: format!(
                "modified Raoult y_i p = x_i gamma_i psat_i; vapor {:?} (phi=1); no Poynting, no phi_sat; liquid g_i = g_i^ig(T,p0) + RT ln(psat_i/p0); pure-liquid caloric terms from the saturation-pressure slope with ideal-gas vapor and negligible liquid volume, plus NRTL excess for mixtures; psat: exponential vapor-pressure correlations; liquid volume: saturated-liquid density correlations with ideal mixing, uncoupled; {}",
                self.vapor, nrtl.formulation
            ),
        }
    }

    /// Caloric zero shared by the vapor and liquid phases.
    pub fn caloric_reference() -> CaloricReference {
        crate::ideal_gas_caloric_reference()
    }

    /// Package envelope: 273.16..=450 K and 100..=5e5 Pa; every pure correlation must
    /// also cover T. Returns `OutsideValidityDomain` otherwise.
    pub fn check_domain(&self, temperature: Temperature, pressure: Pressure) -> Result<(), Error> {
        self.check_temperature(temperature)?;
        let [lo, hi] = if self.is_aqueous_henry() {
            HENRY_PRESSURE_RANGE_PA
        } else {
            ACTIVITY_PRESSURE_RANGE_PA
        };
        if !(lo..=hi).contains(&pressure.value()) {
            return Err(Error::OutsideValidityDomain(format!(
                "gamma-phi ideal-gas vapor package: {lo}..={hi} Pa"
            )));
        }
        Ok(())
    }

    pub fn check_temperature(&self, temperature: Temperature) -> Result<(), Error> {
        let t = temperature.value();
        let [lo, hi] = if self.is_aqueous_henry() {
            HENRY_TEMPERATURE_RANGE_K
        } else {
            ACTIVITY_TEMPERATURE_RANGE_K
        };
        if !(lo..=hi).contains(&t) {
            return Err(Error::OutsideValidityDomain(format!(
                "gamma-phi package: {lo}..={hi} K"
            )));
        }
        for standard in &self.standards {
            let LiquidStandard::Pure(l) = standard else {
                continue;
            };
            let [a, b] = l.vapor_pressure_range();
            let [c, d] = l.liquid_density_range();
            if !(a..=b).contains(&t) || !(c..=d).contains(&t) {
                return Err(Error::OutsideValidityDomain(format!(
                    "{} liquid correlations: {}..={} K",
                    l.id(),
                    a.max(c),
                    b.min(d)
                )));
            }
        }
        Ok(())
    }

    /// Pure-liquid standard state of component `i` at T. An index outside the
    /// component list is `InvalidInput(ComponentMismatch)`.
    pub fn pure_liquid(
        &self,
        i: usize,
        temperature: Temperature,
    ) -> Result<PureLiquidState, Error> {
        if i >= self.components.len() {
            return Err(Error::InvalidInput(InputError::ComponentMismatch));
        }
        self.check_temperature(temperature)?;
        self.pure_liquid_in_domain(i, temperature)
    }

    /// Pure-liquid standard states of every component at T, checking the
    /// temperature domain once.
    pub fn pure_liquids(&self, temperature: Temperature) -> Result<Vec<PureLiquidState>, Error> {
        self.check_temperature(temperature)?;
        (0..self.components.len())
            .map(|i| self.pure_liquid_in_domain(i, temperature))
            .collect()
    }

    /// Pure-liquid state for a valid index at a temperature already accepted by
    /// [`Self::check_temperature`].
    fn pure_liquid_in_domain(
        &self,
        i: usize,
        temperature: Temperature,
    ) -> Result<PureLiquidState, Error> {
        let standard = &self.standards[i];
        let LiquidStandard::Pure(_) = standard else {
            return Err(Error::UnsupportedCapability(format!(
                "{} has an infinite-dilution Henry standard",
                self.components[i].id()
            )));
        };
        self.liquid_reference(
            i,
            temperature,
            self.standard_pressure(standard, temperature)?,
        )
    }

    /// Liquid fugacity standard pressures in component order. A value for a
    /// Henry solute is a volatility constant, in Pa per mole fraction.
    pub fn liquid_standard_pressures(
        &self,
        temperature: Temperature,
    ) -> Result<Vec<LiquidStandardPressure>, Error> {
        self.check_temperature(temperature)?;
        self.standards
            .iter()
            .map(|standard| self.standard_pressure(standard, temperature))
            .collect()
    }

    fn standard_pressure(
        &self,
        standard: &LiquidStandard,
        temperature: Temperature,
    ) -> Result<LiquidStandardPressure, Error> {
        match standard {
            LiquidStandard::Pure(liquid) => {
                let vp = liquid.vapor_pressure(temperature)?;
                Ok(LiquidStandardPressure {
                    pressure: vp.pressure,
                    ln_pressure: vp.ln_pressure,
                    d_ln_pressure_dt: vp.d_ln_pressure_dt,
                    d2_ln_pressure_dt2: vp.d2_ln_pressure_dt2,
                })
            }
            LiquidStandard::Henry(record) => {
                let t = temperature.value();
                let pressure = HENRY_WATER_MOLAR_CONCENTRATION / record.solubility(temperature)?;
                let slope = record.slope_kelvin().expect("checked Henry standard");
                Ok(LiquidStandardPressure {
                    pressure,
                    ln_pressure: pressure.ln(),
                    d_ln_pressure_dt: slope / t.powi(2),
                    d2_ln_pressure_dt2: -2.0 * slope / t.powi(3),
                })
            }
        }
    }

    fn liquid_reference(
        &self,
        i: usize,
        temperature: Temperature,
        standard: LiquidStandardPressure,
    ) -> Result<PureLiquidState, Error> {
        let t = temperature.value();
        let ideal = self.components[i].ideal_gas(temperature)?;
        let LiquidStandardPressure {
            pressure,
            ln_pressure,
            d_ln_pressure_dt: first,
            d2_ln_pressure_dt2: second,
        } = standard;
        let dh = R * t * t * first;
        Ok(PureLiquidState {
            vapor_pressure: pressure,
            d_ln_vapor_pressure_dt: first,
            d2_ln_vapor_pressure_dt2: second,
            enthalpy_of_vaporization: dh,
            enthalpy: ideal.enthalpy - dh,
            entropy: ideal.entropy - R * (ln_pressure - REFERENCE_PRESSURE.ln()) - R * t * first,
            heat_capacity: ideal.heat_capacity - R * (2.0 * t * first + t * t * second),
        })
    }

    /// Liquid state at the model's fractions.
    pub fn liquid(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<ActivityPhaseState, Error> {
        self.check_domain(temperature, pressure)?;
        self.liquid_with_references(temperature, pressure, |i| {
            let standard = self.standard_pressure(&self.standards[i], temperature)?;
            let pure = self.liquid_reference(i, temperature, standard)?;
            Ok((pure, pure.vapor_pressure.ln()))
        })
    }

    fn liquid_with_references(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        reference: impl Fn(usize) -> Result<(PureLiquidState, f64), Error>,
    ) -> Result<ActivityPhaseState, Error> {
        let (t, p) = (temperature.value(), pressure.value());
        let x = &self.fractions;
        self.validate_liquid_fractions(x)?;
        let ex = self.nrtl.excess_at(temperature, x)?;
        let (mut h, mut s, mut cp, mut v, mut mass) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let mut ln_phi = Vec::with_capacity(x.len());
        for (i, xi) in x.iter().enumerate() {
            let (pure, ln_standard_fugacity) = reference(i)?;
            ln_phi.push(ex.ln_activity_coefficients[i] + ln_standard_fugacity - p.ln());
            h += xi * pure.enthalpy;
            s += xi * pure.entropy;
            cp += xi * pure.heat_capacity;
            if *xi > 0.0 {
                s -= R * xi * xi.ln();
            }
            let volume_index = self.water_index.unwrap_or(i);
            let LiquidStandard::Pure(liquid) = &self.standards[volume_index] else {
                unreachable!("liquid volume reference is a pure liquid");
            };
            v += xi / liquid.saturated_liquid_molar_density(temperature)?;
            mass += xi * self.components[i].molar_mass().value();
        }
        h += ex.excess_enthalpy;
        s += ex.excess_entropy;
        cp += ex.excess_heat_capacity;
        let (validity, inferred) = (ex.validity, ex.inferred_regression_interval);
        self.finish(
            Phase::Liquid,
            t,
            p,
            ln_phi,
            h,
            s,
            cp,
            v,
            mass,
            Some(ex),
            validity,
            inferred,
        )
    }

    /// Vapor state at the model's fractions.
    pub fn vapor(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<ActivityPhaseState, Error> {
        self.check_domain(temperature, pressure)?;
        let (t, p) = (temperature.value(), pressure.value());
        let VaporModel::IdealGas = self.vapor;
        let (mut h, mut s, mut cp, mut mass) = (0.0, -R * (p / REFERENCE_PRESSURE).ln(), 0.0, 0.0);
        for (c, y) in self.components.iter().zip(&self.fractions) {
            let ideal = c.ideal_gas(temperature)?;
            h += y * ideal.enthalpy;
            s += y * ideal.entropy;
            cp += y * ideal.heat_capacity;
            if *y > 0.0 {
                s -= R * y * y.ln();
            }
            mass += y * c.molar_mass().value();
        }
        let ln_phi = vec![0.0; self.fractions.len()];
        self.finish(
            Phase::Vapor,
            t,
            p,
            ln_phi,
            h,
            s,
            cp,
            R * t / p,
            mass,
            None,
            ValidityStatus::Unassessed,
            false,
        )
    }

    /// Fixed-T,p derivatives in the normalized mole-amount basis.
    pub fn phase_composition_derivatives(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        phase: Phase,
    ) -> Result<crate::PhaseCompositionDerivatives, Error> {
        self.check_domain(temperature, pressure)?;
        let x = &self.fractions;
        let (ln_fugacity, liquid_slopes) = match phase {
            Phase::Liquid => {
                self.validate_liquid_fractions(x)?;
                let (state, jacobian) = self
                    .nrtl
                    .excess_with_composition_derivatives(temperature, x)?;
                (jacobian, Some(state.d_ln_activity_coefficients_dt))
            }
            Phase::Vapor => (vec![vec![0.0; x.len()]; x.len()], None),
            _ => {
                return Err(Error::UnsupportedCapability(
                    "gamma-phi phase composition derivatives".into(),
                ));
            }
        };
        let scale = R * temperature.value().powi(2);
        let partial_h = self
            .components
            .iter()
            .enumerate()
            .map(|(i, component)| {
                let ideal_h = component.ideal_gas(temperature)?.enthalpy;
                Ok(if let Some(slopes) = &liquid_slopes {
                    let standard = self.standard_pressure(&self.standards[i], temperature)?;
                    ideal_h - scale * (standard.d_ln_pressure_dt + slopes[i])
                } else {
                    ideal_h
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let h: f64 = partial_h.iter().zip(x).map(|(h, x)| h * x).sum();
        let enthalpy: Vec<_> = partial_h.iter().map(|hi| hi - h).collect();
        if enthalpy.iter().any(|value| !value.is_finite()) {
            return Err(Error::NumericalFailure(
                "nonfinite gamma-phi enthalpy derivative".into(),
            ));
        }
        Ok(crate::PhaseCompositionDerivatives {
            ln_fugacity,
            enthalpy,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        phase: Phase,
        t: f64,
        p: f64,
        ln_phi: Vec<f64>,
        h: f64,
        s: f64,
        cp: f64,
        v: f64,
        mass: f64,
        excess: Option<ExcessState>,
        validity: ValidityStatus,
        inferred_regression_interval: bool,
    ) -> Result<ActivityPhaseState, Error> {
        if ![h, s, cp, v, mass / v]
            .iter()
            .chain(&ln_phi)
            .all(|x| x.is_finite())
            || v <= 0.0
        {
            return Err(Error::NumericalFailure(
                "nonfinite gamma-phi phase state".into(),
            ));
        }
        if cp <= 0.0 {
            return Err(Error::NumericalFailure(format!(
                "nonpositive {phase:?} heat capacity {cp} J/(mol K)"
            )));
        }
        Ok(ActivityPhaseState {
            phase,
            temperature_k: t,
            pressure_pa: p,
            composition: self.fractions.clone(),
            ln_fugacity_coefficients: ln_phi,
            enthalpy: h,
            entropy: s,
            gibbs_energy: h - t * s,
            cp,
            molar_volume: v,
            mass_density: mass / v,
            excess,
            model: self.metadata(),
            data: self.data.clone(),
            caloric_reference: Self::caloric_reference(),
            validity,
            inferred_regression_interval,
        })
    }
}
