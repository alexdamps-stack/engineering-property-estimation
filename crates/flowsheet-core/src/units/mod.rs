//! Unit-operation groups of work package A17 and the calculation context
//! they share.
//!
//! Each group module (`rotating`, `heat_transport`, `simple_logical`,
//! `reactors`, `columns`, `multiphase`, `solids`) owns, for its kinds:
//!
//! - `info(kind) -> KindInfo`: label, tag series, palette category, fixed
//!   material and energy ports, sub-issue;
//! - `status(kind) -> CalculationStatus`: calculated or drawn only;
//! - its specification type (an enum with one variant per kind) with
//!   `default_spec(kind)` and a [`GroupSpec`] implementation (issues,
//!   variable ports, energy roles);
//! - `calculate(kind, spec, inputs, ctx)`, called by the engine.
//!
//! Groups extend [`CalcContext`] additively with their own `impl` blocks in
//! their own file (Rust allows inherent impls anywhere in the crate), so
//! property-access helpers do not collide. See `docs/a17-architecture.md`.

use property_packages::{
    CubicPackage, EquilibriumState, FlowsheetPackage, PhaseProperties, RootSelection,
    SaturationKind, SaturationState,
};
use std::any::Any;
use std::sync::OnceLock;
use thermo_types::Composition;

use crate::engine::{MaterialExchange, MaterialStream};
use crate::unit::{PortSpec, SpecIssue, UnitKind};

pub mod columns;
pub mod heat_transport;
pub mod multiphase;
pub mod reactors;
pub mod rotating;
pub mod separator_sizing;
pub mod simple_logical;
pub mod solids;
mod transport;

pub use columns::ColumnSpec;
pub use heat_transport::HeatTransportSpec;
pub use multiphase::MultiphaseSpec;
pub use rotating::RotatingSpec;
pub use simple_logical::SimpleLogicalSpec;
pub use solids::SolidsSpec;

/// Behaviour every group specification provides to the shared registry.
pub trait GroupSpec {
    /// The unit kind this specification belongs to.
    fn kind(&self) -> UnitKind;

    /// Missing and invalid fields, as [`crate::UnitSpec::issues`].
    fn issues(&self) -> Vec<SpecIssue>;

    /// Ports defined by the specification (numbered groups), appended after
    /// the kind's fixed ports. Each must be unique by
    /// [`PortSpec::same_port`]; connected ports keep their stream when the
    /// group grows or shrinks around them.
    fn variable_ports(&self) -> Vec<PortSpec> {
        Vec::new()
    }

    /// Whether the unit takes the duty of the energy stream at `port` from
    /// the stream (`true`) instead of determining it (`false`, default).
    fn consumes_energy(&self, _port: &PortSpec) -> bool {
        false
    }
}

/// Inlet values handed to a unit calculation.
#[derive(Debug, Clone, Copy)]
pub struct UnitInputs<'a> {
    /// One stream per material inlet port, in port order. An unconnected
    /// optional inlet is a zero-flow stream without a state.
    pub material: &'a [MaterialStream],
    /// One value per energy *inlet* port, in port order: the duty in W
    /// delivered into the unit, or `None` when the port is unconnected or
    /// the stream's source takes its value from this unit (an energy source
    /// set to "calculated").
    pub energy: &'a [Option<f64>],
}

/// Result of one unit calculation.
#[derive(Debug, Clone)]
pub struct UnitOutput {
    /// One stream per material outlet port, in port order.
    pub outlets: Vec<MaterialStream>,
    /// Net external duty in W, positive into the unit; it enters the energy
    /// balance. Energy streams at the unit's energy ports are part of it.
    pub duty_w: f64,
    /// Outlet minus inlet gravitational potential energy flow in W.
    pub potential_energy_change_w: f64,
    /// Heat moved internally between sides of an exchanger, W.
    pub transferred_duty_w: Option<f64>,
    /// Minimum approach in the multi-stream exchanger zone model.
    pub exchanger_zone_pinch: Option<heat_transport::ExchangerZonePinch>,
    /// Design estimates for a shortcut distillation column.
    pub shortcut_column: Option<columns::ShortcutColumnResult>,
    /// Stage temperatures and duties of a rigorous distillation column.
    pub distillation_column: Option<columns::DistillationColumnResult>,
    /// Stage temperatures of an adiabatic absorber or stripper.
    pub absorber: Option<columns::AbsorberResult>,
    /// Stage profile of a liquid–liquid extractor (#189).
    pub liquid_extractor: Option<multiphase::LiquidExtractorResult>,
    /// Stage profile and decanter of a three-phase column (#188).
    pub three_phase_column: Option<multiphase::ThreePhaseColumnResult>,
    /// Optional FEL sizing screen for a three-phase separator.
    pub three_phase_separator_sizing: Option<multiphase::ThreePhaseSeparatorSizing>,
    /// Stages, isentropic states and power of a rotating machine.
    pub rotating: Option<rotating::RotatingResult>,
    /// Ideal gas nozzle estimate for a prescribed relief case (#184).
    pub relief_valve: Option<heat_transport::ReliefValveEstimate>,
    /// Tank working and total storage capacity at the solved outlet.
    pub tank_sizing: Option<simple_logical::TankSizing>,
    /// Optional preliminary sizing for a duty-only fired heater.
    pub fired_heater_sizing: Option<heat_transport::FiredHeaterSizingEstimate>,
    /// Optional preliminary batch vessel sizing outcome.
    pub batch_sizing: Option<crate::BatchSizingResult>,
    /// Named SI values from an equation model or a module assembly.
    pub equation_values: Option<std::collections::BTreeMap<String, f64>>,
    /// Extents, flow and heat duties of the internal calcium circuit.
    pub calcium_looping: Option<solids::CalciumLoopingResult>,
    /// Extents and duties of a connectable carbonator or calciner.
    pub calcium_stage: Option<solids::CalciumStageResult>,
    /// Dry mass recovery to the solids or oversize outlet.
    pub solids_separation: Option<solids::SolidsSeparationResult>,
    pub granulation: Option<solids::GranulationResult>,
    pub crystallization: Option<solids::CrystallizationResult>,
    /// Material crossing the flowsheet boundary at this unit.
    pub material_exchange: Option<MaterialExchange>,
    /// Species generation and formation-enthalpy terms for reacting units.
    pub reaction: Option<crate::ReactionTerms>,
    /// Free-carrier and dry-solid generation on the sensible stream basis.
    pub particle_reaction: Option<crate::engine::ParticleReaction>,
    /// Warnings shown with the result.
    pub warnings: Vec<String>,
    /// Duty in W at each energy port, in energy-port order, positive in the
    /// port's direction (into the unit for an inlet, out of it for an
    /// outlet). Leave empty for the default: a unit with exactly one energy
    /// port puts `duty_w` through it (negated for an outlet).
    pub energy: Vec<Option<f64>>,
}

impl UnitOutput {
    /// Output with outlets, duty and warnings; no transferred duty and the
    /// default energy-port values.
    pub fn new(outlets: Vec<MaterialStream>, duty_w: f64, warnings: Vec<String>) -> Self {
        Self {
            outlets,
            duty_w,
            potential_energy_change_w: 0.0,
            transferred_duty_w: None,
            exchanger_zone_pinch: None,
            shortcut_column: None,
            distillation_column: None,
            absorber: None,
            liquid_extractor: None,
            three_phase_column: None,
            three_phase_separator_sizing: None,
            rotating: None,
            relief_valve: None,
            tank_sizing: None,
            fired_heater_sizing: None,
            batch_sizing: None,
            equation_values: None,
            calcium_looping: None,
            calcium_stage: None,
            solids_separation: None,
            granulation: None,
            crystallization: None,
            material_exchange: None,
            reaction: None,
            particle_reaction: None,
            warnings,
            energy: Vec::new(),
        }
    }
}

/// The explicit failure of a kind whose calculation is not implemented.
pub fn not_implemented(kind: UnitKind) -> String {
    match kind.issue() {
        Some(issue) => format!("{kind} calculation is not yet implemented (#{issue})"),
        None => format!("{kind} calculation is not yet implemented"),
    }
}

/// Builds [`KindInfo`](crate::KindInfo) in the group modules.
pub(crate) const fn kind_info(
    label: &'static str,
    tag_series: &'static str,
    category: crate::PaletteCategory,
    ports: &'static [PortSpec],
    energy_ports: &'static [PortSpec],
    issue: u16,
) -> crate::KindInfo {
    crate::KindInfo {
        label,
        tag_series,
        category,
        ports,
        energy_ports,
        issue: Some(issue),
    }
}

/// `count` numbered copies of `port` (1-based), for variable port groups.
pub fn numbered(port: PortSpec, count: u16) -> impl Iterator<Item = PortSpec> {
    (1..=count).map(move |n| port.numbered(n))
}

/// Status of a group kind that is drawn only.
pub(crate) const DRAWN_ONLY: crate::CalculationStatus =
    crate::CalculationStatus::DrawnOnly("is drawn only; its calculation is not implemented yet");

pub(crate) type UnitWarmStart = Box<dyn Any + Send + Sync>;

/// Property access for unit calculations: one immutable property package and,
/// for feeds, the feed composition. Methods return `Err(String)` with the
/// property error, so calculations can use `?` and fail explicitly.
///
/// Group modules may add methods in their own `impl CalcContext<'_>` block.
#[derive(Debug, Clone, Copy)]
pub struct CalcContext<'a> {
    package: &'a dyn FlowsheetPackage,
    feed: Option<&'a Composition>,
    previous_start: Option<&'a UnitWarmStart>,
    next_start: Option<&'a OnceLock<UnitWarmStart>>,
    tolerance_floor: f64,
}

impl<'a> CalcContext<'a> {
    /// Context for one unit calculation.
    pub fn new(package: &'a dyn FlowsheetPackage, feed: Option<&'a Composition>) -> Self {
        Self {
            package,
            feed,
            previous_start: None,
            next_start: None,
            tolerance_floor: 0.0,
        }
    }

    pub(crate) fn with_warm_start(
        mut self,
        previous: Option<&'a UnitWarmStart>,
        next: &'a OnceLock<UnitWarmStart>,
    ) -> Self {
        self.previous_start = previous;
        self.next_start = Some(next);
        self
    }

    fn without_warm_start(mut self) -> Self {
        self.previous_start = None;
        self.next_start = None;
        self
    }

    fn warm_start<T: Any>(&self) -> Option<&T> {
        self.previous_start?.downcast_ref()
    }

    fn save_warm_start<T: Any + Send + Sync>(&self, state: impl FnOnce() -> T) {
        if let Some(next) = self.next_start {
            next.get_or_init(|| Box::new(state()));
        }
    }

    pub(crate) fn with_tolerance_floor(mut self, tolerance_floor: f64) -> Self {
        self.tolerance_floor = tolerance_floor;
        self
    }

    pub(crate) fn iterative_tolerance(&self, configured: f64) -> f64 {
        // Unit residuals can feed stricter specification and balance checks.
        configured.max((0.01 * self.tolerance_floor).min(1e-9))
    }

    fn caloric_flash_tolerance(&self) -> property_packages::CaloricFlashTolerance {
        // Caloric error also enters the pass energy balance. Keep a tighter
        // budget for that residual and for the TP samples inside the search.
        property_packages::CaloricFlashTolerance {
            fugacity: self.tolerance_floor.min(1e-8),
            caloric: 0.001 * self.tolerance_floor,
        }
    }

    /// The property package.
    pub fn package(&self) -> &'a dyn FlowsheetPackage {
        self.package
    }

    /// Legacy access to the cubic package. No unit uses it: call the package
    /// operations below, which every package implements or rejects explicitly.
    pub fn cubic_package(&self) -> Result<&'a CubicPackage, String> {
        self.package.cubic().map_err(|e| e.to_string())
    }

    /// Number of components, in package order.
    pub fn component_count(&self) -> usize {
        self.package.component_ids().len()
    }

    /// Component identifiers in package order.
    pub fn component_ids(&self) -> Vec<&'a str> {
        self.package.component_ids()
    }

    /// Feed composition (feeds only).
    pub fn feed(&self) -> Option<&'a Composition> {
        self.feed
    }

    /// TP equilibrium of overall composition `z`.
    pub fn tp(&self, z: &[f64], t_k: f64, p_pa: f64) -> Result<EquilibriumState, String> {
        if self.tolerance_floor > 0.0 {
            return self
                .package
                .tp_with_tolerance(z, t_k, p_pa, self.tolerance_floor)
                .map_err(|e| e.to_string());
        }
        self.package.tp(z, t_k, p_pa).map_err(|e| e.to_string())
    }

    /// PH equilibrium of overall composition `z` (molar enthalpy in J/mol on
    /// the package caloric reference).
    pub fn ph(&self, z: &[f64], p_pa: f64, h_j_mol: f64) -> Result<EquilibriumState, String> {
        if self.tolerance_floor > 0.0 {
            return self
                .package
                .ph_with_tolerance(z, p_pa, h_j_mol, None, self.caloric_flash_tolerance())
                .map_err(|e| e.to_string());
        }
        self.package.ph(z, p_pa, h_j_mol).map_err(|e| e.to_string())
    }

    /// PH equilibrium with a starting temperature in K.
    pub fn ph_from(
        &self,
        z: &[f64],
        p_pa: f64,
        h_j_mol: f64,
        hint_k: f64,
    ) -> Result<EquilibriumState, String> {
        if self.tolerance_floor > 0.0 {
            return self
                .package
                .ph_with_tolerance(
                    z,
                    p_pa,
                    h_j_mol,
                    Some(hint_k),
                    self.caloric_flash_tolerance(),
                )
                .map_err(|e| e.to_string());
        }
        self.package
            .ph_from(z, p_pa, h_j_mol, hint_k)
            .map_err(|e| e.to_string())
    }

    /// PS equilibrium of overall composition `z` (molar entropy in J/(mol K)
    /// on the package caloric reference).
    pub fn ps(&self, z: &[f64], p_pa: f64, s_j_mol_k: f64) -> Result<EquilibriumState, String> {
        if self.tolerance_floor > 0.0 {
            return self
                .package
                .ps_with_tolerance(z, p_pa, s_j_mol_k, None, self.caloric_flash_tolerance())
                .map_err(|e| e.to_string());
        }
        self.package
            .ps(z, p_pa, s_j_mol_k)
            .map_err(|e| e.to_string())
    }

    /// PS equilibrium with a starting temperature in K.
    pub fn ps_from(
        &self,
        z: &[f64],
        p_pa: f64,
        s_j_mol_k: f64,
        hint_k: f64,
    ) -> Result<EquilibriumState, String> {
        if self.tolerance_floor > 0.0 {
            return self
                .package
                .ps_with_tolerance(
                    z,
                    p_pa,
                    s_j_mol_k,
                    Some(hint_k),
                    self.caloric_flash_tolerance(),
                )
                .map_err(|e| e.to_string());
        }
        self.package
            .ps_from(z, p_pa, s_j_mol_k, hint_k)
            .map_err(|e| e.to_string())
    }

    /// Homogeneous single-phase properties (enthalpy, entropy, cp, density,
    /// ln φ, …) of composition `x` at T and p on the selected root, from the
    /// package's own phase model. No stability claim.
    pub fn homogeneous(
        &self,
        x: &[f64],
        t_k: f64,
        p_pa: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, String> {
        self.package
            .homogeneous(x, t_k, p_pa, root)
            .map_err(|e| e.to_string())
    }

    /// Fugacity coefficients (as ln φ, package order) of composition `x` on
    /// the selected root, without phase-stability assessment.
    pub fn ln_fugacity_coefficients(
        &self,
        x: &[f64],
        t_k: f64,
        p_pa: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, String> {
        self.package
            .ln_fugacity_coefficients(x, t_k, p_pa, root)
            .map_err(|e| e.to_string())
    }

    /// Equilibrium ratios K_i = φ_i(liquid x) / φ_i(vapor y) at T and p,
    /// liquid on the smallest-volume root and vapor on the largest-volume
    /// root. A successive-substitution building block for column and
    /// multiphase solvers; it does not check phase stability.
    pub fn k_values(&self, x: &[f64], y: &[f64], t_k: f64, p_pa: f64) -> Result<Vec<f64>, String> {
        self.package
            .k_values(x, y, t_k, p_pa)
            .map_err(|e| e.to_string())
    }

    /// Bubble or dew temperature of `x` at `p_pa` from the package's
    /// saturation solver, inside its declared interval. The column models that
    /// use it have one liquid per stage, so a three-phase bubble point (the
    /// liquid splits into two liquids, #227) is an explicit error here.
    pub fn saturation_temperature(
        &self,
        x: &[f64],
        p_pa: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, String> {
        let state = self
            .package
            .saturation_temperature(x, p_pa, kind)
            .map_err(|e| e.to_string())?;
        if state.second_liquid.is_some() {
            return Err(format!(
                "three-phase bubble point at {:.3} K: the liquid splits into two liquids, which this unit's single-liquid model does not support",
                state.temperature_k
            ));
        }
        Ok(state)
    }
}

/// Shared test helpers for the group modules: every group kind has
/// consistent metadata, a fitting default specification, and fails with an
/// explicit "not yet implemented" error while it is drawn only.
#[cfg(test)]
pub(crate) mod testing {
    use crate::{CalculationStatus, UnitGroup, UnitKind};

    /// Kinds of `group`.
    pub(crate) fn kinds(group: UnitGroup) -> Vec<UnitKind> {
        UnitKind::ALL
            .into_iter()
            .filter(|k| k.group() == group)
            .collect()
    }

    /// Checks the scaffolding contract for every drawn-only kind of `group`.
    pub(crate) fn check_drawn_only_contract(group: UnitGroup) {
        let kinds = kinds(group);
        assert!(!kinds.is_empty());
        for kind in kinds {
            let spec = kind.default_spec();
            assert!(spec.fits(kind), "{kind}");
            if let CalculationStatus::DrawnOnly(reason) = kind.calculation_status() {
                assert!(!reason.is_empty());
                assert!(
                    super::not_implemented(kind).contains("not yet implemented"),
                    "{kind}"
                );
            }
        }
    }
}
