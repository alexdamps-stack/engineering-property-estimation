//! In-memory project, its JSON file format, and solving.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::Path;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::heat_transport::size_heat_exchanger;
use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
use flowsheet_core::{
    BlockSolveOptions, Calculation, DefaultSpecField, FeedCompositions, Flowsheet, MAX_IDENTIFIER,
    PortRef, ReactionLibrary, RecycleOptions, RecycleSolver, SolveProgress, Stream, StreamId, Unit,
    UnitId, UnitKind, UnitSpec, UtilityService,
};
use serde::{Deserialize, Serialize};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, ComponentId, Composition, CompositionBasis, NormalizationPolicy,
};

use crate::reactor_records::{LegacyReactorSpec, ReactionLibraryRecord, check_reactor_identifiers};
use crate::records::{KindRecord, SpecRecord};
use crate::{
    Fingerprints, InventoryControlStudy, PackageId, PackageSelection, PreparedPackage,
    PreparedPackageLibrary, ProjectError, ProjectPackageLibrary, ResultSet, UtilityCatalog,
};

mod template;
pub use template::{SubflowsheetTemplate, TemplateInsertion};

/// Latest project file format version supported by this program.
///
/// Version 7 adds nested sub-flowsheets, package and block solve settings, and
/// explicit property package libraries. Other projects write version 6 with flat windows and version 5
/// without windows. Older version 5 files can also contain flat windows.
///
/// Version 5 moves reactor chemistry into a project reaction library. Optional
/// allocation floors preserve IDs through deletion and reopening.
/// Version 4 (A17 foundation, #170/#171) adds energy streams (energy ports,
/// the `energy_source` / `energy_sink` specifications, the heater
/// `energy_stream` thermal choice and `results.energy_streams`), every A17
/// unit kind, reactor specifications and results, and nested group specification records
/// `{"type": "<group>", "unit": {"kind": ...}}`. Group work packages add
/// fields to their records with serde defaults behind version 4; only the
/// integrator bumps this number. Version 3 added the optional heat-exchanger
/// `results.units.<id>.transferred_duty_w` (#152), version 2 the optional
/// `results.recycle` closure evidence (A10). Versions 1 to 3 are still read
/// through migration (stored exchanger results from versions 1 and 2 have
/// no transferred duty until recalculated) and are written back as version
/// 5. Files declaring any other version are rejected, so older programs
/// report an unsupported version instead of an unknown field.
pub const FORMAT_VERSION: u64 = 7;

const FORMAT_WITHOUT_SUBFLOWSHEETS: u64 = 5;
const FORMAT_WITH_FLAT_SUBFLOWSHEETS: u64 = 6;

/// Oldest project file format version this program reads.
pub const OLDEST_READABLE_FORMAT_VERSION: u64 = 1;

/// Largest serialized project file, in bytes, supported for reading and writing.
pub const MAX_PROJECT_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Largest number of units a project file may contain.
pub const MAX_UNITS: usize = 10_000;

/// Largest number of streams a project file may contain.
pub const MAX_STREAMS: usize = 20_000;

/// Feed mole fractions in package component order, per feed unit.
pub type FeedFractions = BTreeMap<UnitId, Vec<f64>>;

pub use engineering_units::DisplayUnitSet;

/// A problem with project-level inputs that `flowsheet-core` does not hold,
/// such as feed compositions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputIssue {
    /// The affected unit.
    pub unit: UnitId,
    /// The input to inspect.
    pub target: InputTarget,
    /// User-facing message naming the unit.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputTarget {
    FeedComposition,
    ComponentSplit,
}

/// A solve that produced no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolveFailure {
    /// The unit whose calculation failed, if the failure is attributable.
    pub unit: Option<UnitId>,
    /// The specification field responsible for a named unit failure, if known.
    pub field: Option<&'static str>,
    /// The internal User unit field responsible for a module assembly failure, if known.
    pub module_target: Option<flowsheet_core::units::simple_logical::module_assembly::ModuleTarget>,
    /// User-facing cause.
    pub message: String,
    /// The solve was cancelled by the caller rather than failing.
    pub cancelled: bool,
    pub recycle: Option<Box<flowsheet_core::RecycleFailure>>,
}

/// Complete editable project: inputs, layout, display settings and the most
/// recent successful results.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    /// Topology and unit specifications.
    pub flowsheet: Flowsheet,
    /// Default property package and component roster for the project.
    pub package: PackageSelection,
    /// Additional packages indexed by their stable project IDs.
    pub package_library: ProjectPackageLibrary,
    /// Method used to close material recycles.
    pub recycle_solver: RecycleSolver,
    /// Feed mole fractions in package order.
    pub feeds: FeedFractions,
    /// Canvas position (world coordinates) of each unit.
    pub layout: BTreeMap<UnitId, [f32; 2]>,
    pub subflowsheets: Vec<Subflowsheet>,
    /// Internal module positions, independent of calculation inputs.
    pub module_layout: BTreeMap<UnitId, BTreeMap<u32, [f32; 2]>>,
    /// Display unit set.
    pub display_units: DisplayUnitSet,
    /// Most recent successful results, if any. Check currency before use.
    pub results: Option<ResultSet>,
    /// An isolated dynamic study and its committed cursor, if configured.
    pub inventory_control: Option<InventoryControlStudy>,
    /// Utility profiles and energy-stream planning assignments.
    pub utilities: UtilityCatalog,
    /// Optional post-solve FEL sizing bases for control valves.
    pub control_valve_sizing: BTreeMap<UnitId, crate::ControlValveSizingBasis>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortRecord {
    unit: u64,
    port: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnitRecord {
    id: u64,
    kind: KindRecord,
    tag: String,
    spec: SpecRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    control_valve_sizing: Option<crate::ControlValveSizingBasis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    default_spec_fields: Vec<DefaultSpecField>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamRecord {
    id: u64,
    name: String,
    from: PortRecord,
    to: PortRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    utility: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedRecord {
    unit: u64,
    mole_fractions: Vec<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutRecord {
    unit: u64,
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubflowsheetRecord {
    units: Vec<u64>,
    minimized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    solve_as_block: Option<BlockSolveSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package: Option<PackageId>,
}

/// Recycle settings used whenever the enclosing sequence reaches this block.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockSolveSettings {
    pub method: RecycleSolver,
    pub tolerance: f64,
    pub maximum_iterations: usize,
}

impl Default for BlockSolveSettings {
    fn default() -> Self {
        let options = RecycleOptions::default();
        Self {
            method: RecycleSolver::default(),
            tolerance: options.tolerance,
            maximum_iterations: options.maximum_iterations,
        }
    }
}

impl BlockSolveSettings {
    pub fn options(self) -> RecycleOptions {
        RecycleOptions {
            method: self.method.method(),
            tolerance: self.tolerance,
            maximum_iterations: self.maximum_iterations,
        }
    }
}

/// A window and calculation scope over units in the same graph.
#[derive(Clone, Debug, PartialEq)]
pub struct Subflowsheet {
    /// Direct members. Units of child windows are stored only in their innermost window.
    pub units: Vec<UnitId>,
    pub minimized: bool,
    /// Persistent numeric part of the window's SF tag.
    pub tag: u64,
    pub name: Option<String>,
    /// The persistent tag of the parent window, if this window is nested.
    pub parent: Option<u64>,
    /// Absent for windows that use the enclosing solve sequence.
    pub solve_as_block: Option<BlockSolveSettings>,
    /// A library package for this scope. None inherits the parent or project default.
    pub package: Option<PackageId>,
}

impl Subflowsheet {
    /// Smallest positive tag not already assigned to a window.
    pub fn next_tag<'a>(windows: impl IntoIterator<Item = &'a Self>) -> u64 {
        let used = windows.into_iter().map(|w| w.tag).collect();
        free_window_tags(&used).next().unwrap()
    }

    pub fn title(&self) -> String {
        let tag = self.tag_label();
        match &self.name {
            Some(name) => format!("{tag} · {name}"),
            None => tag,
        }
    }

    pub fn tag_label(&self) -> String {
        format!("SF-{:02}", self.tag)
    }
}

pub(crate) fn free_window_tags(used: &BTreeSet<u64>) -> impl Iterator<Item = u64> + '_ {
    (1..).filter(|tag| !used.contains(tag))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleLayoutRecord {
    unit: u64,
    module: u32,
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayRecord {
    unit_set: DisplayUnitSet,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AllocationFloors {
    unit: u64,
    stream: u64,
    reaction: u64,
    reaction_set: u64,
}

impl AllocationFloors {
    fn for_flowsheet(fs: &Flowsheet) -> Option<Self> {
        let [unit, stream, reaction, reaction_set] = fs.allocation_floors();
        let live_unit = fs.units().map(|u| u.id.0).max().unwrap_or_default();
        let live_stream = fs.streams().map(|s| s.id.0).max().unwrap_or_default();
        let reactions = fs.reactions();
        let live_reaction = reactions
            .reactions()
            .keys()
            .next_back()
            .map_or(0, |id| id.0);
        let live_set = reactions.sets().keys().next_back().map_or(0, |id| id.0);
        // Existing records already establish these floors when no higher
        // IDs were retired or reserved by a reference.
        (unit > live_unit
            || stream > live_stream
            || reaction > live_reaction
            || reaction_set > live_set)
            .then_some(Self {
                unit,
                stream,
                reaction,
                reaction_set,
            })
    }

    fn restore_into(self, fs: &mut Flowsheet) -> Result<(), ProjectError> {
        let floors = [self.unit, self.stream, self.reaction, self.reaction_set];
        if floors.iter().any(|&floor| floor > MAX_IDENTIFIER) {
            return Err(ProjectError::Invalid(format!(
                "Allocation floors cannot exceed {MAX_IDENTIFIER}."
            )));
        }
        fs.reserve_identifiers(floors);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectFile {
    format_version: u64,
    generator: String,
    package: PackageSelection,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    package_library: ProjectPackageLibrary,
    #[serde(default, skip_serializing_if = "RecycleSolver::is_default")]
    recycle_solver: RecycleSolver,
    #[serde(default, skip_serializing_if = "ReactionLibraryRecord::is_empty")]
    reaction_library: ReactionLibraryRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allocation_floors: Option<AllocationFloors>,
    units: Vec<UnitRecord>,
    streams: Vec<StreamRecord>,
    feeds: Vec<FeedRecord>,
    layout: Vec<LayoutRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    module_layout: Vec<ModuleLayoutRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    subflowsheets: Vec<SubflowsheetRecord>,
    display: DisplayRecord,
    results: Option<ResultSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inventory_control: Option<InventoryControlStudy>,
    #[serde(default, skip_serializing_if = "UtilityCatalog::is_empty")]
    utilities: UtilityCatalog,
}

impl Project {
    /// An empty project with the given package.
    pub fn new(package: PackageSelection) -> Self {
        Self {
            flowsheet: Flowsheet::new(),
            package,
            package_library: BTreeMap::new(),
            recycle_solver: RecycleSolver::default(),
            feeds: FeedFractions::new(),
            layout: BTreeMap::new(),
            subflowsheets: Vec::new(),
            module_layout: BTreeMap::new(),
            display_units: DisplayUnitSet::default(),
            results: None,
            inventory_control: None,
            utilities: UtilityCatalog::default(),
            control_valve_sizing: BTreeMap::new(),
        }
    }

    /// Preserves the previous project's allocation history when restoring
    /// older inputs in the same project history.
    pub fn preserve_allocations_from(&mut self, previous: &Self) {
        self.flowsheet
            .preserve_allocations_from(&previous.flowsheet);
    }

    /// Serializes to the versioned JSON project format. Results for units
    /// and streams that no longer exist are omitted, along with utility
    /// assignments for deleted streams.
    ///
    /// JSON has no NaN or infinity (serde would write `null`, which then
    /// fails to load or silently reads as "unset"), so any non-finite
    /// number in the package, specifications, feeds, layout or results is
    /// rejected with [`ProjectError::Invalid`].
    /// File sizes and topology counts use the same limits as [`Self::from_json`].
    pub fn to_json(&self) -> Result<String, ProjectError> {
        self.encode_json(self.results.as_ref())
    }

    pub(crate) fn snapshot_json(&self) -> Result<String, ProjectError> {
        self.encode_json(None)
    }

    fn encode_json(&self, results: Option<&ResultSet>) -> Result<String, ProjectError> {
        let file = self.to_file(results)?;
        let mut text =
            serde_json::to_string_pretty(&file).map_err(|e| ProjectError::Format(e.to_string()))?;
        text.push('\n');
        if text.len() as u64 > MAX_PROJECT_FILE_BYTES {
            return Err(too_large());
        }
        Ok(text)
    }

    fn to_file(&self, results: Option<&ResultSet>) -> Result<ProjectFile, ProjectError> {
        let fs = &self.flowsheet;
        check_topology_size(fs.units().count(), fs.streams().count())?;
        let reaction_library = ReactionLibraryRecord::from(fs.reactions());
        self.check_serializable_inputs(&reaction_library)?;
        let mut utilities = self.utilities.clone();
        utilities.retain_existing_streams(fs);
        utilities.validate(fs)?;
        let port = |p: PortRef| PortRecord {
            unit: p.unit.0,
            port: p.port,
        };
        let format_version = if !self.package_library.is_empty()
            || self
                .subflowsheets
                .iter()
                .any(|w| w.parent.is_some() || w.solve_as_block.is_some() || w.package.is_some())
        {
            FORMAT_VERSION
        } else if self.subflowsheets.is_empty() {
            FORMAT_WITHOUT_SUBFLOWSHEETS
        } else {
            FORMAT_WITH_FLAT_SUBFLOWSHEETS
        };
        let results = results.cloned().map(|mut r| {
            r.retain_existing(fs);
            r.retain_packages(|id| self.package_library.contains_key(&id));
            r.block_recycles.retain(|tag, _| {
                self.subflowsheets
                    .iter()
                    .any(|w| w.tag == *tag && w.solve_as_block.is_some())
            });
            r.provenance.update_identifiers();
            if format_version < 7 {
                // Older formats have no explicit ID field. Retain the model
                // provenance of stale results after the last package is removed.
                for unit in r.units.values_mut() {
                    unit.package_id = None;
                }
                for stream in r.streams.values_mut() {
                    stream.package_id = None;
                    stream.upstream_package_id = None;
                }
            }
            r
        });
        if let Some(problem) = results
            .as_ref()
            .and_then(|r| r.first_component_mismatch(&self.package, &self.package_library))
        {
            return Err(ProjectError::Invalid(problem));
        }
        if let Some(what) = results.as_ref().and_then(ResultSet::first_non_finite) {
            return Err(non_finite(&what));
        }
        Ok(ProjectFile {
            format_version,
            generator: concat!("thermo-desktop ", env!("CARGO_PKG_VERSION")).into(),
            package: self.package.clone(),
            package_library: self.package_library.clone(),
            recycle_solver: self.recycle_solver,
            reaction_library,
            allocation_floors: AllocationFloors::for_flowsheet(fs),
            units: fs
                .units()
                .map(|u| -> Result<_, ProjectError> {
                    let sizing = self.control_valve_sizing.get(&u.id);
                    if let Some(basis) = sizing {
                        check_control_valve_basis(u.kind, &u.name, basis)?;
                    }
                    Ok(UnitRecord {
                        id: u.id.0,
                        kind: u.kind.into(),
                        tag: u.name.clone(),
                        spec: (&u.spec).into(),
                        control_valve_sizing: sizing.cloned(),
                        default_spec_fields: u.default_spec_fields.clone(),
                    })
                })
                .collect::<Result<_, _>>()?,
            streams: fs
                .streams()
                .map(|s| StreamRecord {
                    id: s.id.0,
                    name: s.name.clone(),
                    from: port(s.from),
                    to: port(s.to),
                    utility: s.utility.map(|service| service.key().to_owned()),
                })
                .collect(),
            feeds: self
                .feeds
                .iter()
                .filter(|(id, _)| fs.unit(**id).is_some())
                .map(|(id, x)| FeedRecord {
                    unit: id.0,
                    mole_fractions: x.clone(),
                })
                .collect(),
            layout: self
                .layout
                .iter()
                .filter(|(id, _)| fs.unit(**id).is_some())
                .map(|(id, [x, y])| LayoutRecord {
                    unit: id.0,
                    x: *x,
                    y: *y,
                })
                .collect(),
            subflowsheets: self
                .subflowsheets
                .iter()
                .map(|w| SubflowsheetRecord {
                    units: w.units.iter().map(|id| id.0).collect(),
                    minimized: w.minimized,
                    tag: Some(w.tag),
                    name: w.name.clone(),
                    parent: w.parent,
                    solve_as_block: w.solve_as_block,
                    package: w.package,
                })
                .collect(),
            module_layout: self
                .module_layout
                .iter()
                .filter_map(|(&unit, modules)| Some((unit, modules, module_assembly(fs, unit)?)))
                .flat_map(|(unit, modules, model)| {
                    modules
                        .iter()
                        .filter(move |(id, _)| model.modules.iter().any(|m| m.id == **id))
                        .map(move |(&module, &[x, y])| ModuleLayoutRecord {
                            unit: unit.0,
                            module,
                            x,
                            y,
                        })
                })
                .collect(),
            display: DisplayRecord {
                unit_set: self.display_units,
            },
            results,
            inventory_control: self.inventory_control,
            utilities,
        })
    }

    /// Check that input numbers and reference IDs can be exchanged as JSON.
    /// Results are checked in [`Self::to_json`] after obsolete entries are dropped.
    fn check_serializable_inputs(
        &self,
        reaction_library: &ReactionLibraryRecord,
    ) -> Result<(), ProjectError> {
        crate::package_library::validate_library_ids(&self.package_library)?;
        if let Some(study) = self.inventory_control {
            study.resume().map_err(invalid_inventory_control)?;
        }
        for p in std::iter::once(&self.package)
            .chain(self.package_library.values().map(|entry| &entry.selection))
        {
            if p.kij.iter().flatten().any(|v| !v.is_finite()) {
                return Err(non_finite("package interaction matrix"));
            }
            if !p.ph_minimum_temperature_k.is_finite() || !p.ph_maximum_temperature_k.is_finite() {
                return Err(non_finite("package PH search interval"));
            }
        }
        reaction_library
            .check_identifiers()
            .map_err(ProjectError::Invalid)?;
        if let Some(name) = reaction_library.first_non_finite() {
            return Err(non_finite(&format!("reaction {name}")));
        }
        for u in self.flowsheet.units() {
            check_reactor_identifiers(&u.spec)
                .map_err(|e| ProjectError::Invalid(format!("unit {}: {e}", u.name)))?;
            let spec = SpecRecord::from(&u.spec);
            if spec.numbers().iter().any(|v| !v.is_finite()) {
                return Err(non_finite(&format!("specification of {}", u.name)));
            }
            if let SpecRecord::SimpleLogical { unit } = spec {
                unit.check_structure()
                    .map_err(|e| ProjectError::Invalid(format!("unit {}: {e}", u.name)))?;
            }
        }
        for (id, x) in &self.feeds {
            if self.flowsheet.unit(*id).is_some() && x.iter().any(|v| !v.is_finite()) {
                return Err(non_finite(&format!("feed composition of {id}")));
            }
        }
        for (id, [x, y]) in &self.layout {
            if self.flowsheet.unit(*id).is_some() && !(x.is_finite() && y.is_finite()) {
                return Err(non_finite(&format!("layout position of {id}")));
            }
        }
        crate::subflowsheets::validate_windows(
            &self.subflowsheets,
            &self.flowsheet,
            &self.package_library,
        )?;
        for (&unit, modules) in &self.module_layout {
            if let Some(model) = module_assembly(&self.flowsheet, unit)
                && model.modules.iter().any(|module| {
                    modules
                        .get(&module.id)
                        .is_some_and(|[x, y]| !x.is_finite() || !y.is_finite())
                })
            {
                return Err(non_finite(&format!("module layout of {unit}")));
            }
        }
        Ok(())
    }

    /// Parses the versioned JSON project format. The version is checked
    /// before the content, so files from newer programs fail clearly.
    /// Versions [`OLDEST_READABLE_FORMAT_VERSION`] to [`FORMAT_VERSION`]
    /// are read.
    ///
    /// The package selection must build ([`ProjectError::Package`]
    /// otherwise), and stored results must have one mole fraction per
    /// package component ([`ProjectError::Invalid`] otherwise). Mismatched
    /// results are rejected rather than dropped, so a hand-edited component
    /// list cannot silently discard or misattribute stored values.
    ///
    /// Text longer than [`MAX_PROJECT_FILE_BYTES`], more than [`MAX_UNITS`]
    /// units or [`MAX_STREAMS`] streams, and duplicate feed or layout entries
    /// are rejected with [`ProjectError::Invalid`].
    pub fn from_json(text: &str) -> Result<Self, ProjectError> {
        if text.len() as u64 > MAX_PROJECT_FILE_BYTES {
            return Err(too_large());
        }
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ProjectError::Format(e.to_string()))?;
        let version = match value
            .get("format_version")
            .and_then(serde_json::Value::as_u64)
        {
            Some(v) if (OLDEST_READABLE_FORMAT_VERSION..=FORMAT_VERSION).contains(&v) => v,
            other => return Err(ProjectError::UnsupportedVersion(other)),
        };
        let value = migrate(value, version)?;
        let file: ProjectFile =
            serde_json::from_value(value).map_err(|e| ProjectError::Format(e.to_string()))?;
        Self::from_file(file, version)
    }

    fn from_file(mut file: ProjectFile, version: u64) -> Result<Self, ProjectError> {
        if let Some(study) = file.inventory_control {
            if version < 4 {
                return Err(invalid_inventory_control(
                    "requires project format version 4 or later",
                ));
            }
            study.resume().map_err(invalid_inventory_control)?;
        }
        check_topology_size(file.units.len(), file.streams.len())?;
        // Fails clearly for, e.g., an empty component list or a kij matrix
        // of the wrong size, which the editor would otherwise index.
        file.package.build()?;
        if version < 7 && !file.package_library.is_empty() {
            return Err(ProjectError::Invalid(
                "Package libraries require project format version 7.".into(),
            ));
        }
        crate::package_library::prepare_additional(&file.package_library)?;
        if let Some(results) = &mut file.results {
            results.retain_packages(|id| file.package_library.contains_key(&id));
        }
        if let Some(problem) = file
            .results
            .as_ref()
            .and_then(|r| r.first_component_mismatch(&file.package, &file.package_library))
        {
            return Err(ProjectError::Invalid(format!(
                "{problem}; recalculate or remove the stored results"
            )));
        }

        if let Some(results) = &mut file.results {
            results.provenance.update_identifiers();
        }

        file.reaction_library
            .check_identifiers()
            .map_err(ProjectError::Invalid)?;
        let mut reactions: ReactionLibrary = file.reaction_library.into();
        let mut units = Vec::new();
        let mut control_valve_sizing = BTreeMap::new();
        for u in file.units {
            if u.kind.since_format() > version {
                return Err(ProjectError::Invalid(format!(
                    "unit {}: this unit kind requires format version {} or later (file declares {version})",
                    u.tag,
                    u.kind.since_format()
                )));
            }
            let legacy_placeholder = version == 4 && matches!(u.spec, SpecRecord::Reactors { .. });
            let mut spec = flowsheet_core::UnitSpec::try_from(u.spec)
                .map_err(|e| ProjectError::Invalid(format!("unit {}: {e}", u.tag)))?;
            check_reactor_identifiers(&spec)
                .map_err(|e| ProjectError::Invalid(format!("unit {}: {e}", u.tag)))?;
            if legacy_placeholder && let Some((kind, _)) = spec.reaction_set() {
                spec.set_reaction_set(reactions.add_set(u.tag.clone(), kind));
            }
            if let Some(basis) = u.control_valve_sizing {
                check_control_valve_basis(u.kind.into(), &u.tag, &basis)?;
                control_valve_sizing.insert(UnitId(u.id), basis);
            }
            units.push(Unit {
                id: UnitId(u.id),
                kind: u.kind.into(),
                name: u.tag,
                spec,
                default_spec_fields: u.default_spec_fields,
            });
        }
        let streams = file
            .streams
            .into_iter()
            .map(|s| {
                let utility = s
                    .utility
                    .map(|key| {
                        UtilityService::from_key(&key).ok_or_else(|| {
                            ProjectError::Invalid(format!(
                                "stream {}: unknown utility '{key}'",
                                s.name
                            ))
                        })
                    })
                    .transpose()?;
                Ok(Stream {
                    id: StreamId(s.id),
                    name: s.name,
                    from: PortRef::new(UnitId(s.from.unit), s.from.port),
                    to: PortRef::new(UnitId(s.to.unit), s.to.port),
                    utility,
                })
            })
            .collect::<Result<Vec<_>, ProjectError>>()?;
        let mut flowsheet =
            Flowsheet::restore(units, streams).map_err(|e| ProjectError::Invalid(e.to_string()))?;
        flowsheet.set_reactions(reactions);
        if let Some(floors) = file.allocation_floors {
            floors.restore_into(&mut flowsheet)?;
        }
        if version < 4 && !file.utilities.is_empty() {
            return Err(ProjectError::Invalid(
                "utility profiles require project format version 4 or later".into(),
            ));
        }
        file.utilities.validate(&flowsheet)?;

        let mut layout = BTreeMap::new();
        for l in file.layout {
            let id = UnitId(l.unit);
            if flowsheet.unit(id).is_none() || !l.x.is_finite() || !l.y.is_finite() {
                return Err(ProjectError::Invalid(format!(
                    "layout entry for {id} is invalid"
                )));
            }
            if layout.insert(id, [l.x, l.y]).is_some() {
                return Err(ProjectError::Invalid(format!(
                    "layout entry for {id} appears twice"
                )));
            }
        }
        if version < 7
            && file
                .subflowsheets
                .iter()
                .any(|w| w.parent.is_some() || w.package.is_some())
        {
            return Err(ProjectError::Invalid(
                "Nested sub-flowsheets and sub-flowsheet packages require project format version 7.".into(),
            ));
        }
        if version < 7
            && (file
                .subflowsheets
                .iter()
                .any(|w| w.solve_as_block.is_some())
                || file
                    .results
                    .as_ref()
                    .is_some_and(|r| !r.block_recycles.is_empty()))
        {
            return Err(ProjectError::Invalid(
                "Block solves require project format version 7.".into(),
            ));
        }
        let tags = file.subflowsheets.iter().filter_map(|w| w.tag).collect();
        let mut free_tags = free_window_tags(&tags);
        let subflowsheets: Vec<_> = file
            .subflowsheets
            .into_iter()
            .map(|w| Subflowsheet {
                units: w.units.into_iter().map(UnitId).collect(),
                minimized: w.minimized,
                tag: w.tag.unwrap_or_else(|| free_tags.next().unwrap()),
                name: w.name,
                parent: w.parent,
                solve_as_block: w.solve_as_block,
                package: w.package,
            })
            .collect();
        crate::subflowsheets::validate_windows(&subflowsheets, &flowsheet, &file.package_library)?;
        let tree = crate::SubflowsheetTree::new(&subflowsheets);
        let mut feeds = FeedFractions::new();
        for f in file.feeds {
            let id = UnitId(f.unit);
            match flowsheet.unit(id) {
                Some(u) if u.kind == UnitKind::Feed => {}
                _ => {
                    return Err(ProjectError::Invalid(format!(
                        "composition given for {id}, which is not a feed"
                    )));
                }
            }
            let n = tree
                .package_for_unit(id, &file.package, &file.package_library)
                .components
                .len();
            if f.mole_fractions.len() != n {
                return Err(ProjectError::Invalid(format!(
                    "feed {id} has {} fractions for {n} components",
                    f.mole_fractions.len()
                )));
            }
            if feeds.insert(id, f.mole_fractions).is_some() {
                return Err(ProjectError::Invalid(format!("feed {id} appears twice")));
            }
        }
        let mut module_layout = BTreeMap::<UnitId, BTreeMap<u32, [f32; 2]>>::new();
        for l in file.module_layout {
            let unit = UnitId(l.unit);
            if !l.x.is_finite()
                || !l.y.is_finite()
                || !module_assembly(&flowsheet, unit)
                    .is_some_and(|model| model.modules.iter().any(|m| m.id == l.module))
            {
                return Err(ProjectError::Invalid(format!(
                    "module layout for {unit}, module {} is invalid",
                    l.module
                )));
            }
            if module_layout
                .entry(unit)
                .or_default()
                .insert(l.module, [l.x, l.y])
                .is_some()
            {
                return Err(ProjectError::Invalid(format!(
                    "module layout for {unit}, module {} appears twice",
                    l.module
                )));
            }
        }
        let results = file.results.map(|mut results| {
            // Older versions could calculate a false zero on an unsupported power link.
            for stream in flowsheet.energy_streams() {
                if [stream.from, stream.to].into_iter().any(|port| {
                    flowsheet
                        .port_spec(port)
                        .is_some_and(|spec| spec.unavailable_reason.is_some())
                }) {
                    results.energy_streams.remove(&stream.id);
                }
            }
            results
        });
        Ok(Self {
            flowsheet,
            package: file.package,
            package_library: file.package_library,
            recycle_solver: file.recycle_solver,
            feeds,
            layout,
            subflowsheets,
            module_layout,
            display_units: file.display.unit_set,
            results,
            inventory_control: file.inventory_control,
            utilities: file.utilities,
            control_valve_sizing,
        })
    }

    /// Writes the project file atomically (see [`write_atomically`]): an
    /// interrupted or failed save leaves any existing file unchanged.
    pub fn save(&self, path: &Path) -> Result<(), ProjectError> {
        let text = self.to_json()?;
        write_atomically(path, text.as_bytes())
    }

    /// Reads a project file. Files larger than [`MAX_PROJECT_FILE_BYTES`]
    /// are rejected before they are read into memory.
    pub fn load(path: &Path) -> Result<Self, ProjectError> {
        Self::load_with_source(path).map(|(project, _)| project)
    }

    /// Reads a validated project and returns the original UTF-8 bytes as text.
    /// Callers can fingerprint the source without reading the file again.
    pub fn load_with_source(path: &Path) -> Result<(Self, String), ProjectError> {
        use std::io::Read;
        let io = |e: std::io::Error| ProjectError::Io(e.to_string());
        let file = std::fs::File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_PROJECT_FILE_BYTES {
            return Err(too_large());
        }
        // The length can change after the check; never read past the limit.
        let mut text = String::new();
        file.take(MAX_PROJECT_FILE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(io)?;
        Ok((Self::from_json(&text)?, text))
    }

    /// Current input fingerprints.
    pub fn fingerprints(&self) -> Fingerprints {
        self.fingerprints_prepared(self.package.prepare().ok().as_ref())
    }

    pub fn fingerprints_prepared(&self, package: Option<&PreparedPackage>) -> Fingerprints {
        Fingerprints::compute_with_scopes(
            &self.flowsheet,
            &self.feeds,
            package,
            &self.package_library,
            &self.subflowsheets,
        )
        .with_recycle_solver(self.recycle_solver)
        .with_control_valve_sizing(&self.control_valve_sizing)
        .with_solve_blocks(&self.subflowsheets)
    }

    /// Input problems that depend on the selected package.
    pub fn input_issues(&self) -> Vec<InputIssue> {
        input_issues_for(&self.flowsheet, &self.feeds, self.preview_packages())
    }

    /// Feed compositions with identities for the engine.
    pub fn feed_compositions(&self) -> Result<FeedCompositions, Vec<InputIssue>> {
        feed_compositions(&self.flowsheet, &self.feeds, self.preview_packages())
    }

    fn preview_packages<'a>(&'a self) -> impl Fn(UnitId) -> &'a PackageSelection {
        let tree = crate::SubflowsheetTree::new(&self.subflowsheets);
        let assignments = tree.package_assignments(&self.package, &self.package_library);
        let assigned = self.flowsheet.preview_unit_packages(&assignments);
        move |id| {
            assigned
                .get(&id)
                .and_then(|id| self.package_library.get(id))
                .map_or(&self.package, |entry| &entry.selection)
        }
    }
}

fn check_control_valve_basis(
    kind: UnitKind,
    name: &str,
    basis: &crate::ControlValveSizingBasis,
) -> Result<(), ProjectError> {
    if kind != UnitKind::Valve {
        return Err(ProjectError::Invalid(format!(
            "Unit {name}: control valve sizing requires a Valve unit."
        )));
    }
    if !basis.numbers().into_iter().all(f64::is_finite) {
        return Err(non_finite(&format!(
            "control valve sizing basis for {name}"
        )));
    }
    Ok(())
}

pub(crate) fn module_assembly(fs: &Flowsheet, unit: UnitId) -> Option<&ModuleAssemblySpec> {
    match &fs.unit(unit)?.spec {
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            model,
        ))) => Some(model),
        _ => None,
    }
}

/// Upgrades the JSON of a file of format `version` to the current format,
/// one version step at a time. Version 5 extracts the chemistry of each
/// inline reactor into its own ordered set.
///
/// - 1 → 2 → 3: no change to stored inputs or results; the additions are
///   optional fields.
/// - 3 → 4: no change. Version-3 records are a subset of version 4: material
///   streams keep their port indices (energy ports follow the material
///   ports), and the new energy and group records did not exist before.
/// - 5 → 6: no structural change. Older window records remain readable,
///   and the reader assigns missing tags in window order.
/// - 6 → 7: window parent tags and property package libraries are optional
///   additions. Older files use flat windows and the legacy package selections.
pub(crate) fn migrate(
    mut value: serde_json::Value,
    version: u64,
) -> Result<serde_json::Value, ProjectError> {
    for from in version..FORMAT_VERSION {
        match from {
            1..=3 | 5 | 6 => {}
            4 => migrate_reactions(&mut value)?,
            _ => return Err(ProjectError::UnsupportedVersion(Some(version))),
        }
    }
    if let Some(v) = value.get_mut("format_version") {
        *v = FORMAT_VERSION.into();
    }
    Ok(value)
}

fn migrate_reactions(value: &mut serde_json::Value) -> Result<(), ProjectError> {
    if value.get("reaction_library").is_some() {
        return Err(ProjectError::Invalid(
            "reaction library requires project format version 5 or later".into(),
        ));
    }
    let mut reactions = ReactionLibrary::default();
    if let Some(units) = value
        .get_mut("units")
        .and_then(serde_json::Value::as_array_mut)
    {
        for unit in units {
            if !matches!(
                unit["spec"]["type"].as_str(),
                Some("conversion_reactor" | "equilibrium_reactor" | "cstr" | "plug_flow" | "batch")
            ) {
                continue;
            }
            let tag = unit["tag"].as_str().unwrap_or_default().to_owned();
            let old = serde_json::from_value::<LegacyReactorSpec>(unit["spec"].take())
                .map_err(|e| ProjectError::Format(format!("unit {tag}: {e}")))?;
            unit["spec"] = serde_json::to_value(old.migrate(&tag, &mut reactions))
                .map_err(|e| ProjectError::Format(e.to_string()))?;
        }
    }
    let library = ReactionLibraryRecord::from(&reactions);
    if !library.is_empty() {
        value["reaction_library"] =
            serde_json::to_value(library).map_err(|e| ProjectError::Format(e.to_string()))?;
    }
    Ok(())
}

fn too_large() -> ProjectError {
    ProjectError::Invalid(format!(
        "the project file exceeds the {} MiB limit",
        MAX_PROJECT_FILE_BYTES / (1024 * 1024)
    ))
}

fn invalid_inventory_control(message: impl std::fmt::Display) -> ProjectError {
    ProjectError::Invalid(format!("PI inventory study: {message}"))
}

fn check_topology_size(units: usize, streams: usize) -> Result<(), ProjectError> {
    if units > MAX_UNITS {
        return Err(ProjectError::Invalid(format!(
            "{units} units exceed the limit of {MAX_UNITS}"
        )));
    }
    if streams > MAX_STREAMS {
        return Err(ProjectError::Invalid(format!(
            "{streams} streams exceed the limit of {MAX_STREAMS}"
        )));
    }
    Ok(())
}

fn non_finite(what: &str) -> ProjectError {
    ProjectError::Invalid(format!(
        "{what} contains a number that is not finite (NaN or infinity), which a project file cannot store"
    ))
}

/// Replaces the file at `path` with `contents` atomically.
///
/// The contents are written to a new temporary file in the same directory,
/// flushed and synced to disk, then renamed over the target (on Windows the
/// rename replaces an existing file). If any step fails the temporary file is
/// removed and an existing target is left untouched.
pub fn write_atomically(path: &Path, contents: &[u8]) -> Result<(), ProjectError> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let io = |e: std::io::Error| ProjectError::Io(format!("{}: {e}", path.display()));
    let name = path
        .file_name()
        .ok_or_else(|| ProjectError::Io(format!("{} is not a file path", path.display())))?;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut temp_name = std::ffi::OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = dir.join(temp_name);
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(contents)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(io(e));
    }
    // Persist the rename itself where the platform allows syncing a directory.
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Input problems of a flowsheet that depend on the given package, without
/// assembling a [`Project`] (as [`Project::input_issues`] does).
pub fn input_issues(
    fs: &Flowsheet,
    feeds: &FeedFractions,
    package: &PackageSelection,
) -> Vec<InputIssue> {
    input_issues_for(fs, feeds, |_| package)
}

pub fn input_issues_for<'a>(
    fs: &Flowsheet,
    feeds: &FeedFractions,
    package_for: impl Fn(UnitId) -> &'a PackageSelection,
) -> Vec<InputIssue> {
    let mut out = Vec::new();
    for u in fs.units().filter(|u| u.spec.requires_carrier_composition()) {
        let n = package_for(u.id).components.len();
        let issue = |message: String| InputIssue {
            unit: u.id,
            target: InputTarget::FeedComposition,
            message: format!("{}: {message}", u.name),
        };
        match feeds.get(&u.id) {
            None => out.push(issue("missing composition.".into())),
            Some(x) if x.len() != n => out.push(issue(format!(
                "composition has {} entries for {n} components.",
                x.len()
            ))),
            Some(x) if x.iter().any(|v| !v.is_finite() || *v < 0.0) => out.push(issue(
                "mole fractions must be finite and not negative.".into(),
            )),
            Some(x) => {
                let sum: f64 = x.iter().sum();
                if (sum - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
                    out.push(issue(format!(
                        "mole fractions sum to {sum:.10}; normalize them to 1."
                    )));
                }
            }
        }
    }
    for u in fs.units() {
        if let UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(spec)) = &u.spec
            && let Err(message) = spec.check_components(
                &package_for(u.id)
                    .components
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            )
        {
            out.push(InputIssue {
                unit: u.id,
                target: InputTarget::ComponentSplit,
                message: format!("{}: {message}.", u.name),
            });
        }
    }
    out
}

/// Builds engine feed compositions, or returns the input issues.
fn feed_compositions<'a>(
    fs: &Flowsheet,
    feeds: &FeedFractions,
    package_for: impl Fn(UnitId) -> &'a PackageSelection,
) -> Result<FeedCompositions, Vec<InputIssue>> {
    let issues = input_issues_for(fs, feeds, &package_for);
    if !issues.is_empty() {
        return Err(issues);
    }
    let mut out = FeedCompositions::new();
    for u in fs.units().filter(|u| u.spec.requires_carrier_composition()) {
        let fail = |e: &dyn std::fmt::Display| {
            vec![InputIssue {
                unit: u.id,
                target: InputTarget::FeedComposition,
                message: format!("{}: {e}", u.name),
            }]
        };
        let entries = package_for(u.id)
            .components
            .iter()
            .zip(&feeds[&u.id])
            .map(|(id, x)| Ok((ComponentId::new(id.clone()).map_err(|e| fail(&e))?, *x)))
            .collect::<Result<Vec<_>, Vec<InputIssue>>>()?;
        let c = Composition::new(
            CompositionBasis::Mole,
            entries,
            NormalizationPolicy::RequireUnitSum,
        )
        .map_err(|e| fail(&e))?;
        out.insert(u.id, c);
    }
    Ok(out)
}

/// Solves a project with a package prepared from its selection (see
/// [`PackageSelection::prepare`]). `progress` is called before each unit;
/// returning [`ControlFlow::Break`] cancels between units.
///
/// The package must have been prepared from exactly `project.package`
/// (same variant, components, interactions, source and PH interval);
/// otherwise the solve fails without calculating, because the results would
/// be stamped with the project's selection but computed with another one.
/// Reuse the prepared package across solves. The alternate package is
/// prepared on first use if the project contains a stream cutter.
///
/// The returned results carry the fingerprints of exactly the solved inputs.
/// A failure returns no results; the caller keeps any earlier results, whose
/// fingerprints show them stale where inputs changed.
pub fn solve_project(
    project: &Project,
    package: &PreparedPackage,
    progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
) -> Result<ResultSet, SolveFailure> {
    solve_with_postprocessing(project, package, progress, solved_at_unix_s, |_, _| ())
        .map(|(results, ())| results)
}

pub(crate) fn solve_with_postprocessing<T>(
    project: &Project,
    package: &PreparedPackage,
    progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
    postprocess: impl FnOnce(&Calculation, &PreparedPackageLibrary<'_>) -> T,
) -> Result<(ResultSet, T), SolveFailure> {
    solve_with_seed_and_postprocessing(
        project,
        package,
        None,
        progress,
        solved_at_unix_s,
        postprocess,
    )
}

pub(crate) fn solve_with_seed_and_postprocessing<T>(
    project: &Project,
    package: &PreparedPackage,
    seed: Option<&crate::RecycleStudySeed>,
    mut progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
    postprocess: impl FnOnce(&Calculation, &PreparedPackageLibrary<'_>) -> T,
) -> Result<(ResultSet, T), SolveFailure> {
    if package.selection() != &project.package {
        return Err(SolveFailure {
            unit: None,
            field: None,
            module_target: None,
            message: "The property package was prepared for a different package selection \
                      than the project's; prepare it again from the project's selection."
                .into(),
            recycle: None,
            cancelled: false,
        });
    }
    package
        .package()
        .require_flowsheet_equilibrium()
        .map_err(|error| SolveFailure {
            unit: None,
            field: None,
            module_target: None,
            message: error.to_string(),
            recycle: None,
            cancelled: false,
        })?;
    let cutter = project
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::StreamCutter);
    let packages =
        PreparedPackageLibrary::prepare(package, &project.package_library, &project.flowsheet)
            .map_err(|error| SolveFailure {
                unit: cutter.map(|u| u.id),
                field: None,
                module_target: None,
                message: cutter
                    .map_or_else(|| error.to_string(), |u| format!("{}: {error}", u.name)),
                recycle: None,
                cancelled: false,
            })?;
    let assignments = crate::SubflowsheetTree::new(&project.subflowsheets)
        .package_assignments(&project.package, &project.package_library);
    let scoped = project
        .subflowsheets
        .iter()
        .any(|window| window.package.is_some());
    let feeds = project.feed_compositions().map_err(|issues| SolveFailure {
        unit: issues.first().map(|i| i.unit),
        field: None,
        module_target: None,
        message: issues
            .iter()
            .map(|i| i.message.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        recycle: None,
        cancelled: false,
    })?;
    let package_fingerprints = packages
        .additional
        .iter()
        .map(|(id, package)| (*id, package.fingerprint()))
        .collect();
    let fingerprints = Fingerprints::compute_with_package_fingerprints(
        &project.flowsheet,
        &project.feeds,
        Some(package),
        &package_fingerprints,
        &assignments.scopes,
    )
    .with_recycle_solver(project.recycle_solver)
    .with_control_valve_sizing(&project.control_valve_sizing)
    .with_solve_blocks(&project.subflowsheets);
    let recycle_options = RecycleOptions {
        method: project.recycle_solver.method(),
        ..RecycleOptions::default()
    };
    let guesses = seed
        .map(|seed| seed.guesses(project, &packages, &mut progress))
        .transpose()?;
    let blocks = crate::SubflowsheetTree::new(&project.subflowsheets).solve_blocks();
    let default_guesses = BTreeMap::new();
    let calc = match (blocks.is_empty(), cutter.is_some() || scoped, &guesses) {
        (false, _, guesses) => project.flowsheet.solve_blocks_with_package_assignments(
            package.package(),
            &packages.models(),
            &assignments,
            &feeds,
            BlockSolveOptions {
                blocks: &blocks,
                recycle: recycle_options,
                seeds: guesses.as_ref().unwrap_or(&default_guesses),
            },
            &mut progress,
        ),
        (true, true, guesses) => project.flowsheet.solve_with_package_assignments(
            package.package(),
            &packages.models(),
            &assignments,
            &feeds,
            guesses.as_ref(),
            recycle_options,
            &mut progress,
        ),
        (true, false, Some(guesses)) => project.flowsheet.solve_recycles(
            package.package(),
            &feeds,
            guesses,
            recycle_options,
            &mut progress,
        ),
        (true, false, None) => project.flowsheet.solve_network_with_recycle_options(
            package.package(),
            &feeds,
            recycle_options,
            &mut progress,
        ),
    }
    .map_err(|e| SolveFailure {
        unit: e.unit,
        field: e.diagnostics.iter().find_map(|d| match d.kind {
            flowsheet_core::DiagnosticKind::InvalidSpecification(unit, issue)
                if Some(unit) == e.unit =>
            {
                Some(issue.field)
            }
            _ => None,
        }),
        module_target: e.diagnostics.iter().find_map(|d| match d.kind {
            flowsheet_core::DiagnosticKind::ModuleAssembly(unit, target)
                if Some(unit) == e.unit =>
            {
                Some(target)
            }
            _ => None,
        }),
        message: e.message,
        cancelled: e.cancelled,
        recycle: e.recycle,
    })?;
    let mut results = ResultSet::from_calculation(
        &calc,
        &project.flowsheet,
        &fingerprints,
        package.provenance().clone(),
        solved_at_unix_s,
    );
    if cutter.is_some() || scoped {
        results.attach_cutter_results(&calc, &packages);
    } else {
        results.attach_engineering_liquid_densities(&calc, package.package());
    }
    for unit in project.flowsheet.units() {
        let UnitSpec::Separator {
            sizing: Some(basis),
            ..
        } = unit.spec
        else {
            continue;
        };
        let Some(result) = results.units.get_mut(&unit.id) else {
            continue;
        };
        let outlet = |port| {
            let stream = project.flowsheet.stream_at(PortRef::new(unit.id, port))?;
            calc.streams.get(&stream.id)
        };
        let outlet_package = packages.for_unit(&calc, unit.id);
        result.separator_sizing =
            Some(basis.evaluate(outlet(1), outlet(2), outlet_package.package()));
    }
    for unit in project.flowsheet.units() {
        if let UnitSpec::HeatExchanger {
            sizing: Some(basis),
            ..
        } = unit.spec
        {
            if progress(SolveProgress {
                iteration: calc.recycle.as_ref().map_or(0, |r| r.iterations),
                completed: calc.order.len(),
                total: calc.order.len(),
                unit: unit.id,
            })
            .is_break()
            {
                return Err(SolveFailure {
                    unit: None,
                    field: None,
                    module_target: None,
                    message: "Calculation cancelled; no results were produced.".into(),
                    recycle: None,
                    cancelled: true,
                });
            }
            let unit_package = packages.for_unit(&calc, unit.id);
            if let Some(result) = results.units.get_mut(&unit.id) {
                result.heat_exchanger_sizing = Some(size_heat_exchanger(
                    &project.flowsheet,
                    &calc,
                    unit.id,
                    unit_package.package(),
                    basis,
                ));
            }
        }
    }
    crate::control_valve::attach_results(&mut results, project, &calc, &packages);
    results.attach_conversion_reactor_sizing(&calc, &project.flowsheet, &packages);
    for unit in project.flowsheet.units() {
        let UnitSpec::YieldReactor {
            sizing: Some(sizing),
            ..
        } = unit.spec
        else {
            continue;
        };
        let Some(result) = results.units.get_mut(&unit.id) else {
            continue;
        };
        let stream = |port| {
            let stream = project.flowsheet.stream_at(PortRef::new(unit.id, port))?;
            calc.streams.get(&stream.id)
        };
        let effective_package = packages.for_unit(&calc, unit.id);
        result.yield_reactor_sizing =
            Some(sizing.evaluate(stream(0), stream(1), effective_package.package()));
    }
    Ok((results, postprocess(&calc, &packages)))
}
