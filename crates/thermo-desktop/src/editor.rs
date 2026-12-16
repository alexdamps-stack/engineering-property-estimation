//! Editor state: the project inputs (flowsheet, package, feed compositions),
//! results and their currency, plus GUI-only layout, viewport and selection.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Id, Pos2, Rect, Vec2, pos2};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::SpreadsheetSpec;
use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
use flowsheet_core::{
    ConnectError, EditHistory, Flowsheet, PackageId, PackageTransition, PortMedium, PortRef,
    RecycleSolver, SpecChangeError, StreamId, UnitId, UnitKind, UnitSpec, UnitStatus,
};
use flowsheet_project::revisions::{RevisionStore, sha256};
use flowsheet_project::study_run::RunCapture;
use flowsheet_project::{
    ControlValveSizingBasis, CubicVariantChoice, Currency, EditInputs, EnergyStreamResult,
    FeedFractions, Fingerprint, Fingerprints, InputIssue, InventoryControlStudy, PackageSelection,
    Project, ProjectClipboard, ProjectPackageLibrary, ResultSet, SpreadsheetCsvDialect,
    StreamResult, Subflowsheet, SubflowsheetTree, UnitResult, UtilityCatalog,
    export_spreadsheet_csv_with_dialect, write_atomically,
};

use crate::inventory_control::InventoryControlSession;
use crate::model_edit::ModelChange;
use crate::solve::{PackageCache, SolveJob, SolveOutcome, plain_diagnostic};
use crate::stream_phase::StreamPhase;
use crate::units::{DisplayOptions, DisplayUnits, UnitDisplay};
use crate::view::Viewport;

mod commands;
mod selection;
pub(crate) use commands::Arrangement;

/// A stored state is ordered by the receiving package at solve time.
/// Legacy results (including the implicit alternate) use the default roster.
#[derive(Clone, Copy)]
pub(crate) struct ResultComposition<'a> {
    pub components: &'a [String],
    pub state: &'a flowsheet_project::StateResult,
}

impl<'a> ResultComposition<'a> {
    pub fn new(
        stream: &'a StreamResult,
        default: &'a PackageSelection,
        library: &'a ProjectPackageLibrary,
    ) -> Option<Self> {
        let selection = match stream.package_id {
            None | Some(PackageId::DEFAULT | PackageId::LEGACY_ALTERNATE) => default,
            Some(id) => &library.get(&id)?.selection,
        };
        let state = stream.state.as_ref()?;
        (state.mole_fractions.len() == selection.components.len()).then_some(Self {
            components: &selection.components,
            state,
        })
    }

    pub fn fraction(&self, id: &str) -> Option<f64> {
        let index = self.components.iter().position(|name| name == id)?;
        Some(self.state.mole_fractions[index])
    }
}

/// The selected canvas element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Selection {
    Unit(UnitId),
    Stream(StreamId),
}

/// Why the Solve command is unavailable.
#[derive(Debug, PartialEq, Eq)]
pub enum SolveBlocker {
    /// A calculation is already running.
    Running,
    /// A project prerequisite needs attention.
    Prerequisite(String),
}

pub(crate) enum PackageSolveBlocker {
    Prerequisite(String),
    AnalysisOnly(String),
}

impl PackageSolveBlocker {
    pub(crate) fn reason(self) -> String {
        match self {
            Self::Prerequisite(reason) | Self::AnalysisOnly(reason) => reason,
        }
    }
}

/// An in-progress pointer drag on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    /// Panning the view.
    Panning,
    /// Translating the selection with the grabbed unit as the grid anchor.
    Moving {
        origin: Pos2,
        grab: Vec2,
        offset: Vec2,
    },
    /// Selecting items inside a background drag, in world coordinates.
    Marquee { start: Pos2, end: Pos2 },
    /// Drawing a new stream from a free port.
    Connecting { from: PortRef },
}

/// Status of a unit or stream as shown to the user (proposal section 4.6).
/// Exactly one applies; values are never shown without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    /// A specification, composition or connection is missing or invalid.
    Underspecified,
    /// Complete, but no result exists.
    Ready,
    /// Current result without warnings.
    Solved,
    /// Current result with at least one warning.
    Warning,
    /// The last solve failed at the relevant unit and its inputs are unchanged.
    Failed,
    /// A result exists but inputs changed since it was calculated.
    Stale,
}

#[derive(Default)]
pub(crate) struct StreamPresentation<'a> {
    pub(crate) status: Option<ItemStatus>,
    pub(crate) material: Option<&'a StreamResult>,
    pub(crate) energy: Option<&'a EnergyStreamResult>,
    pub(crate) diagnostic: Option<&'a str>,
}

/// The most recent failed solve attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Unit the failure is attributed to, if any.
    pub unit: Option<UnitId>,
    /// Specification involved in the failure, if known.
    pub field: Option<&'static str>,
    /// Internal User unit field involved in the failure, if known.
    pub module_target: Option<flowsheet_core::units::simple_logical::module_assembly::ModuleTarget>,
    /// Fingerprint of that unit's inputs when it failed.
    pub unit_fingerprint: Option<Fingerprint>,
    /// User-facing cause.
    pub message: String,
    /// Combined fingerprint of all inputs of the failed attempt.
    pub inputs: Fingerprint,
    /// Completion time of this session's failed attempt, when observed.
    pub completed_at_unix_s: Option<u64>,
    pub recycle: Option<Box<flowsheet_core::RecycleFailure>>,
}

impl Failure {
    pub(crate) fn currency(&self, fps: &Fingerprints) -> Currency {
        if self.inputs == fps.combined() {
            Currency::Current
        } else {
            Currency::Stale
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FeedbackAction {
    General,
    Open,
    Save,
    Connect,
    UtilityService(StreamId),
    UtilityProfile(StreamId),
    ImportSpreadsheet,
    ExportSpreadsheet,
    ExportStreamTable,
    SaveSubflowsheetTemplate,
    InsertSubflowsheetTemplate,
    BackUpProject,
    RecordCalculation,
}

impl FeedbackAction {
    pub(crate) fn label(self) -> String {
        match self {
            Self::General => "last action",
            Self::Open => "open project",
            Self::Save => "save project",
            Self::Connect => "connection",
            Self::UtilityService(id) => return format!("{id} utility service"),
            Self::UtilityProfile(id) => return format!("{id} utility profile"),
            Self::ImportSpreadsheet => "spreadsheet import",
            Self::ExportSpreadsheet => "spreadsheet export",
            Self::ExportStreamTable => "stream table export",
            Self::SaveSubflowsheetTemplate => "save sub-flowsheet template",
            Self::InsertSubflowsheetTemplate => "insert sub-flowsheet template",
            Self::BackUpProject => "back up project",
            Self::RecordCalculation => "record calculation",
        }
        .into()
    }
}

pub(crate) struct ActionFeedback {
    pub action: FeedbackAction,
    pub message: String,
    pub is_error: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum SolveActivity {
    Started,
    Solved,
    Cancelled,
    Failed,
    FailedAfterUnitRemoval,
}

/// Inputs the modified state depends on besides the saved text, so the
/// project is serialized only when one of them changed rather than every
/// frame. The flowsheet is represented by [`Flowsheet::revision`], which
/// every mutation advances; a flowsheet replaced wholesale must go through
/// [`Editor::load_project`] or [`Editor::clear`], which reset the caches.
struct ModifiedCache {
    revision: u64,
    package: Option<PackageSelection>,
    package_library: ProjectPackageLibrary,
    recycle_solver: RecycleSolver,
    feeds: FeedFractions,
    layout: HashMap<UnitId, Pos2>,
    subflowsheets: Vec<flowsheet_project::Subflowsheet>,
    module_layout: BTreeMap<UnitId, BTreeMap<u32, [f32; 2]>>,
    units: DisplayUnits,
    results: Option<ResultSet>,
    inventory_control: Option<InventoryControlStudy>,
    utilities: UtilityCatalog,
    control_valve_sizing: BTreeMap<UnitId, ControlValveSizingBasis>,
    modified: bool,
    snapshot_digest: Option<Option<String>>,
}

impl ModifiedCache {
    fn matches(&self, ed: &Editor) -> bool {
        self.revision == ed.fs.revision()
            && self.units == ed.units
            && self.package == ed.package
            && self.package_library == ed.package_library
            && self.recycle_solver == ed.recycle_solver
            && self.feeds == ed.feeds
            && self.layout == ed.layout
            && self.subflowsheets == ed.subflowsheets
            && self.module_layout == ed.module_layout
            && self.results == ed.results
            && self.inventory_control == ed.inventory_control
            && self.utilities == ed.utilities
            && self.control_valve_sizing == ed.control_valve_sizing
    }
}

/// Fingerprints together with the inputs they were computed from.
struct FingerprintCache {
    revision: u64,
    package: Option<PackageSelection>,
    package_library: ProjectPackageLibrary,
    recycle_solver: RecycleSolver,
    feeds: FeedFractions,
    subflowsheets: Vec<Subflowsheet>,
    control_valve_sizing: BTreeMap<UnitId, ControlValveSizingBasis>,
    fingerprints: Fingerprints,
    package_transitions: TransitionPreview,
}

#[derive(Default)]
pub(crate) struct TransitionPreview {
    pub valid: BTreeMap<StreamId, PackageTransition>,
    pub errors: BTreeMap<StreamId, String>,
}

/// Groups model changes from a focused text editor or a pointer drag.
pub(crate) fn edit_field(ctx: &egui::Context) -> Option<Id> {
    ctx.dragged_id().or_else(|| {
        ctx.memory(|memory| memory.focused()).filter(|&id| {
            egui::TextEdit::load_state(ctx, id).is_some()
                && !crate::panels::committed_quantity_focused(ctx)
        })
    })
}

/// Complete editor state.
pub struct Editor {
    /// Advances when the project is replaced, even if its inputs match.
    pub(crate) project_generation: u64,
    pub fs: Flowsheet,
    /// Property package of the project; `None` until a project is created.
    pub package: Option<PackageSelection>,
    pub(crate) package_library: ProjectPackageLibrary,
    /// Project method used to close material recycles.
    pub recycle_solver: RecycleSolver,
    /// Feed mole fractions in package component order.
    pub feeds: FeedFractions,
    /// Most recent successful results (check currency before showing them).
    pub results: Option<ResultSet>,
    /// Session revision distinguishes successful solves with identical inputs or timestamps.
    pub(crate) result_revision: u64,
    pub(crate) stream_phase: StreamPhase,
    /// Roster of retained results after a component edit. Their fingerprints
    /// still drive stale status, but positional values need the original roster.
    result_components: Option<Vec<String>>,
    /// Saved PI study inputs and committed step count.
    pub inventory_control: Option<InventoryControlStudy>,
    pub(crate) inventory_control_session: InventoryControlSession,
    /// Project utility planning profiles and energy-stream overrides.
    pub utilities: UtilityCatalog,
    pub(crate) control_valve_sizing: BTreeMap<UnitId, ControlValveSizingBasis>,
    /// Most recent failed solve, if it happened after the last success.
    pub failure: Option<Failure>,
    /// Recalculate automatically after each completed edit.
    pub auto_solve: bool,
    /// File the project was last saved to or opened from.
    pub path: Option<PathBuf>,
    /// Digest of the bytes last read from or written to the draft file.
    draft_digest: Option<String>,
    /// Canonical store for the draft last opened or saved successfully.
    draft_store: Option<RevisionStore>,
    /// World-space centre of each unit block. Layout is GUI-only data.
    pub layout: HashMap<UnitId, Pos2>,
    pub(crate) subflowsheets: Vec<flowsheet_project::Subflowsheet>,
    /// Internal module positions, independent of the physical flowsheet.
    pub(crate) module_layout: BTreeMap<UnitId, BTreeMap<u32, [f32; 2]>>,
    pub viewport: Viewport,
    /// Primary item for focus and the single-item inspector. Use `select` to replace it.
    pub selection: Option<Selection>,
    other_selected: BTreeSet<Selection>,
    pub(crate) selected_window_tags: BTreeSet<u64>,
    pub drag: Option<Drag>,
    pub units: DisplayUnits,
    pub(crate) display_options: DisplayOptions,
    pub(crate) stream_table_rows: crate::panels::StreamTableRows,
    /// Fit the view to the content on the next canvas frame.
    pub fit_requested: bool,
    /// Keep a fitted view framed when the available canvas changes.
    pub(crate) refit_on_resize: bool,
    /// Last user-facing status message (e.g. a rejected connection).
    pub status: Option<String>,
    pub(crate) action_feedback: Vec<ActionFeedback>,
    /// Screen rectangle of the canvas in the last frame (used by UI tests to
    /// convert drawing coordinates to pointer positions).
    pub canvas_rect: Rect,
    pub(crate) job: Option<SolveJob>,
    pub(crate) solve_activity: Option<SolveActivity>,
    pub(crate) package_cache: PackageCache,
    /// Combined input fingerprint of the last solve attempt (any outcome).
    pub(crate) last_attempt: Option<Fingerprint>,
    /// Serialized project at the last save or open, to detect changes. Set it
    /// through [`Self::set_saved`] so the modified-state cache is dropped.
    pub(crate) saved: Option<String>,
    /// Cached [`Self::is_modified`] answer and the inputs it was computed for.
    modified_cache: RefCell<Option<ModifiedCache>>,
    /// Cached [`Self::fingerprints`] and the inputs they were computed for.
    fingerprint_cache: Option<FingerprintCache>,
    history: EditHistory<EditInputs, Id>,
    clipboard: Option<(String, ProjectClipboard)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            project_generation: 0,
            fs: Flowsheet::new(),
            package: None,
            package_library: ProjectPackageLibrary::new(),
            recycle_solver: RecycleSolver::default(),
            feeds: FeedFractions::new(),
            results: None,
            result_revision: 0,
            stream_phase: StreamPhase::default(),
            result_components: None,
            inventory_control: None,
            utilities: UtilityCatalog::default(),
            control_valve_sizing: BTreeMap::new(),
            inventory_control_session: InventoryControlSession::default(),
            failure: None,
            auto_solve: false,
            path: None,
            draft_digest: None,
            draft_store: None,
            layout: HashMap::new(),
            subflowsheets: Vec::new(),
            module_layout: BTreeMap::new(),
            viewport: Viewport::default(),
            selection: None,
            other_selected: BTreeSet::new(),
            selected_window_tags: BTreeSet::new(),
            drag: None,
            units: DisplayUnits::default(),
            display_options: DisplayOptions::default(),
            stream_table_rows: Default::default(),
            fit_requested: false,
            refit_on_resize: false,
            status: None,
            action_feedback: Vec::new(),
            canvas_rect: Rect::NOTHING,
            job: None,
            solve_activity: None,
            package_cache: PackageCache::default(),
            last_attempt: None,
            saved: None,
            modified_cache: RefCell::new(None),
            fingerprint_cache: None,
            history: EditHistory::default(),
            clipboard: None,
        }
    }
}

impl Editor {
    /// Replaces the project with an empty one without a package, keeping
    /// display preferences.
    pub fn clear(&mut self) {
        *self = Self {
            project_generation: self.project_generation.wrapping_add(1),
            units: self.units,
            display_options: self.display_options,
            stream_table_rows: std::mem::take(&mut self.stream_table_rows),
            ..Self::default()
        };
    }

    /// Starts an empty project with the given package.
    pub fn new_project(&mut self, package: PackageSelection) {
        let auto_solve = self.auto_solve;
        self.clear();
        self.package = Some(package);
        self.set_auto_solve(auto_solve);
    }

    pub(crate) fn display(&self) -> UnitDisplay {
        UnitDisplay {
            set: self.units,
            options: self.display_options,
        }
    }

    /// Changes the project's property package, keeping its
    /// components and pseudo-components. Recheck the proposed package against
    /// the current inputs before cancelling any active solve or making results stale.
    pub fn change_package_model(
        &mut self,
        variant: flowsheet_project::PackageChoice,
    ) -> Result<(), String> {
        if self.package.as_ref().is_some_and(|p| p.variant == variant) {
            return Ok(());
        }
        let result = ModelChange::preview(self, variant).and_then(|change| change.apply(self));
        if let Err(reason) = &result {
            self.status = Some(reason.clone());
        }
        result
    }

    /// Adds a unit at `center` (world) and selects it.
    ///
    /// # Panics
    /// Panics if the unit identifier limit is reached. Use
    /// [`Self::try_add_unit_at`] when editing restored projects.
    pub fn add_unit_at(&mut self, kind: UnitKind, center: Pos2) -> UnitId {
        self.try_add_unit_at(kind, center)
            .expect("unit identifier limit reached")
    }

    /// Adds a unit at `center` (world) and selects it, or reports an error.
    pub fn try_add_unit_at(&mut self, kind: UnitKind, center: Pos2) -> Option<UnitId> {
        self.add_configured_unit_at(kind, center, None)
    }

    fn add_configured_unit_at(
        &mut self,
        kind: UnitKind,
        center: Pos2,
        spec: Option<UnitSpec>,
    ) -> Option<UnitId> {
        let id = match self.edit(None, |inputs| {
            let id = inputs
                .flowsheet
                .try_add_unit(kind)
                .map_err(|error| error.to_string())?;
            if let Some(spec) = spec {
                inputs
                    .flowsheet
                    .try_set_spec(id, spec)
                    .map_err(|error| error.to_string())?;
            } else {
                inputs.flowsheet.record_seeded_spec_fields(id);
            }
            inputs.layout.insert(id, [center.x, center.y]);
            let tag = &inputs.flowsheet.unit(id).expect("new unit").name;
            Ok::<_, String>((id, format!("place {tag}")))
        }) {
            Ok(id) => id,
            Err(error) => {
                self.status = Some(error);
                return None;
            }
        };
        self.select(Some(Selection::Unit(id)));
        Some(id)
    }

    /// Adds a unit near `hint` (world), offset so it does not cover an existing block.
    ///
    /// # Panics
    /// Panics if the unit identifier limit is reached. Use
    /// [`Self::try_add_unit_near`] when editing restored projects.
    pub fn add_unit_near(&mut self, kind: UnitKind, hint: Pos2) -> UnitId {
        self.try_add_unit_near(kind, hint)
            .expect("unit identifier limit reached")
    }

    /// Adds a unit near `hint` without overlapping an existing block, or reports an error.
    pub fn try_add_unit_near(&mut self, kind: UnitKind, hint: Pos2) -> Option<UnitId> {
        self.add_configured_unit_near(kind, hint, None)
    }

    pub(crate) fn add_configured_unit_near(
        &mut self,
        kind: UnitKind,
        hint: Pos2,
        spec: Option<UnitSpec>,
    ) -> Option<UnitId> {
        let mut center = pos2(
            (hint.x / 10.0).round() * 10.0,
            (hint.y / 10.0).round() * 10.0,
        );
        while self.layout.values().any(|p| p.distance(center) < 30.0) {
            center += Vec2::splat(30.0);
        }
        self.add_configured_unit_at(kind, center, spec)
    }

    /// Whether a new stream between the two ports would be accepted, in either order.
    pub fn can_connect(&self, a: PortRef, b: PortRef) -> bool {
        self.connection_ports(a, b).is_ok()
    }

    fn connection_ports(&self, a: PortRef, b: PortRef) -> Result<(PortRef, PortRef), ConnectError> {
        use flowsheet_core::PortDirection::Inlet;
        // Put the outlet first if the gesture starts at an inlet.
        let (from, to) = if self
            .fs
            .port_spec(a)
            .is_some_and(|spec| spec.direction == Inlet)
        {
            (b, a)
        } else {
            (a, b)
        };
        self.fs.connection_medium(from, to)?;
        Ok((from, to))
    }

    pub(crate) fn connection_rejection(&self, a: PortRef, b: PortRef) -> Option<String> {
        self.connection_ports(a, b)
            .err()
            .map(|error| self.connection_reason(error))
    }

    /// Connects two ports dragged in either direction; reports rejections in
    /// the status line and selects the new stream on success.
    pub fn connect(&mut self, a: PortRef, b: PortRef) -> Option<StreamId> {
        if a == b {
            return None;
        }
        let (from, to) = match self.connection_ports(a, b) {
            Ok(ports) => ports,
            Err(error) => {
                self.status = Some(self.connection_reason(error));
                return None;
            }
        };
        match self.edit(None, |inputs| {
            let id = inputs.flowsheet.connect(from, to)?;
            let tag = &inputs.flowsheet.stream(id).expect("new stream").name;
            Ok((id, format!("connect {tag}")))
        }) {
            Ok(id) => {
                self.status = None;
                self.select(Some(Selection::Stream(id)));
                Some(id)
            }
            Err(error) => {
                self.status = Some(self.connection_reason(error));
                None
            }
        }
    }

    pub(crate) fn connection_reason(&self, e: ConnectError) -> String {
        let reason = match e {
            ConnectError::SourceNotOutlet(_) | ConnectError::DestinationNotInlet(_) => {
                "Connect an outlet to an inlet.".into()
            }
            ConnectError::PortOccupied(port) => {
                let name = self.fs.unit(port.unit).map(|unit| unit.name.as_str());
                match (name, self.fs.port_spec(port), self.fs.stream_at(port)) {
                    (Some(unit), Some(spec), Some(stream)) => format!(
                        "{unit} {} already carries {}. Choose a free port or remove that stream first.",
                        spec.label(),
                        stream.name,
                    ),
                    _ => format!("{e}. Choose a free port."),
                }
            }
            ConnectError::MediumMismatch(..) => {
                "The ports carry different media. Choose two material ports or two energy ports."
                    .into()
            }
            ConnectError::SelfConnection(_) => "Choose ports on two different units.".into(),
            _ => format!("{e}."),
        };
        format!("Cannot connect: {reason}")
    }

    /// Deletes selected items, including streams attached to deleted units.
    pub fn delete_selection(&mut self) {
        self.remove_selection("delete");
    }

    fn remove_selection(&mut self, action: &str) {
        let items: Vec<_> = self.selected_items().collect();
        let label = match items.as_slice() {
            [] => return,
            [Selection::Unit(id)] => self.fs.unit(*id).map_or_else(
                || format!("{action} unit"),
                |unit| format!("{action} {}", unit.name),
            ),
            [Selection::Stream(id)] => self.fs.stream(*id).map_or_else(
                || format!("{action} stream"),
                |stream| format!("{action} {}", stream.name),
            ),
            _ => format!("{action} selection"),
        };
        self.edit_infallible(label, None, |inputs| {
            for item in items {
                match item {
                    Selection::Unit(id) => {
                        inputs.flowsheet.remove_unit(id);
                        inputs.layout.remove(&id);
                        inputs.module_layout.remove(&id);
                        inputs.feeds.remove(&id);
                        inputs.control_valve_sizing.remove(&id);
                    }
                    Selection::Stream(id) => {
                        inputs.flowsheet.disconnect(id);
                    }
                }
            }
            for window in &mut inputs.subflowsheets {
                window
                    .units
                    .retain(|&id| inputs.flowsheet.unit(id).is_some());
            }
            inputs.prune_subflowsheets();
            inputs.utilities.retain_existing_streams(&inputs.flowsheet);
        });
        self.select(None);
        if self
            .failure
            .as_ref()
            .and_then(|f| f.unit)
            .is_some_and(|id| self.fs.unit(id).is_none())
        {
            self.failure = None;
        }
    }

    /// Drawing position, including the preview of an in-progress unit move.
    pub(crate) fn unit_center(&self, id: UnitId) -> Option<Pos2> {
        let center = *self.layout.get(&id)?;
        Some(match self.drag {
            Some(Drag::Moving { offset, .. }) if self.selected(Selection::Unit(id)) => {
                center + offset
            }
            _ => center,
        })
    }

    pub fn move_unit(&mut self, id: UnitId, center: Pos2) {
        let Some(unit) = self.fs.unit(id) else { return };
        if self.layout.get(&id) == Some(&center) {
            return;
        }
        self.edit_infallible(format!("move {}", unit.name), None, |inputs| {
            inputs.layout.insert(id, [center.x, center.y]);
        });
    }

    pub(crate) fn validated_tag(name: &str) -> Result<&str, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a tag.");
        }
        Ok(name)
    }

    pub(crate) fn rename(&mut self, target: Selection, name: &str) -> Result<(), &'static str> {
        let name = Self::validated_tag(name)?;
        let tag = match target {
            Selection::Unit(id) => self.fs.unit(id).map(|unit| &unit.name),
            Selection::Stream(id) => self.fs.stream(id).map(|stream| &stream.name),
        };
        let Some(tag) = tag.filter(|tag| tag.as_str() != name) else {
            return Ok(());
        };
        self.edit_infallible(format!("rename {tag}"), None, |inputs| match target {
            Selection::Unit(id) => {
                inputs.flowsheet.rename_unit(id, name);
            }
            Selection::Stream(id) => {
                inputs.flowsheet.rename_stream(id, name);
            }
        });
        Ok(())
    }

    pub(crate) fn set_spec(
        &mut self,
        id: UnitId,
        spec: UnitSpec,
        field: Option<Id>,
    ) -> Result<(), SpecChangeError> {
        self.set_inspector_spec(id, spec, field, None)
    }

    pub(crate) fn set_inspector_spec(
        &mut self,
        id: UnitId,
        spec: UnitSpec,
        field: Option<Id>,
        defaults: Option<&[flowsheet_core::DefaultSpecField]>,
    ) -> Result<(), SpecChangeError> {
        if self.fs.unit(id).is_some_and(|unit| {
            unit.spec == spec && defaults.is_none_or(|fields| unit.default_spec_fields == fields)
        }) {
            return Ok(());
        }
        self.edit(field, |inputs| {
            if !matches!(
                &spec,
                UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                    _
                )))
            ) {
                inputs.module_layout.remove(&id);
            }
            inputs.flowsheet.try_set_spec(id, spec)?;
            if let Some(fields) = defaults {
                inputs.flowsheet.set_default_spec_fields(id, fields);
            }
            let tag = &inputs.flowsheet.unit(id).expect("updated unit").name;
            Ok(((), format!("edit {tag} specification")))
        })
    }

    pub(crate) fn module_assembly(&self, id: UnitId) -> Option<&ModuleAssemblySpec> {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            assembly,
        ))) = &self.fs.unit(id)?.spec
        else {
            return None;
        };
        Some(assembly)
    }

    pub(crate) fn edit_module_assembly(
        &mut self,
        id: UnitId,
        assembly: ModuleAssemblySpec,
        positions: BTreeMap<u32, [f32; 2]>,
        label: &str,
        field: Option<Id>,
    ) -> Result<(), String> {
        assembly
            .check_storage()
            .map_err(|error| error.to_string())?;
        self.edit(field, |inputs| {
            let spec = UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(
                UserUnitSpec::ModuleAssembly(assembly),
            ));
            if inputs
                .flowsheet
                .unit(id)
                .is_none_or(|unit| unit.spec != spec)
            {
                inputs
                    .flowsheet
                    .try_set_spec(id, spec)
                    .map_err(|error| error.to_string())?;
            }
            if positions.is_empty() {
                inputs.module_layout.remove(&id);
            } else {
                inputs.module_layout.insert(id, positions);
            }
            Ok(((), label.to_owned()))
        })
    }

    pub(crate) fn set_feed(
        &mut self,
        id: UnitId,
        fractions: Vec<f64>,
        field: Option<Id>,
        seeded: bool,
    ) {
        let Some(unit) = self.fs.unit(id) else { return };
        let composition = flowsheet_core::DefaultSpecField::FeedComposition;
        if self.feeds.get(&id) == Some(&fractions)
            && unit.default_spec_fields.contains(&composition) == seeded
        {
            return;
        }
        let mut defaults = unit.default_spec_fields.clone();
        defaults.retain(|field| *field != composition);
        if seeded {
            defaults.push(composition);
        }
        self.edit_infallible(format!("edit {} composition", unit.name), field, |inputs| {
            inputs.feeds.insert(id, fractions);
            inputs.flowsheet.set_default_spec_fields(id, &defaults);
        });
    }

    pub(crate) fn set_solvent_feed(
        &mut self,
        id: UnitId,
        fractions: Vec<f64>,
        flow: f64,
    ) -> Result<(), SpecChangeError> {
        let unit = self.fs.unit(id).ok_or(SpecChangeError::UnknownUnit(id))?;
        let UnitSpec::Feed {
            temperature_k,
            pressure_pa,
            ..
        } = unit.spec
        else {
            return Err(SpecChangeError::WrongKind(id));
        };
        let mut defaults = unit.default_spec_fields.clone();
        defaults.retain(|field| *field != flowsheet_core::DefaultSpecField::FeedComposition);
        self.edit(None, |inputs| {
            inputs.flowsheet.try_set_spec(
                id,
                UnitSpec::Feed {
                    temperature_k,
                    pressure_pa,
                    molar_flow_mol_s: Some(flow),
                },
            )?;
            inputs.flowsheet.set_default_spec_fields(id, &defaults);
            inputs.feeds.insert(id, fractions);
            let tag = &inputs.flowsheet.unit(id).expect("updated feed").name;
            Ok(((), format!("edit {tag} solvent composition and flow")))
        })
    }

    /// World-space bounding box of all blocks.
    pub fn content_bounds(&self) -> Option<Rect> {
        crate::canvas::Windows::new(self)
            .bounds(self)
            .reduce(Rect::union)
    }

    /// Fits the viewport to the content (or resets it when empty).
    pub fn fit_to_content(&mut self, canvas: Rect) {
        match self.content_bounds() {
            Some(bounds) => self.viewport.fit(canvas, bounds.expand(30.0)),
            None => self.viewport = Viewport::default(),
        }
    }

    /// Replaces the project with the qualified A8 demonstration: two natural
    /// gas feeds are mixed, cooled, expanded and separated, with PR-BM and
    /// the explicit synthetic zero-kij approximation (proposal section 4.1).
    pub fn load_demonstration(&mut self) {
        let units = self.units;
        self.load_project(flowsheet_project::demonstration(
            CubicVariantChoice::PengRobinsonBostonMathias,
        ));
        self.units = units;
        self.set_saved(None);
    }

    /// Replaces the editor content with a project. The file path is kept by
    /// the caller ([`Self::open_path`]).
    pub fn load_project(&mut self, project: Project) {
        let auto_solve = self.auto_solve;
        *self = Self {
            project_generation: self.project_generation.wrapping_add(1),
            display_options: self.display_options,
            stream_table_rows: std::mem::take(&mut self.stream_table_rows),
            ..Self::default()
        };
        self.layout = project
            .layout
            .iter()
            .map(|(id, [x, y])| (*id, pos2(*x, *y)))
            .collect();
        // Units without a stored position are placed in a row below.
        let mut spare = 0.0;
        for u in project.flowsheet.units() {
            self.layout.entry(u.id).or_insert_with(|| {
                spare += 120.0;
                pos2(spare, 300.0)
            });
        }
        self.fs = project.flowsheet;
        self.subflowsheets = project.subflowsheets;
        self.module_layout = project.module_layout;
        self.package = Some(project.package);
        self.package_library = project.package_library;
        self.recycle_solver = project.recycle_solver;
        self.feeds = project.feeds;
        self.results = project.results;
        self.inventory_control = project.inventory_control;
        self.utilities = project.utilities;
        self.control_valve_sizing = project.control_valve_sizing;
        self.units = project.display_units;
        self.fit_requested = true;
        self.set_auto_solve(auto_solve);
    }

    /// The current project, or `None` before a package is chosen.
    pub fn to_project(&self) -> Option<Project> {
        let mut project = self.study_project()?;
        project.results = self.result_values().cloned();
        Some(project)
    }

    pub(crate) fn study_project(&self) -> Option<Project> {
        Some(Project {
            flowsheet: self.fs.clone(),
            package: self.package.clone()?,
            package_library: self.package_library.clone(),
            recycle_solver: self.recycle_solver,
            feeds: self.feeds.clone(),
            layout: self
                .layout
                .iter()
                .filter(|(id, _)| self.fs.unit(**id).is_some())
                .map(|(id, p)| (*id, [p.x, p.y]))
                .collect(),
            subflowsheets: self.subflowsheets.clone(),
            module_layout: self.module_layout.clone(),
            display_units: self.units,
            results: None,
            inventory_control: self.inventory_control,
            utilities: self.utilities.clone(),
            control_valve_sizing: self.control_valve_sizing.clone(),
        })
    }

    /// Writes the project to `path` and remembers it as the project file.
    ///
    /// The file is replaced atomically (see [`write_atomically`]): a failed or
    /// interrupted save leaves any existing file unchanged, and the editor
    /// keeps its previous project file and saved state.
    pub fn save_to(&mut self, path: &Path) -> Result<(), String> {
        let project = self
            .to_project()
            .ok_or("Choose a property package in Properties before saving.")?;
        let text = project
            .to_json()
            .map_err(|e| format!("Saving failed: {}: {e}", path.display()))?;
        self.write_draft(path, text.as_bytes())
            .map_err(|e| format!("Saving failed: {e}"))?;
        self.path = Some(path.to_path_buf());
        self.draft_digest = Some(sha256(text.as_bytes()));
        self.draft_store = RevisionStore::for_project(path).ok();
        self.set_saved(Some(text));
        self.status = Some(format!("Saved {}.", path.display()));
        Ok(())
    }

    pub(crate) fn report_action(
        &mut self,
        action: FeedbackAction,
        outcome: Result<String, String>,
    ) {
        let is_error = outcome.is_err();
        let message = outcome.unwrap_or_else(|error| error);
        self.action_feedback.push(ActionFeedback {
            action,
            message,
            is_error,
        });
    }

    /// Opens a project file. On failure the current project is unchanged.
    pub fn open_path(&mut self, path: &Path) -> Result<(), String> {
        let (mut project, raw) = Project::load_with_source(path)
            .map_err(|error| format!("Cannot open: {error}.\nFile: {}", path.display()))?;
        let store = RevisionStore::for_project(path).ok();
        if let Some(store) = &store
            && let Ok(history) = store.history()
        {
            project
                .flowsheet
                .reserve_identifiers(history.allocation_floors);
        }
        self.load_project(project);
        self.path = Some(path.to_path_buf());
        self.draft_digest = Some(sha256(raw.as_bytes()));
        self.draft_store = store;
        let saved = self.to_project().and_then(|p| p.to_json().ok());
        self.set_saved(saved);
        let stale = self.count_stale();
        self.status = Some(if stale > 0 {
            format!(
                "Opened {}. {stale} stored result(s) are stale; solve to update.",
                path.display()
            )
        } else {
            format!("Opened {}.", path.display())
        });
        Ok(())
    }

    fn write_draft(&self, path: &Path, contents: &[u8]) -> Result<(), String> {
        let target = RevisionStore::for_project(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if target.is_enabled().map_err(|error| error.to_string())? {
            let current = self
                .path
                .as_deref()
                .and_then(|path| RevisionStore::for_project(path).ok());
            if current.as_ref().map(RevisionStore::directory) != Some(target.directory()) {
                return Err(
                    "This destination has revision history. Open its draft or choose a new file."
                        .into(),
                );
            }
            let digest = self
                .revision_draft_digest()
                .ok_or("Reopen the draft before saving.")?;
            return target
                .write_draft(digest, contents)
                .map_err(|error| error.to_string());
        }
        write_atomically(path, contents).map_err(|error| error.to_string())
    }

    pub(crate) fn revision_draft_digest(&self) -> Option<&str> {
        self.draft_digest.as_deref()
    }

    pub(crate) fn restore_revision_project(&mut self, project: Project) {
        let path = self.path.take();
        let draft_digest = self.draft_digest.take();
        let draft_store = self.draft_store.take();
        let saved = self.saved.take();
        self.load_project(project);
        self.path = path;
        self.draft_digest = draft_digest;
        self.draft_store = draft_store;
        self.set_saved(saved);
    }

    pub(crate) fn active_revision_store(&self) -> Result<Option<RevisionStore>, String> {
        let Some(store) = &self.draft_store else {
            return Ok(None);
        };
        let enabled = store.is_enabled().map_err(|error| error.to_string())?;
        Ok(enabled.then(|| store.clone()))
    }

    /// Opens a preview of a worksheet CSV without changing the sheet.
    pub fn preview_spreadsheet_csv(
        &mut self,
        ctx: &egui::Context,
        id: UnitId,
        path: &Path,
    ) -> Result<(), String> {
        crate::panels::preview_worksheet_csv(self, ctx, id, path)
    }

    pub(crate) fn replace_spreadsheet_csv(
        &mut self,
        id: UnitId,
        path: &Path,
        spec: SpreadsheetSpec,
    ) -> Result<(), String> {
        let count = spec.cells.len();
        self.set_spec(
            id,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec)),
            None,
        )
        .map_err(|e| format!("CSV import failed: {e}"))?;
        self.report_action(
            FeedbackAction::ImportSpreadsheet,
            Ok(format!("Imported {count} cells from {}.", path.display())),
        );
        Ok(())
    }

    pub(crate) fn current_spreadsheet_values(
        &self,
        id: UnitId,
        fps: &Fingerprints,
    ) -> Option<&BTreeMap<String, Result<f64, String>>> {
        let results = self.results.as_ref()?;
        if results.unit_currency(id, fps) != Currency::Current {
            return None;
        }
        results.units.get(&id)?.spreadsheet.as_ref()
    }

    /// Writes the sheet's current values without changing project inputs.
    pub fn export_spreadsheet_csv(&mut self, id: UnitId, path: &Path) -> Result<(), String> {
        self.export_spreadsheet_csv_with_format(id, path, SpreadsheetCsvDialect::CommaDot)
    }

    pub(crate) fn export_spreadsheet_csv_with_format(
        &mut self,
        id: UnitId,
        path: &Path,
        dialect: SpreadsheetCsvDialect,
    ) -> Result<(), String> {
        let result = self.write_spreadsheet_csv(id, path, dialect);
        self.report_action(
            FeedbackAction::ExportSpreadsheet,
            result
                .clone()
                .map(|()| format!("Exported spreadsheet to {}.", path.display())),
        );
        result
    }

    fn write_spreadsheet_csv(
        &mut self,
        id: UnitId,
        path: &Path,
        dialect: SpreadsheetCsvDialect,
    ) -> Result<(), String> {
        let fps = self.fingerprints();
        let spec = self
            .fs
            .unit(id)
            .and_then(|unit| SpreadsheetSpec::of(&unit.spec))
            .ok_or("Choose a spreadsheet before exporting.")?;
        let preview;
        let values = if let Some(values) = self.current_spreadsheet_values(id, &fps) {
            values
        } else if spec.uses_streams() {
            return Err("Solve to update the spreadsheet's stream values before exporting.".into());
        } else {
            preview = spec
                .preview(&self.fs)
                .into_iter()
                .map(|(cell, result)| (cell.to_string(), result.map_err(|e| e.to_string())))
                .collect();
            &preview
        };
        let csv = export_spreadsheet_csv_with_dialect(spec, values, dialect)
            .map_err(|e| format!("CSV export failed: {e}"))?;
        write_atomically(path, csv.as_bytes()).map_err(|e| format!("CSV export failed: {e}"))
    }

    /// Records the serialized project at the last save or open and drops the
    /// cached modified state.
    pub(crate) fn set_saved(&mut self, saved: Option<String>) {
        self.saved = saved;
        self.modified_cache.get_mut().take();
    }

    /// Whether the project changed since it was last saved or opened.
    ///
    /// The answer is cached and recomputed (by serializing the project) only
    /// when the flowsheet revision or another project input changed, so
    /// calling this every frame is cheap.
    pub fn is_modified(&self) -> bool {
        if let Some(cache) = self.modified_cache.borrow().as_ref()
            && cache.matches(self)
        {
            return cache.modified;
        }
        let modified = match (&self.saved, self.to_project()) {
            (_, None) => self.fs.units().next().is_some(),
            (None, Some(_)) => true,
            (Some(saved), Some(p)) => p.to_json().ok().as_ref() != Some(saved),
        };
        *self.modified_cache.borrow_mut() = Some(ModifiedCache {
            revision: self.fs.revision(),
            package: self.package.clone(),
            package_library: self.package_library.clone(),
            recycle_solver: self.recycle_solver,
            feeds: self.feeds.clone(),
            layout: self.layout.clone(),
            subflowsheets: self.subflowsheets.clone(),
            module_layout: self.module_layout.clone(),
            units: self.units,
            results: self.results.clone(),
            inventory_control: self.inventory_control,
            utilities: self.utilities.clone(),
            control_valve_sizing: self.control_valve_sizing.clone(),
            modified,
            snapshot_digest: None,
        });
        modified
    }

    pub(crate) fn matches_revision_snapshot(&self, digest: &str) -> bool {
        use flowsheet_project::revisions::{sha256, snapshot_bytes};

        self.is_modified();
        let mut cache = self.modified_cache.borrow_mut();
        let current = cache
            .as_mut()
            .unwrap()
            .snapshot_digest
            .get_or_insert_with(|| {
                let project = self.study_project()?;
                snapshot_bytes(&project).ok().map(|bytes| sha256(&bytes))
            });
        current.as_deref() == Some(digest)
    }

    /// Current input fingerprints (none without a package). Cached on the
    /// flowsheet revision, feed compositions, package and recycle method.
    pub fn fingerprints(&mut self) -> Fingerprints {
        if let Some(c) = &self.fingerprint_cache
            && c.revision == self.fs.revision()
            && c.package == self.package
            && c.package_library == self.package_library
            && c.recycle_solver == self.recycle_solver
            && c.feeds == self.feeds
            && c.control_valve_sizing == self.control_valve_sizing
            && c.subflowsheets == self.subflowsheets
        {
            return c.fingerprints.clone();
        }
        let package = match &self.package {
            Some(p) => self.package_cache.get(p).built.as_ref().ok(),
            None => None,
        };
        let fingerprints = Fingerprints::compute_with_scopes(
            &self.fs,
            &self.feeds,
            package,
            &self.package_library,
            &self.subflowsheets,
        )
        .with_recycle_solver(self.recycle_solver)
        .with_control_valve_sizing(&self.control_valve_sizing)
        .with_solve_blocks(&self.subflowsheets);
        let package_transitions = self.preview_transitions();
        self.fingerprint_cache = Some(FingerprintCache {
            revision: self.fs.revision(),
            package: self.package.clone(),
            package_library: self.package_library.clone(),
            recycle_solver: self.recycle_solver,
            feeds: self.feeds.clone(),
            subflowsheets: self.subflowsheets.clone(),
            control_valve_sizing: self.control_valve_sizing.clone(),
            fingerprints: fingerprints.clone(),
            package_transitions,
        });
        fingerprints
    }

    /// Inspect individual scope crossings even while another branch is incomplete.
    /// Solving still uses the engine's strict whole-graph assignment.
    fn preview_transitions(&self) -> TransitionPreview {
        let mut preview = TransitionPreview::default();
        let Some(default) = &self.package else {
            return preview;
        };
        if !self.subflowsheets.iter().any(|w| w.package.is_some()) {
            return preview;
        }
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let assignments = tree.package_assignments(default, &self.package_library);
        let packages = self.fs.preview_unit_packages(&assignments);
        let scope = |id| assignments.scopes.get(&id).map(|s| s.tag);
        let path = |id| {
            tree.innermost(id)
                .map_or_else(|| "Project".into(), |i| tree.path(i))
        };
        let mut contracts = BTreeMap::new();
        let check = |source, destination| {
            let alternate = if source == PackageId::LEGACY_ALTERNATE {
                Some(
                    default
                        .prepare()
                        .and_then(|p| p.cutter_alternate().map(|a| a.selection().clone()))
                        .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            let from = alternate
                .as_ref()
                .or_else(|| self.package_selection(source))
                .ok_or("Missing source package")?;
            let to = self
                .package_selection(destination)
                .ok_or("Missing destination package")?;
            flowsheet_project::package_compatibility(from, to)
        };
        for stream in self.fs.material_streams() {
            let (from, to) = (stream.from.unit, stream.to.unit);
            if scope(from) == scope(to) {
                continue;
            }
            let source = packages[&from];
            let destination = tree.package_id_for_unit(to);
            let unset = self.fs.unit(from).is_some_and(|u| {
                u.kind == UnitKind::StreamCutter
                    && flowsheet_project::cutter_destination(&u.spec).is_none()
            });
            let error = if unset {
                Some("Choose a destination")
            } else if source == destination {
                continue;
            } else {
                contracts
                    .entry((source, destination))
                    .or_insert_with(|| check(source, destination))
                    .as_ref()
                    .err()
                    .map(String::as_str)
            };
            if let Some(reason) = error {
                let name = if unset {
                    "Unset cutter"
                } else {
                    self.package_name(source)
                };
                preview.errors.insert(
                    stream.id,
                    format!(
                        "{}: {} ({name}) to {} ({}): {reason}",
                        stream.name,
                        path(from),
                        path(to),
                        self.package_name(destination)
                    ),
                );
            } else {
                preview.valid.insert(
                    stream.id,
                    PackageTransition {
                        source,
                        destination,
                    },
                );
            }
        }
        preview
    }

    pub(crate) fn package_transitions(&self) -> &TransitionPreview {
        &self
            .fingerprint_cache
            .as_ref()
            .expect("fingerprints initialized")
            .package_transitions
    }

    pub(crate) fn package_name(&self, id: PackageId) -> &str {
        match id {
            PackageId::DEFAULT => self
                .package
                .as_ref()
                .map_or("Project package", |p| p.variant.descriptor().display_name),
            PackageId::LEGACY_ALTERNATE => self
                .package
                .as_ref()
                .and_then(PackageSelection::cutter_alternate_choice)
                .map_or("Alternate package", |p| p.descriptor().display_name),
            _ => self
                .package_library
                .get(&id)
                .map_or("Unavailable package", |p| p.display_name()),
        }
    }

    pub(crate) fn composition<'a>(
        &'a self,
        stream: &'a StreamResult,
    ) -> Option<ResultComposition<'a>> {
        ResultComposition::new(stream, self.package.as_ref()?, &self.package_library)
    }

    /// A cutter's unit package describes its outlet, not the incoming stream.
    pub(crate) fn receiving_package(&self, id: StreamId) -> Option<&PackageSelection> {
        let unit = self.fs.stream(id)?.to.unit;
        if self.fs.unit(unit)?.kind != UnitKind::StreamCutter {
            return self.package_for_unit(unit);
        }
        let default = self.package.as_ref()?;
        let assignments = SubflowsheetTree::new(&self.subflowsheets)
            .package_assignments(default, &self.package_library);
        let id = self.fs.preview_cutter_inlet(&assignments, unit);
        Some(self.package_selection(id).unwrap_or(default))
    }

    pub(crate) fn package_for_unit(&self, id: UnitId) -> Option<&PackageSelection> {
        let default = self.package.as_ref()?;
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let package = if self.package_library.is_empty() {
            tree.package_id_for_unit(id)
        } else {
            let assignments = tree.package_assignments(default, &self.package_library);
            self.fs
                .preview_unit_packages(&assignments)
                .get(&id)
                .copied()
                .unwrap_or(PackageId::DEFAULT)
        };
        Some(self.package_selection(package).unwrap_or(default))
    }

    pub(crate) fn package_selection(&self, id: PackageId) -> Option<&PackageSelection> {
        if id == PackageId::DEFAULT {
            self.package.as_ref()
        } else {
            self.package_library.get(&id).map(|entry| &entry.selection)
        }
    }

    /// Feed composition problems (missing package, missing or invalid fractions).
    pub fn input_issues(&self) -> Vec<InputIssue> {
        match &self.package {
            Some(package) => {
                let tree = SubflowsheetTree::new(&self.subflowsheets);
                let assignments = tree.package_assignments(package, &self.package_library);
                let assigned = self.fs.preview_unit_packages(&assignments);
                flowsheet_project::input_issues_for(&self.fs, &self.feeds, |id| {
                    self.package_selection(assigned[&id]).unwrap_or(package)
                })
            }
            None => Vec::new(),
        }
    }

    fn retain_results_for_previous_components(&mut self) {
        if self.results.is_some() && self.result_components.is_none() {
            self.result_components = self.package.as_ref().map(|p| p.components.clone());
        }
    }

    pub(crate) fn result_values(&self) -> Option<&ResultSet> {
        if let Some(components) = &self.result_components
            && self
                .package
                .as_ref()
                .is_none_or(|p| p.components != *components)
        {
            return None;
        }
        self.results.as_ref()
    }

    pub(crate) fn unit_result_values(&self, id: UnitId, status: ItemStatus) -> Option<&UnitResult> {
        self.result_values_for_status(status)?.units.get(&id)
    }

    fn result_values_for_status(&self, status: ItemStatus) -> Option<&ResultSet> {
        if matches!(
            status,
            ItemStatus::Solved | ItemStatus::Warning | ItemStatus::Stale
        ) {
            self.result_values()
        } else {
            None
        }
    }

    /// Display status of a unit.
    pub fn unit_status(&self, id: UnitId, fps: &Fingerprints, issues: &[InputIssue]) -> ItemStatus {
        if self.fs.unit_status(id) != Some(UnitStatus::Ready)
            || issues.iter().any(|i| i.unit == id)
            || (self.package.is_none()
                && self.fs.unit(id).is_some_and(|u| u.kind == UnitKind::Feed))
        {
            return ItemStatus::Underspecified;
        }
        self.ready_unit_status(id, fps)
    }

    /// Display status of all units for a canvas or overview pass.
    pub(crate) fn unit_statuses<'a>(
        &'a self,
        fps: &'a Fingerprints,
        checks: &'a crate::unit_availability::UnitChecks,
    ) -> impl Iterator<Item = (UnitId, ItemStatus)> + 'a {
        let invalid: HashSet<_> = checks.issues.iter().map(|issue| issue.unit).collect();
        self.fs.unit_statuses().map(move |(unit, readiness)| {
            let status = if checks.warnings.contains_key(&unit.id) {
                ItemStatus::Warning
            } else if readiness != UnitStatus::Ready
                || invalid.contains(&unit.id)
                || (self.package.is_none() && unit.kind == UnitKind::Feed)
            {
                ItemStatus::Underspecified
            } else {
                self.ready_unit_status(unit.id, fps)
            };
            (unit.id, status)
        })
    }

    fn ready_unit_status(&self, id: UnitId, fps: &Fingerprints) -> ItemStatus {
        if self.unit_failure(id, fps).is_some() {
            return ItemStatus::Failed;
        }
        let Some(results) = &self.results else {
            return ItemStatus::Ready;
        };
        match results.unit_currency(id, fps) {
            Currency::Current => {
                let unit = &results.units[&id];
                if unit.warnings.is_empty()
                    && unit
                        .spreadsheet
                        .as_ref()
                        .is_none_or(|cells| cells.values().all(Result::is_ok))
                {
                    ItemStatus::Solved
                } else {
                    ItemStatus::Warning
                }
            }
            Currency::Stale => ItemStatus::Stale,
            Currency::Missing => ItemStatus::Ready,
        }
    }

    pub(crate) fn unit_failure(&self, id: UnitId, fps: &Fingerprints) -> Option<&Failure> {
        self.failure.as_ref().filter(|f| {
            f.unit == Some(id)
                && f.unit_fingerprint.is_some()
                && f.unit_fingerprint == fps.units.get(&id).copied()
                && f.currency(fps) == Currency::Current
        })
    }

    /// Display status of a stream result, or `None` if it has none.
    pub fn stream_status(&self, id: StreamId, fps: &Fingerprints) -> Option<ItemStatus> {
        self.stream_presentation(id, fps).status
    }

    /// Resolve validity, displayable values and the failure cause together.
    pub(crate) fn stream_presentation(
        &self,
        id: StreamId,
        fps: &Fingerprints,
    ) -> StreamPresentation<'_> {
        let Some(stream) = self.fs.stream(id) else {
            return StreamPresentation::default();
        };
        let failure = self.unit_failure(stream.from.unit, fps).or_else(|| {
            self.unit_failure(stream.to.unit, fps)
                .filter(|_| self.fs.stream_medium(id) == Some(PortMedium::Energy))
        });
        if let Some(failure) = failure {
            return StreamPresentation {
                status: Some(ItemStatus::Failed),
                diagnostic: Some(&failure.message),
                ..Default::default()
            };
        }
        let Some(results) = &self.results else {
            return StreamPresentation::default();
        };
        let status = match results.stream_currency(&self.fs, id, fps) {
            Currency::Current
                if results
                    .streams
                    .get(&id)
                    .is_some_and(|r| !r.warnings.is_empty()) =>
            {
                ItemStatus::Warning
            }
            Currency::Current => ItemStatus::Solved,
            Currency::Stale => ItemStatus::Stale,
            Currency::Missing => return StreamPresentation::default(),
        };
        let values = self.result_values_for_status(status);
        StreamPresentation {
            status: Some(status),
            material: values.and_then(|r| r.streams.get(&id)),
            energy: values.and_then(|r| r.energy_streams.get(&id)),
            diagnostic: None,
        }
    }

    /// Number of stored unit and stream results that are stale.
    pub fn count_stale(&mut self) -> usize {
        let fps = self.fingerprints();
        let Some(r) = &self.results else {
            return 0;
        };
        r.units
            .keys()
            .filter(|id| self.fs.unit(**id).is_some())
            .filter(|id| r.unit_currency(**id, &fps) == Currency::Stale)
            .count()
            + r.streams
                .keys()
                .filter(|id| r.stream_currency(&self.fs, **id, &fps) == Currency::Stale)
                .count()
    }

    pub(crate) fn package_solve_blocker(&mut self) -> Option<PackageSolveBlocker> {
        let Some(package) = &self.package else {
            return Some(PackageSolveBlocker::Prerequisite(
                "Choose components and a property package in Properties.".into(),
            ));
        };
        let prepared = match &self.package_cache.get(package).built {
            Ok(prepared) => prepared,
            Err(error) => {
                return Some(PackageSolveBlocker::Prerequisite(format!(
                    "The property package cannot be built: {}",
                    plain_diagnostic(error)
                )));
            }
        };
        prepared
            .package()
            .require_flowsheet_equilibrium()
            .err()
            .map(|_| {
                PackageSolveBlocker::AnalysisOnly(package.variant.descriptor().limitations.into())
            })
    }

    pub(crate) fn set_auto_solve(&mut self, enabled: bool) {
        self.auto_solve = enabled && self.package_solve_blocker().is_none();
    }

    /// Why a solve cannot start now, if it cannot.
    pub fn solve_blocker(&mut self) -> Option<SolveBlocker> {
        if self.is_solving() {
            return Some(SolveBlocker::Running);
        }
        self.package_solve_blocker()
            .map(PackageSolveBlocker::reason)
            .or_else(|| {
                self.fs
                    .recycle_diagnostics()
                    .into_iter()
                    .next()
                    .map(|diagnostic| diagnostic.message)
            })
            .or_else(|| {
                self.input_issues()
                    .into_iter()
                    .next()
                    .map(|issue| issue.message)
            })
            .map(SolveBlocker::Prerequisite)
    }

    /// Starts a background solve of the current inputs. Without `repaint`
    /// the caller must poll [`Self::poll_solve`] (tests do this).
    pub fn start_solve(&mut self, repaint: Option<eframe::egui::Context>) {
        self.start_solve_with_capture(repaint, true);
    }

    fn start_solve_with_capture(&mut self, repaint: Option<eframe::egui::Context>, record: bool) {
        if self.solve_blocker().is_some() {
            return;
        }
        let Some(project) = self.to_project() else {
            return;
        };
        let package = match &self.package_cache.get(&project.package).built {
            Ok(p) => p.clone(),
            Err(_) => return,
        };
        let capture = if record {
            match self.active_revision_store().and_then(|store| {
                store
                    .map(|store| RunCapture::flowsheet(&store, &project, &package))
                    .transpose()
                    .map_err(|error| error.to_string())
            }) {
                Ok(capture) => capture,
                Err(error) => {
                    self.report_action(
                        FeedbackAction::RecordCalculation,
                        Err(format!("Could not record calculation inputs: {error}")),
                    );
                    return;
                }
            }
        } else {
            None
        };
        let inputs = self.fingerprints();
        self.last_attempt = Some(inputs.combined());
        self.job = Some(SolveJob::spawn(project, package, inputs, repaint, capture));
        self.solve_activity = Some(SolveActivity::Started);
    }

    /// Cancels a running solve. The result, if it still arrives, is discarded
    /// and earlier results keep their currency.
    ///
    /// The cancelled inputs stay recorded as the last attempt on purpose:
    /// clearing it would make auto-solve restart the very calculation the
    /// user just stopped on the next frame. Auto-solve resumes with the next
    /// input change; F5 (or Solve) retries the unchanged inputs at once.
    pub fn cancel_solve(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
            self.solve_activity = Some(SolveActivity::Cancelled);
        }
    }

    /// Whether a background solve is running.
    pub fn is_solving(&self) -> bool {
        self.job.is_some()
    }

    /// `(completed, total, recycle_iteration)` of the running solve.
    pub fn solve_progress(&self) -> Option<(usize, usize, usize)> {
        self.job.as_ref().map(SolveJob::progress)
    }

    /// Collects a finished background solve. Returns `true` if one finished.
    pub fn poll_solve(&mut self) -> bool {
        let Some((outcome, record_error)) = self.job.as_ref().and_then(SolveJob::try_take) else {
            return false;
        };
        let job = self.job.take().expect("job present");
        match outcome {
            SolveOutcome::Solved(results) => {
                self.solve_activity = Some(SolveActivity::Solved);
                self.results = Some(*results);
                self.result_revision = self.result_revision.wrapping_add(1);
                self.result_components = None;
                self.failure = None;
            }
            SolveOutcome::Failed(f, _) if f.cancelled => {
                self.solve_activity = Some(SolveActivity::Cancelled);
            }
            // The worker solved a snapshot. A deleted unit has no place in
            // the current project to report its failure.
            SolveOutcome::Failed(f, _) if f.unit.is_some_and(|id| self.fs.unit(id).is_none()) => {
                self.solve_activity = Some(SolveActivity::FailedAfterUnitRemoval);
            }
            SolveOutcome::Failed(f, completed_at_unix_s) => {
                self.solve_activity = Some(SolveActivity::Failed);
                self.failure = Some(Failure {
                    unit: f.unit,
                    field: f.field,
                    module_target: f.module_target,
                    unit_fingerprint: f.unit.and_then(|u| job.inputs.units.get(&u).copied()),
                    message: f.message,
                    recycle: f.recycle,
                    inputs: job.inputs.combined(),
                    completed_at_unix_s,
                });
            }
        }
        if let Some(error) = record_error {
            self.report_action(
                FeedbackAction::RecordCalculation,
                Err(format!("Could not save calculation record: {error}")),
            );
        }
        true
    }

    /// Blocks until a running solve finishes (tests and the self-test).
    pub fn wait_for_solve(&mut self) {
        while self.is_solving() {
            if !self.poll_solve() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }

    /// Starts an automatic solve if enabled, idle, complete and changed
    /// since the last attempt.
    pub fn auto_solve_if_due(&mut self, repaint: Option<eframe::egui::Context>) {
        if !self.auto_solve || self.is_solving() {
            return;
        }
        let combined = self.fingerprints().combined();
        if self.last_attempt == Some(combined) {
            return;
        }
        self.start_solve_with_capture(repaint, false);
    }
}

#[cfg(test)]
pub(crate) fn scoped_mixture(default: &[&str]) -> (Editor, StreamId, StreamId) {
    use flowsheet_project::{LibraryPackage, PackageChoice};
    let mut project = Project::new(PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        default.iter().map(|s| s.to_string()).collect(),
        "Test",
    ));
    project.package_library.insert(
        PackageId(2),
        LibraryPackage {
            name: None,
            selection: PackageSelection::zero_interactions(
                PackageChoice::PengRobinsonBostonMathias,
                vec!["ethane".into(), "methane".into()],
                "Test",
            ),
        },
    );
    let mut pair = |scoped: bool| {
        let fs = &mut project.flowsheet;
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(320.0),
                pressure_pa: Some(101325.0),
                molar_flow_mol_s: Some(1.0),
            },
        );
        let mut x = vec![0.8, 0.2];
        if scoped {
            project.subflowsheets.push(Subflowsheet {
                units: vec![feed, product],
                minimized: false,
                tag: 1,
                name: None,
                parent: None,
                solve_as_block: None,
                package: Some(PackageId(2)),
            });
        } else {
            x.resize(default.len(), 0.0);
        }
        project.feeds.insert(feed, x);
        fs.connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap()
    };
    let local = pair(true);
    let global = pair(false);
    let mut ed = Editor::default();
    ed.load_project(project);
    ed.start_solve(None);
    ed.wait_for_solve();
    assert!(ed.results.is_some());
    (ed, local, global)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_mixture_reused_id_cannot_relabel_stale_results() {
        let (mut ed, local, global) = scoped_mixture(&["methane", "ethane"]);
        ed.edit_infallible("Inherit".into(), None, |inputs| {
            inputs.subflowsheets[0].package = None
        });
        let mut replacement = ed.package_library[&PackageId(2)].clone();
        replacement.selection.components.reverse();
        ed.edit_infallible("Remove".into(), None, |inputs| {
            inputs.package_library.remove(&PackageId(2));
        });
        ed.edit_infallible("Add".into(), None, |inputs| {
            inputs.package_library.insert(PackageId(2), replacement);
        });
        let results = ed.results.as_ref().unwrap();
        assert!(!results.streams.contains_key(&local));
        assert!(results.streams.contains_key(&global));
    }

    #[test]
    fn scoped_mixture_remove_package_and_reopen() {
        for last in [true, false] {
            let (mut ed, local, global) = scoped_mixture(&["methane", "ethane", "propane"]);
            if !last {
                ed.package_library
                    .insert(PackageId(3), ed.package_library[&PackageId(2)].clone());
            }
            ed.edit_infallible("Inherit".into(), None, |inputs| {
                inputs.subflowsheets[0].package = None
            });
            // Project API users can also remove the package before serializing.
            let mut direct = ed.to_project().unwrap();
            direct.package_library.remove(&PackageId(2));
            let saved = Project::from_json(&direct.to_json().unwrap()).unwrap();
            assert!(!saved.results.unwrap().streams.contains_key(&local));
            ed.edit_infallible("Remove".into(), None, |inputs| {
                inputs.package_library.remove(&PackageId(2));
            });
            let project = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
            let results = project.results.unwrap();
            assert!(results.streams.contains_key(&global));
            assert!(!results.streams.contains_key(&local));
        }
    }

    #[test]
    fn model_change_supersedes_a_running_solve_and_restarts_auto_solve() {
        use flowsheet_project::PackageChoice;

        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.package.as_mut().unwrap().kij[0][1] = 0.02;
        ed.package.as_mut().unwrap().kij[1][0] = 0.02;
        ed.package.as_mut().unwrap().ph_minimum_temperature_k = 200.0;
        ed.start_solve(None);
        ed.wait_for_solve();
        let results = ed.results.clone().expect("baseline result");
        ed.start_solve(None);
        ed.auto_solve = true;
        let last_attempt = ed.last_attempt;
        let before = ed.to_project();

        assert!(
            ed.change_package_model(PackageChoice::NrtlIdealGas)
                .is_err()
        );
        assert!(ed.is_solving());
        assert_eq!(ed.last_attempt, last_attempt);
        assert_eq!(ed.to_project(), before);

        let before = before.unwrap();
        let expected = PackageSelection::default_for(
            PackageChoice::SoaveRedlichKwong,
            before.package.components.clone(),
            "Explicit zero-kij approximation selected in Change package.",
        );
        let preview = ModelChange::preview(&ed, PackageChoice::SoaveRedlichKwong).unwrap();
        assert!(
            preview
                .effects
                .iter()
                .any(|effect| effect.contains("explicit zero-kij matrix"))
        );
        assert!(
            preview
                .effects
                .iter()
                .any(|effect| effect.contains("PH search interval · 200"))
        );
        assert!(ed.is_solving());
        assert_eq!(ed.last_attempt, last_attempt);
        assert_eq!(ed.results.as_ref(), Some(&results));

        ed.change_package_model(PackageChoice::SoaveRedlichKwong)
            .unwrap();
        assert_eq!(ed.package.as_ref(), Some(&expected));
        assert!(expected.kij.iter().flatten().all(|&value| value == 0.0));
        assert!(!ed.is_solving());
        assert!(!ed.poll_solve());
        assert_eq!(ed.results.as_ref(), Some(&results));
        assert_eq!(ed.feeds, before.feeds);
        ed.auto_solve_if_due(None);
        assert!(ed.is_solving());
        ed.wait_for_solve();
        assert!(ed.failure.is_none(), "{:?}", ed.failure);
        let fps = ed.fingerprints();
        let updated = ed.results.as_ref().unwrap();
        assert_ne!(updated.provenance, results.provenance);
        assert!(
            updated
                .units
                .keys()
                .all(|&id| updated.unit_currency(id, &fps) == Currency::Current)
        );
    }

    #[test]
    fn connect_accepts_either_drag_direction() {
        let mut ed = Editor::default();
        let feed = ed.add_unit_at(UnitKind::Feed, pos2(-100.0, 0.0));
        let valve = ed.add_unit_at(UnitKind::Valve, pos2(200.0, 0.0));
        // Dragged from the inlet back to the outlet.
        let id = ed
            .connect(PortRef::new(valve, 0), PortRef::new(feed, 0))
            .expect("connected");
        let s = ed.fs.stream(id).unwrap();
        assert_eq!(s.from, PortRef::new(feed, 0));
        assert_eq!(s.to, PortRef::new(valve, 0));
        assert_eq!(ed.selection, Some(Selection::Stream(id)));
    }

    #[test]
    fn rejected_connection_sets_status() {
        let mut ed = Editor::default();
        let a = ed.add_unit_at(UnitKind::Feed, pos2(-100.0, 0.0));
        let b = ed.add_unit_at(UnitKind::Feed, pos2(200.0, 0.0));
        assert!(!ed.can_connect(PortRef::new(a, 0), PortRef::new(b, 0)));
        assert!(ed.connect(PortRef::new(a, 0), PortRef::new(b, 0)).is_none());
        assert!(ed.status.is_some());
        assert_eq!(ed.fs.streams().count(), 0);
    }

    #[test]
    fn deleting_a_unit_removes_layout_streams_and_composition() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let feed = ed.fs.units().find(|u| u.kind == UnitKind::Feed).unwrap().id;
        let mixer = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Mixer)
            .unwrap()
            .id;
        ed.selection = Some(Selection::Unit(feed));
        let layout = ed.layout[&feed];
        let fractions = ed.feeds[&feed].clone();
        let stream = ed.fs.stream_at(PortRef::new(feed, 0)).unwrap().clone();
        ed.delete_selection();
        assert!(ed.fs.unit(feed).is_none());
        assert!(!ed.layout.contains_key(&feed));
        assert!(!ed.feeds.contains_key(&feed));
        assert_eq!(ed.fs.streams().count(), 6);
        assert_eq!(
            ed.fs.unit_status(mixer),
            Some(flowsheet_core::UnitStatus::Underspecified)
        );
        assert!(ed.undo());
        assert_eq!(ed.layout[&feed], layout);
        assert_eq!(ed.feeds[&feed], fractions);
        assert_eq!(ed.fs.stream(stream.id), Some(&stream));
        assert!(ed.redo());
        assert!(ed.fs.unit(feed).is_none());
    }

    #[test]
    fn add_unit_near_avoids_stacking() {
        let mut ed = Editor::default();
        let a = ed.add_unit_near(UnitKind::Heater, pos2(100.0, 100.0));
        let b = ed.add_unit_near(UnitKind::Heater, pos2(100.0, 100.0));
        assert_ne!(ed.layout[&a], ed.layout[&b]);
    }

    #[test]
    fn adding_a_unit_at_the_identifier_limit_leaves_the_project_untouched() {
        let mut ed = Editor::default();
        let product = ed.add_unit_at(UnitKind::Product, pos2(100.0, 100.0));
        let mut unit = ed.fs.unit(product).unwrap().clone();
        unit.id = UnitId(flowsheet_core::MAX_IDENTIFIER);
        ed.fs = Flowsheet::restore([unit], []).unwrap();
        let before = ed.fs.clone();
        let layout = ed.layout.clone();
        let selection = ed.selection;

        assert!(
            ed.try_add_unit_near(UnitKind::Feed, pos2(0.0, 0.0))
                .is_none()
        );
        assert_eq!(ed.fs, before);
        assert_eq!(ed.layout, layout);
        assert_eq!(ed.selection, selection);
        assert!(ed.status.unwrap().contains("unit identifier"));
    }

    #[test]
    fn demonstration_is_complete_and_ready_to_solve() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        assert_eq!(ed.fs.units().count(), 8);
        assert_eq!(ed.fs.streams().count(), 7);
        assert!(ed.fs.recycle_diagnostics().is_empty());
        assert!(ed.input_issues().is_empty());
        assert_eq!(ed.solve_blocker(), None);
        let fps = ed.fingerprints();
        assert!(
            ed.fs
                .units()
                .all(|u| ed.unit_status(u.id, &fps, &[]) == ItemStatus::Ready)
        );
        assert!(ed.content_bounds().is_some());
        assert!(ed.is_modified());
    }

    #[test]
    fn solving_marks_results_current_and_edits_mark_them_stale() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.start_solve(None);
        ed.wait_for_solve();
        assert!(ed.failure.is_none(), "{:?}", ed.failure);
        let fps = ed.fingerprints();
        for u in ed.fs.units() {
            assert_eq!(
                ed.unit_status(u.id, &fps, &[]),
                ItemStatus::Solved,
                "{}",
                u.name
            );
        }
        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            flowsheet_core::UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(6.0e6)),
            },
        );
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(valve, &fps, &[]), ItemStatus::Stale);
        ed.start_solve(None);
        ed.wait_for_solve();
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(valve, &fps, &[]), ItemStatus::Failed);
        let failure = ed.failure.as_ref().unwrap();
        assert!(failure.message.contains("V-100"));
        let inlet = ed.fs.stream_at(PortRef::new(valve, 0)).unwrap().id;
        let outlet = ed.fs.stream_at(PortRef::new(valve, 1)).unwrap().id;
        let presented = ed.stream_presentation(outlet, &fps);
        assert_eq!(presented.status, Some(ItemStatus::Failed));
        assert_eq!(presented.diagnostic, Some(failure.message.as_str()));
        assert!(presented.material.is_none());
        assert!(ed.results.as_ref().unwrap().streams.contains_key(&outlet));
        assert!(ed.stream_presentation(inlet, &fps).material.is_some());
        assert_eq!(ed.stream_status(inlet, &fps), Some(ItemStatus::Solved));
        let mixer = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Mixer)
            .unwrap()
            .id;
        assert_eq!(ed.unit_status(mixer, &fps, &[]), ItemStatus::Solved);
        // The separator keeps its old, now stale, values; none are current.
        let sep = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Separator)
            .unwrap()
            .id;
        assert_eq!(ed.unit_status(sep, &fps, &[]), ItemStatus::Stale);
    }

    #[test]
    fn scope_preview_keeps_valid_links_and_names_incompatible_crossings() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let default = ed.package.as_ref().unwrap();
        let alternate = default
            .prepare()
            .unwrap()
            .cutter_alternate()
            .unwrap()
            .selection()
            .clone();
        for (id, selection, name) in [(2, alternate, "Cold"), (3, default.clone(), "Other")] {
            ed.package_library.insert(
                PackageId(id),
                flowsheet_project::LibraryPackage {
                    name: Some(name.into()),
                    selection,
                },
            );
        }
        let feeds: Vec<_> = ed
            .fs
            .units()
            .filter(|u| u.kind == UnitKind::Feed)
            .take(2)
            .map(|u| u.id)
            .collect();
        for (index, &id) in feeds.iter().enumerate() {
            ed.subflowsheets.push(Subflowsheet {
                tag: index as u64 + 1,
                units: vec![id],
                name: None,
                minimized: false,
                parent: None,
                package: Some(PackageId(index as u64 + 2)),
                solve_as_block: None,
            });
        }
        ed.fingerprints();
        let preview = ed.package_transitions();
        assert_eq!(preview.valid.len(), 1);
        let stream = ed.fs.stream_at(PortRef::new(feeds[1], 0)).unwrap();
        let message = &preview.errors[&stream.id];
        for name in [
            stream.name.as_str(),
            "SF-02",
            "Other",
            "Project",
            ed.package_name(PackageId::DEFAULT),
        ] {
            assert!(message.contains(name), "{message}");
        }
    }

    #[test]
    fn scope_history_cancels_obsolete_solves_and_preserves_presentation_edits() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let ids: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        ed.replace_selection(ids.iter().copied().map(Selection::Unit));
        ed.create_window();
        ed.edit_infallible("Block".into(), None, |inputs| {
            inputs.subflowsheets[0].solve_as_block = Some(Default::default())
        });
        ed.start_solve(None);
        assert!(ed.is_solving());
        assert!(ed.undo());
        assert!(!ed.is_solving());
        assert!(ed.redo());
        ed.start_solve(None);
        ed.wait_for_solve();
        ed.rename_window(1, "New");
        ed.toggle_window(0);
        ed.move_selection(egui::vec2(40.0, 10.0), None);
        for _ in 0..3 {
            assert!(ed.undo());
            let fps = ed.fingerprints();
            assert_eq!(ed.unit_status(ids[0], &fps, &[]), ItemStatus::Solved);
        }
        assert!(ed.undo());
        assert!(ed.redo());
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(ids[0], &fps, &[]), ItemStatus::Ready);
    }

    #[test]
    fn scope_history_never_revives_block_method_or_membership_results() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let ids: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        ed.replace_selection(ids.iter().copied().map(Selection::Unit));
        ed.create_window();
        ed.edit_infallible("Block".into(), None, |inputs| {
            inputs.subflowsheets[0].solve_as_block = Some(Default::default())
        });
        for method in [true, false] {
            ed.edit_infallible("Change block".into(), None, |inputs| {
                let scope = &mut inputs.subflowsheets[0];
                if method {
                    scope.solve_as_block.as_mut().unwrap().method = RecycleSolver::Broyden;
                } else {
                    scope.units.pop();
                }
            });
            ed.start_solve(None);
            ed.wait_for_solve();
            for expected in [ItemStatus::Solved, ItemStatus::Stale, ItemStatus::Ready] {
                match expected {
                    ItemStatus::Stale => assert!(ed.undo()),
                    ItemStatus::Ready => assert!(ed.redo()),
                    _ => {}
                }
                let fps = ed.fingerprints();
                assert_eq!(ed.unit_status(ids[0], &fps, &[]), expected);
            }
        }
    }

    #[test]
    fn history_never_revives_stale_results() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        let mixer = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Mixer)
            .unwrap()
            .id;
        let outlet = ed.fs.stream_at(PortRef::new(valve, 1)).unwrap().id;
        ed.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(1.6e6)),
            },
            None,
        )
        .unwrap();
        ed.start_solve(None);
        ed.wait_for_solve();
        assert!(ed.failure.is_none(), "{:?}", ed.failure);
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(valve, &fps, &[]), ItemStatus::Solved);
        assert!(ed.undo());
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(valve, &fps, &[]), ItemStatus::Stale);
        assert_eq!(ed.stream_status(outlet, &fps), Some(ItemStatus::Stale));
        assert!(ed.redo());
        let fps = ed.fingerprints();
        assert_eq!(ed.unit_status(valve, &fps, &[]), ItemStatus::Ready);
        assert_eq!(ed.stream_status(outlet, &fps), None);
        assert_eq!(ed.unit_status(mixer, &fps, &[]), ItemStatus::Solved);
    }

    #[test]
    fn auto_solve_runs_once_per_input_change() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.auto_solve = true;
        ed.auto_solve_if_due(None);
        assert!(ed.is_solving());
        ed.wait_for_solve();
        ed.auto_solve_if_due(None);
        assert!(!ed.is_solving(), "unchanged inputs must not solve again");
        let feed = ed.fs.units().find(|u| u.kind == UnitKind::Feed).unwrap().id;
        ed.feeds.get_mut(&feed).unwrap().swap(0, 1);
        ed.auto_solve_if_due(None);
        assert!(ed.is_solving());
        ed.cancel_solve();
        assert!(!ed.is_solving());
        assert!(matches!(ed.solve_activity, Some(SolveActivity::Cancelled)));
    }

    #[test]
    fn cancelled_auto_solve_is_not_restarted_until_inputs_change() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.auto_solve = true;
        ed.auto_solve_if_due(None);
        assert!(ed.is_solving());
        ed.cancel_solve();
        ed.auto_solve_if_due(None);
        assert!(!ed.is_solving(), "cancel must not restart at once");
        assert!(matches!(ed.solve_activity, Some(SolveActivity::Cancelled)));
        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            flowsheet_core::UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(2.0e6)),
            },
        );
        ed.auto_solve_if_due(None);
        assert!(ed.is_solving(), "an input change solves again");
        ed.cancel_solve();
    }

    #[test]
    fn deleting_the_failed_unit_clears_the_failure() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            flowsheet_core::UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(6.0e6)),
            },
        );
        ed.start_solve(None);
        ed.wait_for_solve();
        assert_eq!(ed.failure.as_ref().and_then(|f| f.unit), Some(valve));
        // Deleting another unit keeps the failure.
        let product = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Product)
            .unwrap()
            .id;
        ed.selection = Some(Selection::Unit(product));
        ed.delete_selection();
        assert!(ed.failure.is_some());
        ed.selection = Some(Selection::Unit(valve));
        ed.delete_selection();
        assert!(ed.failure.is_none());
    }

    #[test]
    fn a_running_solve_cannot_report_failure_for_a_deleted_unit() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            flowsheet_core::UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(6.0e6)),
            },
        );
        ed.start_solve(None);
        assert!(ed.is_solving());
        ed.selection = Some(Selection::Unit(valve));
        ed.delete_selection();
        ed.wait_for_solve();
        assert!(ed.results.is_none());
        assert!(ed.failure.is_none());
    }

    #[test]
    fn a_second_solve_request_keeps_the_running_job() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.start_solve(None);
        assert_eq!(ed.solve_blocker(), Some(SolveBlocker::Running));
        let first_attempt = ed.last_attempt.unwrap();

        let valve = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: flowsheet_core::PressureSpec::OutletPressure(Some(2.0e6)),
            },
        );
        assert_ne!(ed.fingerprints().combined(), first_attempt);
        ed.start_solve(None);
        assert_eq!(ed.last_attempt, Some(first_attempt));
        ed.wait_for_solve();
        assert!(ed.results.is_some());
        assert_eq!(ed.solve_blocker(), None);
    }

    #[test]
    fn modified_state_and_fingerprints_follow_every_kind_of_edit() {
        let dir =
            std::env::temp_dir().join(format!("thermo-desktop-modified-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.flowsheet.json");
        let mut ed = Editor::default();
        ed.load_demonstration();
        assert!(ed.is_modified());
        ed.save_to(&path).unwrap();
        assert!(!ed.is_modified());
        assert!(!ed.is_modified(), "cached answer is stable");

        let feed = ed.fs.units().find(|u| u.kind == UnitKind::Feed).unwrap().id;
        // Flowsheet edit (advances the revision).
        ed.fs.rename_unit(feed, "F-1");
        assert!(ed.is_modified());
        ed.save_to(&path).unwrap();
        assert!(!ed.is_modified());
        // Layout edit (no revision change).
        *ed.layout.get_mut(&feed).unwrap() += Vec2::new(10.0, 0.0);
        assert!(ed.is_modified());
        ed.save_to(&path).unwrap();
        // Feed composition edit (no revision change) also changes fingerprints.
        let before = ed.fingerprints();
        assert_eq!(ed.fingerprints(), before);
        ed.feeds.get_mut(&feed).unwrap().swap(0, 1);
        assert!(ed.is_modified());
        assert_ne!(ed.fingerprints(), before);
        ed.save_to(&path).unwrap();
        // Display units and results.
        ed.units = DisplayUnits::Si;
        assert!(ed.is_modified());
        ed.save_to(&path).unwrap();
        ed.start_solve(None);
        ed.wait_for_solve();
        assert!(ed.is_modified());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_open_round_trip_through_a_file() {
        let dir =
            std::env::temp_dir().join(format!("thermo-desktop-editor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.flowsheet.json");
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.start_solve(None);
        ed.wait_for_solve();
        ed.units = DisplayUnits::Si;
        ed.save_to(&path).unwrap();
        assert!(!ed.is_modified());

        let mut other = Editor::default();
        other.open_path(&path).unwrap();
        assert!(!other.is_modified());
        assert_eq!(other.units, DisplayUnits::Si);
        assert_eq!(other.count_stale(), 0);
        let fps = other.fingerprints();
        assert!(
            other
                .fs
                .units()
                .all(|u| other.unit_status(u.id, &fps, &[]) == ItemStatus::Solved)
        );
        assert_eq!(other.layout, ed.layout);

        // A file that cannot be read leaves the open project untouched.
        std::fs::write(dir.join("bad.json"), "{\"format_version\": 99}").unwrap();
        let err = other.open_path(&dir.join("bad.json")).unwrap_err();
        assert!(err.contains("version 99"), "{err}");
        assert_eq!(other.path.as_deref(), Some(path.as_path()));
        assert_eq!(other.fs.units().count(), 8);
    }

    #[test]
    fn revisioned_manual_solve_pins_unsaved_inputs_and_stale_draft_cannot_overwrite() {
        use flowsheet_project::study_run::{RunOutcome, list_runs, run_baseline};

        let directory = std::env::temp_dir().join(format!(
            "thermo-desktop-revisioned-solve-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("project.flowsheet.json");
        let mut editor = Editor::default();
        editor.load_demonstration();
        editor.save_to(&path).unwrap();
        let store = RevisionStore::for_project(&path).unwrap();
        store
            .save_revision_checked(
                None,
                editor.revision_draft_digest().unwrap(),
                &editor.to_project().unwrap(),
                "Engineer",
                "",
                None,
            )
            .unwrap();
        let mut other = Editor::default();
        other.open_path(&path).unwrap();

        let feed = editor
            .fs
            .units()
            .find(|unit| unit.kind == UnitKind::Feed)
            .unwrap()
            .id;
        editor.fs.rename_unit(feed, "Captured feed");
        editor.start_solve(None);
        assert!(editor.is_solving());
        editor.fs.rename_unit(feed, "Later draft edit");
        editor.wait_for_solve();
        let runs = list_runs(&store).unwrap();
        assert_eq!(runs.len(), 1);
        assert!(matches!(
            runs[0].outcome,
            Some(RunOutcome::Completed { .. })
        ));
        let baseline = run_baseline(&store, &runs[0].id).unwrap();
        assert_eq!(baseline.flowsheet.unit(feed).unwrap().name, "Captured feed");
        assert_eq!(editor.fs.unit(feed).unwrap().name, "Later draft edit");

        editor.save_to(&path).unwrap();
        other.fs.rename_unit(feed, "Conflicting draft");
        let error = other.save_to(&path).unwrap_err();
        assert!(error.contains("changed on disk"), "{error}");
        assert_eq!(other.fs.unit(feed).unwrap().name, "Conflicting draft");
        assert_eq!(
            Project::load(&path)
                .unwrap()
                .flowsheet
                .unit(feed)
                .unwrap()
                .name,
            "Later draft edit"
        );
        let unsaved_unit = editor.fs.add_unit(UnitKind::Mixer);
        store
            .save_revision_checked(
                Some(1),
                editor.revision_draft_digest().unwrap(),
                &editor.to_project().unwrap(),
                "Engineer",
                "Checkpoint with a new mixer",
                None,
            )
            .unwrap();
        other.open_path(&path).unwrap();
        assert!(other.fs.unit(unsaved_unit).is_none());
        assert!(other.fs.add_unit(UnitKind::Mixer).0 > unsaved_unit.0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    fn directory_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn saving_is_atomic_and_a_failed_save_keeps_the_original_file() {
        let dir =
            std::env::temp_dir().join(format!("thermo-desktop-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.flowsheet.json");
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.save_to(&path).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();

        // Overwriting an existing file replaces it and leaves no temporary files.
        ed.units = DisplayUnits::Si;
        ed.save_to(&path).unwrap();
        let replaced = std::fs::read_to_string(&path).unwrap();
        assert_ne!(replaced, original);
        assert_eq!(
            directory_entries(&dir),
            vec!["a.flowsheet.json".to_string()]
        );

        // A save whose final rename fails reports the error, cleans up its
        // temporary file and keeps the editor's project file and saved state.
        ed.units = DisplayUnits::ProcessMetric;
        assert!(ed.is_modified());
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("occupied")).unwrap();
        let err = ed.save_to(&blocked).unwrap_err();
        assert!(err.starts_with("Saving failed:"), "{err}");
        assert!(blocked.join("occupied").is_dir());
        assert_eq!(
            directory_entries(&dir),
            vec!["a.flowsheet.json".to_string(), "blocked".to_string()]
        );
        assert_eq!(ed.path.as_deref(), Some(path.as_path()));
        assert!(ed.is_modified());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), replaced);

        // On Unix a read-only directory still allows rewriting the existing
        // file in place (what a non-atomic save would do), but not creating
        // the temporary file beside it: the save must fail and keep the
        // original contents.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode;
            std::fs::remove_dir_all(&blocked).unwrap();
            std::fs::set_permissions(&dir, mode(0o555)).unwrap();
            // Privileged users bypass directory permissions; skip the check then.
            let probe = dir.join("probe");
            let enforced = std::fs::File::create(&probe).is_err();
            let _ = std::fs::remove_file(&probe);
            let result = enforced.then(|| ed.save_to(&path));
            std::fs::set_permissions(&dir, mode(0o755)).unwrap();
            if let Some(result) = result {
                assert!(result.unwrap_err().starts_with("Saving failed:"));
                assert_eq!(std::fs::read_to_string(&path).unwrap(), replaced);
                assert!(ed.is_modified());
            }
        }

        // Windows refuses to replace a read-only file: the original survives.
        #[cfg(windows)]
        {
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(&path, perms.clone()).unwrap();
            let result = ed.save_to(&path);
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            std::fs::set_permissions(&path, perms).unwrap();
            assert!(result.unwrap_err().starts_with("Saving failed:"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), replaced);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
