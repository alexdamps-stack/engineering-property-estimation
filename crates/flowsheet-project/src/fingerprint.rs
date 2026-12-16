//! Input fingerprints for precise result invalidation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use flowsheet_core::units::simple_logical::{
    AdjustSpec, AuditSource, BalanceSolveSpec, BalanceSpec, CellAddress, SetSource, SetSpec,
    SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{
    Flowsheet, PackageScope, PortDirection, PortMedium, PortRef, RecycleSolver, StreamId, UnitId,
    UnitKind,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::reactor_records::{LegacyReactorSpec, ReactionLibraryRecord};
use crate::records::{
    CellRecord, KindRecord, PressureRecord, SimpleLogicalRecord, SpecRecord, ThermalRecord,
};
use crate::{
    FeedFractions, PackageId, PackageSelection, PreparedPackage, ProjectPackageLibrary, Provenance,
    Subflowsheet, SubflowsheetTree, cutter_destination,
};
use flowsheet_core::units::simple_logical::CutterDestination;

/// 64-bit FNV-1a digest of a canonical input description. It detects
/// changes; it is not a cryptographic hash. Stored as 16 hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fingerprint(pub u64);

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        if text.len() != 16 {
            return Err(serde::de::Error::custom(
                "fingerprint must have 16 hex digits",
            ));
        }
        u64::from_str_radix(&text, 16)
            .map(Fingerprint)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy)]
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }
    /// Length-prefixed, so concatenations cannot collide by shifting bytes.
    fn field(&mut self, text: &str) -> &mut Self {
        self.bytes(&(text.len() as u64).to_le_bytes())
            .bytes(text.as_bytes())
    }
    fn number(&mut self, n: u64) -> &mut Self {
        self.bytes(&n.to_le_bytes())
    }
    fn finish(&self) -> Fingerprint {
        Fingerprint(self.0)
    }
}

/// Fingerprints of the current inputs of every unit.
///
/// A unit fingerprint covers the package selection and result provenance,
/// the unit kind and specification, the feed composition for feeds, and for
/// every upstream unit and its connected outlet/inlet ports. Tags and stream
/// names are not inputs. An iterative traversal hashes each upstream unit once
/// in identifier order, so loops and long chains need no recursive hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprints {
    /// Package selection plus provenance, or `None` if the package cannot be built.
    pub package: Option<Fingerprint>,
    /// Per-unit fingerprints.
    pub units: BTreeMap<UnitId, Fingerprint>,
    /// Post-solve estimates depend on the basis without changing the solved balances.
    pub(crate) valve_sizing: BTreeMap<UnitId, Fingerprint>,
}

impl Fingerprints {
    /// Include sizing in solve attempts while preserving unit and stream currency.
    pub fn with_control_valve_sizing(
        mut self,
        sizing: &BTreeMap<UnitId, crate::ControlValveSizingBasis>,
    ) -> Self {
        self.valve_sizing = sizing
            .iter()
            .map(|(&id, basis)| {
                let mut hash = Fnv::new();
                hash.field(&basis.reference);
                for value in basis.numbers() {
                    hash.number(value.to_bits());
                }
                (id, hash.finish())
            })
            .collect();
        self
    }

    /// Includes the project's recycle method without changing legacy Wegstein fingerprints.
    pub fn with_recycle_solver(mut self, solver: RecycleSolver) -> Self {
        let method = match solver {
            RecycleSolver::Wegstein => return self,
            RecycleSolver::DirectSubstitution => "direct_substitution",
            RecycleSolver::Broyden => "broyden",
        };
        for fingerprint in self.units.values_mut() {
            *fingerprint = Fnv::new()
                .field("recycle-solver")
                .field(method)
                .number(fingerprint.0)
                .finish();
        }
        self
    }

    /// Block boundaries can change the parent tear layout as well as local
    /// convergence, so enabled blocks participate in every unit fingerprint.
    pub fn with_solve_blocks(mut self, windows: &[crate::Subflowsheet]) -> Self {
        if let Some(blocks) = solve_block_fingerprint(windows) {
            for fingerprint in self.units.values_mut() {
                *fingerprint = Fnv::new()
                    .field("solve-blocks")
                    .number(blocks.0)
                    .number(fingerprint.0)
                    .finish();
            }
        }
        self
    }

    /// Computes fingerprints for the given inputs.
    pub fn compute(fs: &Flowsheet, feeds: &FeedFractions, package: &PackageSelection) -> Self {
        Self::compute_prepared(fs, feeds, package.prepare().ok().as_ref())
    }

    /// Fingerprints using a previously prepared project package. Each cutter
    /// also depends on the alternate package's model and data provenance.
    pub fn compute_prepared(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package: Option<&PreparedPackage>,
    ) -> Self {
        Self::compute_with_library(fs, feeds, package, &ProjectPackageLibrary::new())
    }

    pub fn compute_with_library(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package: Option<&PreparedPackage>,
        library: &ProjectPackageLibrary,
    ) -> Self {
        Self::compute_with_scopes(fs, feeds, package, library, &[])
    }

    pub fn compute_with_scopes(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package: Option<&PreparedPackage>,
        library: &ProjectPackageLibrary,
        windows: &[Subflowsheet],
    ) -> Self {
        let additional = library
            .iter()
            .filter_map(|(id, entry)| Some((*id, Self::package(&entry.selection)?)))
            .collect();
        let assignments = package
            .map(|default| {
                SubflowsheetTree::new(windows).package_assignments(default.selection(), library)
            })
            .unwrap_or_default();
        Self::compute_with_package_fingerprints(
            fs,
            feeds,
            package,
            &additional,
            &assignments.scopes,
        )
    }

    pub(crate) fn compute_with_package_fingerprints(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package: Option<&PreparedPackage>,
        additional: &BTreeMap<PackageId, Fingerprint>,
        scopes: &BTreeMap<UnitId, PackageScope>,
    ) -> Self {
        let alternate = crate::package_library::uses_legacy_cutter_packages(fs)
            .then(|| {
                package?
                    .cutter_alternate()
                    .ok()
                    .map(PreparedPackage::fingerprint)
            })
            .flatten();
        Self::compute_with_cutters(
            fs,
            feeds,
            package.map(PreparedPackage::fingerprint),
            alternate,
            additional,
            scopes,
        )
    }

    /// Fingerprint of a package selection together with the provenance of
    /// results it would produce, or `None` if the package cannot be built.
    /// Building the model is comparatively expensive; interactive callers
    /// cache this value per selection and use [`Self::compute_with`].
    pub fn package(package: &PackageSelection) -> Option<Fingerprint> {
        package
            .provenance()
            .ok()
            .map(|prov| package_fingerprint(package, &prov))
    }

    /// Computes local input fingerprints with a precomputed package digest.
    /// For a project with cutters, use [`Self::compute_prepared`] to include both packages.
    pub fn compute_with(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package_fp: Option<Fingerprint>,
    ) -> Self {
        Self::compute_with_cutters(
            fs,
            feeds,
            package_fp,
            None,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
    }

    fn compute_with_cutters(
        fs: &Flowsheet,
        feeds: &FeedFractions,
        package_fp: Option<Fingerprint>,
        alternate_fp: Option<Fingerprint>,
        additional: &BTreeMap<PackageId, Fingerprint>,
        scopes: &BTreeMap<UnitId, PackageScope>,
    ) -> Self {
        let mut units = BTreeMap::new();
        if let Some(pfp) = package_fp {
            // Serialize local inputs once, then traverse indexed dependencies.
            // Repeated ancestors in long chains/loops do not rescan streams or
            // repeatedly serialize the same specifications and compositions.
            let mut inputs: BTreeMap<_, _> = fs
                .units()
                .map(|u| {
                    (
                        u.id,
                        local_inputs(fs, feeds, u.id, alternate_fp, additional),
                    )
                })
                .collect();
            for (&unit, scope) in scopes {
                let input = inputs.get_mut(&unit).expect("scope member");
                input.fingerprint = hash_package_scope(
                    Fnv::new()
                        .field("property-package-scope")
                        .number(input.fingerprint.0),
                    Some(scope),
                    additional,
                )
                .finish();
            }
            // A stream is reported on the receiving side. The producing
            // unit's fingerprint also covers the connected receiving scope.
            if !scopes.is_empty() {
                for stream in fs.material_streams() {
                    let source = scopes.get(&stream.from.unit);
                    let destination = scopes.get(&stream.to.unit);
                    if source.map(|s| s.tag) != destination.map(|s| s.tag) {
                        let input = inputs.get_mut(&stream.from.unit).expect("stream producer");
                        input.fingerprint = hash_package_scope(
                            Fnv::new()
                                .field("property-package-boundary")
                                .number(input.fingerprint.0)
                                .number(stream.from.port as u64),
                            destination,
                            additional,
                        )
                        .finish();
                    }
                }
            }
            for u in fs.units() {
                for (_, target) in SetSpec::writes(u) {
                    if let Some(node) = inputs.get_mut(&target.unit) {
                        node.upstream.push(u.id);
                    }
                }
            }
            for u in fs.units() {
                units.insert(u.id, closure_fp(&inputs, pfp, u.id));
            }
        }
        let mut fingerprints = Self {
            package: package_fp,
            units,
            valve_sizing: BTreeMap::new(),
        };
        if package_fp.is_some() {
            for u in fs.units() {
                if let Some(BalanceSpec::Audit { references }) = BalanceSpec::of(&u.spec) {
                    let mut h = Fnv::new();
                    h.field("balance-audit-v1")
                        .number(fingerprints.units[&u.id].0);
                    for reference in references {
                        match reference.source {
                            AuditSource::Material(id) | AuditSource::Energy(id) => {
                                fingerprints.hash_audit_stream(fs, id, &mut h);
                            }
                            AuditSource::UnitTerms(id) => {
                                match fs.unit(id).filter(|u| BalanceSpec::of(&u.spec).is_none()) {
                                    Some(unit) => {
                                        h.field("unit").number(fingerprints.units[&id].0);
                                        for (i, p) in unit.ports().iter().enumerate() {
                                            if p.medium == PortMedium::Energy
                                                && let Some(s) = fs.stream_at(PortRef::new(id, i))
                                            {
                                                fingerprints.hash_audit_stream(fs, s.id, &mut h);
                                            }
                                        }
                                    }
                                    None => {
                                        h.field("missing-unit");
                                    }
                                }
                            }
                        }
                    }
                    fingerprints.units.insert(u.id, h.finish());
                }
            }
        }
        fingerprints
    }

    fn hash_audit_stream(&self, fs: &Flowsheet, id: StreamId, h: &mut Fnv) {
        match self.stream(fs, id) {
            Some(fp) => {
                h.field("stream").number(id.0).number(fp.0);
            }
            None => {
                h.field("missing-stream");
            }
        }
    }

    /// Fingerprint of a stream: its source unit's fingerprint and outlet port.
    pub fn stream(&self, fs: &Flowsheet, id: StreamId) -> Option<Fingerprint> {
        let s = fs.stream(id)?;
        let source = self.units.get(&s.from.unit)?;
        let fp = stream_fp(*source, s.from.port);
        if fs.stream_medium(id) == Some(PortMedium::Energy) {
            // An energy source left to the connected unit reports that
            // unit's duty, so an energy stream depends on both ends.
            let destination = self.units.get(&s.to.unit)?;
            let mut h = Fnv::new();
            h.field("energy").number(fp.0).number(destination.0);
            return Some(h.finish());
        }
        Some(fp)
    }

    /// One digest of all unit fingerprints, used to recognise whether the
    /// whole input set changed since a solve attempt.
    pub fn combined(&self) -> Fingerprint {
        let mut h = Fnv::new();
        h.field("project");
        if let Some(p) = self.package {
            h.number(p.0);
        }
        for (id, fp) in &self.units {
            h.number(id.0).number(fp.0);
        }
        for (id, fp) in &self.valve_sizing {
            h.field("control-valve-sizing").number(id.0).number(fp.0);
        }
        h.finish()
    }
}

/// Package fingerprint of a selection whose provenance is already known.
pub(crate) fn package_fingerprint(package: &PackageSelection, prov: &Provenance) -> Fingerprint {
    let text = serde_json::to_string(&(package, prov.fingerprint_identity()))
        .expect("serializable selection");
    Fnv::new().field("package").field(&text).finish()
}

/// Dependency identity for a starting guess. Preserve references, operating
/// modes and unset inputs while allowing the study's scalar edits.
fn solve_block_fingerprint(windows: &[crate::Subflowsheet]) -> Option<Fingerprint> {
    let active: BTreeMap<_, _> = windows
        .iter()
        .enumerate()
        .filter_map(|(i, w)| Some((w.tag, (i, w.solve_as_block?))))
        .collect();
    if active.is_empty() {
        return None;
    }
    let tree = crate::SubflowsheetTree::new(windows);
    let mut hash = Fnv::new();
    hash.field("solve-blocks").number(active.len() as u64);
    for (tag, (index, settings)) in active {
        let parent = tree
            .ancestors(index)
            .map(|i| &windows[i])
            .find(|w| w.solve_as_block.is_some());
        let members: BTreeSet<_> = tree.units(index).collect();
        hash.number(tag)
            .number(parent.map_or(0, |w| w.tag))
            .field(settings.method.label())
            .number(settings.tolerance.to_bits())
            .number(settings.maximum_iterations as u64)
            .number(members.len() as u64);
        for id in members {
            hash.number(id.0);
        }
    }
    Some(hash.finish())
}

pub(crate) fn recycle_study_layout(
    fs: &Flowsheet,
    tears: &BTreeSet<StreamId>,
    windows: &[crate::Subflowsheet],
) -> Fingerprint {
    let mut h = Fnv::new();
    if let Some(blocks) = solve_block_fingerprint(windows) {
        h.field("solve-blocks").number(blocks.0);
    }
    h.field("ordered-recycle-study-v1").field(
        &serde_json::to_string(&ReactionLibraryRecord::from(fs.reactions()))
            .expect("serializable reaction library"),
    );
    for unit in fs.units() {
        let mut spec = SpecRecord::from(&unit.spec);
        let clear_value = |slot: &mut Option<f64>| {
            if let Some(value) = slot {
                *value = 0.0;
            }
        };
        match &mut spec {
            SpecRecord::Feed {
                temperature_k,
                pressure_pa,
                molar_flow_mol_s,
            } => {
                for slot in [temperature_k, pressure_pa, molar_flow_mol_s] {
                    clear_value(slot);
                }
            }
            SpecRecord::HeatExchange {
                thermal: ThermalRecord::OutletTemperatureK(value) | ThermalRecord::DutyW(value),
                ..
            }
            | SpecRecord::Separator {
                thermal: ThermalRecord::OutletTemperatureK(value) | ThermalRecord::DutyW(value),
                ..
            }
            | SpecRecord::Valve {
                pressure: PressureRecord::OutletPressurePa(value),
            }
            | SpecRecord::Splitter {
                fraction_to_first: value,
            } => clear_value(value),
            SpecRecord::SimpleLogical {
                unit: SimpleLogicalRecord::ComponentSplitter { overhead_recovery },
            } => overhead_recovery
                .values_mut()
                .for_each(|value| *value = 0.0),
            _ => {}
        }
        h.field("unit")
            .number(unit.id.0)
            .field(&serde_json::to_string(&KindRecord::from(unit.kind)).expect("serializable kind"))
            .field(&serde_json::to_string(&spec).expect("serializable specification"));
    }
    for stream in fs.streams() {
        h.field("stream")
            .number(stream.id.0)
            .number(stream.from.unit.0)
            .number(stream.from.port as u64)
            .number(stream.to.unit.0)
            .number(stream.to.port as u64);
    }
    for id in tears {
        h.field("tear").number(id.0);
    }
    h.finish()
}

pub(crate) fn recycle_study_package_fingerprint(
    project: &crate::Project,
    default: &PreparedPackage,
    tears: &BTreeSet<StreamId>,
) -> Option<Fingerprint> {
    let tree = SubflowsheetTree::new(&project.subflowsheets);
    let mut hash = None;
    for &id in tears {
        let package = tree.package_id_for_unit(project.flowsheet.stream(id)?.to.unit);
        if package != PackageId::DEFAULT {
            let hash = hash.get_or_insert_with(|| {
                let mut h = Fnv::new();
                h.field("recycle-scope-packages")
                    .number(default.fingerprint().0);
                h
            });
            let selection = &project.package_library.get(&package)?.selection;
            hash.number(id.0)
                .number(package.0)
                .number(Fingerprints::package(selection)?.0);
        }
    }
    Some(hash.map_or_else(|| default.fingerprint(), |h| h.finish()))
}

struct InputNode {
    fingerprint: Fingerprint,
    upstream: Vec<UnitId>,
}

fn local_inputs(
    fs: &Flowsheet,
    feeds: &FeedFractions,
    id: UnitId,
    alternate_fp: Option<Fingerprint>,
    additional: &BTreeMap<PackageId, Fingerprint>,
) -> InputNode {
    let u = fs.unit(id).expect("unit");
    let spec = SpecRecord::from(&u.spec);
    // Valid sets hash their ordered, resolved chemistry using the format 4
    // spelling. Migrated current results and unrelated units keep their currency.
    let spec_text = if let Ok(reactions) = fs.reactions().resolve(&u.spec)
        && let Some(legacy) = LegacyReactorSpec::from_resolved(spec.clone(), reactions)
    {
        serde_json::to_string(&legacy)
    } else {
        serde_json::to_string(&spec)
    }
    .expect("spec");
    let mut h = Fnv::new();
    h.number(id.0)
        .field(&serde_json::to_string(&KindRecord::from(u.kind)).expect("kind"))
        .field(&spec_text)
        .field(&serde_json::to_string(&feeds.get(&id)).expect("feed"));
    if let flowsheet_core::UnitSpec::ParticleFeed(feed) = &u.spec {
        h.field(thermo_models::SOLID_PROPERTIES_REVISION);
        for dry in feed.populations.iter().flat_map(|p| &p.dry_constituents) {
            if dry.properties.is_none() {
                h.field(
                    thermo_data::solid_shomate(&dry.component)
                        .map_or("missing", |data| data.version),
                );
            }
        }
    }
    // The resolved format 4 reactor spelling predates optional batch sizing.
    if let SpecRecord::Batch {
        sizing: Some(sizing),
        ..
    } = spec
    {
        h.field("batch-sizing-v1")
            .field(&serde_json::to_string(&sizing).expect("batch sizing"));
    }
    if let Some(CutterDestination::Package(package)) = cutter_destination(&u.spec) {
        h.field("stream-cutter-package");
        if let Some(fp) = additional.get(&package) {
            h.number(fp.0);
        }
    } else if u.kind == UnitKind::StreamCutter
        && let Some(fp) = alternate_fp
    {
        h.field("stream-cutter-v1").number(fp.0);
    }
    let mut upstream = vec![];
    for (i, port) in u.ports().iter().enumerate() {
        if port.direction != PortDirection::Inlet {
            continue;
        }
        let stream = fs.stream_at(PortRef::new(id, i));
        // An unconnected optional port (such as a heater's energy inlet) is
        // not an input; skipping it keeps fingerprints of earlier projects.
        if port.optional && stream.is_none() {
            continue;
        }
        h.number(i as u64);
        match stream {
            Some(s) => {
                h.field("connected")
                    .number(s.from.unit.0)
                    .number(s.from.port as u64);
                upstream.push(s.from.unit);
            }
            None => {
                h.field("open");
            }
        }
    }
    if let Some(source) = SetSpec::of(&u.spec).and_then(|s| s.source) {
        if let SetSource::SpreadsheetCell { sheet, cell, .. } = source {
            if let Some(spec) = fs
                .unit(sheet)
                .and_then(|u| SpreadsheetSpec::for_report(&u.spec))
            {
                h.field("set spreadsheet source");
                for address in spec.dependencies(cell) {
                    h.field(&address.to_string());
                    if let Some(cell) = spec.cells.get(&address) {
                        h.field(&serde_json::to_string(&CellRecord::from(cell)).expect("cell"));
                        hash_sheet_binding(fs, address, cell, false, &mut h, &mut upstream);
                    } else {
                        h.field("empty");
                    }
                }
            }
        } else if let Some(producer) = source.producer(fs) {
            h.field("set source").number(producer.0);
            if let SetSource::MaterialStream { stream, .. } = source {
                h.number(fs.stream(stream).expect("resolved stream").from.port as u64);
            }
            upstream.push(producer);
        }
    }
    if let Some(adjust) = AdjustSpec::of(&u.spec) {
        if let Some(source) = adjust.measurement
            && let Some(producer) = source.producer(fs)
        {
            h.field("adjust measurement").number(producer.0);
            if let SetSource::MaterialStream { stream, .. } = source {
                h.number(fs.stream(stream).expect("resolved stream").from.port as u64);
            }
            upstream.push(producer);
        }
        if let Some(target) = adjust.adjustable.filter(|t| fs.unit(t.unit).is_some()) {
            upstream.push(target.unit);
        }
    }
    if let Some(balance) = BalanceSolveSpec::of(&u.spec) {
        for reference in &balance.references {
            if let AuditSource::Material(id) = reference.source
                && fs.stream_medium(id) == Some(PortMedium::Material)
                && let Some(stream) = fs.stream(id)
            {
                h.field("balance crossing")
                    .number(id.0)
                    .number(stream.from.unit.0)
                    .number(stream.from.port as u64);
                upstream.push(stream.from.unit);
            }
        }
        if let Some(target) = balance.adjustable.filter(|t| fs.unit(t.unit).is_some()) {
            upstream.push(target.unit);
        }
    }
    if let Some(spec) = SpreadsheetSpec::for_report(&u.spec) {
        for (&address, cell) in &spec.cells {
            hash_sheet_binding(fs, address, cell, true, &mut h, &mut upstream);
        }
    }
    InputNode {
        fingerprint: h.finish(),
        upstream,
    }
}

fn hash_sheet_binding(
    fs: &Flowsheet,
    address: CellAddress,
    cell: &SpreadsheetCell,
    report: bool,
    h: &mut Fnv,
    upstream: &mut Vec<UnitId>,
) {
    if let SpreadsheetCell::Specification(Some(input)) = cell {
        h.field("spreadsheet-input").field(&address.to_string());
        match fs.unit(input.unit).and_then(|u| input.field.input(&u.spec)) {
            Some(Some(value)) => {
                h.field("fixed").number(value.to_bits());
            }
            Some(None) => {
                // Older reports could read a temporary Adjust or Balance trial value.
                // Change this marker to stale those snapshots and their dependents.
                h.field("unset-fixed-input");
            }
            None => {
                h.field("unavailable");
            }
        }
    }
    let Some(producer) = cell.producer(fs) else {
        return;
    };
    let stream = fs
        .stream(cell.stream().expect("stream cell"))
        .expect("checked stream");
    h.field("spreadsheet-stream")
        .field(&address.to_string())
        .number(stream.from.unit.0)
        .number(stream.from.port as u64);
    if matches!(cell, SpreadsheetCell::Energy { .. }) {
        h.number(stream.to.unit.0).number(stream.to.port as u64);
        if report {
            // Retain the existing read-only energy-cell fingerprint.
            upstream.extend([stream.from.unit, stream.to.unit]);
            return;
        }
        h.number(producer.0);
    }
    upstream.push(producer);
}

fn hash_package_scope<'a>(
    hash: &'a mut Fnv,
    scope: Option<&PackageScope>,
    additional: &BTreeMap<PackageId, Fingerprint>,
) -> &'a mut Fnv {
    if let Some(scope) = scope {
        hash.number(scope.tag).number(scope.package.0);
        if let Some(fp) = additional.get(&scope.package) {
            hash.number(fp.0);
        }
    }
    hash
}

fn closure_fp(
    inputs: &BTreeMap<UnitId, InputNode>,
    package: Fingerprint,
    root: UnitId,
) -> Fingerprint {
    let mut upstream = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        if upstream.insert(id) {
            pending.extend(&inputs[&id].upstream);
        }
    }
    let mut h = Fnv::new();
    h.field("upstream-closure-v2")
        .number(package.0)
        .number(root.0);
    for id in upstream {
        h.number(id.0).number(inputs[&id].fingerprint.0);
    }
    h.finish()
}

fn stream_fp(source: Fingerprint, port: usize) -> Fingerprint {
    Fnv::new()
        .field("stream")
        .number(source.0)
        .number(port as u64)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CubicVariantChoice, Currency, Project, demonstration, solve_project};
    use std::ops::ControlFlow;

    #[test]
    fn legacy_labels_load_with_current_results() {
        for variant in [
            CubicVariantChoice::PengRobinson,
            CubicVariantChoice::PengRobinsonBostonMathias,
        ] {
            let mut project = demonstration(variant);
            let package = project.package.prepare().unwrap();
            let provenance = package.provenance();
            let mut old = provenance.clone();
            if variant == CubicVariantChoice::PengRobinsonBostonMathias {
                old.model = "PR-exact-BM-Clapeyron-0.6.30".into();
            }
            old.data = "coolprop-7.2-cubic-cantera-3.2-nasa7".into();
            let old_input = serde_json::to_string(&(&project.package, &old)).unwrap();
            let old_hash = Fnv::new().field("package").field(&old_input).finish();
            assert_eq!(package.fingerprint(), old_hash);

            project.results =
                Some(solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap());
            let legacy_json = project
                .to_json()
                .unwrap()
                .replace(&provenance.model, &old.model)
                .replace(&provenance.data, &old.data);
            let loaded = Project::from_json(&legacy_json).unwrap();
            let results = loaded.results.as_ref().unwrap();
            assert_eq!(&results.provenance, provenance);
            let current = loaded.fingerprints();
            for stream in loaded.flowsheet.streams() {
                assert_eq!(
                    results.stream_currency(&loaded.flowsheet, stream.id, &current),
                    Currency::Current
                );
            }
            assert_eq!(loaded.to_json().unwrap(), project.to_json().unwrap());
        }
    }
}
