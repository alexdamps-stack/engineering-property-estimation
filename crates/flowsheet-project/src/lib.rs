//! Versioned project files, property-package selection, result snapshots and
//! result invalidation for the flowsheet editor (A9).
//!
//! This crate is independent of any GUI framework. It turns the A8 engine
//! (`flowsheet-core`) into a persistent, recalculable project:
//!
//! - [`PackageSelection`] records the exact cubic package choice (variant,
//!   ordered components, explicit interaction matrix and its source, PH
//!   search interval) and builds the immutable [`CubicPackage`].
//! - [`Project`] holds the flowsheet, feed mole fractions, layout and display
//!   settings, and reads/writes the versioned JSON project file
//!   (`docs/flowsheet-and-ui.md`, section 5). Unknown format versions fail.
//! - [`Fingerprints`] identify the inputs each unit result depends on: the
//!   unit's own kind and specification, its feed composition, the package and
//!   result provenance, and recursively every upstream unit. An edit
//!   therefore invalidates exactly the affected unit and everything
//!   downstream of it.
//! - [`ResultSet`] is a serializable snapshot of a successful [`Calculation`].
//!   Every entry carries the fingerprint it was computed for, so stored or
//!   loaded results are shown as current only while their inputs and the
//!   engine/model/data provenance are unchanged.
//!
//! [`CubicPackage`]: property_packages::CubicPackage
//! [`Calculation`]: flowsheet_core::Calculation

mod acceptance;
mod compressor_sizing;
mod control_valve;
mod cooler_sizing;
mod demonstration;
mod edit;
mod equilibrium_reactor_sizing;
mod error;
mod fingerprint;
mod gibbs_reactor_sizing;
mod heater_sizing;
mod inventory_control;
mod multi_stream_exchanger_sizing;
mod package;
mod package_library;
mod project;
mod pump_sizing;
mod reactor_records;
mod records;
mod recycle_study;
mod results;
pub mod review;
pub mod review_package;
pub mod revision_diff;
pub mod revision_export;
pub mod revisions;
mod spreadsheet_csv;
pub mod study_run;
mod subflowsheets;
mod time;
mod utility;
mod utility_evaluation;

pub use acceptance::{AcceptanceReport, run_acceptance};
pub use compressor_sizing::{
    AftercoolerScreen, CompressorSizing, CompressorSizingBasis, CompressorSizingError,
    CompressorSizingReports, solve_project_with_compressor_sizing,
};
pub use control_valve::{
    ControlValveEstimate, ControlValveSizingBasis, ControlValveSizingIssue,
    ControlValveSizingIssueKind, ControlValveSizingResult,
};
pub use cooler_sizing::{
    CoolerProcessRegime, CoolerSizing, CoolerSizingBasis, CoolerSurface, cooler_on_utility_stream,
    size_cooler,
};
pub use demonstration::{
    DEMONSTRATION_COMPONENTS, DEMONSTRATION_INTERACTIONS, demonstration, recycle_demonstration,
};
pub use edit::{EditInputs, ProjectClipboard, remap_feed_fractions};
pub use equilibrium_reactor_sizing::{
    EquilibriumReactorSizing, EquilibriumReactorSizingError, EquilibriumReactorSizingInputs,
    EquilibriumReactorVolumeBasis, size_equilibrium_reactor,
};
pub use error::ProjectError;
pub use fingerprint::{Fingerprint, Fingerprints};
pub use flowsheet_core::PackageId;
pub use gibbs_reactor_sizing::{
    GibbsReactorSizing, GibbsReactorSizingBasis, GibbsReactorSizingError, GibbsVolumetricBasis,
    size_gibbs_reactor,
};
pub use heater_sizing::{HeaterSizingBasis, HeaterSizingEstimate, HeaterUtilityMode};
pub use inventory_control::{
    InletCommand, InventoryControlRun, InventoryControlStudy, InventoryMol, InventoryPiSpec,
    InventorySample, MAX_INVENTORY_CONTROL_STEPS,
};
pub use multi_stream_exchanger_sizing::{
    MultiStreamExchangerSizing, MultiStreamExchangerSizingBasis, MultiStreamExchangerSizingError,
    MultiStreamExchangerSizingResults, MultiStreamExchangerZoneSizing,
    solve_project_with_multi_stream_exchanger_sizing,
};
pub use package::{
    CubicVariantChoice, PackageChoice, PackageSelection, PreparedPackage, Provenance,
};
pub use package_library::{
    LibraryPackage, PreparedPackageLibrary, ProjectPackageLibrary, cutter_destination,
    next_package_id, package_compatibility, package_is_used,
};
pub use project::{
    BlockSolveSettings, DisplayUnitSet, FORMAT_VERSION, FeedFractions, InputIssue, InputTarget,
    MAX_PROJECT_FILE_BYTES, MAX_STREAMS, MAX_UNITS, OLDEST_READABLE_FORMAT_VERSION, Project,
    SolveFailure, Subflowsheet, SubflowsheetTemplate, TemplateInsertion, input_issues,
    input_issues_for, solve_project, write_atomically,
};
pub use pump_sizing::{PumpSizingBasis, PumpSizingEstimate};
pub use records::particles::{DryConstituentRecord, ParticlePopulationRecord};
pub use recycle_study::{RecycleStudySeed, recycle_study_support, solve_project_with_recycle_seed};
pub use results::{
    AbsorberProfile, AdjustSolution, AuditResiduals, BalanceSolution, CalciumLoopingPerformance,
    CalciumStagePerformance, CrystallizationPerformance, Currency, DistillationColumnEstimate,
    DryCollectionPerformance, EnergyStreamResult, EngineeringDensityResult,
    ExchangerZonePinchResult, ExpanderSizingResult, GranulationPerformance, LiquidExtractorProfile,
    MaterialExchangeResult, PhaseResult, ProductCurveEstimate, PumpHydraulicsResult,
    RateBasedSegmentsProfile, ReactionComponentFlow, ReactionDetail, ReactionResult,
    ReactorDetails, RecycleResult, ReliefNozzleEstimate, ResultSet, RotatingPerformance,
    RotatingStageResult, ShortcutColumnEstimate, SideStripperResult, SolidsSeparationPerformance,
    StageLiquidSplitProfile, StateResult, StreamResult, ThreePhaseColumnProfile, TransportResult,
    UnitResult, WetCollectionPerformance,
};
pub use results::{DrySolidPropertyResult, ParticlePopulationResult, RetainedLiquidStateResult};
pub use spreadsheet_csv::{
    SpreadsheetCsvDialect, SpreadsheetCsvSource, export_spreadsheet_csv,
    export_spreadsheet_csv_with_dialect, parse_spreadsheet_csv, read_spreadsheet_csv,
};
pub use subflowsheets::{MAX_SUBFLOWSHEET_DEPTH, SubflowsheetTree};
pub use thermo_data::{PseudoComponentInput, SpecifiedConstants};
pub use time::format_utc;
pub use utility::{
    UtilityAssignment, UtilityCatalog, UtilityProfile, UtilityProfileId, UtilityState,
    required_utility_package,
};
pub use utility_evaluation::{
    UtilityEvaluation, UtilityMassBasis, UtilityPhase, UtilityRates, UtilityStateResult,
    evaluate_utility,
};

/// Revision of the flowsheet engine numerics recorded in result provenance.
/// Change it whenever `flowsheet-core` unit-operation equations, balances or
/// routing conventions change, so that stored results load as stale.
/// It also names the stream transport-property methods and data (#225),
/// `thermo_models::TRANSPORT_MODEL_VERSION` and
/// `thermo_data::TRANSPORT_DATA_VERSION`, which stored phase results carry.
pub const ENGINE_REVISION: &str = "flowsheet-core a17-integrated-v10; transport-v1 2026-11-24.1";
