//! Standalone block-flow documents, steady-state balances and chart data.

mod appearance;
mod balance;
mod chart;
mod display;
mod document;
mod examples;
mod properties;
mod stage;
mod template;

pub use appearance::{SankeyAppearance, SankeyColor, SankeySpacing, SankeyTheme};
pub use balance::{
    Balance, EnergyBoundaryRates, Evaluation, LinkedUtilityDuty, Quantity, Rate, Status,
};
pub use chart::{Chart, ChartBlock, ChartLabel, Ribbon, curve, flow_color};
pub use display::{ProjectUnits, format_engineering};
pub use document::{
    Block, Document, Endpoint, EnergyKind, EnergySpec, Flow, FlowMedium, FlowSpec, Id, MassSpec,
    Role, UtilityMaterialPair, write_atomically,
};
pub use examples::{ProcessExample, PtlExample};
pub use properties::{
    PROCESS_MODELS, PackageChoice, ProcessPackage, PropertyRequest, PropertyResults,
    StreamEnthalpy, StreamState, UtilityEntry, available_components_for,
};
pub use property_packages::utility::{
    UtilityMassBasis, UtilityService, UtilitySpec, UtilityState, required_utility_package,
};
pub use stage::{Stage, StageLayout};
pub use template::{BlockTemplate, BuiltinTemplate, Direction, TemplatePort};
