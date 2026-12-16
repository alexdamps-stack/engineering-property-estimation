//! An adiabatic, isobaric boundary between PR and PR-BM regions.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use property_packages::FlowsheetPackage;
use thermo_models::CubicVariant::{self, PengRobinson, PengRobinsonBostonMathias};
use thermo_types::{CalculationError, Phase};

use super::{CalcContext, SimpleLogicalSpec, UnitOutput};
use crate::{
    Flowsheet, MaterialStream, SolveError, StreamId, UnitId, UnitSpec,
    engine::{balance, empty},
};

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

// The contract is symmetric and requires identical canonical component order,
// caloric references, and ordered interactions (including their source).
const CUTTER_CONTRACTS: &[(CubicVariant, CubicVariant)] =
    &[(PengRobinson, PengRobinsonBostonMathias)];

fn check_contract(
    source: &dyn FlowsheetPackage,
    target: &dyn FlowsheetPackage,
) -> Result<(), &'static str> {
    let unsupported = "missing stream cutter compatibility contract (requires PR and PR-BM with canonical database components)";
    let (a, ar) = source.stream_cutter_basis().ok_or(unsupported)?;
    let (b, br) = target.stream_cutter_basis().ok_or(unsupported)?;
    if !CUTTER_CONTRACTS.contains(&(a, b)) && !CUTTER_CONTRACTS.contains(&(b, a)) {
        return Err(unsupported);
    }
    if ar != br {
        return Err("incompatible caloric references at stream cutter");
    }
    if source.component_ids() != target.component_ids() {
        return Err("stream cutter packages require identical component identities and order");
    }
    let interactions = source.stream_cutter_interactions();
    if interactions.is_none() || interactions != target.stream_cutter_interactions() {
        return Err("stream cutter packages require identical interaction matrices and sources");
    }
    Ok(())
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
        let same_scope = |from, to| scope(from).map(|s| s.tag) == scope(to).map(|s| s.tag);
        let base = |id| scope(id).map_or(PackageId::DEFAULT, |s| s.package);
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
        let mut material_in = BTreeMap::<_, Vec<_>>::new();
        let mut material_out = BTreeMap::<_, Vec<_>>::new();
        let mut successors = BTreeMap::<_, Vec<_>>::new();
        for stream in fs.streams() {
            successors
                .entry(stream.from.unit)
                .or_default()
                .push(stream.to.unit);
        }
        for stream in fs.material_streams() {
            material_in.entry(stream.to.unit).or_default().push(stream);
            material_out
                .entry(stream.from.unit)
                .or_default()
                .push(stream);
        }
        let mut pending = VecDeque::new();
        let mut cutters = BTreeSet::new();
        // A cutter overrides its scope downstream until another cutter or
        // a scope boundary. An inlet at a scope boundary uses that scope's
        // configured package. Ordinary units still require agreeing inlets.
        for unit in fs.units() {
            let id = unit.id;
            let inlets = material_in.get(&id).map_or(&[][..], Vec::as_slice);
            let initial = match &unit.spec {
                UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) => {
                    cutters.insert(id);
                    Some(
                        spec.destination
                            .ok_or_else(|| {
                                fail(id, &unit.name, "missing destination package".into())
                            })?
                            .package_id(),
                    )
                }
                _ if inlets.iter().any(|s| !same_scope(s.from.unit, id)) => Some(base(id)),
                _ => None,
            };
            if let Some(package) = initial {
                regions.units.insert(id, package);
                pending.push_back(id);
            }
        }
        while let Some(from) = pending.pop_front() {
            let package = regions.units[&from];
            for stream in material_out.get(&from).into_iter().flatten() {
                let to = stream.to.unit;
                if same_scope(from, to)
                    && let std::collections::btree_map::Entry::Vacant(slot) =
                        regions.units.entry(to)
                {
                    slot.insert(package);
                    pending.push_back(to);
                }
            }
        }
        for unit in fs.units() {
            regions
                .units
                .entry(unit.id)
                .or_insert_with(|| base(unit.id));
        }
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
        let has_cycle = fs.find_cycle().is_some();
        let transition_error = |stream: &crate::Stream, label: &str, from, to| {
            let mut visited = BTreeSet::new();
            let mut pending = if has_cycle {
                vec![stream.to.unit]
            } else {
                Vec::new()
            };
            while let Some(id) = pending.pop() {
                if id == stream.from.unit {
                    return Some(fail(
                        stream.to.unit,
                        label,
                        format!(
                            "recycle crosses a package boundary ({} to {} on {}); the recycle must stay in one package region",
                            name(from),
                            name(to),
                            stream.name
                        ),
                    ));
                }
                if visited.insert(id) {
                    pending.extend(successors.get(&id).into_iter().flatten().copied());
                }
            }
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
                if !cutters.contains(&id) && incoming != outgoing {
                    return Err(fail(
                        id,
                        &unit.name,
                        format!(
                            "material inlets use different packages ({} and {}); place a stream cutter before joining them",
                            name(incoming),
                            name(outgoing)
                        ),
                    ));
                }
            }
            if cutters.contains(&id) {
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
        let package = self
            .package(transition.destination)
            .expect("validated transition");
        let ctx = CalcContext::new(package, None);
        let outlet = reflash(inlet, &ctx)?;
        balance(
            std::slice::from_ref(inlet),
            std::slice::from_ref(&outlet),
            0.0,
            0.0,
            None,
            package.component_ids().len(),
            None,
        )?;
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

pub(super) fn calculate(inlet: &MaterialStream, ctx: &CalcContext) -> Result<UnitOutput, String> {
    Ok(UnitOutput::new(vec![reflash(inlet, ctx)?], 0.0, vec![]))
}

fn reflash(inlet: &MaterialStream, ctx: &CalcContext) -> Result<MaterialStream, String> {
    let package = ctx.package();
    let (_, reference) = package.stream_cutter_basis().ok_or_else(|| {
        CalculationError::UnsupportedCapability("stream cutter destination package".into())
            .to_string()
    })?;
    if inlet.molar_flow_mol_s == 0.0 {
        return Ok(empty());
    }
    let state = inlet
        .state
        .as_ref()
        .ok_or("stream cutter inlet has flow but no state")?;
    let check_reference = |state: &property_packages::EquilibriumState| {
        if state.phases.is_empty()
            || state
                .phases
                .iter()
                .any(|p| p.state.caloric_reference != reference)
        {
            Err("stream cutter state has an incompatible caloric reference")
        } else {
            Ok(())
        }
    };
    check_reference(state)?;
    if state
        .phases
        .iter()
        .filter(|p| p.phase == Phase::Liquid && p.phase_fraction > 0.0)
        .count()
        > 1
    {
        return Err("stream cutter does not support an inlet with multiple liquid phases".into());
    }
    let converted = ctx.ph(&state.mole_fractions, state.pressure_pa, state.enthalpy())?;
    check_reference(&converted)?;
    if converted.pressure_pa != state.pressure_pa {
        return Err("stream cutter destination flash did not preserve inlet pressure".into());
    }
    let outlet = MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: inlet.molar_flow_mol_s,
        state: Some(converted),
    };
    let mass = inlet.mass_flow_kg_s();
    let outlet_mass = outlet.mass_flow_kg_s();
    if !mass.is_finite()
        || !outlet_mass.is_finite()
        || (outlet_mass - mass).abs() > 1e-8 * mass.abs()
    {
        return Err("stream cutter mass balance failed (1e-8 relative budget)".into());
    }
    // The engine checks component and energy balances for the two states.
    Ok(outlet)
}
