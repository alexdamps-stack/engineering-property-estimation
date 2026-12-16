//! Flowsheet topology: units, streams, and structural diagnostics.

use crate::{ReactionLibrary, UtilityService};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

use crate::unit::{
    DefaultSpecField, EnergyRole, PortDirection, PortMedium, PortRef, PortSpec, SpecIssue,
    SpecProblem, Unit, UnitId, UnitKind, UnitSpec, ports_for,
};
use crate::units::SimpleLogicalSpec;
use crate::units::simple_logical::{
    AdjustSpec, AuditSource, BalanceSolveSpec, BalanceSpec, CalculatorSpec, LinkPlan, SetSource,
    SetSpec, SpreadsheetCell, SpreadsheetSpec, UserUnitSpec,
};

/// Largest persisted unit or stream identifier: 2^53 − 1, the upper end of
/// the interoperable integer range for JSON readers using binary64 numbers.
pub const MAX_IDENTIFIER: u64 = (1 << 53) - 1;

/// The unit identifier counter has reached [`MAX_IDENTIFIER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitIdsExhausted;

impl fmt::Display for UnitIdsExhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no unused unit identifier remains above the current counter")
    }
}

impl std::error::Error for UnitIdsExhausted {}

/// Stable identifier of a material stream within one [`Flowsheet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamId(pub u64);

impl fmt::Display for StreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "S{}", self.0)
    }
}

/// A material or energy stream from an outlet port to an inlet port. The
/// medium follows from the ports ([`Flowsheet::stream_medium`]); both ends
/// carry the same medium.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// Identifier, unique within its flowsheet.
    pub id: StreamId,
    /// User-facing stream name.
    pub name: String,
    /// Source outlet port.
    pub from: PortRef,
    /// Destination inlet port.
    pub to: PortRef,
    /// Intended utility service on an energy stream, for planning and reporting.
    pub utility: Option<UtilityService>,
}

/// Reasons a connection request is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectError {
    /// A referenced unit does not exist.
    UnknownUnit(UnitId),
    /// A referenced port index does not exist on its unit.
    UnknownPort(PortRef),
    /// The source port is not an outlet.
    SourceNotOutlet(PortRef),
    /// The destination port is not an inlet.
    DestinationNotInlet(PortRef),
    /// The port already carries a stream.
    PortOccupied(PortRef),
    /// The model does not support a connection on this port.
    PortUnavailable(PortRef, &'static str),
    /// Source and destination belong to the same unit.
    SelfConnection(UnitId),
    /// No unused stream identifier remains.
    StreamIdsExhausted,
    /// One port carries material and the other energy.
    MediumMismatch(PortRef, PortRef),
}

/// Reasons [`Flowsheet::try_set_spec`] rejects a specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecChangeError {
    /// The unit does not exist.
    UnknownUnit(UnitId),
    /// The specification belongs to another unit kind.
    WrongKind(UnitId),
    /// The new specification removes a port that carries a stream;
    /// disconnect it first.
    ConnectedPortRemoved(PortRef),
}

impl fmt::Display for SpecChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpecChangeError::UnknownUnit(u) => write!(f, "unit {u} does not exist"),
            SpecChangeError::WrongKind(u) => {
                write!(f, "the specification does not belong to unit {u}")
            }
            SpecChangeError::ConnectedPortRemoved(p) => write!(
                f,
                "port {} of unit {} carries a stream; disconnect it first",
                p.port, p.unit
            ),
        }
    }
}

impl std::error::Error for SpecChangeError {}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::UnknownUnit(u) => write!(f, "unit {u} does not exist"),
            ConnectError::UnknownPort(p) => write!(f, "unit {} has no port {}", p.unit, p.port),
            ConnectError::SourceNotOutlet(_) => f.write_str("a stream must start at an outlet"),
            ConnectError::DestinationNotInlet(_) => f.write_str("a stream must end at an inlet"),
            ConnectError::PortOccupied(_) => f.write_str("the port is already connected"),
            ConnectError::PortUnavailable(_, reason) => f.write_str(reason),
            ConnectError::SelfConnection(_) => f.write_str("a unit cannot be connected to itself"),
            ConnectError::StreamIdsExhausted => f.write_str("no unused stream identifier remains"),
            ConnectError::MediumMismatch(..) => {
                f.write_str("an energy port connects only to another energy port")
            }
        }
    }
}

impl std::error::Error for ConnectError {}

/// Reasons stored units and streams cannot be rebuilt by [`Flowsheet::restore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreError {
    /// Two units share an identifier.
    DuplicateUnit(UnitId),
    /// Two streams share an identifier.
    DuplicateStream(StreamId),
    /// A unit's specification variant does not belong to its kind.
    SpecKindMismatch(UnitId),
    /// A unit identifier is zero or above [`MAX_IDENTIFIER`].
    InvalidUnitId(UnitId),
    /// A stream identifier is zero or above [`MAX_IDENTIFIER`].
    InvalidStreamId(StreamId),
    /// A stream fails the ordinary connection checks.
    Connection(StreamId, ConnectError),
    /// A material stream carries a utility label meant for an energy stream.
    UtilityOnMaterialStream(StreamId),
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RestoreError::DuplicateUnit(u) => write!(f, "unit identifier {u} is used twice"),
            RestoreError::DuplicateStream(s) => write!(f, "stream identifier {s} is used twice"),
            RestoreError::SpecKindMismatch(u) => {
                write!(f, "unit {u} has a specification of another unit kind")
            }
            RestoreError::InvalidUnitId(u) => write!(
                f,
                "unit identifier {u} is not valid (identifiers run from 1 to {MAX_IDENTIFIER})"
            ),
            RestoreError::InvalidStreamId(s) => write!(
                f,
                "stream identifier {s} is not valid (identifiers run from 1 to {MAX_IDENTIFIER})"
            ),
            RestoreError::Connection(s, e) => write!(f, "stream {s}: {e}"),
            RestoreError::UtilityOnMaterialStream(s) => {
                write!(
                    f,
                    "stream {s}: utility service labels require an energy stream"
                )
            }
        }
    }
}

impl std::error::Error for RestoreError {}

/// Category of a structural diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// A port has no stream attached.
    UnconnectedPort(PortRef),
    /// Required specification fields are unset.
    MissingSpecification(UnitId, Vec<&'static str>),
    /// A specified value is outside its admissible range.
    InvalidSpecification(UnitId, SpecIssue),
    /// A module field caused a User unit calculation to fail.
    ModuleAssembly(
        UnitId,
        crate::units::simple_logical::module_assembly::ModuleTarget,
    ),
    /// A Balance audit reference cannot be used.
    InvalidBalanceReference(UnitId),
    /// A cycle requires the tear-stream solver rather than the acyclic API.
    RecycleUnsupported(Vec<UnitId>),
    /// A process flowsheet requires a material feed.
    NoFeed,
    /// Both ends of an energy stream determine its duty (#171).
    EnergyOverspecified(StreamId),
    /// Neither end of an energy stream determines its duty (#171).
    EnergyUnderspecified(StreamId),
    /// The duty would have to flow against the calculation order: the
    /// source unit takes it from the destination unit. Only an energy
    /// source boundary may do that.
    EnergyAgainstFlow(StreamId),
    /// A unit takes its duty from an energy stream, but the port is not
    /// connected.
    EnergyStreamMissing(PortRef),
    /// A Set references an unavailable, incompatible or already specified field.
    InvalidSetLink(UnitId),
    /// An Adjust link, bound or number of Adjust blocks is unsupported.
    InvalidAdjustLink(UnitId),
    /// A Balance solve input or combination of outer solves is unsupported.
    InvalidBalanceSolve(UnitId),
    /// A dependency cycle contains at least one Set.
    SetCycle(Vec<UnitId>),
}

/// A structural problem that prevents calculation of the flowsheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Machine-readable category.
    pub kind: DiagnosticKind,
    /// User-facing message.
    pub message: String,
}

/// Pre-calculation status of a unit (proposal section 4.6).
///
/// This describes readiness only. Successful solved/warning results live in
/// [`crate::Calculation`]; failures use [`crate::SolveError`] and result currency
/// is checked with [`crate::Calculation::is_current`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitStatus {
    /// A specification is missing or invalid, or a port is unconnected.
    Underspecified,
    /// Complete and ready to be solved.
    Ready,
}

/// GUI-independent flowsheet topology and specifications.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flowsheet {
    reactions: ReactionLibrary,
    units: BTreeMap<UnitId, Unit>,
    link_unit_ids: BTreeSet<UnitId>,
    streams: BTreeMap<StreamId, Stream>,
    next_unit: u64,
    next_stream: u64,
    tag_counters: BTreeMap<&'static str, u64>,
    revision: u64,
}

impl Flowsheet {
    /// Creates an empty flowsheet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic counter incremented by every mutation.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Replaces inputs during history traversal while keeping the revision and
    /// allocation counters advancing across branches of the edit history.
    pub fn restore_edit(&mut self, mut snapshot: Self) {
        snapshot.revision = self.revision + 1;
        snapshot.preserve_allocations_from(self);
        *self = snapshot;
    }

    /// Retains allocation history when older project inputs are restored.
    pub fn preserve_allocations_from(&mut self, previous: &Self) {
        self.reserve_identifiers(previous.allocation_floors());
        for (&series, &count) in &previous.tag_counters {
            let counter = self.tag_counters.entry(series).or_default();
            *counter = (*counter).max(count);
        }
    }

    /// High-water marks for unit, stream, reaction and reaction-set IDs,
    /// in that order. Zero indicates an unused ID sequence.
    pub fn allocation_floors(&self) -> [u64; 4] {
        let [reaction, reaction_set] = self.reactions.allocation_floors();
        [self.next_unit, self.next_stream, reaction, reaction_set]
    }

    /// Reserves IDs through each high-water mark without changing the model.
    /// Values above the maximum are treated as an exhausted ID sequence.
    pub fn reserve_identifiers(&mut self, [unit, stream, reaction, reaction_set]: [u64; 4]) {
        self.next_unit = self.next_unit.max(unit.min(MAX_IDENTIFIER));
        self.next_stream = self.next_stream.max(stream.min(MAX_IDENTIFIER));
        self.reactions.reserve_identifiers([reaction, reaction_set]);
    }

    /// Project reaction library, shared by all reactor specifications.
    pub fn reactions(&self) -> &ReactionLibrary {
        &self.reactions
    }

    /// Replace the reaction library as one flowsheet edit.
    pub fn set_reactions(&mut self, mut reactions: ReactionLibrary) {
        reactions.preserve_allocations(&self.reactions);
        for unit in self.units.values() {
            reactions.reserve_references(&unit.spec);
        }
        if reactions != self.reactions {
            self.reactions = reactions;
            self.revision += 1;
        }
    }

    /// Local specification issues including references to shared reactions.
    pub fn spec_issues(&self, unit: &Unit) -> Vec<SpecIssue> {
        let mut issues = unit.issues();
        match self.reactions.resolve(&unit.spec) {
            Ok(reactions) => reactions.issues(&mut issues),
            Err(issue) => issues.push(issue),
        }
        issues
    }

    /// Units in identifier order.
    pub fn units(&self) -> impl Iterator<Item = &Unit> {
        self.units.values()
    }

    pub(crate) fn link_units(&self) -> impl Iterator<Item = &Unit> {
        self.link_unit_ids.iter().map(|id| &self.units[id])
    }

    pub(crate) fn outer_units(&self) -> impl Iterator<Item = &Unit> {
        self.link_units()
            .filter(|u| u.kind == UnitKind::Adjust || BalanceSolveSpec::of(&u.spec).is_some())
    }

    /// Streams in identifier order.
    pub fn streams(&self) -> impl Iterator<Item = &Stream> {
        self.streams.values()
    }

    /// Looks up a unit.
    pub fn unit(&self, id: UnitId) -> Option<&Unit> {
        self.units.get(&id)
    }

    /// Looks up a stream.
    pub fn stream(&self, id: StreamId) -> Option<&Stream> {
        self.streams.get(&id)
    }

    /// Static description of a port, if it exists.
    pub fn port_spec(&self, port: PortRef) -> Option<PortSpec> {
        let unit = self.units.get(&port.unit)?;
        unit.ports().get(port.port).copied()
    }

    /// Whether a stream carries material or energy, if it exists.
    pub fn stream_medium(&self, id: StreamId) -> Option<PortMedium> {
        self.port_spec(self.streams.get(&id)?.from)
            .map(|p| p.medium)
    }

    /// Material streams in identifier order.
    pub fn material_streams(&self) -> impl Iterator<Item = &Stream> {
        self.streams()
            .filter(|s| self.stream_medium(s.id) == Some(PortMedium::Material))
    }

    /// Energy streams in identifier order.
    pub fn energy_streams(&self) -> impl Iterator<Item = &Stream> {
        self.streams()
            .filter(|s| self.stream_medium(s.id) == Some(PortMedium::Energy))
    }

    /// The stream attached to a port, if any.
    pub fn stream_at(&self, port: PortRef) -> Option<&Stream> {
        self.streams
            .values()
            .find(|s| s.from == port || s.to == port)
    }

    /// Whether both flowsheets define the same calculation: identical unit
    /// identifiers, kinds and specifications, and identical stream identifiers
    /// and connections. Names, the revision counter and tag counters do not
    /// affect a solve and are ignored, so a rename does not make results stale.
    pub fn same_calculation_inputs(&self, other: &Flowsheet) -> bool {
        self.units.len() == other.units.len()
            && self.streams.len() == other.streams.len()
            && self.units.values().zip(other.units.values()).all(|(a, b)| {
                a.id == b.id
                    && a.kind == b.kind
                    && a.spec == b.spec
                    && (a.spec.reaction_set().is_none()
                        || self.reactions.resolve(&a.spec) == other.reactions.resolve(&b.spec))
            })
            && self
                .streams
                .values()
                .zip(other.streams.values())
                .all(|(a, b)| a.id == b.id && a.from == b.from && a.to == b.to)
    }

    /// Adds a unit with a generated tag and default specification.
    ///
    /// Use [`Self::try_add_unit`] when editing a restored flowsheet that may
    /// already contain identifiers near the limit.
    ///
    /// # Panics
    /// Panics if the unit identifier counter has reached [`MAX_IDENTIFIER`].
    pub fn add_unit(&mut self, kind: UnitKind) -> UnitId {
        self.try_add_unit(kind)
            .expect("unit identifier limit reached")
    }

    /// Adds a unit, returning an error without editing the flowsheet if the
    /// unit identifier counter has reached [`MAX_IDENTIFIER`].
    pub fn try_add_unit(&mut self, kind: UnitKind) -> Result<UnitId, UnitIdsExhausted> {
        if self.next_unit == MAX_IDENTIFIER {
            return Err(UnitIdsExhausted);
        }
        self.next_unit += 1;
        let id = UnitId(self.next_unit);
        let counter = self.tag_counters.entry(kind.tag_series()).or_insert(0);
        // Restored tag numbers are bounded too; saturating only guards the
        // generated name, which need not be unique.
        *counter = counter.saturating_add(1);
        let name = kind.tag(*counter);
        self.insert_unit(Unit {
            id,
            kind,
            name,
            spec: kind.default_spec(),
            default_spec_fields: Vec::new(),
        });
        self.revision += 1;
        Ok(id)
    }

    fn insert_unit(&mut self, unit: Unit) {
        if matches!(
            unit.kind,
            UnitKind::Set | UnitKind::Adjust | UnitKind::Balance | UnitKind::UserUnit
        ) {
            self.link_unit_ids.insert(unit.id);
        }
        self.units.insert(unit.id, unit);
    }

    /// Removes a unit and every stream attached to it. Returns the removed unit.
    pub fn remove_unit(&mut self, id: UnitId) -> Option<Unit> {
        let unit = self.units.remove(&id)?;
        self.link_unit_ids.remove(&id);
        self.streams
            .retain(|_, s| s.from.unit != id && s.to.unit != id);
        self.revision += 1;
        Some(unit)
    }

    /// Renames a unit. Returns `false` if the unit does not exist.
    pub fn rename_unit(&mut self, id: UnitId, name: impl Into<String>) -> bool {
        let Some(unit) = self.units.get_mut(&id) else {
            return false;
        };
        unit.name = name.into();
        self.revision += 1;
        true
    }

    /// Replaces a unit's specification. Returns `false` if
    /// [`Self::try_set_spec`] rejects it.
    pub fn set_spec(&mut self, id: UnitId, spec: UnitSpec) -> bool {
        self.try_set_spec(id, spec).is_ok()
    }

    /// Replaces a unit's specification. The specification must belong to
    /// the unit's kind. If it changes the unit's variable ports (for example
    /// the number of column feeds), streams keep their port by identity
    /// ([`PortSpec::same_port`]) and are re-indexed; a specification that
    /// would remove a connected port is rejected.
    pub fn try_set_spec(&mut self, id: UnitId, spec: UnitSpec) -> Result<(), SpecChangeError> {
        let unit = self
            .units
            .get(&id)
            .ok_or(SpecChangeError::UnknownUnit(id))?;
        if !spec.fits(unit.kind) {
            return Err(SpecChangeError::WrongKind(id));
        }
        if unit.spec == spec {
            return Ok(());
        }
        let old = unit.ports();
        let new = ports_for(unit.kind, &spec);
        let mut moves = Vec::new();
        for s in self.streams.values() {
            for (end, port) in [(false, s.from), (true, s.to)] {
                if port.unit != id {
                    continue;
                }
                let index = old
                    .get(port.port)
                    .and_then(|p| new.iter().position(|q| q.same_port(p)))
                    .ok_or(SpecChangeError::ConnectedPortRemoved(port))?;
                if index != port.port {
                    moves.push((s.id, end, index));
                }
            }
        }
        for (sid, to_end, index) in moves {
            let s = self.streams.get_mut(&sid).expect("stream");
            if to_end {
                s.to.port = index;
            } else {
                s.from.port = index;
            }
        }
        self.reactions.reserve_references(&spec);
        let unit = self.units.get_mut(&id).expect("unit");
        unit.default_spec_fields.retain(|field| {
            field.applies_to(&spec) && field.value(&unit.spec) == field.value(&spec)
        });
        unit.spec = spec;
        self.revision += 1;
        Ok(())
    }

    /// Record the defaults initialized by placement in the inspector.
    pub fn record_seeded_spec_fields(&mut self, id: UnitId) {
        if let Some(unit) = self.unit(id) {
            let defaults = unit.kind.default_spec();
            let fields = DefaultSpecField::seeded_fields(&defaults)
                .filter(|field| {
                    field
                        .value(&unit.spec)
                        .is_some_and(|value| field.value(&defaults) == Some(value))
                })
                .collect::<Vec<_>>();
            self.set_default_spec_fields(id, &fields);
        }
    }

    /// Set display provenance. The calculation reads the specification itself.
    pub fn set_default_spec_fields(&mut self, id: UnitId, fields: &[DefaultSpecField]) {
        if let Some(unit) = self.units.get_mut(&id) {
            let mut fields = fields
                .iter()
                .copied()
                .filter(|field| field.applies_to(&unit.spec))
                .collect::<Vec<_>>();
            fields.sort_unstable();
            fields.dedup();
            if unit.default_spec_fields != fields {
                unit.default_spec_fields = fields;
                self.revision += 1;
            }
        }
    }

    /// Connects an outlet port to an inlet port with a new stream. Material
    /// streams are named `S<n>`, energy streams `Q<n>`.
    pub fn connect(&mut self, from: PortRef, to: PortRef) -> Result<StreamId, ConnectError> {
        let medium = self.connection_medium(from, to)?;
        let next = self.next_stream + 1;
        self.next_stream = next;
        let id = StreamId(next);
        let name = match medium {
            PortMedium::Material => id.to_string(),
            PortMedium::Energy => format!("Q{}", id.0),
        };
        self.streams.insert(
            id,
            Stream {
                id,
                name,
                from,
                to,
                utility: None,
            },
        );
        self.revision += 1;
        Ok(id)
    }

    /// Validates a proposed stream without changing the flowsheet.
    pub fn connection_medium(
        &self,
        from: PortRef,
        to: PortRef,
    ) -> Result<PortMedium, ConnectError> {
        let medium = self.check_connection(from, to, |port| self.stream_at(port).is_some())?;
        for port in [from, to] {
            if let Some(reason) = self
                .port_spec(port)
                .and_then(|spec| spec.unavailable_reason)
            {
                return Err(ConnectError::PortUnavailable(port, reason));
            }
        }
        if self.next_stream >= MAX_IDENTIFIER {
            return Err(ConnectError::StreamIdsExhausted);
        }
        Ok(medium)
    }

    /// Structural port checks shared by new connections and [`Self::restore`].
    /// Restored links to unavailable ports are diagnosed during preflight.
    fn check_connection(
        &self,
        from: PortRef,
        to: PortRef,
        occupied: impl Fn(PortRef) -> bool,
    ) -> Result<PortMedium, ConnectError> {
        let from_spec = self.checked_port(from)?;
        let to_spec = self.checked_port(to)?;
        if from_spec.direction != PortDirection::Outlet {
            return Err(ConnectError::SourceNotOutlet(from));
        }
        if to_spec.direction != PortDirection::Inlet {
            return Err(ConnectError::DestinationNotInlet(to));
        }
        if from_spec.medium != to_spec.medium {
            return Err(ConnectError::MediumMismatch(from, to));
        }
        if from.unit == to.unit {
            return Err(ConnectError::SelfConnection(from.unit));
        }
        for port in [from, to] {
            if occupied(port) {
                return Err(ConnectError::PortOccupied(port));
            }
        }
        Ok(from_spec.medium)
    }

    /// Removes a stream. Returns the removed stream.
    pub fn disconnect(&mut self, id: StreamId) -> Option<Stream> {
        let stream = self.streams.remove(&id)?;
        self.revision += 1;
        Some(stream)
    }

    /// Sets the intended utility on an energy stream. Returns false for an
    /// unknown stream or a material stream.
    pub fn set_stream_utility(&mut self, id: StreamId, utility: Option<UtilityService>) -> bool {
        if self.stream_medium(id) != Some(PortMedium::Energy) {
            return false;
        }
        let stream = self.streams.get_mut(&id).expect("energy stream exists");
        if stream.utility != utility {
            stream.utility = utility;
            self.revision += 1;
        }
        true
    }

    /// Renames a stream. Returns `false` if the stream does not exist.
    pub fn rename_stream(&mut self, id: StreamId, name: impl Into<String>) -> bool {
        let Some(stream) = self.streams.get_mut(&id) else {
            return false;
        };
        stream.name = name.into();
        self.revision += 1;
        true
    }

    /// Rebuilds a flowsheet from stored units and streams, for example from a
    /// project file. Every unit keeps its identifier, tag and specification;
    /// every stream is reconnected through the same checks as [`Self::connect`].
    ///
    /// Identifiers must lie in `1..=`[`MAX_IDENTIFIER`]. Identifier counters
    /// continue after the largest stored identifier, including dangling references in Set,
    /// Balance, Spreadsheet and Calculator specs. Tag counters continue after
    /// the largest stored tag number of each series (numbers above
    /// [`MAX_IDENTIFIER`] count as user-chosen names), so new units never
    /// reuse a stored identifier or generated tag. The restored flowsheet
    /// starts at revision 0. Ports are indexed, so restoring takes
    /// O((U + S) log(U + S)) time.
    pub fn restore(
        units: impl IntoIterator<Item = Unit>,
        streams: impl IntoIterator<Item = Stream>,
    ) -> Result<Self, RestoreError> {
        let mut fs = Flowsheet::new();
        let mut series_sizes: BTreeMap<&'static str, u64> = BTreeMap::new();
        for unit in units {
            if !(1..=MAX_IDENTIFIER).contains(&unit.id.0) {
                return Err(RestoreError::InvalidUnitId(unit.id));
            }
            if fs.units.contains_key(&unit.id) {
                return Err(RestoreError::DuplicateUnit(unit.id));
            }
            if !unit.spec.fits(unit.kind) {
                return Err(RestoreError::SpecKindMismatch(unit.id));
            }
            fs.next_unit = fs.next_unit.max(unit.id.0);
            fs.reactions.reserve_references(&unit.spec);
            // A deleted stream must stay unresolved after saving and
            // reopening the project, even if new streams are connected.
            if let Some(spec) = SpreadsheetSpec::for_report(&unit.spec) {
                for cell in spec.cells.values() {
                    if let Some(id) = cell.stream().filter(|id| id.0 <= MAX_IDENTIFIER) {
                        fs.next_stream = fs.next_stream.max(id.0);
                    }
                    if let SpreadsheetCell::Specification(Some(input)) = cell
                        && input.unit.0 <= MAX_IDENTIFIER
                    {
                        fs.next_unit = fs.next_unit.max(input.unit.0);
                    }
                }
            }
            let series = unit.kind.tag_series();
            let in_series = series_sizes.entry(series).or_insert(0);
            *in_series += 1;
            let tag_number = unit
                .kind
                .tag_number(&unit.name)
                .filter(|&n| n <= MAX_IDENTIFIER)
                .unwrap_or(0);
            let counter = fs.tag_counters.entry(series).or_insert(0);
            *counter = (*counter).max(*in_series).max(tag_number);
            fs.insert_unit(unit);
        }
        let mut occupied: HashSet<PortRef> = HashSet::new();
        for stream in streams {
            let id = stream.id;
            if !(1..=MAX_IDENTIFIER).contains(&id.0) {
                return Err(RestoreError::InvalidStreamId(id));
            }
            if fs.streams.contains_key(&id) {
                return Err(RestoreError::DuplicateStream(id));
            }
            let medium = fs
                .check_connection(stream.from, stream.to, |port| occupied.contains(&port))
                .map_err(|e| RestoreError::Connection(id, e))?;
            if stream.utility.is_some() && medium != PortMedium::Energy {
                return Err(RestoreError::UtilityOnMaterialStream(id));
            }
            occupied.insert(stream.from);
            occupied.insert(stream.to);
            fs.next_stream = fs.next_stream.max(id.0);
            fs.streams.insert(id, stream);
        }
        for unit in fs.units.values() {
            if matches!(unit.kind, UnitKind::Set | UnitKind::Adjust) {
                let source = SetSpec::of(&unit.spec)
                    .and_then(|s| s.source)
                    .or_else(|| AdjustSpec::of(&unit.spec).and_then(|s| s.measurement));
                match source {
                    Some(SetSource::MaterialStream { stream, .. })
                        if stream.0 <= MAX_IDENTIFIER =>
                    {
                        fs.next_stream = fs.next_stream.max(stream.0);
                    }
                    Some(SetSource::UnitDuty(id)) if id.0 <= MAX_IDENTIFIER => {
                        fs.next_unit = fs.next_unit.max(id.0);
                    }
                    Some(SetSource::SpreadsheetCell { sheet, .. }) if sheet.0 <= MAX_IDENTIFIER => {
                        fs.next_unit = fs.next_unit.max(sheet.0);
                    }
                    _ => {}
                }
            }
            for (_, target) in SetSpec::writes(unit) {
                if target.unit.0 <= MAX_IDENTIFIER {
                    fs.next_unit = fs.next_unit.max(target.unit.0);
                }
            }
            if let Some(balance) = BalanceSpec::of(&unit.spec) {
                for reference in balance.references() {
                    match reference.source {
                        AuditSource::Material(id) | AuditSource::Energy(id)
                            if (1..=MAX_IDENTIFIER).contains(&id.0) =>
                        {
                            fs.next_stream = fs.next_stream.max(id.0);
                        }
                        AuditSource::UnitTerms(id) if (1..=MAX_IDENTIFIER).contains(&id.0) => {
                            fs.next_unit = fs.next_unit.max(id.0);
                        }
                        _ => {}
                    }
                }
            }
        }
        fs.revision = 0;
        Ok(fs)
    }

    /// Pre-calculation status of a unit, or `None` if it does not exist.
    pub fn unit_status(&self, id: UnitId) -> Option<UnitStatus> {
        let unit = self.units.get(&id)?;
        Some(self.unit_status_with(unit, &self.link_plan(), |port| {
            self.stream_at(port).is_some()
        }))
    }

    /// Readiness of all units in identifier order, using one link plan and port index.
    pub fn unit_statuses(&self) -> impl Iterator<Item = (&Unit, UnitStatus)> {
        let plan = self.link_plan();
        let connected: HashSet<_> = self.streams().flat_map(|s| [s.from, s.to]).collect();
        self.units().map(move |unit| {
            (
                unit,
                self.unit_status_with(unit, &plan, |port| connected.contains(&port)),
            )
        })
    }

    fn unit_status_with(
        &self,
        unit: &Unit,
        plan: &LinkPlan,
        connected: impl Fn(PortRef) -> bool,
    ) -> UnitStatus {
        let invalid_port = unit.ports().iter().enumerate().any(|(i, p)| {
            let connected = connected(PortRef::new(unit.id, i));
            (unit.spec.requires_connection(p) && !connected)
                || (p.unavailable_reason.is_some() && connected)
        });
        let invalid_spec = self
            .spec_issues(unit)
            .iter()
            .any(|issue| !plan.supplies(unit.id, issue));
        let invalid_link = plan.invalid_units.contains(&unit.id);
        let invalid_audit = BalanceSpec::of(&unit.spec)
            .and_then(|s| s.reference_error(self))
            .is_some();
        if invalid_port || invalid_spec || invalid_link || invalid_audit {
            UnitStatus::Underspecified
        } else {
            UnitStatus::Ready
        }
    }

    fn checked_port(&self, port: PortRef) -> Result<PortSpec, ConnectError> {
        let unit = self
            .units
            .get(&port.unit)
            .ok_or(ConnectError::UnknownUnit(port.unit))?;
        unit.ports()
            .get(port.port)
            .copied()
            .ok_or(ConnectError::UnknownPort(port))
    }

    /// Energy-stream consistency (#171): each energy stream must be
    /// determined by exactly one end, and a unit that takes its duty from an
    /// energy stream must have one connected.
    fn energy_diagnostics(&self, out: &mut Vec<Diagnostic>) {
        let name = |id: UnitId| self.units.get(&id).map_or("?", |u| u.name.as_str());
        let role = |port: PortRef| {
            let unit = self.units.get(&port.unit)?;
            let spec = unit.ports().get(port.port).copied()?;
            Some(unit.spec.energy_role(&spec))
        };
        for s in self.energy_streams() {
            if let Some((port, spec, reason)) = [s.from, s.to].into_iter().find_map(|port| {
                let spec = self.port_spec(port)?;
                Some((port, spec, spec.unavailable_reason?))
            }) {
                out.push(Diagnostic {
                    kind: DiagnosticKind::InvalidSpecification(
                        port.unit,
                        SpecIssue {
                            field: spec.name,
                            problem: SpecProblem::NotAvailableForKind,
                        },
                    ),
                    message: format!(
                        "{}: {reason}. Disconnect energy stream {} from the {spec} port before solving.",
                        name(port.unit),
                        s.name,
                    ),
                });
                continue;
            }
            let (Some(from), Some(to)) = (role(s.from), role(s.to)) else {
                continue;
            };
            let source_is_boundary =
                self.units.get(&s.from.unit).map(|u| u.kind) == Some(UnitKind::EnergySource);
            let (kind, message) = match (from, to) {
                (EnergyRole::Determines, EnergyRole::Consumes) => continue,
                (EnergyRole::Consumes, EnergyRole::Determines) if source_is_boundary => continue,
                (EnergyRole::Determines, EnergyRole::Determines) => (
                    DiagnosticKind::EnergyOverspecified(s.id),
                    format!(
                        "Energy stream {}: both {} and {} determine its duty; let one of them take the duty from the stream.",
                        s.name,
                        name(s.from.unit),
                        name(s.to.unit)
                    ),
                ),
                (EnergyRole::Consumes, EnergyRole::Consumes) => (
                    DiagnosticKind::EnergyUnderspecified(s.id),
                    format!(
                        "Energy stream {}: neither {} nor {} determines its duty; specify it at one end.",
                        s.name,
                        name(s.from.unit),
                        name(s.to.unit)
                    ),
                ),
                (EnergyRole::Consumes, EnergyRole::Determines) => (
                    DiagnosticKind::EnergyAgainstFlow(s.id),
                    format!(
                        "Energy stream {}: {} would take its duty from {}, against the calculation order; only an energy source can do that.",
                        s.name,
                        name(s.from.unit),
                        name(s.to.unit)
                    ),
                ),
            };
            out.push(Diagnostic { kind, message });
        }
        for unit in self.units.values() {
            if let Some(message) =
                BalanceSpec::of(&unit.spec).and_then(|spec| spec.reference_error(self))
            {
                out.push(Diagnostic {
                    kind: DiagnosticKind::InvalidBalanceReference(unit.id),
                    message: format!("{}: {message}.", unit.name),
                });
            }
            for (index, spec) in unit.ports().iter().enumerate() {
                let port = PortRef::new(unit.id, index);
                if spec.optional
                    && unit.spec.requires_connection(spec)
                    && self.stream_at(port).is_none()
                {
                    out.push(Diagnostic {
                        kind: DiagnosticKind::EnergyStreamMissing(port),
                        message: format!(
                            "{}: takes its duty from an energy stream, but port '{spec}' is not connected.",
                            unit.name
                        ),
                    });
                }
            }
        }
    }

    /// Structural problems that must be resolved before calculation.
    ///
    /// An empty result means the topology and specifications are complete;
    /// it says nothing about whether a calculation would converge.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let plan = self.link_plan();
        let has_feed = self.units.values().any(|u| u.kind == UnitKind::Feed);
        let spreadsheets_only =
            !self.units.is_empty() && self.units.values().all(|u| u.kind == UnitKind::Spreadsheet);
        if !has_feed && !spreadsheets_only {
            out.push(Diagnostic {
                kind: DiagnosticKind::NoFeed,
                message: "The flowsheet has no feed.".into(),
            });
        }
        for unit in self.units.values() {
            for (index, spec) in unit.ports().iter().enumerate() {
                let port = PortRef::new(unit.id, index);
                if !spec.optional && self.stream_at(port).is_none() {
                    out.push(Diagnostic {
                        kind: DiagnosticKind::UnconnectedPort(port),
                        message: format!("{}: port '{spec}' is not connected.", unit.name),
                    });
                }
            }
            let (missing, invalid): (Vec<SpecIssue>, Vec<SpecIssue>) = self
                .spec_issues(unit)
                .into_iter()
                .filter(|issue| !plan.supplies(unit.id, issue))
                .partition(|i| i.problem == SpecProblem::Missing);
            if !missing.is_empty() {
                let fields: Vec<&'static str> = missing.iter().map(|i| i.field).collect();
                out.push(Diagnostic {
                    message: format!("{}: missing {}.", unit.name, fields.join(", ")),
                    kind: DiagnosticKind::MissingSpecification(unit.id, fields),
                });
            }
            for issue in invalid {
                let message = if let SpecProblem::ParticlePopulation(issue) = issue.problem
                    && let UnitSpec::ParticleFeed(feed) = &unit.spec
                {
                    format!("{} · {}", unit.name, issue.message(feed))
                } else if issue.problem == SpecProblem::IncompleteModuleAssembly
                    && let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(
                        UserUnitSpec::ModuleAssembly(assembly),
                    )) = &unit.spec
                    && let Some(diagnostic) = assembly.diagnostic()
                {
                    format!("{} · Module assembly: {diagnostic}.", unit.name)
                } else {
                    format!("{}: {} {}.", unit.name, issue.field, issue.problem)
                };
                out.push(Diagnostic {
                    message,
                    kind: DiagnosticKind::InvalidSpecification(unit.id, issue),
                });
            }
        }
        self.energy_diagnostics(&mut out);
        if let Some(mut cycle) = self.set_cycle(&plan) {
            cycle.sort_by_key(|&id| (SetSpec::writes(&self.units[&id]).next().is_none(), id));
            let names: Vec<_> = cycle
                .iter()
                .map(|id| self.units[id].name.as_str())
                .collect();
            let label = if cycle
                .iter()
                .any(|id| CalculatorSpec::of(&self.units[id].spec).is_some())
            {
                "Calculator/Set"
            } else {
                "Set"
            };
            out.push(Diagnostic {
                message: format!("{label} dependency cycle involving {}.", names.join(", ")),
                kind: DiagnosticKind::SetCycle(cycle),
            });
        }
        out.extend(plan.diagnostics);
        if let Some(cycle) = self.find_cycle() {
            let names: Vec<&str> = cycle
                .iter()
                .filter_map(|id| self.units.get(id).map(|u| u.name.as_str()))
                .collect();
            out.push(Diagnostic {
                message: format!(
                    "Recycle loop through {} — use solve_network or explicit tear streams with solve_recycles.",
                    names.join(" → ")
                ),
                kind: DiagnosticKind::RecycleUnsupported(cycle),
            });
        }
        out
    }

    /// Returns the units of one directed cycle, if any exists.
    pub(crate) fn find_cycle(&self) -> Option<Vec<UnitId>> {
        let mut successors: BTreeMap<UnitId, BTreeSet<UnitId>> = BTreeMap::new();
        for s in self.streams.values() {
            successors.entry(s.from.unit).or_default().insert(s.to.unit);
        }
        Self::cycle_in(self.units.keys().copied(), &successors)
    }

    pub(crate) fn cycle_in(
        nodes: impl IntoIterator<Item = UnitId>,
        successors: &BTreeMap<UnitId, BTreeSet<UnitId>>,
    ) -> Option<Vec<UnitId>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Active,
            Done,
        }
        let mut marks: BTreeMap<UnitId, Mark> = BTreeMap::new();
        for start in nodes {
            if marks.contains_key(&start) {
                continue;
            }
            // Iterative depth-first search; `path` holds the active chain.
            let mut path: Vec<UnitId> = vec![start];
            let mut stack: Vec<Vec<UnitId>> = vec![Self::next_of(successors, start)];
            marks.insert(start, Mark::Active);
            while let Some(pending) = stack.last_mut() {
                match pending.pop() {
                    Some(next) => match marks.get(&next) {
                        Some(Mark::Active) => {
                            let begin = path.iter().position(|&u| u == next).unwrap_or(0);
                            return Some(path[begin..].to_vec());
                        }
                        Some(Mark::Done) => {}
                        None => {
                            marks.insert(next, Mark::Active);
                            path.push(next);
                            stack.push(Self::next_of(successors, next));
                        }
                    },
                    None => {
                        stack.pop();
                        if let Some(done) = path.pop() {
                            marks.insert(done, Mark::Done);
                        }
                    }
                }
            }
        }
        None
    }

    fn next_of(successors: &BTreeMap<UnitId, BTreeSet<UnitId>>, id: UnitId) -> Vec<UnitId> {
        successors
            .get(&id)
            .map(|s| s.iter().rev().copied().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::{PressureSpec, ThermalSpec};

    fn out(unit: UnitId) -> PortRef {
        PortRef::new(unit, 0)
    }

    #[test]
    fn generated_tags_count_per_kind() {
        let mut fs = Flowsheet::new();
        let a = fs.add_unit(UnitKind::Feed);
        let b = fs.add_unit(UnitKind::Mixer);
        let c = fs.add_unit(UnitKind::Feed);
        let d = fs.add_unit(UnitKind::Heater);
        let e = fs.add_unit(UnitKind::Cooler);
        assert_eq!(fs.unit(a).unwrap().name, "Feed 1");
        assert_eq!(fs.unit(b).unwrap().name, "M-100");
        assert_eq!(fs.unit(c).unwrap().name, "Feed 2");
        // Heaters and coolers share the heat-exchanger series.
        assert_eq!(fs.unit(d).unwrap().name, "E-100");
        assert_eq!(fs.unit(e).unwrap().name, "E-101");
    }

    #[test]
    fn indexed_defaults_follow_only_their_unchanged_passes() {
        use crate::units::HeatTransportSpec;
        use DefaultSpecField::PassPressureDrop;

        let mut fs = Flowsheet::new();
        let exchanger = fs.add_unit(UnitKind::MultiStreamExchanger);
        fs.record_seeded_spec_fields(exchanger);
        assert!(
            fs.unit(exchanger)
                .unwrap()
                .default_spec_fields
                .contains(&PassPressureDrop(0))
        );
        let UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(mut spec)) =
            fs.unit(exchanger).unwrap().spec.clone()
        else {
            panic!("expected exchanger specification");
        };
        spec.passes[0].pressure_drop_pa = 1_000.0;
        spec.passes.truncate(2);
        fs.try_set_spec(
            exchanger,
            UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)),
        )
        .unwrap();

        let defaults = &fs.unit(exchanger).unwrap().default_spec_fields;
        assert!(!defaults.contains(&PassPressureDrop(0)));
        assert!(defaults.contains(&PassPressureDrop(1)));
        assert!(!defaults.contains(&PassPressureDrop(2)));
    }

    #[test]
    fn unit_status_requires_connections_and_valid_specs() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        assert_eq!(fs.unit_status(product), Some(UnitStatus::Underspecified));
        fs.connect(out(feed), PortRef::new(product, 0)).unwrap();
        assert_eq!(fs.unit_status(product), Some(UnitStatus::Ready));
        assert_eq!(fs.unit_status(feed), Some(UnitStatus::Underspecified));
        let valid = UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(5.0e6),
            molar_flow_mol_s: Some(1.0),
        };
        fs.set_spec(feed, valid);
        assert_eq!(fs.unit_status(feed), Some(UnitStatus::Ready));
        fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(300.0),
                pressure_pa: Some(-1.0),
                molar_flow_mol_s: Some(1.0),
            },
        );
        assert_eq!(fs.unit_status(feed), Some(UnitStatus::Underspecified));
        assert!(fs.diagnostics().iter().any(|d| d.kind
            == DiagnosticKind::InvalidSpecification(
                feed,
                SpecIssue {
                    field: "pressure",
                    problem: SpecProblem::NotPositive
                }
            )));
        assert_eq!(fs.unit_status(UnitId(999)), None);
    }

    #[test]
    fn connect_enforces_direction_occupancy_and_self_loops() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let heater = fs.add_unit(UnitKind::Heater);
        let heater_in = PortRef::new(heater, 0);
        let heater_out = PortRef::new(heater, 1);

        assert_eq!(
            fs.connect(heater_in, out(feed)),
            Err(ConnectError::SourceNotOutlet(heater_in))
        );
        assert_eq!(
            fs.connect(out(feed), heater_out),
            Err(ConnectError::DestinationNotInlet(heater_out))
        );
        assert_eq!(
            fs.connect(heater_out, heater_in),
            Err(ConnectError::SelfConnection(heater))
        );
        let bad = PortRef::new(feed, 7);
        assert_eq!(
            fs.connect(bad, heater_in),
            Err(ConnectError::UnknownPort(bad))
        );

        fs.connect(out(feed), heater_in).unwrap();
        let feed2 = fs.add_unit(UnitKind::Feed);
        assert_eq!(
            fs.connect(out(feed2), heater_in),
            Err(ConnectError::PortOccupied(heater_in))
        );
    }

    #[test]
    fn removing_a_unit_removes_attached_streams() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let valve = fs.add_unit(UnitKind::Valve);
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(out(feed), PortRef::new(valve, 0)).unwrap();
        fs.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
            .unwrap();
        assert_eq!(fs.streams().count(), 2);
        fs.remove_unit(valve).unwrap();
        assert_eq!(fs.streams().count(), 0);
        assert_eq!(fs.units().count(), 2);
    }

    #[test]
    fn every_mutation_advances_the_revision() {
        let mut fs = Flowsheet::new();
        let r0 = fs.revision();
        let feed = fs.add_unit(UnitKind::Feed);
        let r1 = fs.revision();
        assert!(r1 > r0);
        let spec = UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(5.0e6),
            molar_flow_mol_s: Some(1.0),
        };
        assert!(fs.set_spec(feed, spec.clone()));
        let r2 = fs.revision();
        assert!(r2 > r1);
        // Setting an identical spec is not a change.
        assert!(fs.set_spec(feed, spec));
        assert_eq!(fs.revision(), r2);
        assert!(fs.rename_unit(feed, "Natural gas"));
        assert!(fs.revision() > r2);
    }

    #[test]
    fn calculation_inputs_ignore_names_and_revision() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        let s = fs.connect(out(feed), PortRef::new(product, 0)).unwrap();
        let before = fs.clone();
        assert!(fs.rename_unit(feed, "Natural gas"));
        assert!(fs.rename_stream(s, "gas"));
        assert_ne!(fs.revision(), before.revision());
        assert!(fs.same_calculation_inputs(&before));
        fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(300.0),
                pressure_pa: None,
                molar_flow_mol_s: None,
            },
        );
        assert!(!fs.same_calculation_inputs(&before));
        let mut rewired = before.clone();
        rewired.disconnect(s);
        assert!(!rewired.same_calculation_inputs(&before));
        rewired
            .connect(out(feed), PortRef::new(product, 0))
            .unwrap();
        // A new stream identifier keys different results.
        assert!(!rewired.same_calculation_inputs(&before));
    }

    #[test]
    fn set_spec_rejects_variant_of_another_kind() {
        let mut fs = Flowsheet::new();
        let valve = fs.add_unit(UnitKind::Valve);
        let r = fs.revision();
        assert!(!fs.set_spec(
            valve,
            UnitSpec::HeatExchange {
                thermal: ThermalSpec::OutletTemperature(Some(280.0)),
                pressure_drop_pa: 0.0,
            }
        ));
        assert_eq!(fs.revision(), r);
    }

    #[test]
    fn complete_demonstration_topology_has_no_diagnostics() {
        // Mix two gas streams, cool, expand, separate (development plan §3).
        let mut fs = Flowsheet::new();
        let f1 = fs.add_unit(UnitKind::Feed);
        let f2 = fs.add_unit(UnitKind::Feed);
        let mix = fs.add_unit(UnitKind::Mixer);
        let cool = fs.add_unit(UnitKind::Cooler);
        let valve = fs.add_unit(UnitKind::Valve);
        let sep = fs.add_unit(UnitKind::Separator);
        let vap = fs.add_unit(UnitKind::Product);
        let liq = fs.add_unit(UnitKind::Product);
        for f in [f1, f2] {
            fs.set_spec(
                f,
                UnitSpec::Feed {
                    temperature_k: Some(300.0),
                    pressure_pa: Some(6.0e6),
                    molar_flow_mol_s: Some(1.0),
                },
            );
        }
        assert!(fs.set_spec(
            cool,
            UnitSpec::HeatExchange {
                thermal: ThermalSpec::OutletTemperature(Some(250.0)),
                pressure_drop_pa: 0.5e5,
            },
        ));
        assert!(fs.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(2.0e6)),
            },
        ));
        fs.connect(out(f1), PortRef::new(mix, 0)).unwrap();
        fs.connect(out(f2), PortRef::new(mix, 1)).unwrap();
        fs.connect(PortRef::new(mix, 2), PortRef::new(cool, 0))
            .unwrap();
        fs.connect(PortRef::new(cool, 1), PortRef::new(valve, 0))
            .unwrap();
        fs.connect(PortRef::new(valve, 1), PortRef::new(sep, 0))
            .unwrap();
        fs.connect(PortRef::new(sep, 1), PortRef::new(vap, 0))
            .unwrap();
        fs.connect(PortRef::new(sep, 2), PortRef::new(liq, 0))
            .unwrap();

        assert_eq!(fs.diagnostics(), Vec::new());
    }

    #[test]
    fn diagnostics_report_open_ports_missing_specs_and_no_feed() {
        let mut fs = Flowsheet::new();
        let valve = fs.add_unit(UnitKind::Valve);
        let kinds: Vec<_> = fs.diagnostics().into_iter().map(|d| d.kind).collect();
        assert!(kinds.contains(&DiagnosticKind::NoFeed));
        assert!(kinds.contains(&DiagnosticKind::UnconnectedPort(PortRef::new(valve, 0))));
        assert!(kinds.contains(&DiagnosticKind::UnconnectedPort(PortRef::new(valve, 1))));
        assert!(kinds.contains(&DiagnosticKind::MissingSpecification(
            valve,
            vec!["outlet pressure"]
        )));
    }

    #[test]
    fn recycle_loops_are_reported() {
        let mut fs = Flowsheet::new();
        let mix = fs.add_unit(UnitKind::Mixer);
        let heater = fs.add_unit(UnitKind::Heater);
        let sep = fs.add_unit(UnitKind::Separator);
        fs.connect(PortRef::new(mix, 2), PortRef::new(heater, 0))
            .unwrap();
        fs.connect(PortRef::new(heater, 1), PortRef::new(sep, 0))
            .unwrap();
        fs.connect(PortRef::new(sep, 2), PortRef::new(mix, 1))
            .unwrap();

        let cycle = fs
            .diagnostics()
            .into_iter()
            .find_map(|d| match d.kind {
                DiagnosticKind::RecycleUnsupported(c) => Some(c),
                _ => None,
            })
            .expect("recycle diagnostic");
        let mut sorted = cycle.clone();
        sorted.sort();
        assert_eq!(sorted, vec![mix, heater, sep]);
        assert_eq!(fs.flow_order(), vec![mix, heater, sep]);
    }

    #[test]
    fn restore_rebuilds_topology_and_continues_counters() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let gone = fs.add_unit(UnitKind::Valve);
        let valve = fs.add_unit(UnitKind::Valve);
        let product = fs.add_unit(UnitKind::Product);
        fs.remove_unit(gone);
        let s1 = fs.connect(out(feed), PortRef::new(valve, 0)).unwrap();
        let s2 = fs
            .connect(PortRef::new(valve, 1), PortRef::new(product, 0))
            .unwrap();
        fs.rename_stream(s2, "product");
        fs.disconnect(s1);
        let s3 = fs.connect(out(feed), PortRef::new(valve, 0)).unwrap();

        let restored =
            Flowsheet::restore(fs.units().cloned(), fs.streams().cloned()).expect("restored");
        assert_eq!(restored.revision(), 0);
        assert_eq!(
            restored.units().collect::<Vec<_>>(),
            fs.units().collect::<Vec<_>>()
        );
        assert_eq!(
            restored.streams().collect::<Vec<_>>(),
            fs.streams().collect::<Vec<_>>()
        );
        assert_eq!(restored.diagnostics(), fs.diagnostics());

        let mut next = restored.clone();
        let v = next.add_unit(UnitKind::Valve);
        assert!(v > product);
        // V-100 was deleted and V-101 kept; the series continues after V-101.
        assert_eq!(next.unit(v).unwrap().name, "V-102");
        let f = next.add_unit(UnitKind::Product);
        let s = next
            .connect(PortRef::new(v, 1), PortRef::new(f, 0))
            .unwrap();
        assert!(s > s3);
    }

    #[test]
    fn restore_rejects_inconsistent_input() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        let s = fs.connect(out(feed), PortRef::new(product, 0)).unwrap();
        let units: Vec<Unit> = fs.units().cloned().collect();
        let streams: Vec<Stream> = fs.streams().cloned().collect();

        let mut twice = units.clone();
        twice.push(units[0].clone());
        assert_eq!(
            Flowsheet::restore(twice, streams.clone()),
            Err(RestoreError::DuplicateUnit(feed))
        );
        let mut wrong = units.clone();
        wrong[1].spec = UnitSpec::Splitter {
            fraction_to_first: None,
        };
        assert_eq!(
            Flowsheet::restore(wrong, streams.clone()),
            Err(RestoreError::SpecKindMismatch(product))
        );
        let mut doubled = streams.clone();
        doubled.push(streams[0].clone());
        assert_eq!(
            Flowsheet::restore(units.clone(), doubled),
            Err(RestoreError::DuplicateStream(s))
        );
        let mut reversed = streams.clone();
        let r = &mut reversed[0];
        std::mem::swap(&mut r.from, &mut r.to);
        assert!(matches!(
            Flowsheet::restore(units.clone(), reversed),
            Err(RestoreError::Connection(
                _,
                ConnectError::SourceNotOutlet(_)
            ))
        ));
        let mut zero = streams;
        zero[0].id = StreamId(0);
        assert_eq!(
            Flowsheet::restore(units, zero),
            Err(RestoreError::InvalidStreamId(StreamId(0)))
        );
    }

    #[test]
    fn restored_identifiers_respect_the_persisted_range() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(out(feed), PortRef::new(product, 0)).unwrap();
        let units: Vec<Unit> = fs.units().cloned().collect();
        let streams: Vec<Stream> = fs.streams().cloned().collect();

        for bad in [0, MAX_IDENTIFIER + 1, u64::MAX] {
            let mut u = units.clone();
            u[1].id = UnitId(bad);
            assert_eq!(
                Flowsheet::restore(u, Vec::new()),
                Err(RestoreError::InvalidUnitId(UnitId(bad)))
            );
            let mut s = streams.clone();
            s[0].id = StreamId(bad);
            assert_eq!(
                Flowsheet::restore(units.clone(), s),
                Err(RestoreError::InvalidStreamId(StreamId(bad)))
            );
        }

        // The final identifier is usable. Exhaustion leaves the graph intact.
        let mut u = units.clone();
        u[1].id = UnitId(MAX_IDENTIFIER - 1);
        u[1].name = format!("Product {}", u64::MAX);
        let mut restored = Flowsheet::restore(u, Vec::new()).unwrap();
        let next = restored.add_unit(UnitKind::Product);
        assert_eq!(next, UnitId(MAX_IDENTIFIER));
        // An out-of-range tag number counts as a user-chosen name.
        assert_eq!(restored.unit(next).unwrap().name, "Product 2");
        let before = restored.clone();
        assert_eq!(
            restored.try_add_unit(UnitKind::Product),
            Err(UnitIdsExhausted)
        );
        assert_eq!(restored, before);

        let mut s = streams;
        s[0].id = StreamId(MAX_IDENTIFIER - 1);
        let mut restored = Flowsheet::restore(units, s).unwrap();
        let p2 = restored.add_unit(UnitKind::Product);
        let f2 = restored.add_unit(UnitKind::Feed);
        assert_eq!(
            restored.connection_medium(out(f2), PortRef::new(p2, 0)),
            Ok(PortMedium::Material)
        );
        assert_eq!(
            restored.connect(out(f2), PortRef::new(p2, 0)),
            Ok(StreamId(MAX_IDENTIFIER))
        );
        restored.disconnect(StreamId(MAX_IDENTIFIER)).unwrap();
        let before = restored.clone();
        assert_eq!(
            restored.connection_medium(out(f2), PortRef::new(p2, 0)),
            Err(ConnectError::StreamIdsExhausted)
        );
        assert_eq!(
            restored.connect(out(f2), PortRef::new(p2, 0)),
            Err(ConnectError::StreamIdsExhausted)
        );
        assert_eq!(restored, before);
    }

    #[test]
    fn restore_keeps_stream_names_and_rejects_shared_ports() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let split = fs.add_unit(UnitKind::Splitter);
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(out(feed), PortRef::new(split, 0)).unwrap();
        let s = fs
            .connect(PortRef::new(split, 1), PortRef::new(product, 0))
            .unwrap();
        fs.rename_stream(s, "liquid");
        let units: Vec<Unit> = fs.units().cloned().collect();
        let mut streams: Vec<Stream> = fs.streams().cloned().collect();
        let restored = Flowsheet::restore(units.clone(), streams.clone()).unwrap();
        assert_eq!(restored.stream(s).unwrap().name, "liquid");

        // A second stream into the occupied product inlet.
        streams.push(Stream {
            id: StreamId(9),
            name: "S9".into(),
            from: PortRef::new(split, 2),
            to: PortRef::new(product, 0),
            utility: None,
        });
        assert_eq!(
            Flowsheet::restore(units, streams),
            Err(RestoreError::Connection(
                StreamId(9),
                ConnectError::PortOccupied(PortRef::new(product, 0))
            ))
        );
    }

    #[test]
    fn generated_tags_are_recognised() {
        assert_eq!(UnitKind::Mixer.tag_number("M-100"), Some(1));
        assert_eq!(UnitKind::Cooler.tag_number("E-104"), Some(5));
        assert_eq!(UnitKind::Feed.tag_number("Feed 3"), Some(3));
        assert_eq!(UnitKind::Feed.tag_number("Natural gas"), None);
        assert_eq!(UnitKind::Valve.tag_number("V-099"), None);
        assert_eq!(UnitKind::Valve.tag_number("V-0100"), None);
    }

    #[test]
    fn acyclic_branches_are_not_reported_as_recycles() {
        // Diamond: feed → separator → (vapor, liquid) → mixer.
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let sep = fs.add_unit(UnitKind::Separator);
        let mix = fs.add_unit(UnitKind::Mixer);
        fs.connect(out(feed), PortRef::new(sep, 0)).unwrap();
        fs.connect(PortRef::new(sep, 1), PortRef::new(mix, 0))
            .unwrap();
        fs.connect(PortRef::new(sep, 2), PortRef::new(mix, 1))
            .unwrap();
        assert!(
            !fs.diagnostics()
                .iter()
                .any(|d| matches!(d.kind, DiagnosticKind::RecycleUnsupported(_)))
        );
    }
}
