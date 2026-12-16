//! Native flowsheet editor (egui).
//!
//! The editor follows `docs/flowsheet-and-ui.md`. It edits the
//! GUI-independent topology model from `flowsheet-core`, solves it in the
//! background through the A8 engine with the immutable PR/PR-BM package, and
//! reads and writes versioned project files through `flowsheet-project`.
//! Results carry input fingerprints, so every edit marks exactly the
//! affected units and streams stale until the next solve, and failed solves
//! never leave old values marked current.
//!
//! The application is a library so that headless UI tests in `tests/` can
//! drive it with `egui_kittest` without opening a window.

pub mod app;
mod appearance;
pub mod canvas;
mod canvas_dialog;
mod component_display;
mod component_edit;
mod component_editor;
mod component_picker;
use engineering_desktop_style::dialog as dialog_focus;
mod dropdown;
pub mod editor;
mod inventory_control;
mod menu_bar;
mod model_builder;
mod model_builder_visual;
mod model_edit;
mod model_editor;
mod package_display;
pub mod panels;
mod preferences;
mod project_setup;
mod property_analysis;
mod solve;
mod solvent_input;
mod stream_overlay;
mod stream_phase;
#[doc(hidden)]
pub mod study;
mod subflowsheet_solve;
pub mod symbols;
mod ui_style;
mod unit_availability;
pub mod units;
pub mod view;
mod workspace_layout;

pub use app::FlowsheetApp;
