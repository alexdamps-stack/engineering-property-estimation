use std::{fmt::Debug, sync::Arc};

use thermo_data::{AqueousHenryDatabase, Component};
use thermo_models::{
    ACTIVITY_TEMPERATURE_RANGE_K, ActivityModel, CubicModel, CubicVariant, GergModel,
    HENRY_TEMPERATURE_RANGE_K, PhaseCompositionDerivatives, RootSelection,
};
use thermo_solvers::{
    ActivityFlashPhase, ActivityOptions, ActivitySaturation, GergPhFlashOptions,
    QUALIFIED_DRY_COMPONENTS, SaturationOptions, activity_bubble_pressure,
    activity_bubble_temperature, activity_dew_pressure, activity_dew_temperature,
    activity_ph_flash_from, activity_ps_flash_from, activity_tp_flash, gerg_homogeneous,
    gerg_ln_fugacity, gerg_ph_flash_from, gerg_ps_flash_from, gerg_saturation_pressure,
    gerg_saturation_temperature, gerg_tp_flash, liquid_stability,
};
use thermo_types::{
    CalculationError, CaloricReference, Diagnostic, DiagnosticSeverity, MOLAR_GAS_CONSTANT, Phase,
    Pressure, Temperature,
};

use crate::{
    Convergence, CubicPackage, CubicSaturationKind, EngineeringLiquidDensity,
    EquilibriumCo2PartialPressure, EquilibriumPhase, EquilibriumState, PhaseEnvelope,
    PhaseProperties, SaturationKind, SaturationState,
};

mod multiphase;
pub use multiphase::{MultiphaseEquilibrium, PhaseRole};

// Preserve invalid configured options for the solver's validation.
pub(super) fn relaxed_tolerance(configured: f64, requested: f64, limit: f64) -> f64 {
    if configured > 0.0 && configured <= limit && requested.is_finite() {
        configured.max(requested.min(limit))
    } else {
        configured
    }
}

/// Residual floors for an exploratory PH or PS calculation. A package
/// preserves any configured tolerance looser than the corresponding floor.
#[derive(Debug, Clone, Copy)]
pub struct CaloricFlashTolerance {
    /// Floor for the active-component log-fugacity residual tolerance.
    pub fugacity: f64,
    /// Floor for the scaled enthalpy (PH) or entropy (PS) residual tolerance.
    pub caloric: f64,
}

impl CaloricFlashTolerance {
    pub(crate) const CONFIGURED: Self = Self {
        fugacity: 0.0,
        caloric: 0.0,
    };
}

/// Equilibrium operations required by a sequential flowsheet.
pub trait FlowsheetPackage: Debug + Send + Sync {
    /// Independent, pressure-invariant dry-solid caloric method. The constituent
    /// is identified separately from the free fluid component roster.
    fn solid_properties(
        &self,
        id: &str,
        input: Option<&thermo_data::SolidPropertyInput>,
        temperature_k: f64,
    ) -> Result<thermo_models::SolidProperties, CalculationError> {
        thermo_models::solid_properties(id, input, temperature_k)
    }

    fn identity(&self) -> &Arc<()>;
    fn component_ids(&self) -> Vec<&str>;

    /// Molar masses in kg/mol, in package order, on the same apparent species
    /// basis as stream mole fractions. This does not require formation data.
    fn component_molar_masses_kg_mol(&self) -> Result<Vec<f64>, CalculationError> {
        self.formation_components()
            .map(|components| components.iter().map(|c| c.molar_mass().value()).collect())
            .map_err(|error| match error {
                CalculationError::UnsupportedCapability(_) => unsupported("component molar masses"),
                other => other,
            })
    }

    fn temperature_interval(&self) -> [f64; 2];
    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError>;
    fn tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EquilibriumState, CalculationError>;
    fn ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<EquilibriumState, CalculationError>;

    /// PH with a starting temperature in K. Packages may ignore the hint.
    fn ph_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        _temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph(fractions, pressure_pa, enthalpy)
    }

    /// Whether TP, PH or PS can use an exploratory recycle tolerance.
    fn supports_relaxed_flash(&self) -> bool {
        false
    }

    /// TP at exploratory recycle accuracy. Packages may retain their configured
    /// accuracy. Final results require the configured accuracy.
    fn tp_with_tolerance(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        _tolerance_floor: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.tp(fractions, temperature_k, pressure_pa)
    }

    /// PH at exploratory recycle accuracy. Packages may retain their configured
    /// accuracy. Final results require the configured accuracy.
    fn ph_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: Option<f64>,
        _tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        match temperature_hint_k {
            Some(hint) => self.ph_from(fractions, pressure_pa, enthalpy, hint),
            None => self.ph(fractions, pressure_pa, enthalpy),
        }
    }

    /// PS at exploratory recycle accuracy. Packages may retain their configured
    /// accuracy. Final results require the configured accuracy.
    fn ps_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: Option<f64>,
        _tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        match temperature_hint_k {
            Some(hint) => self.ps_from(fractions, pressure_pa, entropy, hint),
            None => self.ps(fractions, pressure_pa, entropy),
        }
    }

    /// Mass fraction of dissolved KCl at solid/liquid saturation in binary KCl brine.
    fn kcl_saturation_mass_fraction(
        &self,
        _temperature_k: f64,
        _pressure_pa: f64,
    ) -> Result<f64, CalculationError> {
        Err(unsupported("binary KCl/water solid–liquid solubility"))
    }

    /// Whether this package can be used to start a flowsheet solve. Pressure
    /// screening models without TP/PH return `UnsupportedCapability`.
    fn require_flowsheet_equilibrium(&self) -> Result<(), CalculationError> {
        Ok(())
    }

    /// Whether the package provides the standalone CO₂ partial-pressure operation.
    fn supports_equilibrium_co2_partial_pressure(&self) -> bool {
        false
    }

    /// Equilibrium CO₂ partial pressure from apparent liquid mole fractions in
    /// package order at T (K). No total pressure or phase state is calculated.
    fn equilibrium_co2_partial_pressure(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
    ) -> Result<EquilibriumCo2PartialPressure, CalculationError> {
        Err(unsupported("equilibrium CO₂ partial-pressure screening"))
    }

    /// Opt-in to the PR/PR-BM stream cutter. The component IDs must refer to
    /// the canonical embedded records, and TP/PH must use this caloric basis.
    fn stream_cutter_basis(&self) -> Option<(CubicVariant, CaloricReference)> {
        None
    }

    /// Access for legacy unit models that depend on cubic-specific operations.
    /// No unit uses it; new code must call package operations instead.
    fn cubic(&self) -> Result<&CubicPackage, CalculationError>;

    /// Whether this package provides an engineering liquid-density method.
    /// The method may still reject a particular component or state.
    fn supports_engineering_liquid_density(&self) -> bool {
        false
    }

    /// Engineering liquid density of one liquid phase at T, p and phase mole
    /// fractions (#228). It is reported beside the phase's EOS density and
    /// never enters equilibrium or caloric results. Packages without one
    /// return `UnsupportedCapability`; nothing is substituted.
    fn engineering_liquid_density(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _pressure_pa: f64,
    ) -> Result<EngineeringLiquidDensity, CalculationError> {
        Err(unsupported("an engineering liquid density"))
    }

    /// Viscosity, thermal conductivity and surface tension of one phase of a
    /// state returned by this package (#225). The provided method applies the
    /// package-independent transport methods to the phase's own state
    /// (molar volume from this package's model); a package without a usable
    /// phase volume must override it and return `UnsupportedCapability`.
    fn transport(
        &self,
        phase: &EquilibriumPhase,
    ) -> Result<crate::TransportProperties, CalculationError> {
        crate::phase_transport(&self.component_ids(), phase)
    }

    // --- Operations beyond TP/PH (#226). Each package overrides the ones it
    // supports; the defaults fail explicitly and never substitute a model.

    /// PS equilibrium at p and molar entropy on the package caloric reference,
    /// with the structure of PH (including the pure saturation lever rule).
    fn ps(
        &self,
        _fractions: &[f64],
        _pressure_pa: f64,
        _entropy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PsRequest.record();
        Err(unsupported("PS flash"))
    }

    /// PS with a starting temperature in K. The existing PS capability applies.
    fn ps_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        _temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps(fractions, pressure_pa, entropy)
    }

    /// Properties of one homogeneous phase of composition `fractions` at T, p
    /// on the selected root. No phase-stability claim.
    fn homogeneous(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _pressure_pa: f64,
        _root: RootSelection,
    ) -> Result<PhaseProperties, CalculationError> {
        Err(unsupported("homogeneous phase evaluation"))
    }

    /// ln φ per component (package order) of one homogeneous phase on the
    /// selected root, from the package's own phase model.
    fn ln_fugacity_coefficients(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _pressure_pa: f64,
        _root: RootSelection,
    ) -> Result<Vec<f64>, CalculationError> {
        Err(unsupported("fugacity coefficients"))
    }

    /// Fixed-T,p Jacobians of homogeneous ln φ and molar enthalpy.
    /// Column j differentiates along e_j - x on the package mole basis.
    fn phase_composition_derivatives(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _pressure_pa: f64,
        _root: RootSelection,
    ) -> Result<PhaseCompositionDerivatives, CalculationError> {
        Err(unsupported("phase composition derivatives"))
    }

    /// Equilibrium ratios K_i = φ_i(x, liquid root) / φ_i(y, vapor root) at T
    /// and p, from [`Self::ln_fugacity_coefficients`]. A successive-substitution
    /// building block; it does not check phase existence or stability.
    fn k_values(
        &self,
        x: &[f64],
        y: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<Vec<f64>, CalculationError> {
        let liquid = self.ln_fugacity_coefficients(
            x,
            temperature_k,
            pressure_pa,
            RootSelection::SmallestVolume,
        )?;
        let vapor = self.ln_fugacity_coefficients(
            y,
            temperature_k,
            pressure_pa,
            RootSelection::LargestVolume,
        )?;
        let k: Vec<f64> = liquid
            .iter()
            .zip(&vapor)
            .map(|(l, v)| (l - v).exp())
            .collect();
        if k.iter().all(|v| v.is_finite() && *v > 0.0) {
            Ok(k)
        } else {
            Err(CalculationError::NumericalFailure(
                "nonfinite equilibrium ratio".into(),
            ))
        }
    }

    /// Temperature interval, K, searched by the package's bubble/dew solver.
    fn saturation_temperature_interval(&self) -> Result<[f64; 2], CalculationError> {
        Err(unsupported("bubble/dew calculation"))
    }

    /// Bubble or dew pressure at T. `fractions` are the material phase: the
    /// liquid for a bubble point, the vapor for a dew point.
    fn saturation_pressure(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        Err(unsupported("bubble/dew pressure"))
    }

    /// Bubble or dew temperature at p, inside
    /// [`Self::saturation_temperature_interval`].
    fn saturation_temperature(
        &self,
        _fractions: &[f64],
        _pressure_pa: f64,
        _kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        Err(unsupported("bubble/dew temperature"))
    }

    /// Active components eligible for A13 branch tracing.
    fn a13_trace_components(&self) -> Result<&'static [&'static str], CalculationError> {
        Err(unsupported(
            "A13 branch tracing (available for PR and PR-BM)",
        ))
    }

    /// Validate the active composition for the dry PR/PR-BM A13 branch trace.
    fn validate_a13_trace(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        let supported = self.a13_trace_components()?;
        self.validate_composition(fractions)?;
        if let Some((id, _)) = self
            .component_ids()
            .into_iter()
            .zip(fractions)
            .find(|(id, fraction)| **fraction > 0.0 && !supported.contains(id))
        {
            return Err(CalculationError::UnsupportedCapability(format!(
                "A13 branch plots require dry methane, ethane, propane, nitrogen or carbon dioxide. Active component {id} is outside this scope."
            )));
        }
        Ok(())
    }

    /// Sample one qualified A13 boundary up to its first unverifiable point.
    fn a13_trace(
        &self,
        _fractions: &[f64],
        _kind: CubicSaturationKind,
        _step_k: f64,
        _maximum_points: usize,
        _bounds: SaturationOptions,
    ) -> Result<PhaseEnvelope, CalculationError> {
        Err(unsupported(
            "A13 branch tracing (available for PR and PR-BM)",
        ))
    }

    /// Components with element and formation data, in package order, when the
    /// package enthalpy is on the formation-compatible ideal-gas reference
    /// (pure ideal gas h = s = 0 at 298.15 K and 1 bar). Reactors add standard
    /// formation enthalpies to stream enthalpies on this basis.
    fn formation_components(&self) -> Result<&[Component], CalculationError> {
        Err(unsupported("reaction formation basis"))
    }

    /// Whether this package implements the multiphase TP and PH flash
    /// operations. A particular state can still be outside their domain.
    fn supports_multiphase_flash(&self) -> bool {
        false
    }

    /// Three-phase (VLLE/LLE) TP flash with multiphase stability (#224). Packages
    /// without the capability return `UnsupportedCapability`.
    fn vlle_tp(
        &self,
        _fractions: &[f64],
        _temperature_k: f64,
        _pressure_pa: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        Err(multiphase::unsupported("TP"))
    }

    /// Three-phase (VLLE/LLE) PH flash (#224). Packages without the capability
    /// return `UnsupportedCapability`.
    fn vlle_ph(
        &self,
        _fractions: &[f64],
        _pressure_pa: f64,
        _enthalpy: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        Err(multiphase::unsupported("PH"))
    }
}

fn unsupported(operation: &str) -> CalculationError {
    CalculationError::UnsupportedCapability(format!(
        "the selected property package does not support {operation}"
    ))
}

/// The bounded NRTL liquid and ideal-gas vapor package.
#[derive(Debug, Clone)]
pub struct NrtlPackage {
    model: ActivityModel,
    options: ActivityOptions,
    identity: Arc<()>,
}

impl NrtlPackage {
    pub const TEMPERATURE_RANGE_K: [f64; 2] = ACTIVITY_TEMPERATURE_RANGE_K;
    pub const COMPONENTS: [&str; 2] = ["methanol", "water"];

    pub fn aqueous_henry_components() -> Result<Vec<String>, CalculationError> {
        let database = AqueousHenryDatabase::embedded()?;
        Ok(std::iter::once("water")
            .chain(database.phase_equilibrium_ids())
            .map(String::from)
            .collect())
    }

    pub fn new(model: ActivityModel, interval: [f64; 2]) -> Result<Self, CalculationError> {
        let [lo, hi] = interval;
        let [min, max] = if model.is_aqueous_henry() {
            HENRY_TEMPERATURE_RANGE_K
        } else {
            Self::TEMPERATURE_RANGE_K
        };
        let range = min..=max;
        if !range.contains(&lo) || !range.contains(&hi) || lo >= hi {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "activity package requires ordered temperature bounds within {min}..={max} K"
            )));
        }
        let options = ActivityOptions {
            minimum_temperature_k: lo,
            maximum_temperature_k: hi,
            ..Default::default()
        };
        Ok(Self {
            model,
            options,
            identity: Arc::new(()),
        })
    }

    pub(crate) fn phase(
        &self,
        p: ActivityFlashPhase,
    ) -> Result<EquilibriumPhase, CalculationError> {
        let s = p.state;
        let (cv, speed_of_sound) = if p.phase == Phase::Vapor {
            // Ideal-gas acoustic derivative at fixed composition.
            let cv = s.cp - MOLAR_GAS_CONSTANT;
            let sound = (s.cp / cv * s.pressure_pa / s.mass_density).sqrt();
            if !cv.is_finite() || cv <= 0.0 || !sound.is_finite() || sound <= 0.0 {
                return Err(CalculationError::NumericalFailure(
                    "invalid ideal-gas heat capacity or speed of sound".into(),
                ));
            }
            (Some(cv), Some(sound))
        } else {
            (None, None)
        };
        let residual_enthalpy = if p.phase == Phase::Vapor {
            0.0
        } else {
            let ideal = self.model.with_fractions(&p.composition)?.vapor(
                Temperature::new(s.temperature_k)?,
                Pressure::new(s.pressure_pa)?,
            )?;
            s.enthalpy - ideal.enthalpy
        };
        Ok(EquilibriumPhase {
            phase: p.phase,
            phase_fraction: p.phase_fraction,
            composition: p.composition,
            state: PhaseProperties {
                temperature_k: s.temperature_k,
                pressure_pa: s.pressure_pa,
                compressibility: s.pressure_pa * s.molar_volume
                    / (MOLAR_GAS_CONSTANT * s.temperature_k),
                molar_volume: s.molar_volume,
                mass_density: s.mass_density,
                ln_fugacity_coefficients: s.ln_fugacity_coefficients,
                residual_enthalpy,
                enthalpy: s.enthalpy,
                entropy: s.entropy,
                cp: s.cp,
                cv,
                speed_of_sound,
                dynamic_viscosity: None,
                thermal_conductivity: None,
                transport: None,
                model: s.model,
                data: s.data,
                caloric_reference: s.caloric_reference,
                validity: s.validity,
                inferred_regression_interval: s.inferred_regression_interval,
            },
        })
    }
}

impl FlowsheetPackage for NrtlPackage {
    fn supports_relaxed_flash(&self) -> bool {
        true
    }

    fn supports_multiphase_flash(&self) -> bool {
        !self.model.is_aqueous_henry()
    }

    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.model.component_ids()
    }

    fn temperature_interval(&self) -> [f64; 2] {
        [
            self.options.minimum_temperature_k,
            self.options.maximum_temperature_k,
        ]
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.model.with_fractions(fractions).map(|_| ())
    }

    fn tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.tp_with_tolerance(fractions, temperature_k, pressure_pa, 0.0)
    }

    fn tp_with_tolerance(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        tolerance_floor: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        let mut options = self.options;
        options.tolerance = relaxed_tolerance(options.tolerance, tolerance_floor, 1e-6);
        let [lo, hi] = self.temperature_interval();
        if !(lo..=hi).contains(&temperature_k) {
            return Err(CalculationError::OutsideValidityDomain(
                "temperature outside activity package search interval".into(),
            ));
        }
        let r = activity_tp_flash(
            &self.model.with_fractions(fractions)?,
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
            options,
        )?;
        Ok(EquilibriumState {
            temperature_k: r.temperature_k,
            pressure_pa: r.pressure_pa,
            mole_fractions: fractions.to_vec(),
            phases: r
                .phases
                .into_iter()
                .map(|p| self.phase(p))
                .collect::<Result<_, _>>()?,
            iterations: r.iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: r.max_ln_fugacity_residual,
                max_component_balance_residual: Some(r.max_component_balance_residual),
                scaled_energy_residual: None,
                scaled_entropy_residual: None,
            },
            diagnostics: r.diagnostics,
        })
    }

    fn ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph_from(fractions, pressure_pa, enthalpy, f64::NAN)
    }

    fn ph_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph_with_tolerance(
            fractions,
            pressure_pa,
            enthalpy,
            Some(temperature_hint_k),
            CaloricFlashTolerance::CONFIGURED,
        )
    }

    fn ph_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        let mut options = self.options;
        options.tolerance = relaxed_tolerance(options.tolerance, tolerance.fugacity, 1e-6);
        options.energy_tolerance =
            relaxed_tolerance(options.energy_tolerance, tolerance.caloric, 1e-6);
        let r = activity_ph_flash_from(
            &self.model.with_fractions(fractions)?,
            Pressure::new(pressure_pa)?,
            enthalpy,
            options,
            temperature_hint_k.unwrap_or(f64::NAN),
        )?;
        Ok(EquilibriumState {
            temperature_k: r.temperature_k,
            pressure_pa: r.pressure_pa,
            mole_fractions: fractions.to_vec(),
            phases: r
                .phases
                .into_iter()
                .map(|p| self.phase(p))
                .collect::<Result<_, _>>()?,
            iterations: r.iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: r
                    .tp
                    .as_ref()
                    .map_or(0.0, |tp| tp.max_ln_fugacity_residual),
                max_component_balance_residual: r
                    .tp
                    .as_ref()
                    .map(|tp| tp.max_component_balance_residual),
                scaled_energy_residual: Some(r.scaled_energy_residual),
                scaled_entropy_residual: None,
            },
            diagnostics: r.diagnostics,
        })
    }

    fn vlle_tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        if self.model.is_aqueous_henry() {
            return Err(unsupported("VLLE TP flash for aqueous Henry"));
        }
        multiphase::nrtl_tp(self, fractions, temperature_k, pressure_pa)
    }

    fn vlle_ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        if self.model.is_aqueous_henry() {
            return Err(unsupported("VLLE PH flash for aqueous Henry"));
        }
        multiphase::nrtl_ph(self, fractions, pressure_pa, enthalpy)
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            "this unit's thermodynamic calculation requires a cubic package".into(),
        ))
    }

    fn ps(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps_from(fractions, pressure_pa, entropy, f64::NAN)
    }

    fn ps_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps_with_tolerance(
            fractions,
            pressure_pa,
            entropy,
            Some(temperature_hint_k),
            CaloricFlashTolerance::CONFIGURED,
        )
    }

    fn ps_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PsRequest.record();
        let mut options = self.options;
        options.tolerance = relaxed_tolerance(options.tolerance, tolerance.fugacity, 1e-6);
        options.energy_tolerance =
            relaxed_tolerance(options.energy_tolerance, tolerance.caloric, 1e-6);
        let r = activity_ps_flash_from(
            &self.model.with_fractions(fractions)?,
            Pressure::new(pressure_pa)?,
            entropy,
            options,
            temperature_hint_k.unwrap_or(f64::NAN),
        )?;
        Ok(EquilibriumState {
            temperature_k: r.temperature_k,
            pressure_pa: r.pressure_pa,
            mole_fractions: fractions.to_vec(),
            phases: r
                .phases
                .into_iter()
                .map(|p| self.phase(p))
                .collect::<Result<_, _>>()?,
            iterations: r.iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: r
                    .tp
                    .as_ref()
                    .map_or(0.0, |tp| tp.max_ln_fugacity_residual),
                max_component_balance_residual: r
                    .tp
                    .as_ref()
                    .map(|tp| tp.max_component_balance_residual),
                scaled_energy_residual: None,
                scaled_entropy_residual: Some(r.scaled_entropy_residual),
            },
            diagnostics: r.diagnostics,
        })
    }

    fn homogeneous(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, CalculationError> {
        let phase = self.homogeneous_phase(fractions, temperature_k, pressure_pa, root)?;
        Ok(self.phase(phase)?.state)
    }

    fn ln_fugacity_coefficients(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, CalculationError> {
        Ok(self
            .homogeneous_phase(fractions, temperature_k, pressure_pa, root)?
            .state
            .ln_fugacity_coefficients)
    }

    fn phase_composition_derivatives(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseCompositionDerivatives, CalculationError> {
        let model = self.model.with_fractions(fractions)?;
        let (t, p) = (
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
        );
        let phase = match root {
            RootSelection::SmallestVolume => Phase::Liquid,
            RootSelection::LargestVolume => Phase::Vapor,
            RootSelection::MinimumGibbs => {
                self.homogeneous_phase(fractions, temperature_k, pressure_pa, root)?
                    .phase
            }
        };
        model.phase_composition_derivatives(t, p, phase)
    }

    fn saturation_temperature_interval(&self) -> Result<[f64; 2], CalculationError> {
        Ok(self.temperature_interval())
    }

    fn saturation_pressure(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let [lo, hi] = self.temperature_interval();
        if !(lo..=hi).contains(&temperature_k) {
            return Err(CalculationError::OutsideValidityDomain(
                "temperature outside activity package search interval".into(),
            ));
        }
        let model = self.model.with_fractions(fractions)?;
        let t = Temperature::new(temperature_k)?;
        let point = match kind {
            SaturationKind::Bubble => activity_bubble_pressure(&model, t)?,
            SaturationKind::Dew => activity_dew_pressure(&model, t, self.options)?,
        };
        self.saturation_state(point, kind)
    }

    fn saturation_temperature(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let model = self.model.with_fractions(fractions)?;
        let p = Pressure::new(pressure_pa)?;
        let point = match kind {
            SaturationKind::Bubble => activity_bubble_temperature(&model, p, self.options)?,
            SaturationKind::Dew => activity_dew_temperature(&model, p, self.options)?,
        };
        self.saturation_state(point, kind)
    }

    fn formation_components(&self) -> Result<&[Component], CalculationError> {
        if self.model.is_aqueous_henry() {
            return Err(unsupported(
                "reactors with molecular aqueous Henry equilibrium",
            ));
        }
        // NRTL-IG shares the NASA7 ideal-gas caloric zero of the cubic packages.
        Ok(self.model.components())
    }
}

impl NrtlPackage {
    /// The gamma–phi phase on the selected root: the NRTL liquid for the smallest
    /// volume, the ideal-gas vapor for the largest, and the one of lower molar
    /// Gibbs energy for minimum Gibbs. No liquid–liquid stability claim.
    fn homogeneous_phase(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<ActivityFlashPhase, CalculationError> {
        let model = self.model.with_fractions(fractions)?;
        let (t, p) = (
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
        );
        let state = match root {
            RootSelection::SmallestVolume => model.liquid(t, p)?,
            RootSelection::LargestVolume => model.vapor(t, p)?,
            RootSelection::MinimumGibbs => {
                let (liquid, vapor) = (model.liquid(t, p)?, model.vapor(t, p)?);
                if liquid.gibbs_energy <= vapor.gibbs_energy {
                    liquid
                } else {
                    vapor
                }
            }
        };
        Ok(ActivityFlashPhase {
            phase: state.phase,
            phase_fraction: 1.0,
            composition: fractions.to_vec(),
            state,
        })
    }

    /// Phase states of a gamma–phi bubble/dew point. The liquid must pass the
    /// NRTL tangent-plane trials: a liquid–liquid split is unsupported (#224).
    fn saturation_state(
        &self,
        point: ActivitySaturation,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let (t, p) = (point.temperature_k, point.pressure_pa);
        let stability = liquid_stability(
            &self.model,
            Temperature::new(t)?,
            &point.liquid,
            self.options,
        )?;
        if !stability.stable_in_trials {
            return Err(CalculationError::UnsupportedCapability(
                "NRTL saturation liquid fails tangent-plane trials: liquid-liquid split (VLLE/LLE) is not supported".into(),
            ));
        }
        let liquid = self.homogeneous_phase(&point.liquid, t, p, RootSelection::SmallestVolume)?;
        let vapor = self.homogeneous_phase(&point.vapor, t, p, RootSelection::LargestVolume)?;
        Ok(SaturationState {
            kind,
            temperature_k: t,
            pressure_pa: p,
            liquid: self.phase(liquid)?.state,
            vapor: self.phase(vapor)?.state,
            liquid_composition: point.liquid,
            vapor_composition: point.vapor,
            max_ln_fugacity_residual: point.max_ln_fugacity_residual,
            iterations: point.iterations,
            second_liquid: None,
            diagnostics: vec![Diagnostic {
                code: "A7-GAMMA-PHI-SATURATION".into(),
                severity: DiagnosticSeverity::Information,
                message: if self.model.is_aqueous_henry() {
                    "Molecular Henry bubble/dew point in dilute water. Chemical reaction and dissociation are excluded."
                } else {
                    "Modified Raoult bubble/dew point: NRTL liquid, ideal-gas vapor, no Poynting factor; liquid stable in finite NRTL tangent-plane trials."
                }.into(),
            }],
        })
    }
}

impl FlowsheetPackage for CubicPackage {
    fn supports_relaxed_flash(&self) -> bool {
        true
    }

    fn supports_engineering_liquid_density(&self) -> bool {
        self.liquid_density.is_some()
    }

    fn supports_multiphase_flash(&self) -> bool {
        true
    }

    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.model().component_ids()
    }

    fn stream_cutter_basis(&self) -> Option<(CubicVariant, CaloricReference)> {
        let variant = self.model().variant();
        (matches!(
            variant,
            CubicVariant::PengRobinson | CubicVariant::PengRobinsonBostonMathias
        ) && !self.model().components().iter().any(Component::is_pseudo))
        .then(|| (variant, CubicModel::caloric_reference()))
    }

    fn temperature_interval(&self) -> [f64; 2] {
        self.temperature_interval()
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.validate_composition(fractions)
    }

    fn a13_trace_components(&self) -> Result<&'static [&'static str], CalculationError> {
        if matches!(
            self.model().variant(),
            CubicVariant::PengRobinson | CubicVariant::PengRobinsonBostonMathias
        ) {
            Ok(&QUALIFIED_DRY_COMPONENTS)
        } else {
            Err(unsupported(
                "A13 branch tracing (available for PR and PR-BM)",
            ))
        }
    }

    fn a13_trace(
        &self,
        fractions: &[f64],
        kind: CubicSaturationKind,
        step_k: f64,
        maximum_points: usize,
        bounds: SaturationOptions,
    ) -> Result<PhaseEnvelope, CalculationError> {
        self.validate_a13_trace(fractions)?;
        self.phase_envelope(fractions, kind, step_k, maximum_points, bounds)
    }

    fn tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.tp(fractions, temperature_k, pressure_pa)
    }

    fn tp_with_tolerance(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        tolerance_floor: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.tp_with_floor(fractions, temperature_k, pressure_pa, tolerance_floor)
    }

    fn ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph(fractions, pressure_pa, enthalpy)
    }

    fn ph_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        CubicPackage::ph_from(self, fractions, pressure_pa, enthalpy, temperature_hint_k)
    }

    fn ph_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph_with_floor(
            fractions,
            pressure_pa,
            enthalpy,
            temperature_hint_k.unwrap_or(f64::NAN),
            tolerance,
        )
    }

    fn vlle_tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        multiphase::cubic_tp(self, fractions, temperature_k, pressure_pa)
    }

    fn vlle_ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<MultiphaseEquilibrium, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        multiphase::cubic_ph(self, fractions, pressure_pa, enthalpy)
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Ok(self)
    }

    fn ps(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps(fractions, pressure_pa, entropy)
    }

    fn ps_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        CubicPackage::ps_from(self, fractions, pressure_pa, entropy, temperature_hint_k)
    }

    fn ps_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps_with_floor(
            fractions,
            pressure_pa,
            entropy,
            temperature_hint_k.unwrap_or(f64::NAN),
            tolerance,
        )
    }

    fn homogeneous(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, CalculationError> {
        CubicPackage::homogeneous(self, fractions, temperature_k, pressure_pa, root).map(Into::into)
    }

    fn ln_fugacity_coefficients(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, CalculationError> {
        self.validate_composition(fractions)?;
        Ok(self
            .model()
            .with_fractions(fractions)?
            .ln_fugacity(
                Temperature::new(temperature_k)?,
                Pressure::new(pressure_pa)?,
                root,
            )?
            .ln_fugacity_coefficients)
    }

    fn phase_composition_derivatives(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseCompositionDerivatives, CalculationError> {
        self.validate_composition(fractions)?;
        self.model()
            .with_fractions(fractions)?
            .phase_composition_derivatives(
                Temperature::new(temperature_k)?,
                Pressure::new(pressure_pa)?,
                root,
            )
    }

    fn saturation_temperature_interval(&self) -> Result<[f64; 2], CalculationError> {
        let bounds = self.default_saturation_bounds()?;
        Ok([bounds.minimum_temperature_k, bounds.maximum_temperature_k])
    }

    fn saturation_pressure(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let point = CubicPackage::saturation_pressure(
            self,
            fractions,
            temperature_k,
            kind.into(),
            self.default_saturation_bounds()?,
        )?;
        Ok(SaturationState::from_point(point, "Cubic"))
    }

    fn saturation_temperature(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let point = CubicPackage::saturation_temperature(
            self,
            fractions,
            pressure_pa,
            kind.into(),
            self.default_saturation_bounds()?,
        )?;
        Ok(SaturationState::from_point(point, "Cubic"))
    }

    fn formation_components(&self) -> Result<&[Component], CalculationError> {
        Ok(self.model().components())
    }

    fn engineering_liquid_density(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EngineeringLiquidDensity, CalculationError> {
        CubicPackage::engineering_liquid_density(self, fractions, temperature_k, pressure_pa)
    }
}

/// GERG-2008 on its qualified dry-gas equilibrium domain and native caloric reference.
#[derive(Debug, Clone)]
pub struct GergPackage {
    model: GergModel,
    options: GergPhFlashOptions,
    identity: Arc<()>,
}

impl GergPackage {
    pub const TEMPERATURE_RANGE_K: [f64; 2] = [230.0, 350.0];
    pub const COMPONENTS: [&str; 5] = QUALIFIED_DRY_COMPONENTS;

    pub fn new(model: GergModel, temperature_interval: [f64; 2]) -> Result<Self, CalculationError> {
        if model
            .component_ids()
            .iter()
            .any(|id| !Self::COMPONENTS.contains(id))
        {
            return Err(CalculationError::UnsupportedCapability(format!(
                "GERG-2008 flowsheet components must be selected from {}",
                Self::COMPONENTS.join(", ")
            )));
        }
        let [lo, hi] = temperature_interval;
        let range = Self::TEMPERATURE_RANGE_K[0]..=Self::TEMPERATURE_RANGE_K[1];
        if !range.contains(&lo) || !range.contains(&hi) || lo >= hi {
            return Err(CalculationError::OutsideValidityDomain(
                "GERG-2008 requires ordered temperature bounds within 230..=350 K".into(),
            ));
        }
        let options = GergPhFlashOptions {
            minimum_temperature_k: lo,
            maximum_temperature_k: hi,
            ..Default::default()
        };
        Ok(Self {
            model,
            options,
            identity: Arc::new(()),
        })
    }
}

impl FlowsheetPackage for GergPackage {
    fn supports_relaxed_flash(&self) -> bool {
        true
    }

    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.model.component_ids()
    }

    fn temperature_interval(&self) -> [f64; 2] {
        [
            self.options.minimum_temperature_k,
            self.options.maximum_temperature_k,
        ]
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.model.with_fractions(fractions).map(|_| ())
    }

    fn tp(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.tp_with_tolerance(fractions, temperature_k, pressure_pa, 0.0)
    }

    fn tp_with_tolerance(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        tolerance_floor: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::TpRequest.record();
        let mut options = self.options;
        options.tp.tolerance = relaxed_tolerance(options.tp.tolerance, tolerance_floor, 1e-7);
        let [lo, hi] = self.temperature_interval();
        if !(lo..=hi).contains(&temperature_k) {
            return Err(CalculationError::OutsideValidityDomain(
                "temperature outside GERG-2008 package search interval".into(),
            ));
        }
        let result = gerg_tp_flash(
            &self.model.with_fractions(fractions)?,
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
            options.tp,
        )?;
        Ok(EquilibriumState::from_tp(result, fractions))
    }

    fn ph(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph_from(fractions, pressure_pa, enthalpy, f64::NAN)
    }

    fn ph_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ph_with_tolerance(
            fractions,
            pressure_pa,
            enthalpy,
            Some(temperature_hint_k),
            CaloricFlashTolerance::CONFIGURED,
        )
    }

    fn ph_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        enthalpy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PhRequest.record();
        let mut options = self.options;
        options.tp.tolerance = relaxed_tolerance(options.tp.tolerance, tolerance.fugacity, 1e-7);
        options.energy_tolerance =
            relaxed_tolerance(options.energy_tolerance, tolerance.caloric, 1e-6);
        let result = gerg_ph_flash_from(
            &self.model.with_fractions(fractions)?,
            Pressure::new(pressure_pa)?,
            enthalpy,
            options,
            temperature_hint_k.unwrap_or(f64::NAN),
        )?;
        Ok(EquilibriumState::from_ph(result, fractions))
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            "this unit's thermodynamic calculation requires a cubic package; selected GERG-2008"
                .into(),
        ))
    }

    fn ps(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps_from(fractions, pressure_pa, entropy, f64::NAN)
    }

    fn ps_from(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        self.ps_with_tolerance(
            fractions,
            pressure_pa,
            entropy,
            Some(temperature_hint_k),
            CaloricFlashTolerance::CONFIGURED,
        )
    }

    fn ps_with_tolerance(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        entropy: f64,
        temperature_hint_k: Option<f64>,
        tolerance: CaloricFlashTolerance,
    ) -> Result<EquilibriumState, CalculationError> {
        thermo_types::performance::Work::PsRequest.record();
        let mut options = self.options;
        options.tp.tolerance = relaxed_tolerance(options.tp.tolerance, tolerance.fugacity, 1e-7);
        options.energy_tolerance =
            relaxed_tolerance(options.energy_tolerance, tolerance.caloric, 1e-6);
        let result = gerg_ps_flash_from(
            &self.model.with_fractions(fractions)?,
            Pressure::new(pressure_pa)?,
            entropy,
            options,
            temperature_hint_k.unwrap_or(f64::NAN),
        )?;
        Ok(EquilibriumState::from_ps(result, fractions))
    }

    fn homogeneous(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, CalculationError> {
        gerg_homogeneous(
            &self.model.with_fractions(fractions)?,
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
            root,
        )
        .map(Into::into)
    }

    fn ln_fugacity_coefficients(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        pressure_pa: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, CalculationError> {
        Ok(gerg_ln_fugacity(
            &self.model.with_fractions(fractions)?,
            Temperature::new(temperature_k)?,
            Pressure::new(pressure_pa)?,
            root,
        )?
        .ln_fugacity_coefficients)
    }

    fn saturation_temperature_interval(&self) -> Result<[f64; 2], CalculationError> {
        Ok(self.temperature_interval())
    }

    fn saturation_pressure(
        &self,
        fractions: &[f64],
        temperature_k: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let point = gerg_saturation_pressure(
            &self.model.with_fractions(fractions)?,
            Temperature::new(temperature_k)?,
            kind.into(),
            self.saturation_bounds(),
        )?;
        Ok(SaturationState::from_point(point, "GERG-2008"))
    }

    fn saturation_temperature(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, CalculationError> {
        let point = gerg_saturation_temperature(
            &self.model.with_fractions(fractions)?,
            Pressure::new(pressure_pa)?,
            kind.into(),
            self.saturation_bounds(),
        )?;
        Ok(SaturationState::from_point(point, "GERG-2008"))
    }

    fn formation_components(&self) -> Result<&[Component], CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            "reactors need the ideal-gas formation basis (h = s = 0 at 298.15 K and 1 bar); GERG-2008 uses its native caloric reference and supplies no conversion offset".into(),
        ))
    }
}

impl GergPackage {
    /// A13 bubble/dew bounds: the package temperature interval and the GERG
    /// equilibrium pressure envelope.
    fn saturation_bounds(&self) -> SaturationOptions {
        SaturationOptions {
            minimum_temperature_k: self.options.minimum_temperature_k,
            maximum_temperature_k: self.options.maximum_temperature_k,
            minimum_pressure_pa: 1e5,
            maximum_pressure_pa: 1e7,
            ..SaturationOptions::default()
        }
    }
}
