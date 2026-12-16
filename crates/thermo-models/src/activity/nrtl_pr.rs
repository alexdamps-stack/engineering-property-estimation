//! Bounded methanol/water NRTL liquid and PR vapor, on one caloric reference.

use super::{ActivityModel, ActivityPhaseState, PureLiquidState, VaporModel};
use crate::{CubicModel, CubicVariant, NrtlModel, RootSelection};
use thermo_data::{ComponentDatabase, LiquidDatabase};
use thermo_types::{
    CalculationError as Error, ComponentId, Composition, CompositionBasis, DataMetadata,
    InputError, ModelMetadata, NormalizationPolicy, Phase, Pressure, Temperature, ValidityStatus,
};

/// Existing ChemSep pair's inferred temperature interval.
pub const NRTL_PR_TEMPERATURE_RANGE_K: [f64; 2] = [337.69, 373.13];
pub const NRTL_PR_PRESSURE_RANGE_PA: [f64; 2] = [20_000.0, 400_000.0];
const VAPOR_INTERACTION: &str = "Explicit dilute-vapor approximation: PR van der Waals mixing, methanol/water kij = 0 (unfitted)";

/// Native model with fixed component order (methanol, water).
#[derive(Debug, Clone)]
pub struct NrtlPrModel {
    liquid: ActivityModel,
    vapor: CubicModel,
    pure_vapors: [CubicModel; 2],
    metadata: ModelMetadata,
    data: DataMetadata,
}

impl NrtlPrModel {
    /// Use the A7 CoolProp/ChemSep data and the same component data as native PR.
    pub fn from_embedded() -> Result<Self, Error> {
        let components = ComponentDatabase::embedded()?;
        let liquids = LiquidDatabase::embedded()?;
        let composition = Composition::new(
            CompositionBasis::Mole,
            vec![
                (ComponentId::new("methanol")?, 0.5),
                (ComponentId::new("water")?, 0.5),
            ],
            NormalizationPolicy::RequireUnitSum,
        )?;
        let liquid = ActivityModel::from_databases(
            &components,
            &liquids,
            &composition,
            VaporModel::IdealGas,
        )?;
        let vapor = CubicModel::new(
            &components,
            &composition,
            CubicVariant::PengRobinson,
            vec![vec![0.0; 2]; 2],
            VAPOR_INTERACTION,
        )?;
        let pure_vapors = [
            vapor.with_fractions(&[1.0, 0.0])?,
            vapor.with_fractions(&[0.0, 1.0])?,
        ];
        let mut data = liquid.data_metadata().clone();
        data.source.push_str("; ");
        data.source.push_str(VAPOR_INTERACTION);
        Ok(Self {
            liquid,
            vapor,
            pure_vapors,
            metadata: ModelMetadata {
                identifier: "gamma-phi/NRTL/PR-exact-1976".into(),
                implementation_version: "nrtl-pr-v1".into(),
                formulation: "ChemSep NRTL; CoolProp psat times pure PR vapor phi at psat; pressure-independent liquid Gibbs energy (Poynting neglected); PR largest-volume vapor root, conventional quadratic a and linear b mixing; NASA7 caloric zero; Amagat liquid density reported separately.".into(),
            },
            data,
        })
    }

    pub fn nrtl(&self) -> &NrtlModel {
        self.liquid.nrtl()
    }

    pub fn at_temperature(&self, temperature: Temperature) -> Result<NrtlPrIsotherm<'_>, Error> {
        if !(NRTL_PR_TEMPERATURE_RANGE_K[0]..=NRTL_PR_TEMPERATURE_RANGE_K[1])
            .contains(&temperature.value())
        {
            return Err(Error::OutsideValidityDomain(format!(
                "methanol/water NRTL-PR temperature: {:?} K",
                NRTL_PR_TEMPERATURE_RANGE_K
            )));
        }
        let standards = self.liquid.liquid_standard_pressures(temperature)?;
        let reference = |i: usize| {
            let standard = standards[i];
            let t = temperature.value();
            let p = standard.pressure;
            let ps = Pressure::new(p)?;
            let vapor =
                self.pure_vapors[i].evaluate(temperature, ps, RootSelection::LargestVolume)?;
            require_vapor_root(vapor.compressibility)?;
            let v = vapor.molar_volume;
            let dp = p * standard.d_ln_pressure_dt;
            let d2p = p * (standard.d2_ln_pressure_dt2 + standard.d_ln_pressure_dt.powi(2));
            let v_t = -vapor.dp_dt / vapor.dp_dv;
            let v_p = 1.0 / vapor.dp_dv;
            // g_l(T) = g_v(T, ps(T)); dg_v = -s_v dT + v_v dp.
            let dh_vap = t * v * dp;
            let pure = PureLiquidState {
                vapor_pressure: p,
                d_ln_vapor_pressure_dt: standard.d_ln_pressure_dt,
                d2_ln_vapor_pressure_dt2: standard.d2_ln_pressure_dt2,
                enthalpy_of_vaporization: dh_vap,
                enthalpy: vapor.enthalpy - dh_vap,
                entropy: vapor.entropy - v * dp,
                heat_capacity: vapor.cp - t * (2.0 * v_t * dp + v_p * dp * dp + v * d2p),
            };
            Ok::<_, Error>((
                pure,
                standard.ln_pressure + vapor.ln_fugacity_coefficients[i],
            ))
        };
        Ok(NrtlPrIsotherm {
            model: self,
            temperature,
            references: [reference(0)?, reference(1)?],
        })
    }
}

/// Temperature-dependent reference states reused during a saturation or TP solve.
#[derive(Debug, Clone)]
pub struct NrtlPrIsotherm<'a> {
    model: &'a NrtlPrModel,
    temperature: Temperature,
    references: [(PureLiquidState, f64); 2],
}

impl NrtlPrIsotherm<'_> {
    pub fn liquid(&self, pressure: Pressure, methanol: f64) -> Result<ActivityPhaseState, Error> {
        check_pressure(pressure)?;
        let x = binary_fractions(methanol)?;
        let mut state = self
            .model
            .liquid
            .with_fractions(&x)?
            .liquid_with_references(self.temperature, pressure, |i| Ok(self.references[i]))?;
        state.model = self.model.metadata.clone();
        state.data = self.model.data.clone();
        Ok(state)
    }

    /// Evaluate vapor at [methanol, water] mole fractions.
    pub fn vapor(&self, pressure: Pressure, y: [f64; 2]) -> Result<ActivityPhaseState, Error> {
        check_pressure(pressure)?;
        let vapor = self.model.vapor.with_fractions(&y)?.evaluate(
            self.temperature,
            pressure,
            RootSelection::LargestVolume,
        )?;
        require_vapor_root(vapor.compressibility)?;
        Ok(ActivityPhaseState {
            phase: Phase::Vapor,
            temperature_k: self.temperature.value(),
            pressure_pa: pressure.value(),
            composition: y.to_vec(),
            ln_fugacity_coefficients: vapor.ln_fugacity_coefficients,
            enthalpy: vapor.enthalpy,
            entropy: vapor.entropy,
            gibbs_energy: vapor.enthalpy - self.temperature.value() * vapor.entropy,
            cp: vapor.cp,
            molar_volume: vapor.molar_volume,
            mass_density: vapor.mass_density,
            excess: None,
            model: self.model.metadata.clone(),
            data: self.model.data.clone(),
            caloric_reference: vapor.caloric_reference,
            validity: ValidityStatus::Unassessed,
            inferred_regression_interval: false,
        })
    }

    /// Liquid coefficients in the convention f_i = x_i phi_i p.
    pub fn liquid_ln_phi(&self, pressure: Pressure, methanol: f64) -> Result<[f64; 2], Error> {
        check_pressure(pressure)?;
        let ex = self
            .model
            .nrtl()
            .excess_at(self.temperature, &binary_fractions(methanol)?)?;
        Ok(std::array::from_fn(|i| {
            ex.ln_activity_coefficients[i] + self.references[i].1 - pressure.value().ln()
        }))
    }

    pub fn vapor_ln_phi(&self, pressure: Pressure, y: [f64; 2]) -> Result<[f64; 2], Error> {
        check_pressure(pressure)?;
        let vapor = self.model.vapor.with_fractions(&y)?.ln_fugacity(
            self.temperature,
            pressure,
            RootSelection::LargestVolume,
        )?;
        require_vapor_root(vapor.compressibility)?;
        Ok([
            vapor.ln_fugacity_coefficients[0],
            vapor.ln_fugacity_coefficients[1],
        ])
    }
}

fn binary_fractions(methanol: f64) -> Result<[f64; 2], Error> {
    if !methanol.is_finite() {
        return Err(InputError::NonFinite("methanol mole fraction").into());
    }
    if !(0.0..=1.0).contains(&methanol) {
        return Err(Error::OutsideValidityDomain(
            "methanol mole fraction must be in [0, 1]".into(),
        ));
    }
    Ok([methanol, 1.0 - methanol])
}

fn check_pressure(pressure: Pressure) -> Result<(), Error> {
    let [lo, hi] = NRTL_PR_PRESSURE_RANGE_PA;
    if !(lo..=hi).contains(&pressure.value()) {
        return Err(Error::OutsideValidityDomain(format!(
            "methanol/water NRTL-PR pressure: {lo}..={hi} Pa"
        )));
    }
    Ok(())
}

fn require_vapor_root(z: f64) -> Result<(), Error> {
    // Reject a lone dense root if the vapor branch ceases to exist.
    if z < 0.75 {
        return Err(Error::OutsideValidityDomain(format!(
            "methanol/water NRTL-PR requires a dilute vapor root (Z >= 0.75, found {z})"
        )));
    }
    Ok(())
}
