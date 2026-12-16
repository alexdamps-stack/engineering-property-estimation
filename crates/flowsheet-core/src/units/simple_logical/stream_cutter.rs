//! An adiabatic, isobaric boundary between PR and PR-BM regions.

use std::collections::BTreeMap;

use property_packages::FlowsheetPackage;
use thermo_models::CubicVariant::{self, PengRobinson, PengRobinsonBostonMathias};
use thermo_types::{CalculationError, Phase};

use super::{CalcContext, SimpleLogicalSpec, UnitOutput};
use crate::{Flowsheet, MaterialStream, SolveError, UnitId, UnitSpec, engine::empty};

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
}

impl<'a> PackageRegions<'a> {
    pub(crate) fn single(project: &'a dyn FlowsheetPackage) -> Self {
        Self {
            project,
            library: BTreeMap::new(),
            units: BTreeMap::new(),
        }
    }

    pub(crate) fn assign(
        fs: &Flowsheet,
        order: &[UnitId],
        project: &'a dyn FlowsheetPackage,
        library: &PackageLibrary<'a>,
    ) -> Result<Self, SolveError> {
        let fail = |id, message: &str| SolveError {
            unit: Some(id),
            message: format!("{}: {message}", fs.unit(id).expect("known unit").name),
            diagnostics: vec![],
            recycle: None,
            cancelled: false,
        };
        let mut regions = Self {
            library: library.clone(),
            ..Self::single(project)
        };
        for &id in order {
            let unit = fs.unit(id).expect("known unit");
            let ports = fs.unit_ports(unit);
            let mut inlets = ports.material_inlets.iter().flatten().map(|&stream| {
                let source = fs.stream(stream).expect("connected inlet").from.unit;
                regions.unit_package_id(source)
            });
            let incoming = inlets.next().unwrap_or(PackageId::DEFAULT);
            if inlets.any(|other| other != incoming) {
                return Err(fail(
                    id,
                    "material inlets use different packages; place a stream cutter before joining them",
                ));
            }
            let outgoing = match &unit.spec {
                UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) => {
                    let outgoing = spec
                        .destination
                        .ok_or_else(|| fail(id, "missing destination package"))?
                        .package_id();
                    if outgoing == incoming {
                        return Err(fail(
                            id,
                            "the destination package is already used by the inlet",
                        ));
                    }
                    let source = regions.package(incoming).expect("assigned inlet package");
                    let target = regions.package(outgoing).ok_or_else(|| {
                        fail(
                            id,
                            &format!(
                                "destination package {} is missing from the library",
                                outgoing.0
                            ),
                        )
                    })?;
                    check_contract(source, target).map_err(|reason| {
                        fail(
                            id,
                            &format!(
                                "{} (package {}) to {} (package {}): {reason}",
                                source.stream_cutter_model_name(),
                                incoming.0,
                                target.stream_cutter_model_name(),
                                outgoing.0,
                            ),
                        )
                    })?;
                    outgoing
                }
                _ => incoming,
            };
            if outgoing != PackageId::DEFAULT {
                regions.units.insert(id, outgoing);
            }
        }
        Ok(regions)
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
    let package = ctx.package();
    let (_, reference) = package.stream_cutter_basis().ok_or_else(|| {
        CalculationError::UnsupportedCapability("stream cutter destination package".into())
            .to_string()
    })?;
    if inlet.molar_flow_mol_s == 0.0 {
        return Ok(UnitOutput::new(vec![empty()], 0.0, vec![]));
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
    Ok(UnitOutput::new(vec![outlet], 0.0, vec![]))
}
