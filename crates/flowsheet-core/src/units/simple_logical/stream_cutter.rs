//! An adiabatic, isobaric boundary between PR and PR-BM regions.

use std::collections::BTreeSet;

use property_packages::FlowsheetPackage;
use thermo_models::CubicVariant::{PengRobinson, PengRobinsonBostonMathias};
use thermo_types::{CalculationError, Phase};

use super::{CalcContext, SimpleLogicalSpec, UnitOutput};
use crate::{Flowsheet, MaterialStream, SolveError, UnitId, UnitSpec, engine::empty};

/// The package applied at the outlet and inherited by downstream units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutterDestination {
    Project,
    Alternate,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamCutterSpec {
    pub destination: Option<CutterDestination>,
}

/// Solve-local package assignment. Only material connections carry a package.
pub(crate) struct PackageRegions<'a> {
    pub(crate) project: &'a dyn FlowsheetPackage,
    pub(crate) alternate: Option<&'a dyn FlowsheetPackage>,
    pub(crate) alternate_units: BTreeSet<UnitId>,
}

impl<'a> PackageRegions<'a> {
    pub(crate) fn single(project: &'a dyn FlowsheetPackage) -> Self {
        Self {
            project,
            alternate: None,
            alternate_units: BTreeSet::new(),
        }
    }

    pub(crate) fn assign(
        fs: &Flowsheet,
        order: &[UnitId],
        project: &'a dyn FlowsheetPackage,
        alternate: &'a dyn FlowsheetPackage,
    ) -> Result<Self, SolveError> {
        let first_cutter = fs.units().find(|u| u.kind == crate::UnitKind::StreamCutter);
        let Some(cutter) = first_cutter else {
            return Ok(Self::single(project));
        };
        let fail = |id, message: &str| SolveError {
            unit: Some(id),
            message: format!("{}: {message}", fs.unit(id).expect("known unit").name),
            diagnostics: vec![],
            recycle: None,
            cancelled: false,
        };
        let unsupported = || {
            fail(
                cutter.id,
                "stream cutters require PR and PR-BM packages with canonical database components",
            )
        };
        let (source_variant, source_reference) =
            project.stream_cutter_basis().ok_or_else(unsupported)?;
        let (target_variant, target_reference) =
            alternate.stream_cutter_basis().ok_or_else(unsupported)?;
        if !matches!(
            (source_variant, target_variant),
            (PengRobinson, PengRobinsonBostonMathias) | (PengRobinsonBostonMathias, PengRobinson)
        ) || std::sync::Arc::ptr_eq(project.identity(), alternate.identity())
        {
            return Err(unsupported());
        }
        if source_reference != target_reference {
            return Err(fail(
                cutter.id,
                "incompatible caloric references at stream cutter",
            ));
        }
        if project.component_ids() != alternate.component_ids() {
            return Err(fail(
                cutter.id,
                "stream cutter packages require identical component identities and order",
            ));
        }

        let mut regions = Self {
            alternate: Some(alternate),
            ..Self::single(project)
        };
        for &id in order {
            let unit = fs.unit(id).expect("known unit");
            let ports = fs.unit_ports(unit);
            let mut inlets = ports.material_inlets.iter().flatten().map(|&stream| {
                let source = fs.stream(stream).expect("connected inlet").from.unit;
                regions.alternate_units.contains(&source)
            });
            let incoming = inlets.next().unwrap_or(false);
            if inlets.any(|other| other != incoming) {
                return Err(fail(
                    id,
                    "material inlets use different packages; place a stream cutter before joining them",
                ));
            }
            let outgoing = match &unit.spec {
                UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) => {
                    let destination = spec
                        .destination
                        .ok_or_else(|| fail(id, "choose a destination package"))?;
                    let outgoing = destination == CutterDestination::Alternate;
                    if outgoing == incoming {
                        return Err(fail(
                            id,
                            "the destination package is already used by the inlet",
                        ));
                    }
                    outgoing
                }
                _ => incoming,
            };
            if outgoing {
                regions.alternate_units.insert(id);
            }
        }
        Ok(regions)
    }

    pub(crate) fn for_unit(&self, id: UnitId) -> &'a dyn FlowsheetPackage {
        if self.alternate_units.contains(&id) {
            self.alternate.expect("alternate region has a package")
        } else {
            self.project
        }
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
