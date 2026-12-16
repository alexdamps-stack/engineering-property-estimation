//! Serializable snapshots of successful calculations.

use std::collections::BTreeMap;

use flowsheet_core::units::columns::ShortcutTraySizing;
use flowsheet_core::units::heat_transport::{
    ExchangerZonePinch, HeatExchangerSizingEstimate, HeatExchangerSizingIssue,
};
use flowsheet_core::units::multiphase::three_phase_column::sizing::ThreePhaseColumnSizing;
use flowsheet_core::units::multiphase::{DecanterSizingResult, ThreePhaseSeparatorSizing};
use flowsheet_core::units::reactors::conversion_sizing::ConversionReactorEstimate;
use flowsheet_core::units::reactors::yield_sizing::YieldReactorSizingResult;
use flowsheet_core::units::rotating::CompressorSizingResult;
use flowsheet_core::units::simple_logical::TankSizing;
use flowsheet_core::units::solids::{
    CalciumLoopingResult, CalciumStageResult, DryCollectionResult, SolidsSeparationResult,
};
use flowsheet_core::{
    BatchPeakSource, BatchSizingResult, Calculation, Flowsheet, MaterialStream, PortRef, StreamId,
    UnitId, UnitSpec,
};
use property_packages::{FlowsheetPackage, LiquidSpeciation};
use serde::{Deserialize, Serialize};
use thermo_types::{DiagnosticSeverity, Phase, ValidityStatus};

use crate::{
    Fingerprint, Fingerprints, PackageId, PackageSelection, PreparedPackage,
    PreparedPackageLibrary, ProjectPackageLibrary, Provenance,
};

/// Whether a stored result belongs to the current inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    /// Computed for exactly the current inputs and provenance.
    Current,
    /// A result exists but its inputs, package or provenance changed.
    Stale,
    /// No result exists for this item.
    Missing,
}

/// Result of one phase of an equilibrium state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhaseResult {
    /// `vapor`, `liquid` or `supercritical` (a label, not a stability claim).
    pub label: String,
    /// Molar phase fraction.
    pub fraction: f64,
    /// Phase mole fractions in package component order.
    pub mole_fractions: Vec<f64>,
    /// True species and loading, for packages with reactive liquid equilibrium.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speciation: Option<LiquidSpeciation>,
    /// Mass density, kg/m³.
    pub density_kg_m3: f64,
    /// Compressibility factor.
    pub compressibility: f64,
    /// Molar enthalpy, J/mol, on the package caloric reference.
    pub enthalpy_j_mol: f64,
    /// Molar entropy, J/(mol K).
    pub entropy_j_mol_k: f64,
    /// Molar isobaric heat capacity in J/(mol K). Absent in older results.
    #[serde(default)]
    pub cp_j_mol_k: Option<f64>,
    /// Molar isochoric heat capacity in J/(mol K), when available.
    #[serde(default)]
    pub cv_j_mol_k: Option<f64>,
    /// Phase speed of sound in m/s, when available.
    #[serde(default)]
    pub speed_of_sound_m_s: Option<f64>,
    #[serde(default)]
    pub dynamic_viscosity_pa_s: Option<f64>,
    #[serde(default)]
    pub thermal_conductivity_w_m_k: Option<f64>,
    /// Surface tension of a liquid phase in N/m, when available (#225).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_tension_n_m: Option<f64>,
    /// Transport method, data, validity and the reason for each unavailable
    /// transport property (#225). Absent in results from older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<TransportResult>,
    /// Computational validity of the phase state.
    pub validity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nrtl_regression_interval_inferred: Option<bool>,
    /// Liquid phases of packages with an engineering liquid density (#228):
    /// that density, reported beside the EOS `density_kg_m3`, or why it is
    /// unavailable. Absent for other phases and packages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engineering_liquid_density: Option<EngineeringDensityResult>,
}

/// Engineering liquid density of a phase (#228). It never replaces the EOS
/// density, which stays in [`PhaseResult::density_kg_m3`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineeringDensityResult {
    /// Engineering liquid mass density, kg/m³; `None` when unavailable.
    #[serde(default)]
    pub density_kg_m3: Option<f64>,
    /// Method and data identity of the density, or why it is unavailable.
    pub basis: String,
    /// `within declared domain` or `unassessed` when calculated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validity: Option<String>,
    /// Whether the compressed-liquid correction was applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_corrected: Option<bool>,
}

impl EngineeringDensityResult {
    pub(crate) fn from_evaluation(
        result: &Result<
            property_packages::EngineeringLiquidDensity,
            thermo_types::CalculationError,
        >,
    ) -> Self {
        match result {
            Ok(d) => Self {
                density_kg_m3: Some(d.mass_density),
                basis: format!(
                    "{} v{} ({} {})",
                    d.model.identifier,
                    d.model.implementation_version,
                    d.data.identifier,
                    d.data.version
                ),
                validity: Some(validity_label(d.validity).into()),
                pressure_corrected: Some(d.pressure_corrected),
            },
            Err(e) => Self {
                density_kg_m3: None,
                basis: format!("unavailable: {e}"),
                validity: None,
                pressure_corrected: None,
            },
        }
    }
}

/// Identity and availability of a phase's transport properties (#225).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportResult {
    /// `gas`, `dense fluid` or `liquid`; `None` when the phase could not be
    /// evaluated at all (for example a component without transport data).
    pub regime: Option<String>,
    /// Method identifier and implementation version.
    pub method: Option<String>,
    /// Transport dataset identifier and version.
    pub data: Option<String>,
    /// `within declared domain` (one component) or `unassessed` (mixing rules).
    pub validity: Option<String>,
    /// Why each unavailable property is unavailable, `property: reason`.
    pub unavailable: Vec<String>,
}

impl TransportResult {
    fn from_state(
        transport: &Result<property_packages::TransportProperties, thermo_types::CalculationError>,
        liquid: bool,
    ) -> Self {
        let t = match transport {
            Ok(t) => t,
            Err(e) => {
                return Self {
                    regime: None,
                    method: None,
                    data: None,
                    validity: None,
                    unavailable: vec![format!("transport: {e}")],
                };
            }
        };
        let mut unavailable = Vec::new();
        let mut note = |name: &str, r: &Result<f64, thermo_types::CalculationError>| {
            if let Err(e) = r {
                unavailable.push(format!("{name}: {e}"));
            }
        };
        note("viscosity", &t.viscosity);
        note("thermal conductivity", &t.thermal_conductivity);
        if liquid {
            note("surface tension", &t.surface_tension);
        }
        Self {
            regime: Some(t.regime.label().into()),
            method: Some(format!(
                "{} {}",
                t.model.identifier, t.model.implementation_version
            )),
            data: Some(format!("{} {}", t.data.identifier, t.data.version)),
            validity: Some(validity_label(t.validity).into()),
            unavailable,
        }
    }
}

pub(crate) fn validity_label(v: ValidityStatus) -> &'static str {
    match v {
        ValidityStatus::WithinDeclaredDomain => "within declared domain",
        ValidityStatus::Extrapolated => "extrapolated",
        ValidityStatus::Unassessed => "unassessed",
    }
}

/// Equilibrium state of a stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateResult {
    /// Temperature, K.
    pub temperature_k: f64,
    /// Absolute pressure, Pa.
    pub pressure_pa: f64,
    /// Overall mole fractions in package component order.
    pub mole_fractions: Vec<f64>,
    /// Molar vapor fraction; `None` for a single supercritical fluid.
    pub vapor_fraction: Option<f64>,
    /// Molar enthalpy, J/mol.
    pub enthalpy_j_mol: f64,
    /// Molar entropy, J/(mol K).
    pub entropy_j_mol_k: f64,
    /// Phases with nonzero fraction.
    pub phases: Vec<PhaseResult>,
    /// Equilibrium solver iterations.
    pub iterations: usize,
    /// Largest log-fugacity residual of the equilibrium solve.
    pub max_ln_fugacity_residual: f64,
    /// Solver diagnostics, `code: message`.
    pub diagnostics: Vec<String>,
}

/// Result of one material stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamResult {
    /// Fingerprint of the source unit and outlet port when calculated.
    pub fingerprint: Fingerprint,
    /// Alternate package provenance, if this stream was produced in its region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    /// Explicit package library entry used for this result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_id: Option<PackageId>,
    /// Source-side package of a stream with an implicit boundary transition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_package_id: Option<PackageId>,
    /// Free carrier molar flow, mol/s.
    pub molar_flow_mol_s: f64,
    /// Total mass flow, kg/s.
    pub mass_flow_kg_s: f64,
    /// Volumetric flow of the liquid phases on the engineering liquid
    /// density (#228), m³/s. Absent without a liquid phase or when the
    /// package cannot supply the density.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engineering_liquid_volume_flow_m3_s: Option<f64>,
    /// Equilibrium state; `None` for an absent separator phase (zero flow).
    pub state: Option<StateResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub particle_populations: Vec<ParticlePopulationResult>,
    /// Total carrier, retained liquid and dry-solid enthalpy flow on their declared references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enthalpy_flow_w: Option<f64>,
    /// Warnings derived from state validity and solver diagnostics.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticlePopulationResult {
    pub inventory: crate::records::particles::ParticlePopulationRecord,
    pub dry_mass_flow_kg_s: f64,
    pub retained_mass_flow_kg_s: f64,
    /// Undefined for bulk particles and for zero dry mass on a specified mesh.
    pub bin_mass_fractions: Option<Vec<f64>>,
    pub dry_enthalpy_flow_w: f64,
    pub retained_enthalpy_flow_w: f64,
    pub dry_enthalpy_reference: String,
    pub dry_properties: BTreeMap<String, DrySolidPropertyResult>,
    pub retained_liquid_state: Option<RetainedLiquidStateResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedLiquidStateResult {
    pub pressure_pa: f64,
    pub caloric_reference: String,
    pub model: String,
    pub model_version: String,
    pub data: String,
    pub data_version: String,
    pub validity: String,
    pub inferred_regression_interval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrySolidPropertyResult {
    pub sensible_enthalpy_j_kg: f64,
    pub cp_j_kg_k: f64,
    pub density_kg_m3: Option<f64>,
    pub formation_enthalpy_j_kg: Option<f64>,
    pub temperature_range_k: [f64; 2],
    pub method: String,
    pub source: String,
    pub data_version: String,
}

impl ParticlePopulationResult {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [
            self.dry_mass_flow_kg_s,
            self.retained_mass_flow_kg_s,
            self.dry_enthalpy_flow_w,
            self.retained_enthalpy_flow_w,
        ]
        .into_iter()
        .chain(self.inventory.numbers())
        .chain(self.retained_liquid_state.iter().map(|s| s.pressure_pa))
        .chain(self.bin_mass_fractions.iter().flatten().copied())
        .chain(self.dry_properties.values().flat_map(|p| {
            [p.sensible_enthalpy_j_kg, p.cp_j_kg_k]
                .into_iter()
                .chain(p.temperature_range_k)
                .chain(p.density_kg_m3)
                .chain(p.formation_enthalpy_j_kg)
        }))
    }
}

impl From<&flowsheet_core::ParticlePopulation> for ParticlePopulationResult {
    fn from(population: &flowsheet_core::ParticlePopulation) -> Self {
        Self {
            inventory: (&population.specification).into(),
            dry_mass_flow_kg_s: population.dry_mass_flow_kg_s(),
            retained_mass_flow_kg_s: population.retained_mass_flow_kg_s(),
            bin_mass_fractions: population.bin_mass_fractions(),
            dry_enthalpy_flow_w: population.dry_enthalpy_flow_w,
            retained_enthalpy_flow_w: population.retained_enthalpy_flow_w,
            dry_enthalpy_reference: flowsheet_core::SOLID_ENTHALPY_REFERENCE.into(),
            dry_properties: population
                .dry_properties
                .iter()
                .map(|(id, p)| {
                    (
                        id.clone(),
                        DrySolidPropertyResult {
                            sensible_enthalpy_j_kg: p.sensible_enthalpy_j_kg,
                            cp_j_kg_k: p.cp_j_kg_k,
                            density_kg_m3: p.density_kg_m3,
                            formation_enthalpy_j_kg: p.formation_enthalpy_j_kg,
                            temperature_range_k: p.temperature_range_k,
                            method: p.method.into(),
                            source: p.source.clone(),
                            data_version: p.data_version.clone(),
                        },
                    )
                })
                .collect(),
            retained_liquid_state: population.retained_state.as_ref().and_then(|liquid| {
                let state = &liquid.phases.iter().find(|p| p.phase_fraction > 0.0)?.state;
                let qualified = liquid
                    .phases
                    .iter()
                    .filter(|p| p.phase_fraction > 0.0)
                    .all(|p| p.state.validity == ValidityStatus::WithinDeclaredDomain);
                Some(RetainedLiquidStateResult {
                    pressure_pa: state.pressure_pa,
                    caloric_reference: state.caloric_reference.identifier.clone(),
                    model: state.model.identifier.clone(),
                    model_version: state.model.implementation_version.clone(),
                    data: state.data.identifier.clone(),
                    data_version: state.data.version.clone(),
                    validity: if qualified {
                        "within declared domain".into()
                    } else {
                        "unassessed".into()
                    },
                    inferred_regression_interval: liquid
                        .phases
                        .iter()
                        .any(|p| p.phase_fraction > 0.0 && p.state.inferred_regression_interval),
                })
            }),
        }
    }
}

/// Result of one unit operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitResult {
    /// Fingerprint of the unit inputs when calculated.
    pub fingerprint: Fingerprint,
    /// Alternate package provenance. For a cutter, this is the destination package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    /// Explicit package library entry used for this result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_id: Option<PackageId>,
    /// External duty, W, positive into the unit. It enters the energy
    /// balance and is zero for heat exchangers.
    pub duty_w: f64,
    /// Heat exchangers only: heat transferred internally from the hot side
    /// (inlet port 0) to the cold side (inlet port 1), W. A solved exchanger
    /// never reports a negative value. It is not an external duty and is not
    /// part of `duty_w`. `None` for other units, and for exchanger results
    /// read from format version 1 or 2 files, which did not store it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transferred_duty_w: Option<f64>,
    /// Full-span zone pinch of a multi-stream exchanger, when calculated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchanger_zone_pinch: Option<ExchangerZonePinchResult>,
    /// Optional post-solve FEL estimate, or the reason sizing is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_exchanger_sizing:
        Option<Result<HeatExchangerSizingEstimate, HeatExchangerSizingIssue>>,
    /// Material and enthalpy crossing the modeled flowsheet boundary at this unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_exchange: Option<MaterialExchangeResult>,
    /// Shortcut column design estimates (#185, added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_column: Option<ShortcutColumnEstimate>,
    /// Rigorous column temperature profile and duties (#186).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distillation_column: Option<DistillationColumnEstimate>,
    /// Adiabatic absorber or stripper stage profile (#187).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorber: Option<AbsorberProfile>,
    /// Liquid–liquid extractor stage profile (#189, added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquid_extractor: Option<LiquidExtractorProfile>,
    /// Three-phase column profile and decanter (#188, added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub three_phase_column: Option<ThreePhaseColumnProfile>,
    /// Optional FEL sizing result or its diagnostic for a three-phase separator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub three_phase_separator_sizing: Option<ThreePhaseSeparatorSizing>,
    /// Standalone decanter FEL estimate or a sizing-specific diagnostic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decanter_sizing: Option<DecanterSizingResult>,
    /// Pump, compressor, expander or multistage compressor stages and power
    /// (A14, #182; added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotating: Option<RotatingPerformance>,
    /// Ideal nozzle estimate for a prescribed choked-gas relief case (#184).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relief_valve: Option<ReliefNozzleEstimate>,
    /// Optional vertical vapor/liquid separator FEL screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator_sizing: Option<flowsheet_core::units::separator_sizing::SeparatorSizingResult>,
    /// Optional FEL tank storage screen with its basis or unavailability reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tank_sizing: Option<TankSizing>,
    /// Optional fired input and effective exposed surface at the design absorbed load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired_heater_sizing:
        Option<flowsheet_core::units::heat_transport::FiredHeaterSizingEstimate>,
    /// Optional single-case FEL liquid flow coefficient for a control valve.
    /// Check the unit currency and compare the stored basis with current inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_valve_sizing: Option<crate::ControlValveSizingResult>,
    /// Optional post-solve volume estimate or its sizing-specific diagnostic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversion_reactor_sizing: Option<Result<ConversionReactorEstimate, String>>,
    /// Optional FEL working and gross internal volumes for a yield reactor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yield_reactor_sizing: Option<YieldReactorSizingResult>,
    /// Optional FEL batch vessel sizing outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_sizing: Option<BatchSizingResult>,
    /// Solved internal calcium recycle, purge, extents and heat duties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calcium_looping: Option<CalciumLoopingPerformance>,
    /// Extents and duties of an explicit carbonator or calciner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calcium_stage: Option<CalciumStagePerformance>,
    /// Dry mass recovery to the solids or oversize outlet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solids_separation: Option<SolidsSeparationPerformance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granulation: Option<GranulationPerformance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crystallization: Option<CrystallizationPerformance>,
    /// Spreadsheet cell values in SI or cell-specific diagnostic text (#214).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spreadsheet: Option<BTreeMap<String, Result<f64, String>>>,
    /// Named SI values from an equation model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation_values: Option<BTreeMap<String, f64>>,
    /// Final bounded design-specification solution (#212).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjust: Option<AdjustSolution>,
    /// Final total molar-flow solution from Balance (#215).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_solve: Option<BalanceSolution>,
    /// Engine warnings (for example a single-phase separator).
    pub warnings: Vec<String>,
    /// Largest scaled component balance residual (internal units and audits).
    pub max_scaled_component_residual: Option<f64>,
    /// Dry class and retained-liquid mass closure of a particle-capable unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub particle_balance: Option<ParticleBalanceResult>,
    /// Scaled energy balance residual (internal units and audits).
    pub scaled_energy_residual: Option<f64>,
    /// Unscaled residuals of a read-only Balance audit, in package order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_residuals: Option<AuditResiduals>,
    /// Reactors only (format 4): extents, generation and standard heat of
    /// reaction of the solved state. `None` for other units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction: Option<ReactionResult>,
}

/// Plug-flow contact time and outlet-to-inlet count ratio for the calibrated model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GranulationPerformance {
    pub residence_s: f64,
    pub count_ratio: f64,
}

/// Solid–liquid phase transfer in the binary KCl crystallizer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrystallizationPerformance {
    pub mother_liquor_kcl_mass_fraction: Option<f64>,
    pub new_crystals_kg_s: f64,
    pub dry_seed_feed_kg_s: f64,
    pub seed_diameter_growth_m: Option<f64>,
}

/// Dry mass recovery by constituent and overall. Zero feed mass gives no fraction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SolidsSeparationPerformance {
    pub dry_recovery_fraction: Option<f64>,
    pub constituent_recovery_fractions: BTreeMap<String, Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_collection: Option<DryCollectionPerformance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wet_collection: Option<WetCollectionPerformance>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WetCollectionPerformance {
    pub gas: DryCollectionPerformance,
    pub water_evaporated_kg_s: f64,
    pub liquor_mist_kg_s: f64,
    pub slurry_liquor_kg_s: f64,
}

impl WetCollectionPerformance {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.gas.numbers().chain([
            self.water_evaporated_kg_s,
            self.liquor_mist_kg_s,
            self.slurry_liquor_kg_s,
        ])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DryCollectionPerformance {
    pub pressure_drop_pa: f64,
    pub inlet_velocity_m_s: Option<f64>,
    pub inlet_dust_kg_m3: f64,
    pub outlet_fines_kg_s: f64,
    pub outlet_fines_kg_m3: f64,
    pub capture_by_bin: BTreeMap<String, BTreeMap<String, Vec<f64>>>,
}

impl DryCollectionPerformance {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [
            self.pressure_drop_pa,
            self.inlet_dust_kg_m3,
            self.outlet_fines_kg_s,
            self.outlet_fines_kg_m3,
        ]
        .into_iter()
        .chain(self.inlet_velocity_m_s)
        .chain(
            self.capture_by_bin
                .values()
                .flat_map(BTreeMap::values)
                .flatten()
                .copied(),
        )
    }
}

impl From<&DryCollectionResult> for DryCollectionPerformance {
    fn from(r: &DryCollectionResult) -> Self {
        Self {
            pressure_drop_pa: r.pressure_drop_pa,
            inlet_velocity_m_s: r.inlet_velocity_m_s,
            inlet_dust_kg_m3: r.inlet_dust_kg_m3,
            outlet_fines_kg_s: r.outlet_fines_kg_s,
            outlet_fines_kg_m3: r.outlet_fines_kg_m3,
            capture_by_bin: r.capture_by_bin.clone(),
        }
    }
}

impl From<&SolidsSeparationResult> for SolidsSeparationPerformance {
    fn from(result: &SolidsSeparationResult) -> Self {
        Self {
            dry_recovery_fraction: result.dry_recovery_fraction,
            constituent_recovery_fractions: result.constituent_recovery_fractions.clone(),
            dry_collection: result.dry_collection.as_ref().map(Into::into),
            wet_collection: result
                .wet_collection
                .as_ref()
                .map(|r| WetCollectionPerformance {
                    gas: (&r.gas).into(),
                    water_evaporated_kg_s: r.water_evaporated_kg_s,
                    liquor_mist_kg_s: r.liquor_mist_kg_s,
                    slurry_liquor_kg_s: r.slurry_liquor_kg_s,
                }),
        }
    }
}

/// Calcium loop result. Solids vectors are CaO, CaCO₃ and CaSO₄ in mol/s.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalciumLoopingPerformance {
    pub carbonation_mol_s: f64,
    pub regeneration_mol_s: f64,
    pub sulfation_mol_s: f64,
    pub makeup_cao_mol_s: f64,
    pub recycle_mol_s: [f64; 3],
    pub purge_mol_s: [f64; 3],
    pub carbonator_duty_w: f64,
    pub calciner_duty_w: f64,
    pub gas_cooling_duty_w: f64,
}

impl From<CalciumLoopingResult> for CalciumLoopingPerformance {
    fn from(r: CalciumLoopingResult) -> Self {
        Self {
            carbonation_mol_s: r.carbonation_mol_s,
            regeneration_mol_s: r.regeneration_mol_s,
            sulfation_mol_s: r.sulfation_mol_s,
            makeup_cao_mol_s: r.makeup_cao_mol_s,
            recycle_mol_s: r.recycle_mol_s,
            purge_mol_s: r.purge_mol_s,
            carbonator_duty_w: r.carbonator_duty_w,
            calciner_duty_w: r.calciner_duty_w,
            gas_cooling_duty_w: r.gas_cooling_duty_w,
        }
    }
}

impl CalciumLoopingPerformance {
    fn numbers(self) -> impl Iterator<Item = f64> {
        [
            self.carbonation_mol_s,
            self.regeneration_mol_s,
            self.sulfation_mol_s,
            self.makeup_cao_mol_s,
            self.carbonator_duty_w,
            self.calciner_duty_w,
            self.gas_cooling_duty_w,
        ]
        .into_iter()
        .chain(self.recycle_mol_s)
        .chain(self.purge_mol_s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalciumStagePerformance {
    pub carbonation_mol_s: f64,
    pub sulfation_mol_s: f64,
    pub regeneration_mol_s: f64,
    pub vessel_duty_w: f64,
    pub gas_conditioning_duty_w: f64,
}

impl From<CalciumStageResult> for CalciumStagePerformance {
    fn from(r: CalciumStageResult) -> Self {
        Self {
            carbonation_mol_s: r.carbonation_mol_s,
            sulfation_mol_s: r.sulfation_mol_s,
            regeneration_mol_s: r.regeneration_mol_s,
            vessel_duty_w: r.vessel_duty_w,
            gas_conditioning_duty_w: r.gas_conditioning_duty_w,
        }
    }
}

impl CalciumStagePerformance {
    fn numbers(self) -> [f64; 5] {
        [
            self.carbonation_mol_s,
            self.sulfation_mol_s,
            self.regeneration_mol_s,
            self.vessel_duty_w,
            self.gas_conditioning_duty_w,
        ]
    }
}

/// Values from the accepted Adjust trial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustSolution {
    /// Adjusted input in its quantity's SI units.
    pub input: f64,
    /// Measured value in its quantity's SI units.
    pub measured: f64,
    /// Measured value minus setpoint, in SI units.
    pub residual: f64,
    /// Number of full flowsheet trials.
    pub evaluations: usize,
}

/// Values from the accepted Balance trial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceSolution {
    /// Effective feed molar flow, in mol/s.
    pub input_mol_s: f64,
    /// Signed outlet-minus-inlet total molar-flow residual, in mol/s.
    pub residual_mol_s: f64,
    /// Number of full flowsheet trials including the rank probe.
    pub evaluations: usize,
}

/// Minimum separation of the full-span zone profiles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExchangerZonePinchResult {
    pub temperature_difference_k: f64,
    /// Fraction of total duty from the cold end (0) to the hot end (1).
    pub duty_fraction: f64,
    /// One-based pass numbers.
    pub hot_pass: u16,
    pub cold_pass: u16,
}

impl From<ExchangerZonePinch> for ExchangerZonePinchResult {
    fn from(pinch: ExchangerZonePinch) -> Self {
        Self {
            temperature_difference_k: pinch.temperature_difference_k,
            duty_fraction: pinch.duty_fraction,
            hot_pass: pinch.hot_pass,
            cold_pass: pinch.cold_pass,
        }
    }
}

/// Signed outlet-minus-inlet residuals of a Balance audit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditResiduals {
    pub component_flows_mol_s: Vec<f64>,
    pub energy_w: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticleBalanceResult {
    pub max_scaled_residual: f64,
    pub populations: Vec<ParticleResidualResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticleResidualResult {
    pub name: String,
    pub mesh_edges_m: Vec<f64>,
    pub dry_kg_s: BTreeMap<String, Vec<f64>>,
    pub retained_liquid_kg_s: BTreeMap<String, f64>,
}

impl ParticleResidualResult {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.mesh_edges_m
            .iter()
            .copied()
            .chain(self.dry_kg_s.values().flatten().copied())
            .chain(self.retained_liquid_kg_s.values().copied())
    }
}

/// Reacting terms of a solved reactor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionResult {
    /// Extent of each listed reaction, mol/s; empty for yield and Gibbs reactors.
    pub extents_mol_s: Vec<f64>,
    /// Reaction names in extent order when this result was calculated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reaction_names: Vec<String>,
    /// Net generation per package component, mol/s.
    pub generation_mol_s: Vec<f64>,
    /// Standard heat of reaction of the generation at 298.15 K, W
    /// (negative when exothermic).
    pub standard_reaction_enthalpy_w: f64,
    /// Outlet minus inlet mass flow, kg/s.
    pub mass_residual_kg_s: f64,
    /// Expanded reporting data; absent in results saved before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<ReactorDetails>,
}

/// Reporting data captured with the solved reactor, independent of later edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactorDetails {
    /// In the same order as the extents.
    pub reactions: Vec<ReactionDetail>,
    /// In the same order as the generation vector.
    pub components: Vec<ReactionComponentFlow>,
    pub max_scaled_element_residual: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionDetail {
    /// Standard heat at 298.15 K and 1 bar, J/mol of extent.
    pub standard_enthalpy_j_mol: Option<f64>,
    pub key_reactant: Option<String>,
    /// Signed consumption attributable to this reaction, as a fraction of
    /// the amount of the key entering the step (conversion) or reactor (kinetic).
    pub key_conversion: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionComponentFlow {
    pub component: String,
    pub inlet_mol_s: f64,
    pub outlet_mol_s: f64,
}

/// Fenske–Underwood–Gilliland estimates of a shortcut column (#185). Stage
/// counts include the reboiler and any partial condenser.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutColumnEstimate {
    pub relative_volatility: f64,
    pub feed_condition_q: f64,
    pub minimum_stages: f64,
    pub underwood_root: f64,
    pub minimum_reflux_ratio: f64,
    pub reflux_ratio: f64,
    pub gilliland_x: f64,
    pub theoretical_stages: f64,
    pub rectifying_stages: f64,
    /// W, positive out of the column.
    pub condenser_duty_w: f64,
    /// W, positive into the column.
    pub reboiler_duty_w: f64,
    pub top_vapor_temperature_k: f64,
    pub volatility_iterations: usize,
    /// Fraction of each package component's feed in the distillate (`null`
    /// when absent from the feed). Added behind format version 4; empty for
    /// results saved before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distillate_recoveries: Vec<Option<f64>>,
    /// Optional FEL tray count and tangent-to-tangent estimate or diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_sizing: Option<ShortcutTraySizing>,
}

impl ShortcutColumnEstimate {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        let sizing_numbers = match &self.tray_sizing {
            Some(ShortcutTraySizing::Estimated(estimate)) => Some([
                estimate.internal_theoretical_stages,
                estimate.tray_stack_height_m,
                estimate.tangent_to_tangent_m,
            ]),
            _ => None,
        };
        [
            self.relative_volatility,
            self.feed_condition_q,
            self.minimum_stages,
            self.underwood_root,
            self.minimum_reflux_ratio,
            self.reflux_ratio,
            self.gilliland_x,
            self.theoretical_stages,
            self.rectifying_stages,
            self.condenser_duty_w,
            self.reboiler_duty_w,
            self.top_vapor_temperature_k,
        ]
        .into_iter()
        .chain(self.distillate_recoveries.iter().flatten().copied())
        .chain(sizing_numbers.into_iter().flatten())
    }
}

impl From<&flowsheet_core::units::columns::ShortcutColumnResult> for ShortcutColumnEstimate {
    fn from(r: &flowsheet_core::units::columns::ShortcutColumnResult) -> Self {
        Self {
            relative_volatility: r.relative_volatility,
            feed_condition_q: r.feed_condition_q,
            minimum_stages: r.minimum_stages,
            underwood_root: r.underwood_root,
            minimum_reflux_ratio: r.minimum_reflux_ratio,
            reflux_ratio: r.reflux_ratio,
            gilliland_x: r.gilliland_x,
            theoretical_stages: r.theoretical_stages,
            rectifying_stages: r.rectifying_stages,
            condenser_duty_w: r.condenser_duty_w,
            reboiler_duty_w: r.reboiler_duty_w,
            top_vapor_temperature_k: r.top_vapor_temperature_k,
            volatility_iterations: r.volatility_iterations,
            distillate_recoveries: r.distillate_recoveries.clone(),
            tray_sizing: r.tray_sizing.clone(),
        }
    }
}

/// Saved stage temperatures and duties of a rigorous distillation column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistillationColumnEstimate {
    pub stage_temperatures_k: Vec<f64>,
    pub condenser_duty_w: f64,
    pub reboiler_duty_w: f64,
    pub packed_height_m: Option<f64>,
    /// Optional preliminary shell estimate or sizing diagnostic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<flowsheet_core::units::columns::DistillationSizingResult>,
    pub iterations: usize,
    /// Stage pressures (#186 pressure profile, added behind format version 4;
    /// empty in results saved before it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stage_pressures_pa: Vec<f64>,
    /// Total distillate, mol/s (added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distillate_mol_s: Option<f64>,
    /// Reflux `L_1`, mol/s (added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflux_mol_s: Option<f64>,
    /// Bottoms, mol/s (added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottoms_mol_s: Option<f64>,
    /// Boilup `V_N`, mol/s (added behind format version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boilup_mol_s: Option<f64>,
    /// TBP/D86 curves of petroleum fractionator products (#190, added
    /// behind format version 4; empty for other columns and older results).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub product_curves: Vec<ProductCurveEstimate>,
    /// Heat removed by each petroleum-fractionator pump-around, W (#190,
    /// added behind format version 4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pump_around_duties_w: Vec<f64>,
    /// Profile of each petroleum-fractionator side stripper (#190, added
    /// behind format version 4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub side_strippers: Vec<SideStripperResult>,
    /// Optional post-solve petroleum fractionator equipment screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub petroleum_sizing: Option<Box<flowsheet_core::units::columns::PetroleumSizingResult>>,
}

/// Saved TBP and ASTM D86 points of one fractionator product (#190).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductCurveEstimate {
    /// Outlet port label or `total distillate` for a combined curve specification.
    pub product: String,
    /// Light ends weighted by their 60 °F saturated-liquid molar volume.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub light_end_liquid_equivalent: bool,
    /// Mole fraction left out of the selected curve basis.
    pub excluded_mole_fraction: f64,
    /// `[volume %, K]` TBP points.
    pub tbp_k: Vec<[f64; 2]>,
    /// `[volume %, K]` ASTM D86 points.
    pub d86_k: Vec<[f64; 2]>,
}

impl ProductCurveEstimate {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        std::iter::once(self.excluded_mole_fraction)
            .chain(self.tbp_k.iter().flatten().copied())
            .chain(self.d86_k.iter().flatten().copied())
    }
}

impl From<&flowsheet_core::units::columns::ProductCurve> for ProductCurveEstimate {
    fn from(c: &flowsheet_core::units::columns::ProductCurve) -> Self {
        Self {
            product: c.product.clone(),
            light_end_liquid_equivalent: c.light_end_liquid_equivalent,
            excluded_mole_fraction: c.excluded_mole_fraction,
            tbp_k: c.tbp_k.iter().map(|&(v, t)| [v, t]).collect(),
            d86_k: c.d86_k.iter().map(|&(v, t)| [v, t]).collect(),
        }
    }
}

/// Saved profile of a petroleum-fractionator side stripper (#190).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SideStripperResult {
    /// Stage temperatures, top first.
    pub stage_temperatures_k: Vec<f64>,
    /// Liquid drawn from the main column, mol/s.
    pub draw_mol_s: f64,
    /// Top vapor returned to the main column, mol/s.
    pub vapor_return_mol_s: f64,
    /// Reboiler duty, W; zero when steam-stripped.
    pub reboiler_duty_w: f64,
}

impl SideStripperResult {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.stage_temperatures_k.iter().copied().chain([
            self.draw_mol_s,
            self.vapor_return_mol_s,
            self.reboiler_duty_w,
        ])
    }
}

impl From<&flowsheet_core::units::columns::DistillationColumnResult>
    for DistillationColumnEstimate
{
    fn from(r: &flowsheet_core::units::columns::DistillationColumnResult) -> Self {
        Self {
            product_curves: r.product_curves.iter().map(Into::into).collect(),
            pump_around_duties_w: r.pump_around_duties_w.clone(),
            side_strippers: r
                .side_strippers
                .iter()
                .map(|s| SideStripperResult {
                    stage_temperatures_k: s.stage_temperatures_k.clone(),
                    draw_mol_s: s.draw_mol_s,
                    vapor_return_mol_s: s.vapor_return_mol_s,
                    reboiler_duty_w: s.reboiler_duty_w,
                })
                .collect(),
            stage_temperatures_k: r.stage_temperatures_k.clone(),
            condenser_duty_w: r.condenser_duty_w,
            reboiler_duty_w: r.reboiler_duty_w,
            packed_height_m: r.packed_height_m,
            sizing: r.sizing.clone(),
            iterations: r.iterations,
            stage_pressures_pa: r.stage_pressures_pa.clone(),
            distillate_mol_s: Some(r.distillate_mol_s),
            reflux_mol_s: Some(r.reflux_mol_s),
            bottoms_mol_s: Some(r.bottoms_mol_s),
            boilup_mol_s: Some(r.boilup_mol_s),
            petroleum_sizing: r.petroleum_sizing.clone(),
        }
    }
}

/// Saved contacting-stage profile of an adiabatic absorber or stripper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbsorberProfile {
    pub stage_temperatures_k: Vec<f64>,
    pub packed_height_m: Option<f64>,
    pub iterations: usize,
    /// Rate-based segment profiles and hydraulics (#241); absent for the
    /// equilibrium-stage mode and for results saved before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_based: Option<RateBasedSegmentsProfile>,
}

/// Saved rate-based packed-section profile (#241), segments from the top.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateBasedSegmentsProfile {
    pub packing: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sieve_trays: bool,
    pub diameter_m: f64,
    pub segment_height_m: f64,
    pub vapor_temperatures_k: Vec<f64>,
    pub liquid_temperatures_k: Vec<f64>,
    pub interface_temperatures_k: Vec<f64>,
    pub vapor_flows_mol_s: Vec<f64>,
    pub liquid_flows_mol_s: Vec<f64>,
    pub vapor_mole_fractions: Vec<Vec<f64>>,
    pub liquid_mole_fractions: Vec<Vec<f64>>,
    /// Component transfer from vapor to liquid, mol/s.
    pub fluxes_mol_s: Vec<Vec<f64>>,
    pub interfacial_area_m2_m3: Vec<f64>,
    pub flooding_fractions: Vec<f64>,
    pub pressure_drops_pa_m: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub liquid_holdup_fractions: Vec<f64>,
    /// Whether the boundary pressures were used in the segment equations.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pressure_drop_coupled: bool,
    /// Whether hydraulic results use a supplied operating-point rating.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hydraulics_specified: bool,
    /// Absolute pressure at segment boundaries, top to bottom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub estimated_boundary_pressures_pa: Vec<f64>,
    pub pressure_drop_pa: f64,
    pub max_flooding_fraction: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_drop_margin_pa_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flooding_margin: Option<f64>,
    pub max_neglected_transport_fraction: f64,
}

impl From<&flowsheet_core::units::columns::RateBasedProfile> for RateBasedSegmentsProfile {
    fn from(r: &flowsheet_core::units::columns::RateBasedProfile) -> Self {
        Self {
            sieve_trays: r.packing.is_none(),
            packing: r
                .packing
                .map_or("Sieve trays (experimental)", |p| p.name())
                .to_owned(),
            diameter_m: r.diameter_m,
            segment_height_m: r.segment_height_m,
            vapor_temperatures_k: r.vapor_temperatures_k.clone(),
            liquid_temperatures_k: r.liquid_temperatures_k.clone(),
            interface_temperatures_k: r.interface_temperatures_k.clone(),
            vapor_flows_mol_s: r.vapor_flows_mol_s.clone(),
            liquid_flows_mol_s: r.liquid_flows_mol_s.clone(),
            vapor_mole_fractions: r.vapor_mole_fractions.clone(),
            liquid_mole_fractions: r.liquid_mole_fractions.clone(),
            fluxes_mol_s: r.fluxes_mol_s.clone(),
            interfacial_area_m2_m3: r.interfacial_area_m2_m3.clone(),
            flooding_fractions: r.flooding_fractions.clone(),
            pressure_drops_pa_m: r.pressure_drops_pa_m.clone(),
            liquid_holdup_fractions: r.liquid_holdup_fractions.clone(),
            pressure_drop_coupled: r.pressure_drop_coupled,
            hydraulics_specified: r.hydraulics_specified,
            estimated_boundary_pressures_pa: r.estimated_boundary_pressures_pa.clone(),
            pressure_drop_pa: r.pressure_drop_pa,
            max_flooding_fraction: r.max_flooding_fraction,
            pressure_drop_margin_pa_m: r.pressure_drop_margin_pa_m,
            flooding_margin: r.flooding_margin,
            max_neglected_transport_fraction: r.max_neglected_transport_fraction,
        }
    }
}

impl From<&flowsheet_core::units::columns::AbsorberResult> for AbsorberProfile {
    fn from(r: &flowsheet_core::units::columns::AbsorberResult) -> Self {
        Self {
            stage_temperatures_k: r.stage_temperatures_k.clone(),
            packed_height_m: r.packed_height_m,
            iterations: r.iterations,
            rate_based: r.rate_based.as_ref().map(Into::into),
        }
    }
}

/// Saved profile of a three-phase column (#188), stages from the decanter
/// (stage 1) to the reboiler. Stage 1 holds the decanter temperature, the
/// reflux (liquid) and the condensate (vapor) composition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseColumnProfile {
    pub stage_temperatures_k: Vec<f64>,
    pub liquid_flows_mol_s: Vec<f64>,
    pub vapor_flows_mol_s: Vec<f64>,
    pub liquid_compositions: Vec<Vec<f64>>,
    pub vapor_compositions: Vec<Vec<f64>>,
    pub light_liquid_mol_s: f64,
    pub light_liquid_composition: Vec<f64>,
    pub heavy_liquid_mol_s: f64,
    pub heavy_liquid_composition: Vec<f64>,
    pub light_refluxed: bool,
    /// Heat removed by the condenser, W.
    pub condenser_duty_w: f64,
    /// Heat supplied to the reboiler, W.
    pub reboiler_duty_w: f64,
    pub packed_height_m: Option<f64>,
    pub iterations: usize,
    /// Phases on each stage (decanter 2, vapor–liquid 2, vapor–liquid–liquid
    /// 3). Empty in results saved before three-phase stages existed.
    #[serde(default)]
    pub stage_phase_counts: Vec<u8>,
    /// Both liquids of each stage that carries two (stage 1: the decanter),
    /// `null` on single-liquid stages; on a three-phase stage
    /// `liquid_compositions` holds the total liquid. Empty in older results.
    #[serde(default)]
    pub stage_liquid_splits: Vec<Option<StageLiquidSplitProfile>>,
    /// Optional FEL sizing screen and diagnostic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<ThreePhaseColumnSizing>,
}

/// Saved two-liquid split of one three-phase column stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageLiquidSplitProfile {
    pub light_mol_s: f64,
    pub light_composition: Vec<f64>,
    pub heavy_mol_s: f64,
    pub heavy_composition: Vec<f64>,
}

impl ThreePhaseColumnProfile {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.stage_temperatures_k
            .iter()
            .chain(&self.liquid_flows_mol_s)
            .chain(&self.vapor_flows_mol_s)
            .chain(self.liquid_compositions.iter().flatten())
            .chain(self.vapor_compositions.iter().flatten())
            .chain(&self.light_liquid_composition)
            .chain(&self.heavy_liquid_composition)
            .copied()
            .chain([
                self.light_liquid_mol_s,
                self.heavy_liquid_mol_s,
                self.condenser_duty_w,
                self.reboiler_duty_w,
            ])
            .chain(self.packed_height_m)
            .chain(self.stage_liquid_splits.iter().flatten().flat_map(|s| {
                s.light_composition
                    .iter()
                    .chain(&s.heavy_composition)
                    .copied()
                    .chain([s.light_mol_s, s.heavy_mol_s])
            }))
            .chain(
                self.sizing
                    .as_ref()
                    .and_then(|sizing| match sizing {
                        ThreePhaseColumnSizing::Screened(screen) => Some(screen.numbers()),
                        ThreePhaseColumnSizing::Unavailable { .. } => None,
                    })
                    .into_iter()
                    .flatten(),
            )
    }
}

impl From<&flowsheet_core::units::multiphase::ThreePhaseColumnResult> for ThreePhaseColumnProfile {
    fn from(r: &flowsheet_core::units::multiphase::ThreePhaseColumnResult) -> Self {
        Self {
            stage_temperatures_k: r.stage_temperatures_k.clone(),
            liquid_flows_mol_s: r.liquid_flows_mol_s.clone(),
            vapor_flows_mol_s: r.vapor_flows_mol_s.clone(),
            liquid_compositions: r.liquid_compositions.clone(),
            vapor_compositions: r.vapor_compositions.clone(),
            light_liquid_mol_s: r.light_liquid_mol_s,
            light_liquid_composition: r.light_liquid_composition.clone(),
            heavy_liquid_mol_s: r.heavy_liquid_mol_s,
            heavy_liquid_composition: r.heavy_liquid_composition.clone(),
            light_refluxed: r.light_refluxed,
            condenser_duty_w: r.condenser_duty_w,
            reboiler_duty_w: r.reboiler_duty_w,
            packed_height_m: r.packed_height_m,
            iterations: r.iterations,
            stage_phase_counts: r.stage_phase_counts.clone(),
            sizing: r.sizing.clone(),
            stage_liquid_splits: r
                .stage_liquid_splits
                .iter()
                .map(|s| {
                    s.as_ref().map(|s| StageLiquidSplitProfile {
                        light_mol_s: s.light_mol_s,
                        light_composition: s.light_composition.clone(),
                        heavy_mol_s: s.heavy_mol_s,
                        heavy_composition: s.heavy_composition.clone(),
                    })
                })
                .collect(),
        }
    }
}

/// Saved stage profile of a liquid–liquid extractor (#189), stages from the
/// feed end (extract outlet) to the solvent end (raffinate outlet).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquidExtractorProfile {
    pub stage_temperatures_k: Vec<f64>,
    pub extract_flows_mol_s: Vec<f64>,
    pub raffinate_flows_mol_s: Vec<f64>,
    pub extract_compositions: Vec<Vec<f64>>,
    pub raffinate_compositions: Vec<Vec<f64>>,
    /// The raffinate (feed) phase is the heavier liquid: the feed enters at the top.
    pub feed_is_heavy: bool,
    /// Duty holding an isothermal column, W, positive into the unit.
    pub duty_w: f64,
    pub packed_height_m: Option<f64>,
    pub iterations: usize,
    /// Preliminary contact-section sizing, if requested and available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<flowsheet_core::units::multiphase::ExtractorSizingEstimate>,
}

impl LiquidExtractorProfile {
    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.stage_temperatures_k
            .iter()
            .chain(&self.extract_flows_mol_s)
            .chain(&self.raffinate_flows_mol_s)
            .chain(self.extract_compositions.iter().flatten())
            .chain(self.raffinate_compositions.iter().flatten())
            .copied()
            .chain([self.duty_w])
            .chain(self.packed_height_m)
            .chain(self.sizing.iter().flat_map(|estimate| estimate.numbers()))
    }
}

impl From<&flowsheet_core::units::multiphase::LiquidExtractorResult> for LiquidExtractorProfile {
    fn from(r: &flowsheet_core::units::multiphase::LiquidExtractorResult) -> Self {
        Self {
            stage_temperatures_k: r.stage_temperatures_k.clone(),
            extract_flows_mol_s: r.extract_flows_mol_s.clone(),
            raffinate_flows_mol_s: r.raffinate_flows_mol_s.clone(),
            extract_compositions: r.extract_compositions.clone(),
            raffinate_compositions: r.raffinate_compositions.clone(),
            feed_is_heavy: r.feed_is_heavy,
            duty_w: r.duty_w,
            packed_height_m: r.packed_height_m,
            iterations: r.iterations,
            sizing: r.sizing.clone(),
        }
    }
}

/// Saved ideal nozzle estimate for the specified relief load.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReliefNozzleEstimate {
    /// Ideal nozzle throat area in m².
    pub ideal_throat_area_m2: f64,
    /// Maximum absolute back pressure for ideal choking, Pa.
    pub critical_back_pressure_pa: f64,
    /// Whether the nozzle throat was subsonic. Older results were choked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subcritical: bool,
}

/// Saved isentropic-efficiency stage of a rotating machine. Powers are W,
/// positive into the fluid (negative for an expander).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotatingStageResult {
    pub inlet_pressure_pa: f64,
    pub outlet_pressure_pa: f64,
    pub isentropic_outlet_temperature_k: f64,
    pub outlet_temperature_k: f64,
    pub isentropic_power_w: f64,
    pub power_w: f64,
}

/// Saved performance of a pump, compressor, expander or multistage
/// compressor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotatingPerformance {
    pub efficiency: f64,
    pub stages: Vec<RotatingStageResult>,
    /// Heat removed by all intercoolers, W.
    pub intercooler_duty_w: f64,
    /// Pumps: hydraulic quantities on the engineering liquid density (#228).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pump_hydraulics: Option<PumpHydraulicsResult>,
    /// Optional multistage compressor FEL screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor_sizing: Option<CompressorSizingResult>,
    /// Expander FEL estimates or a reason they are unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expander_sizing: Option<ExpanderSizingResult>,
}

/// Saved expander sizing at one design point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExpanderSizingResult {
    Calculated {
        inlet_temperature_k: f64,
        inlet_pressure_pa: f64,
        inlet_capacity_m3_s: f64,
        shaft_rating_w: f64,
        generator_rating_w: f64,
        property_domain_unassessed: bool,
    },
    Unavailable {
        reason: String,
    },
}

impl ExpanderSizingResult {
    fn numbers(&self) -> Option<[f64; 5]> {
        match *self {
            Self::Calculated {
                inlet_temperature_k,
                inlet_pressure_pa,
                inlet_capacity_m3_s,
                shaft_rating_w,
                generator_rating_w,
                ..
            } => Some([
                inlet_temperature_k,
                inlet_pressure_pa,
                inlet_capacity_m3_s,
                shaft_rating_w,
                generator_rating_w,
            ]),
            Self::Unavailable { .. } => None,
        }
    }
}

impl From<&flowsheet_core::units::rotating::ExpanderSizing> for ExpanderSizingResult {
    fn from(sizing: &flowsheet_core::units::rotating::ExpanderSizing) -> Self {
        use flowsheet_core::units::rotating::ExpanderSizing;
        match sizing {
            ExpanderSizing::Calculated(v) => Self::Calculated {
                inlet_temperature_k: v.inlet_temperature_k,
                inlet_pressure_pa: v.inlet_pressure_pa,
                inlet_capacity_m3_s: v.inlet_capacity_m3_s,
                shaft_rating_w: v.shaft_rating_w,
                generator_rating_w: v.generator_rating_w,
                property_domain_unassessed: v.property_domain_unassessed,
            },
            ExpanderSizing::Unavailable(reason) => Self::Unavailable {
                reason: reason.clone(),
            },
        }
    }
}

/// Saved pump hydraulics (#228) at inlet conditions on the engineering
/// liquid density. The shaft power comes from the enthalpy change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PumpHydraulicsResult {
    /// Inlet volumetric flow, m³/s.
    #[serde(default)]
    pub inlet_volumetric_flow_m3_s: Option<f64>,
    /// Differential head Δp/(ρ g), m.
    #[serde(default)]
    pub differential_head_m: Option<f64>,
    /// Hydraulic power V̇ Δp, W.
    #[serde(default)]
    pub hydraulic_power_w: Option<f64>,
    /// NPSH available (p_in − p_bubble)/(ρ g), m, on the package bubble pressure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npsh_available_m: Option<f64>,
    /// Why the NPSH available is missing, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npsh_note: Option<String>,
    /// Inlet engineering density and its basis, or why it is unavailable.
    pub inlet_density: EngineeringDensityResult,
}

impl RotatingPerformance {
    /// Total shaft power, W, positive into the fluid.
    pub fn power_w(&self) -> f64 {
        self.stages.iter().map(|s| s.power_w).sum()
    }

    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [self.efficiency, self.intercooler_duty_w]
            .into_iter()
            .chain(self.stages.iter().flat_map(|s| {
                [
                    s.inlet_pressure_pa,
                    s.outlet_pressure_pa,
                    s.isentropic_outlet_temperature_k,
                    s.outlet_temperature_k,
                    s.isentropic_power_w,
                    s.power_w,
                ]
            }))
            .chain(self.pump_hydraulics.iter().flat_map(|h| {
                [
                    h.inlet_volumetric_flow_m3_s,
                    h.differential_head_m,
                    h.hydraulic_power_w,
                    h.npsh_available_m,
                    h.inlet_density.density_kg_m3,
                ]
                .into_iter()
                .flatten()
            }))
            .chain(
                self.expander_sizing
                    .as_ref()
                    .and_then(ExpanderSizingResult::numbers)
                    .into_iter()
                    .flatten(),
            )
            .chain(
                self.compressor_sizing
                    .iter()
                    .filter_map(|sizing| match sizing {
                        CompressorSizingResult::Calculated(report) => Some(report.numbers()),
                        CompressorSizingResult::Unavailable(_) => None,
                    })
                    .flatten(),
            )
    }
}

impl From<&flowsheet_core::units::rotating::RotatingResult> for RotatingPerformance {
    fn from(r: &flowsheet_core::units::rotating::RotatingResult) -> Self {
        Self {
            efficiency: r.efficiency,
            stages: r
                .stages
                .iter()
                .map(|s| RotatingStageResult {
                    inlet_pressure_pa: s.inlet_pressure_pa,
                    outlet_pressure_pa: s.outlet_pressure_pa,
                    isentropic_outlet_temperature_k: s.isentropic_outlet_temperature_k,
                    outlet_temperature_k: s.outlet_temperature_k,
                    isentropic_power_w: s.isentropic_power_w,
                    power_w: s.power_w,
                })
                .collect(),
            intercooler_duty_w: r.intercooler_duty_w,
            expander_sizing: r.expander_sizing.as_ref().map(Into::into),
            compressor_sizing: r.compressor_sizing.clone(),
            pump_hydraulics: r.pump_hydraulics.as_ref().map(|h| {
                use flowsheet_core::units::rotating::PumpHydraulics;
                match h {
                    PumpHydraulics::Calculated(v) => PumpHydraulicsResult {
                        inlet_volumetric_flow_m3_s: Some(v.inlet_volumetric_flow_m3_s),
                        differential_head_m: Some(v.differential_head_m),
                        hydraulic_power_w: Some(v.hydraulic_power_w),
                        npsh_available_m: v.npsh_available_m.as_ref().ok().copied(),
                        npsh_note: v
                            .npsh_available_m
                            .as_ref()
                            .err()
                            .map(|e| format!("unavailable: {e}")),
                        inlet_density: EngineeringDensityResult {
                            density_kg_m3: Some(v.inlet_density_kg_m3),
                            basis: v.density_basis.clone(),
                            validity: Some(validity_label(v.density_validity).into()),
                            pressure_corrected: None,
                        },
                    },
                    PumpHydraulics::Unavailable(reason) => PumpHydraulicsResult {
                        inlet_volumetric_flow_m3_s: None,
                        differential_head_m: None,
                        hydraulic_power_w: None,
                        npsh_available_m: None,
                        npsh_note: None,
                        inlet_density: EngineeringDensityResult {
                            density_kg_m3: None,
                            basis: format!("unavailable: {reason}"),
                            validity: None,
                            pressure_corrected: None,
                        },
                    },
                }
            }),
        }
    }
}

/// External material contribution, positive flow into the unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialExchangeResult {
    pub molar_flow_mol_s: f64,
    /// Signed molar flow of each component in package order.
    pub component_flows_mol_s: Vec<f64>,
    /// Enthalpy carried by the signed flow, on the package reference.
    pub enthalpy_flow_w: f64,
}

/// Result of one energy stream (#171, format version 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnergyStreamResult {
    /// Fingerprint of both connected units when calculated.
    pub fingerprint: Fingerprint,
    /// Duty in W, positive in the stream direction (into the destination
    /// unit, out of the source unit).
    pub duty_w: f64,
}

/// Closure evidence for a successful cyclic network calculation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecycleResult {
    pub iterations: usize,
    pub max_scaled_residual: f64,
    /// Stream identifier and scaled closure residual, in identifier order.
    pub tears: Vec<(u64, f64)>,
    /// Absent on results saved before the solver recorded the final update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solver: Option<flowsheet_core::RecycleSolver>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallbacks: Vec<flowsheet_core::RecycleSolver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<flowsheet_core::RecycleSolver>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before_acceleration: bool,
    /// Full balance and closure checks accepted the material prediction.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reduced_start: bool,
    /// The coupled separator predictor was tried and the solve recovered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub separator_recovery: bool,
}

/// Snapshot of one successful flowsheet calculation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultSet {
    /// Closure evidence for cyclic networks; absent for older or acyclic results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recycle: Option<RecycleResult>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub block_recycles: BTreeMap<u64, flowsheet_core::BlockConvergence>,
    /// Engine, model and data identity that produced the values.
    pub provenance: Provenance,
    /// Completion time, seconds since the Unix epoch (UTC).
    pub solved_at_unix_s: u64,
    /// Unit identifiers in calculation order.
    #[serde(with = "ids::list")]
    pub order: Vec<UnitId>,
    /// Per-unit results.
    #[serde(with = "ids::map")]
    pub units: BTreeMap<UnitId, UnitResult>,
    /// Per-stream results.
    #[serde(with = "ids::map")]
    pub streams: BTreeMap<StreamId, StreamResult>,
    /// Per-energy-stream results (format version 4); absent in older files.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "ids::map")]
    pub energy_streams: BTreeMap<StreamId, EnergyStreamResult>,
}

impl ResultSet {
    /// Converts a successful calculation. `fingerprints` must describe the
    /// inputs that were solved, not later edits.
    pub fn from_calculation(
        calc: &Calculation,
        fs: &Flowsheet,
        fingerprints: &Fingerprints,
        provenance: Provenance,
        solved_at_unix_s: u64,
    ) -> Self {
        let units = calc
            .units
            .iter()
            .filter_map(|(id, u)| {
                Some((
                    *id,
                    UnitResult {
                        provenance: None,
                        package_id: None,
                        fingerprint: *fingerprints.units.get(id)?,
                        duty_w: u.duty_w,
                        transferred_duty_w: u.transferred_duty_w,
                        exchanger_zone_pinch: u.exchanger_zone_pinch.map(Into::into),
                        heat_exchanger_sizing: None,
                        material_exchange: u.material_exchange.as_ref().map(|x| {
                            MaterialExchangeResult {
                                molar_flow_mol_s: x.molar_flow_mol_s,
                                component_flows_mol_s: x.component_flows_mol_s.clone(),
                                enthalpy_flow_w: x.enthalpy_flow_w,
                            }
                        }),
                        shortcut_column: u.shortcut_column.as_ref().map(Into::into),
                        distillation_column: u.distillation_column.as_ref().map(Into::into),
                        absorber: u.absorber.as_ref().map(Into::into),
                        liquid_extractor: u.liquid_extractor.as_ref().map(Into::into),
                        three_phase_column: u.three_phase_column.as_ref().map(Into::into),
                        three_phase_separator_sizing: u.three_phase_separator_sizing.clone(),
                        decanter_sizing: u.decanter_sizing.clone(),
                        rotating: u.rotating.as_ref().map(Into::into),
                        relief_valve: u.relief_valve.map(|r| ReliefNozzleEstimate {
                            ideal_throat_area_m2: r.ideal_throat_area_m2,
                            critical_back_pressure_pa: r.critical_back_pressure_pa,
                            subcritical: r.subcritical,
                        }),
                        separator_sizing: None,
                        tank_sizing: u.tank_sizing.clone(),
                        fired_heater_sizing: u.fired_heater_sizing,
                        conversion_reactor_sizing: None,
                        yield_reactor_sizing: None,
                        batch_sizing: u.batch_sizing.clone(),
                        calcium_looping: u.calcium_looping.map(Into::into),
                        calcium_stage: u.calcium_stage.map(Into::into),
                        solids_separation: u.solids_separation.as_ref().map(Into::into),
                        granulation: u.granulation.map(|g| GranulationPerformance {
                            residence_s: g.residence_s,
                            count_ratio: g.count_ratio,
                        }),
                        crystallization: u.crystallization.map(|c| CrystallizationPerformance {
                            mother_liquor_kcl_mass_fraction: c.mother_liquor_kcl_mass_fraction,
                            new_crystals_kg_s: c.new_crystals_kg_s,
                            dry_seed_feed_kg_s: c.dry_seed_feed_kg_s,
                            seed_diameter_growth_m: c.seed_diameter_growth_m,
                        }),
                        spreadsheet: u.spreadsheet.as_ref().map(|cells| {
                            cells
                                .iter()
                                .map(|(address, result)| {
                                    (
                                        address.to_string(),
                                        result.map_err(|error| error.to_string()),
                                    )
                                })
                                .collect()
                        }),
                        equation_values: u.equation_values.clone(),
                        adjust: u.adjust.map(|r| AdjustSolution {
                            input: r.input,
                            measured: r.measured,
                            residual: r.residual,
                            evaluations: r.evaluations,
                        }),
                        balance_solve: u.balance_solve.map(|r| BalanceSolution {
                            input_mol_s: r.input_mol_s,
                            residual_mol_s: r.residual_mol_s,
                            evaluations: r.evaluations,
                        }),
                        control_valve_sizing: None,
                        warnings: u.warnings.clone(),
                        max_scaled_component_residual: u
                            .balance
                            .as_ref()
                            .map(|b| b.max_scaled_component_residual),
                        particle_balance: u
                            .balance
                            .as_ref()
                            .filter(|b| !b.particle_residuals.is_empty())
                            .map(|b| ParticleBalanceResult {
                                max_scaled_residual: b.max_scaled_particle_residual,
                                populations: b
                                    .particle_residuals
                                    .iter()
                                    .map(|p| ParticleResidualResult {
                                        name: p.name.clone(),
                                        mesh_edges_m: p.mesh_edges_m.clone(),
                                        dry_kg_s: p.dry_kg_s.clone(),
                                        retained_liquid_kg_s: p.retained_liquid_kg_s.clone(),
                                    })
                                    .collect(),
                            }),
                        scaled_energy_residual: u
                            .balance
                            .as_ref()
                            .map(|b| b.scaled_energy_residual),
                        audit_residuals: u
                            .balance
                            .as_ref()
                            .filter(|_| {
                                fs.unit(*id).is_some_and(|unit| {
                                    unit.kind == flowsheet_core::UnitKind::Balance
                                })
                            })
                            .map(|b| AuditResiduals {
                                component_flows_mol_s: b.component_residuals_mol_s.clone(),
                                energy_w: b.energy_residual_w,
                            }),
                        reaction: u
                            .balance
                            .as_ref()
                            .and_then(|b| b.reaction.as_ref())
                            .map(|r| ReactionResult {
                                reaction_names: fs.unit(*id).map_or_else(Vec::new, |unit| {
                                    fs.reactions().names_for(&unit.spec)
                                }),
                                extents_mol_s: r.terms.extents_mol_s.clone(),
                                generation_mol_s: r.terms.generation_mol_s.clone(),
                                standard_reaction_enthalpy_w: r.terms.standard_reaction_enthalpy_w,
                                mass_residual_kg_s: r.mass_residual_kg_s,
                                details: Some(ReactorDetails {
                                    reactions: r
                                        .terms
                                        .details
                                        .iter()
                                        .map(|detail| ReactionDetail {
                                            standard_enthalpy_j_mol: detail
                                                .standard_enthalpy_j_mol
                                                .is_finite()
                                                .then_some(detail.standard_enthalpy_j_mol),
                                            key_reactant: detail.key_reactant.clone(),
                                            key_conversion: detail.key_conversion,
                                        })
                                        .collect(),
                                    components: r
                                        .component_flows
                                        .iter()
                                        .map(|flow| ReactionComponentFlow {
                                            component: flow.component.clone(),
                                            inlet_mol_s: flow.inlet_mol_s,
                                            outlet_mol_s: flow.outlet_mol_s,
                                        })
                                        .collect(),
                                    max_scaled_element_residual: r.max_scaled_element_residual,
                                }),
                            }),
                    },
                ))
            })
            .collect();
        let streams = calc
            .streams
            .iter()
            .filter_map(|(id, s)| Some((*id, stream_result(s, fingerprints.stream(fs, *id)?))))
            .collect();
        let energy_streams = calc
            .energy_streams
            .iter()
            .filter_map(|(id, e)| {
                Some((
                    *id,
                    EnergyStreamResult {
                        fingerprint: fingerprints.stream(fs, *id)?,
                        duty_w: e.duty_w,
                    },
                ))
            })
            .collect();
        Self {
            recycle: calc.recycle.as_ref().map(|r| RecycleResult {
                iterations: r.iterations,
                max_scaled_residual: r.max_scaled_residual,
                tears: r.tear_residuals.iter().map(|(id, r)| (id.0, *r)).collect(),
                solver: Some(r.solver),
                fallbacks: r.fallbacks.clone(),
                requested: Some(r.requested),
                before_acceleration: r.before_acceleration,
                reduced_start: r.reduced_start,
                separator_recovery: r.separator_recovery,
            }),
            block_recycles: calc.block_recycles.clone(),
            provenance,
            solved_at_unix_s,
            order: calc.order.clone(),
            units,
            streams,
            energy_streams,
        }
    }

    /// Adds the package's engineering liquid density (#228) to the liquid
    /// phases of every stored stream, and the engineering liquid volumetric
    /// flow. Packages without the capability leave both absent; liquid
    /// phases outside its domain record why the density is unavailable.
    pub fn attach_engineering_liquid_densities(
        &mut self,
        calc: &Calculation,
        package: &dyn FlowsheetPackage,
    ) {
        self.attach_liquid_densities(calc, |_| package);
    }

    pub(crate) fn attach_cutter_results(
        &mut self,
        calc: &Calculation,
        packages: &PreparedPackageLibrary<'_>,
    ) {
        let reference_id =
            |p: &PreparedPackage| p.package().stream_cutter_model().map(|(_, r)| r.identifier);
        self.provenance.caloric_reference = reference_id(packages.default);
        let provenance = |package: &PreparedPackage| {
            let mut provenance = package.provenance().clone();
            provenance.caloric_reference = reference_id(package);
            provenance
        };
        for (id, unit) in &mut self.units {
            if let Some(package) = calc
                .unit_package(*id)
                .filter(|id| *id != PackageId::DEFAULT)
            {
                unit.provenance = Some(provenance(packages.for_unit(calc, *id)));
                unit.package_id = (package != PackageId::LEGACY_ALTERNATE).then_some(package);
            }
        }
        for (id, stream) in &mut self.streams {
            stream.upstream_package_id = calc.stream_package_transition(*id).map(|t| t.source);
            if let Some(package) = calc
                .stream_package(*id)
                .filter(|id| *id != PackageId::DEFAULT)
            {
                stream.provenance = Some(provenance(packages.for_stream(calc, *id)));
                stream.package_id = (package != PackageId::LEGACY_ALTERNATE).then_some(package);
            }
        }
        self.attach_liquid_densities(calc, |id| packages.for_stream(calc, id).package());
    }

    pub(crate) fn attach_conversion_reactor_sizing(
        &mut self,
        calc: &Calculation,
        fs: &Flowsheet,
        packages: &PreparedPackageLibrary<'_>,
    ) {
        for unit in fs.units() {
            let UnitSpec::ConversionReactor {
                sizing: Some(sizing),
                ..
            } = unit.spec
            else {
                continue;
            };
            let Some(result) = self.units.get_mut(&unit.id) else {
                continue;
            };
            let stream = fs
                .stream_at(PortRef::new(unit.id, sizing.reference.port()))
                .and_then(|stream| calc.streams.get(&stream.id));
            let package = packages.for_unit(calc, unit.id);
            result.conversion_reactor_sizing = Some(sizing.estimate(stream, package.package()));
        }
    }

    fn attach_liquid_densities<'a>(
        &mut self,
        calc: &Calculation,
        package_for: impl Fn(StreamId) -> &'a dyn FlowsheetPackage,
    ) {
        for (id, stream) in &calc.streams {
            let (Some(result), Some(state)) = (self.streams.get_mut(id), &stream.state) else {
                continue;
            };
            let Some(stored) = result.state.as_mut() else {
                continue;
            };
            let package = package_for(*id);
            let densities =
                flowsheet_core::liquid_volume::phase_engineering_densities(package, state);
            let phases = state
                .phases
                .iter()
                .zip(densities)
                .filter(|(p, _)| p.phase_fraction > 0.0)
                .map(|(_, d)| d);
            for (phase, density) in stored.phases.iter_mut().zip(phases) {
                phase.engineering_liquid_density = match density {
                    Some(Err(thermo_types::CalculationError::UnsupportedCapability(_))) | None => {
                        None
                    }
                    Some(d) => Some(EngineeringDensityResult::from_evaluation(&d)),
                };
            }
            result.engineering_liquid_volume_flow_m3_s = stream
                .engineering_liquid_volume_flow_m3_s(package)
                .ok()
                .flatten();
        }
    }

    /// Discards values that were stale before traversing history and would
    /// otherwise become current again. Unaffected results keep their currency,
    /// and results with a mismatched fingerprint can still be shown as stale.
    pub fn discard_revalidated(
        &mut self,
        old_fs: &Flowsheet,
        old: &Fingerprints,
        new_fs: &Flowsheet,
        new: &Fingerprints,
    ) {
        let count = self.units.len() + self.streams.len() + self.energy_streams.len();
        self.units.retain(|id, result| {
            if old.valve_sizing.get(id) != new.valve_sizing.get(id) {
                result.control_valve_sizing = None;
            }
            old.units.get(id) == Some(&result.fingerprint)
                || new.units.get(id) != Some(&result.fingerprint)
        });
        self.order.retain(|id| self.units.contains_key(id));
        let retain_stream = |id, fingerprint| {
            old.stream(old_fs, id) == Some(fingerprint)
                || new.stream(new_fs, id) != Some(fingerprint)
        };
        self.streams
            .retain(|&id, result| retain_stream(id, result.fingerprint));
        self.energy_streams
            .retain(|&id, result| retain_stream(id, result.fingerprint));
        if self.units.len() + self.streams.len() + self.energy_streams.len() != count {
            self.recycle = None;
            self.block_recycles.clear();
        }
    }

    /// Currency of a unit result against the current fingerprints.
    pub fn unit_currency(&self, id: UnitId, current: &Fingerprints) -> Currency {
        match self.units.get(&id) {
            None => Currency::Missing,
            Some(r) if current.units.get(&id) == Some(&r.fingerprint) => Currency::Current,
            Some(_) => Currency::Stale,
        }
    }

    /// Currency of a stream result against the current fingerprints. A
    /// stream that no longer exists has no result.
    pub fn stream_currency(
        &self,
        fs: &Flowsheet,
        id: StreamId,
        current: &Fingerprints,
    ) -> Currency {
        let stored = self
            .streams
            .get(&id)
            .map(|r| r.fingerprint)
            .or_else(|| self.energy_streams.get(&id).map(|r| r.fingerprint));
        match stored {
            _ if fs.stream(id).is_none() => Currency::Missing,
            None => Currency::Missing,
            Some(fp) if current.stream(fs, id) == Some(fp) => Currency::Current,
            Some(_) => Currency::Stale,
        }
    }

    /// Describes the first stored number that is NaN or infinite, if any.
    /// JSON cannot represent such numbers, so they must not be saved.
    pub(crate) fn first_non_finite(&self) -> Option<String> {
        let bad = |v: f64| !v.is_finite();
        let opt = |v: Option<f64>| v.is_some_and(bad);
        if let Some(r) = &self.recycle
            && (bad(r.max_scaled_residual) || r.tears.iter().any(|(_, v)| bad(*v)))
        {
            return Some("recycle closure result".into());
        }
        if self.block_recycles.values().any(|r| {
            r.tears.iter().any(|(_, v)| bad(*v))
                || r.residual_history.iter().flatten().copied().any(bad)
        }) {
            return Some("block recycle closure result".into());
        }
        for (id, u) in &self.units {
            if bad(u.duty_w)
                || u.calcium_looping.is_some_and(|r| r.numbers().any(bad))
                || u.granulation
                    .is_some_and(|g| !g.residence_s.is_finite() || !g.count_ratio.is_finite())
                || u.crystallization.is_some_and(|c| {
                    !c.new_crystals_kg_s.is_finite()
                        || !c.dry_seed_feed_kg_s.is_finite()
                        || c.mother_liquor_kcl_mass_fraction
                            .is_some_and(|w| !w.is_finite())
                        || c.seed_diameter_growth_m.is_some_and(|d| !d.is_finite())
                })
                || u.solids_separation.as_ref().is_some_and(|r| {
                    opt(r.dry_recovery_fraction)
                        || r.constituent_recovery_fractions.values().copied().any(opt)
                        || r.dry_collection
                            .as_ref()
                            .is_some_and(|r| r.numbers().any(bad))
                        || r.wet_collection
                            .as_ref()
                            .is_some_and(|r| r.numbers().any(bad))
                })
                || opt(u.transferred_duty_w)
                || matches!(&u.yield_reactor_sizing, Some(YieldReactorSizingResult::Estimated(r))
                    if r.numbers().any(bad))
                || u.adjust
                    .is_some_and(|r| [r.input, r.measured, r.residual].into_iter().any(bad))
                || u.balance_solve
                    .is_some_and(|r| bad(r.input_mol_s) || bad(r.residual_mol_s))
                || u.exchanger_zone_pinch
                    .is_some_and(|p| bad(p.temperature_difference_k) || bad(p.duty_fraction))
                || u.heat_exchanger_sizing
                    .as_ref()
                    .is_some_and(|r| r.as_ref().is_ok_and(|r| r.numbers().into_iter().any(bad)))
                || u.spreadsheet.as_ref().is_some_and(|cells| {
                    cells
                        .values()
                        .any(|result| result.as_ref().is_ok_and(|&v| bad(v)))
                })
                || u.equation_values
                    .as_ref()
                    .is_some_and(|values| values.values().copied().any(bad))
                || u.material_exchange.as_ref().is_some_and(|x| {
                    bad(x.molar_flow_mol_s)
                        || bad(x.enthalpy_flow_w)
                        || x.component_flows_mol_s.iter().copied().any(bad)
                })
                || u.shortcut_column
                    .as_ref()
                    .is_some_and(|r| r.numbers().any(bad))
                || u.distillation_column.as_ref().is_some_and(|r| {
                    bad(r.condenser_duty_w)
                        || bad(r.reboiler_duty_w)
                        || opt(r.packed_height_m)
                        || matches!(
                            r.sizing.as_ref(),
                            Some(flowsheet_core::units::columns::DistillationSizingResult::Estimated { estimate })
                                if estimate.numbers().into_iter().any(bad)
                        )
                        || r.stage_temperatures_k.iter().copied().any(bad)
                        || r.stage_pressures_pa.iter().copied().any(bad)
                        || r.pump_around_duties_w.iter().copied().any(bad)
                        || r.side_strippers.iter().flat_map(|s| s.numbers()).any(bad)
                        || r.petroleum_sizing
                            .as_ref()
                            .is_some_and(|s| s.numbers().any(bad))
                        || [
                            r.distillate_mol_s,
                            r.reflux_mol_s,
                            r.bottoms_mol_s,
                            r.boilup_mol_s,
                        ]
                        .into_iter()
                        .any(opt)
                        || r.product_curves.iter().any(|c| c.numbers().any(bad))
                })
                || u.absorber.as_ref().is_some_and(|r| {
                    opt(r.packed_height_m) || r.stage_temperatures_k.iter().copied().any(bad)
                })
                || u.liquid_extractor
                    .as_ref()
                    .is_some_and(|r| r.numbers().any(bad))
                || u.three_phase_column
                    .as_ref()
                    .is_some_and(|r| r.numbers().any(bad))
                || u.three_phase_separator_sizing
                    .as_ref()
                    .is_some_and(|r| r.numbers().any(bad))
                || u.decanter_sizing
                    .as_ref()
                    .is_some_and(|r| r.as_ref().is_ok_and(|estimate| estimate.numbers().any(bad)))
                || u.rotating.as_ref().is_some_and(|r| r.numbers().any(bad))
                || u.relief_valve.is_some_and(|r| {
                    bad(r.ideal_throat_area_m2) || bad(r.critical_back_pressure_pa)
                })
                || u.separator_sizing
                    .as_ref()
                    .is_some_and(|r| r.numbers().any(bad))
                || matches!(&u.tank_sizing, Some(TankSizing::Calculated(r)) if r.numbers().any(bad))
                || u.fired_heater_sizing.is_some_and(|r| {
                    bad(r.design_absorbed_duty_w)
                        || bad(r.fired_input_w)
                        || bad(r.exposed_surface_m2)
                        || opt(r.fuel_mass_flow_kg_s)
                })
                || u.control_valve_sizing.as_ref().is_some_and(|r| {
                    r.basis
                        .as_ref()
                        .is_some_and(|basis| basis.numbers().into_iter().any(bad))
                        || r.outcome
                            .as_ref()
                            .is_ok_and(|estimate| estimate.numbers().any(bad))
                })
                || match u.batch_sizing {
                    Some(BatchSizingResult::Estimated {
                        cycle_time_s,
                        fill_fraction,
                        average_inlet_mol_s,
                        charge_mol_per_vessel,
                        peak_m3_per_mol_charged,
                        peak_occupied_volume_m3_per_vessel,
                        minimum_internal_volume_m3_per_vessel,
                        peak_source,
                        ..
                    }) => {
                        [
                            cycle_time_s,
                            fill_fraction,
                            average_inlet_mol_s,
                            charge_mol_per_vessel,
                            peak_m3_per_mol_charged,
                            peak_occupied_volume_m3_per_vessel,
                            minimum_internal_volume_m3_per_vessel,
                        ]
                        .into_iter()
                        .any(bad)
                            || matches!(
                                peak_source,
                                BatchPeakSource::ReactionSample { reaction_elapsed_s } if bad(reaction_elapsed_s)
                            )
                    }
                    _ => false,
                }
                || opt(u.max_scaled_component_residual)
                || u.calcium_stage
                    .is_some_and(|r| r.numbers().into_iter().any(bad))
                || u.particle_balance.as_ref().is_some_and(|r| {
                    bad(r.max_scaled_residual)
                        || r.populations
                            .iter()
                            .flat_map(ParticleResidualResult::numbers)
                            .any(bad)
                })
                || opt(u.scaled_energy_residual)
                || u.audit_residuals.as_ref().is_some_and(|r| {
                    bad(r.energy_w) || r.component_flows_mol_s.iter().any(|v| bad(*v))
                })
                || u.reaction.as_ref().is_some_and(|r| {
                    bad(r.standard_reaction_enthalpy_w)
                        || bad(r.mass_residual_kg_s)
                        || r.extents_mol_s
                            .iter()
                            .chain(&r.generation_mol_s)
                            .any(|v| bad(*v))
                        || r.details.as_ref().is_some_and(|details| {
                            bad(details.max_scaled_element_residual)
                                || details.reactions.iter().any(|reaction| {
                                    opt(reaction.standard_enthalpy_j_mol)
                                        || opt(reaction.key_conversion)
                                })
                                || details
                                    .components
                                    .iter()
                                    .any(|flow| bad(flow.inlet_mol_s) || bad(flow.outlet_mol_s))
                        })
                })
            {
                return Some(format!("result of unit {id}"));
            }
        }
        for (id, e) in &self.energy_streams {
            if bad(e.duty_w) {
                return Some(format!("result of energy stream {id}"));
            }
        }
        for (id, s) in &self.streams {
            let state_bad = s.state.as_ref().is_some_and(|t| {
                [
                    t.temperature_k,
                    t.pressure_pa,
                    t.enthalpy_j_mol,
                    t.entropy_j_mol_k,
                    t.max_ln_fugacity_residual,
                ]
                .into_iter()
                .any(bad)
                    || opt(t.vapor_fraction)
                    || t.mole_fractions.iter().any(|v| bad(*v))
                    || t.phases.iter().any(|p| {
                        [
                            p.fraction,
                            p.density_kg_m3,
                            p.compressibility,
                            p.enthalpy_j_mol,
                            p.entropy_j_mol_k,
                        ]
                        .into_iter()
                        .any(bad)
                            || opt(p.cp_j_mol_k)
                            || opt(p.cv_j_mol_k)
                            || opt(p.speed_of_sound_m_s)
                            || opt(p.dynamic_viscosity_pa_s)
                            || opt(p.thermal_conductivity_w_m_k)
                            || p.engineering_liquid_density
                                .as_ref()
                                .is_some_and(|d| opt(d.density_kg_m3))
                            || opt(p.surface_tension_n_m)
                            || p.mole_fractions.iter().any(|v| bad(*v))
                    })
            });
            if bad(s.molar_flow_mol_s)
                || bad(s.mass_flow_kg_s)
                || opt(s.enthalpy_flow_w)
                || s.particle_populations
                    .iter()
                    .flat_map(ParticlePopulationResult::numbers)
                    .any(bad)
                || opt(s.engineering_liquid_volume_flow_m3_s)
                || state_bad
            {
                return Some(format!("result of stream {id}"));
            }
        }
        None
    }

    /// Describes the first stored component array with a
    /// component count different from the package, if any.
    pub(crate) fn first_component_mismatch(
        &self,
        default: &PackageSelection,
        library: &ProjectPackageLibrary,
    ) -> Option<String> {
        let count = |id: Option<PackageId>| {
            id.and_then(|id| library.get(&id))
                .map_or(default.components.len(), |entry| {
                    entry.selection.components.len()
                })
        };
        for (id, u) in &self.units {
            let components = count(u.package_id);
            if let Some(r) = &u.audit_residuals
                && r.component_flows_mol_s.len() != components
            {
                return Some(format!(
                    "stored balance audit of unit {id} has {} residuals for {components} components",
                    r.component_flows_mol_s.len(),
                ));
            }
            if let Some(r) = &u.reaction
                && r.generation_mol_s.len() != components
            {
                return Some(format!(
                    "stored reaction result of unit {id} has {} generation values for {components} components",
                    r.generation_mol_s.len()
                ));
            }
            if let Some(r) = &u.reaction
                && let Some(details) = &r.details
                && (details.components.len() != components
                    || details.reactions.len() != r.extents_mol_s.len())
            {
                return Some(format!(
                    "stored reaction details of unit {id} do not match its components or extents"
                ));
            }
            if let Some(x) = &u.material_exchange
                && x.component_flows_mol_s.len() != components
            {
                return Some(format!(
                    "stored material exchange of unit {id} has {} flows for {components} components",
                    x.component_flows_mol_s.len()
                ));
            }
        }
        for (id, s) in &self.streams {
            let Some(state) = &s.state else { continue };
            let components = count(s.package_id);
            if state.mole_fractions.len() != components {
                return Some(format!(
                    "stored result of stream {id} has {} mole fractions for {components} components",
                    state.mole_fractions.len()
                ));
            }
            if let Some(p) = state
                .phases
                .iter()
                .find(|p| p.mole_fractions.len() != components)
            {
                return Some(format!(
                    "stored {} phase result of stream {id} has {} mole fractions for {components} components",
                    p.label,
                    p.mole_fractions.len()
                ));
            }
        }
        None
    }

    /// Drop results whose package identity would be lost on save or reused.
    /// The implicit alternate and the default share a component roster.
    pub fn retain_packages(&mut self, keep: impl Fn(PackageId) -> bool) {
        let available = |id: Option<PackageId>| {
            id.is_none_or(|id| {
                matches!(id, PackageId::DEFAULT | PackageId::LEGACY_ALTERNATE) || keep(id)
            })
        };
        let count = self.units.len() + self.streams.len();
        self.units.retain(|_, unit| available(unit.package_id));
        self.streams.retain(|_, stream| {
            available(stream.package_id) && available(stream.upstream_package_id)
        });
        if self.units.len() + self.streams.len() != count {
            self.order.retain(|id| self.units.contains_key(id));
            self.recycle = None;
            self.block_recycles.clear();
        }
    }

    /// Removes entries for units and streams that no longer exist.
    pub fn retain_existing(&mut self, fs: &Flowsheet) {
        self.units.retain(|id, _| fs.unit(*id).is_some());
        self.streams.retain(|id, _| fs.stream(*id).is_some());
        self.energy_streams.retain(|id, _| fs.stream(*id).is_some());
        self.order.retain(|id| fs.unit(*id).is_some());
    }
}

fn stream_result(s: &MaterialStream, fingerprint: Fingerprint) -> StreamResult {
    let mut warnings = Vec::new();
    let state = s.state.as_ref().map(|a| {
        let label = |p: Phase| match p {
            Phase::Vapor => "vapor",
            Phase::Liquid => "liquid",
            Phase::Supercritical => "supercritical",
        };
        let phases: Vec<PhaseResult> = a
            .phases
            .iter()
            .filter(|p| p.phase_fraction > 0.0)
            .map(|p| {
                let validity = match p.state.validity {
                    ValidityStatus::WithinDeclaredDomain => "within declared domain",
                    ValidityStatus::Extrapolated => "extrapolated",
                    ValidityStatus::Unassessed => "unassessed",
                };
                if p.state.validity == ValidityStatus::Extrapolated {
                    warnings.push(format!(
                        "{} phase state is outside the declared model domain (extrapolated).",
                        label(p.phase)
                    ));
                }
                PhaseResult {
                    label: label(p.phase).into(),
                    fraction: p.phase_fraction,
                    mole_fractions: p.composition.clone(),
                    speciation: p.speciation.clone(),
                    density_kg_m3: p.state.mass_density,
                    compressibility: p.state.compressibility,
                    enthalpy_j_mol: p.state.enthalpy,
                    entropy_j_mol_k: p.state.entropy,
                    cp_j_mol_k: Some(p.state.cp),
                    cv_j_mol_k: p.state.cv,
                    speed_of_sound_m_s: p.state.speed_of_sound,
                    dynamic_viscosity_pa_s: p.state.dynamic_viscosity,
                    thermal_conductivity_w_m_k: p.state.thermal_conductivity,
                    surface_tension_n_m: p
                        .state
                        .transport
                        .as_ref()
                        .and_then(|t| t.as_ref().ok())
                        .and_then(|t| t.surface_tension.clone().ok()),
                    transport: p
                        .state
                        .transport
                        .as_ref()
                        .map(|t| TransportResult::from_state(t, p.phase == Phase::Liquid)),
                    validity: validity.into(),
                    nrtl_regression_interval_inferred: p
                        .state
                        .inferred_regression_interval
                        .then_some(true),
                    engineering_liquid_density: None,
                }
            })
            .collect();
        let vapor_fraction =
            (!a.phases.iter().any(|p| p.phase == Phase::Supercritical)).then(|| {
                a.phases
                    .iter()
                    .filter(|p| p.phase == Phase::Vapor)
                    .fold(0.0, |sum, p| sum + p.phase_fraction)
            });
        for d in &a.diagnostics {
            if d.severity == DiagnosticSeverity::Warning {
                warnings.push(format!("{}: {}", d.code, d.message));
            }
        }
        StateResult {
            temperature_k: a.temperature_k,
            pressure_pa: a.pressure_pa,
            mole_fractions: a.mole_fractions.clone(),
            vapor_fraction,
            enthalpy_j_mol: a.enthalpy(),
            entropy_j_mol_k: a.entropy(),
            phases,
            iterations: a.iterations,
            max_ln_fugacity_residual: a.convergence.max_ln_fugacity_residual,
            diagnostics: a
                .diagnostics
                .iter()
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
        }
    });
    StreamResult {
        fingerprint,
        provenance: None,
        package_id: None,
        upstream_package_id: None,
        molar_flow_mol_s: s.molar_flow_mol_s,
        mass_flow_kg_s: s.mass_flow_kg_s(),
        engineering_liquid_volume_flow_m3_s: None,
        state,
        particle_populations: s.particles.iter().map(Into::into).collect(),
        enthalpy_flow_w: (!s.particles.is_empty()).then(|| s.enthalpy_flow_w()),
        warnings,
    }
}

/// Serialization of engine identifiers, which carry no serde support.
pub(crate) mod ids {
    use std::collections::BTreeMap;

    use flowsheet_core::{StreamId, UnitId};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(crate) trait Id: Copy + Ord {
        fn raw(self) -> u64;
        fn from_raw(raw: u64) -> Self;
    }
    impl Id for UnitId {
        fn raw(self) -> u64 {
            self.0
        }
        fn from_raw(raw: u64) -> Self {
            UnitId(raw)
        }
    }
    impl Id for StreamId {
        fn raw(self) -> u64 {
            self.0
        }
        fn from_raw(raw: u64) -> Self {
            StreamId(raw)
        }
    }

    pub(crate) mod map {
        use super::*;

        pub(crate) fn serialize<S: Serializer, K: Id, V: Serialize>(
            m: &BTreeMap<K, V>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            let raw: BTreeMap<u64, &V> = m.iter().map(|(k, v)| (k.raw(), v)).collect();
            raw.serialize(s)
        }

        pub(crate) fn deserialize<'de, D: Deserializer<'de>, K: Id, V: Deserialize<'de>>(
            d: D,
        ) -> Result<BTreeMap<K, V>, D::Error> {
            let raw = BTreeMap::<u64, V>::deserialize(d)?;
            Ok(raw.into_iter().map(|(k, v)| (K::from_raw(k), v)).collect())
        }
    }

    pub(crate) mod list {
        use super::*;

        pub(crate) fn serialize<S: Serializer, K: Id>(v: &[K], s: S) -> Result<S::Ok, S::Error> {
            v.iter().map(|k| k.raw()).collect::<Vec<_>>().serialize(s)
        }

        pub(crate) fn deserialize<'de, D: Deserializer<'de>, K: Id>(
            d: D,
        ) -> Result<Vec<K>, D::Error> {
            Ok(Vec::<u64>::deserialize(d)?
                .into_iter()
                .map(K::from_raw)
                .collect())
        }
    }
}
