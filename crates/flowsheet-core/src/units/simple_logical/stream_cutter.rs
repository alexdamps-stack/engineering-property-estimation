//! Adiabatic, isobaric boundaries between qualified property package regions.

use std::collections::{BTreeMap, VecDeque};

use property_packages::FlowsheetPackage;

use super::{CalcContext, SimpleLogicalSpec};
use crate::{Flowsheet, MaterialStream, SolveError, StreamId, UnitId, UnitSpec, engine::Balance};

mod contract;
use contract::CutterContract;

/// Stable identifier within a flowsheet's package library.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct PackageId(pub u64);

impl PackageId {
    pub const DEFAULT: Self = Self(0);
    /// Reserved for the implicit matching PR variant in older projects.
    pub const LEGACY_ALTERNATE: Self = Self(1);
}

/// The package applied at the outlet and inherited by downstream units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutterDestination {
    Project,
    Alternate,
    Package(PackageId),
}

impl CutterDestination {
    pub fn package_id(self) -> PackageId {
        match self {
            Self::Project => PackageId::DEFAULT,
            Self::Alternate => PackageId::LEGACY_ALTERNATE,
            Self::Package(id) => id,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamCutterSpec {
    pub destination: Option<CutterDestination>,
}

/// Units in an inheriting window share their nearest configured ancestor's region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageScope {
    pub tag: u64,
    pub name: String,
    pub package: PackageId,
}

#[derive(Debug, Clone, Default)]
pub struct PackageAssignments {
    pub scopes: BTreeMap<UnitId, PackageScope>,
    pub names: BTreeMap<PackageId, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackageTransition {
    pub source: PackageId,
    pub destination: PackageId,
}

pub type PackageLibrary<'a> = BTreeMap<PackageId, &'a dyn FlowsheetPackage>;

/// Compatibility of two prepared packages before any stream state is known.
pub fn check_contract(
    source: &dyn FlowsheetPackage,
    target: &dyn FlowsheetPackage,
) -> Result<(), &'static str> {
    CutterContract::check(source, target).map(|_| ())
}

type MaterialLinks<'a> = BTreeMap<UnitId, Vec<&'a crate::Stream>>;

fn material_links(fs: &Flowsheet) -> (MaterialLinks<'_>, MaterialLinks<'_>) {
    let mut incoming = MaterialLinks::new();
    let mut outgoing = MaterialLinks::new();
    for stream in fs.material_streams() {
        incoming.entry(stream.to.unit).or_default().push(stream);
        outgoing.entry(stream.from.unit).or_default().push(stream);
    }
    (incoming, outgoing)
}

fn scope_package(assignments: &PackageAssignments, unit: UnitId) -> PackageId {
    assignments
        .scopes
        .get(&unit)
        .map_or(PackageId::DEFAULT, |s| s.package)
}

fn same_scope(assignments: &PackageAssignments, from: UnitId, to: UnitId) -> bool {
    let tag = |unit| assignments.scopes.get(&unit).map(|s| s.tag);
    tag(from) == tag(to)
}

fn unit_packages(
    fs: &Flowsheet,
    assignments: &PackageAssignments,
    incoming: &MaterialLinks<'_>,
    outgoing: &MaterialLinks<'_>,
) -> BTreeMap<UnitId, PackageId> {
    let base = |unit| scope_package(assignments, unit);
    let mut units = BTreeMap::new();
    let mut pending = VecDeque::new();
    // Cutter outlets, sources and scope entries anchor propagation through
    // material connections, including those on cycles. Unanchored paths
    // use their scope's base package.
    for unit in fs.units() {
        let package = match &unit.spec {
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) => Some(
                spec.destination
                    .map_or_else(|| base(unit.id), CutterDestination::package_id),
            ),
            _ if incoming.get(&unit.id).is_none_or(|inlets| {
                inlets
                    .iter()
                    .any(|s| !same_scope(assignments, s.from.unit, unit.id))
            }) =>
            {
                Some(base(unit.id))
            }
            _ => None,
        };
        if let Some(package) = package {
            units.insert(unit.id, package);
            pending.push_back(unit.id);
        }
    }
    while let Some(from) = pending.pop_front() {
        let package = units[&from];
        for stream in outgoing.get(&from).into_iter().flatten() {
            let to = stream.to.unit;
            if same_scope(assignments, from, to)
                && let std::collections::btree_map::Entry::Vacant(slot) = units.entry(to)
            {
                slot.insert(package);
                pending.push_back(to);
            }
        }
    }
    for unit in fs.units() {
        units.entry(unit.id).or_insert_with(|| base(unit.id));
    }
    units
}

impl Flowsheet {
    /// Preview package choices in an incomplete drawing. The solver checks
    /// whether the resulting boundaries and mixed inlets are valid.
    pub fn preview_unit_packages(
        &self,
        assignments: &PackageAssignments,
    ) -> BTreeMap<UnitId, PackageId> {
        let (incoming, outgoing) = material_links(self);
        unit_packages(self, assignments, &incoming, &outgoing)
    }

    /// Package arriving at the cutter inlet after any automatic boundary.
    pub fn preview_cutter_inlet(
        &self,
        assignments: &PackageAssignments,
        cutter: UnitId,
    ) -> PackageId {
        self.stream_at(crate::PortRef::new(cutter, 0))
            .filter(|stream| same_scope(assignments, stream.from.unit, cutter))
            .map_or_else(
                || scope_package(assignments, cutter),
                |stream| self.preview_unit_packages(assignments)[&stream.from.unit],
            )
    }
}

/// Solve-local package assignment. Only material connections carry a package.
pub(crate) struct PackageRegions<'a> {
    pub(crate) project: &'a dyn FlowsheetPackage,
    pub(crate) library: PackageLibrary<'a>,
    pub(crate) units: BTreeMap<UnitId, PackageId>,
    pub(crate) transitions: BTreeMap<StreamId, PackageTransition>,
}

impl<'a> PackageRegions<'a> {
    pub(crate) fn single(project: &'a dyn FlowsheetPackage) -> Self {
        Self {
            project,
            library: BTreeMap::new(),
            units: BTreeMap::new(),
            transitions: BTreeMap::new(),
        }
    }

    pub(crate) fn assign(
        fs: &Flowsheet,
        project: &'a dyn FlowsheetPackage,
        library: &PackageLibrary<'a>,
        assignments: &PackageAssignments,
    ) -> Result<Self, SolveError> {
        let scope = |id| assignments.scopes.get(&id);
        let same_scope = |from, to| same_scope(assignments, from, to);
        let base = |id| scope_package(assignments, id);
        let fail = |id, label: &str, message: String| SolveError {
            unit: Some(id),
            message: format!("{label}: {message}"),
            diagnostics: vec![],
            recycle: None,
            cancelled: false,
        };
        let mut regions = Self {
            library: library.clone(),
            ..Self::single(project)
        };
        let (material_in, material_out) = material_links(fs);
        for unit in fs.units() {
            if let UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) = &unit.spec
                && spec.destination.is_none()
            {
                return Err(fail(
                    unit.id,
                    &unit.name,
                    "missing destination package".into(),
                ));
            }
        }
        regions.units = unit_packages(fs, assignments, &material_in, &material_out);
        let name = |id| -> String {
            assignments.names.get(&id).cloned().unwrap_or_else(|| {
                regions.package(id).map_or_else(
                    || format!("library entry {}", id.0),
                    |p| p.stream_cutter_model_name().to_string(),
                )
            })
        };
        let contract = |from, to| {
            let source = regions
                .package(from)
                .ok_or("source package is missing from the library")?;
            let target = regions
                .package(to)
                .ok_or("destination package is missing from the library")?;
            check_contract(source, target)
        };
        let transition_error = |stream: &crate::Stream, label: &str, from, to| {
            contract(from, to).err().map(|reason| {
                fail(
                    stream.to.unit,
                    label,
                    format!(
                        "{} to {} on {}: {reason}",
                        name(from),
                        name(to),
                        stream.name
                    ),
                )
            })
        };
        let mut transitions = BTreeMap::new();
        for unit in fs.units() {
            let id = unit.id;
            let outgoing = regions.unit_package_id(id);
            let inlets = material_in.get(&id).map_or(&[][..], Vec::as_slice);
            let mut incoming = base(id);
            for stream in inlets {
                let source = regions.unit_package_id(stream.from.unit);
                incoming = if same_scope(stream.from.unit, id) {
                    source
                } else {
                    base(id)
                };
                if source != incoming {
                    let scope = scope(id)
                        .or_else(|| scope(stream.from.unit))
                        .expect("scope boundary");
                    if let Some(error) = transition_error(stream, &scope.name, source, incoming) {
                        return Err(error);
                    }
                    transitions.insert(
                        stream.id,
                        PackageTransition {
                            source,
                            destination: incoming,
                        },
                    );
                }
                if unit.kind != crate::UnitKind::StreamCutter && incoming != outgoing {
                    return Err(fail(
                        id,
                        &unit.name,
                        format!(
                            "material inlets use different packages ({} and {} on {}); place a stream cutter before joining them",
                            name(incoming),
                            name(outgoing),
                            stream.name
                        ),
                    ));
                }
            }
            if unit.kind == crate::UnitKind::StreamCutter {
                if outgoing == incoming {
                    return Err(fail(
                        id,
                        &unit.name,
                        format!(
                            "the destination package {} is already used by the inlet",
                            name(outgoing)
                        ),
                    ));
                }
                if let Some(stream) = inlets.first() {
                    if let Some(error) = transition_error(stream, &unit.name, incoming, outgoing) {
                        return Err(error);
                    }
                } else if let Err(reason) = contract(incoming, outgoing) {
                    return Err(fail(
                        id,
                        &unit.name,
                        format!("{} to {}: {reason}", name(incoming), name(outgoing)),
                    ));
                }
            }
            if regions.package(outgoing).is_none() {
                let label = scope(id).map_or(unit.name.as_str(), |s| s.name.as_str());
                return Err(fail(
                    id,
                    label,
                    format!("{} is missing from the library", name(outgoing)),
                ));
            }
        }
        regions.transitions = transitions;
        regions.units.retain(|_, id| *id != PackageId::DEFAULT);
        Ok(regions)
    }

    pub(crate) fn for_stream(&self, stream: &crate::Stream) -> &'a dyn FlowsheetPackage {
        self.transitions.get(&stream.id).map_or_else(
            || self.for_unit(stream.from.unit),
            |transition| {
                self.package(transition.destination)
                    .expect("validated transition")
            },
        )
    }

    pub(crate) fn transition(
        &self,
        id: StreamId,
        inlet: &MaterialStream,
    ) -> Result<Option<MaterialStream>, String> {
        let Some(transition) = self.transitions.get(&id) else {
            return Ok(None);
        };
        let source = self
            .package(transition.source)
            .expect("validated transition");
        let destination = self
            .package(transition.destination)
            .expect("validated transition");
        let ctx = CalcContext::new(destination, None);
        let (outlet, _) = CutterContract::check(source, destination)?.transfer(inlet, &ctx)?;
        Ok(Some(outlet))
    }

    fn unit_package_id(&self, id: UnitId) -> PackageId {
        self.units.get(&id).copied().unwrap_or(PackageId::DEFAULT)
    }

    fn package(&self, id: PackageId) -> Option<&'a dyn FlowsheetPackage> {
        if id == PackageId::DEFAULT {
            Some(self.project)
        } else {
            self.library.get(&id).copied()
        }
    }

    pub(crate) fn for_unit(&self, id: UnitId) -> &'a dyn FlowsheetPackage {
        self.package(self.unit_package_id(id))
            .expect("assigned package")
    }
}

pub(crate) fn calculate(
    source: &dyn FlowsheetPackage,
    inlet: &MaterialStream,
    ctx: &CalcContext,
) -> Result<(MaterialStream, Balance), String> {
    CutterContract::check(source, ctx.package())?.transfer(inlet, ctx)
}

pub(crate) fn audit_closure(
    source: &dyn FlowsheetPackage,
    destination: &dyn FlowsheetPackage,
    inlet: &MaterialStream,
    outlet: &MaterialStream,
) -> Result<Balance, String> {
    CutterContract::check(source, destination)?.audit_closure(inlet, outlet)
}

pub(crate) fn check_mass_closure(
    inlet: &MaterialStream,
    outlet: &MaterialStream,
) -> Result<(), String> {
    let mass = inlet.mass_flow_kg_s();
    let outlet_mass = outlet.mass_flow_kg_s();
    if !mass.is_finite()
        || !outlet_mass.is_finite()
        || (outlet_mass - mass).abs() > 1e-8 * mass.abs()
    {
        return Err("stream cutter mass balance failed (1e-8 relative budget)".into());
    }
    Ok(())
}
