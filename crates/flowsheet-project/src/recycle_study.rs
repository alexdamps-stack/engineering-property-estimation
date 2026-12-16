//! Project adapter for ordered studies of fluid material recycles.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use flowsheet_core::units::simple_logical::BalanceSolveSpec;
use flowsheet_core::{
    MaterialStream, PortDirection, PortMedium, PortRef, SolveProgress, StreamId, UnitKind, UnitSpec,
};
use serde::{Deserialize, Serialize};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::fingerprint::{recycle_study_layout, recycle_study_package_fingerprint};
use crate::project::solve_with_seed_and_postprocessing;
use crate::{
    Fingerprint, PackageChoice, PreparedPackage, PreparedPackageLibrary, Project, ResultSet,
    SolveFailure, SubflowsheetTree,
};

/// Starting guesses for the automatic material tears of a converged project.
///
/// The seed contains package and layout identities and the scalar inputs to
/// rebuild the fluid guesses. Each solve computes its own engineering results.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecycleStudySeed {
    package: Fingerprint,
    layout: Fingerprint,
    tears: BTreeMap<u64, TearGuess>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TearGuess {
    molar_flow_mol_s: f64,
    state: Option<FluidGuess>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FluidGuess {
    mole_fractions: Vec<f64>,
    pressure_pa: f64,
    molar_enthalpy_j_mol: f64,
    temperature_k: f64,
}

/// Checks whether a project's recycle configuration supports continuation.
/// The solve still validates the individual case inputs and convergence.
pub fn recycle_study_support(project: &Project) -> Result<(), String> {
    supported_tears(project).map(|_| ())
}

fn supported_tears(project: &Project) -> Result<BTreeSet<StreamId>, String> {
    let fs = &project.flowsheet;
    for unit in fs.units() {
        let reason = match unit.kind {
            UnitKind::StreamCutter => Some("stream cutters"),
            UnitKind::Adjust => Some("Adjust design specifications"),
            UnitKind::Balance if BalanceSolveSpec::of(&unit.spec).is_some() => {
                Some("Balance solves")
            }
            _ => None,
        };
        if let Some(reason) = reason {
            return Err(format!(
                "Ordered Continuation does not support {reason} ({}).",
                unit.name
            ));
        }
    }
    if project.package.variant == PackageChoice::Amine {
        return Err("Ordered Continuation requires a package with flowsheet equilibrium.".into());
    }
    let blocks = crate::SubflowsheetTree::new(&project.subflowsheets).solve_blocks();
    let tears = if blocks.is_empty() {
        fs.automatic_tears()
    } else {
        fs.block_tears(&blocks).map_err(|e| e.message)?
    };
    if tears.is_empty() {
        return Err("Ordered Continuation requires a material recycle.".into());
    }
    let mut upstream = Vec::new();
    for &id in &tears {
        if fs.stream_medium(id) != Some(PortMedium::Material) {
            return Err(format!(
                "Ordered Continuation requires material tears ({id})."
            ));
        }
        upstream.push(fs.stream(id).expect("automatic tear").from.unit);
    }
    // Trace material paths only. A separate solids train or energy connection
    // cannot introduce particles into the fluid tear.
    let mut visited = BTreeSet::new();
    while let Some(id) = upstream.pop() {
        if !visited.insert(id) {
            continue;
        }
        let unit = fs.unit(id).expect("connected unit");
        if matches!(unit.spec, UnitSpec::ParticleFeed(_) | UnitSpec::Solids(_)) {
            return Err(format!(
                "Ordered Continuation does not support particle tear seeds ({} is upstream of a tear).",
                unit.name
            ));
        }
        for (port, spec) in unit.ports().iter().enumerate() {
            if spec.medium == PortMedium::Material
                && spec.direction == PortDirection::Inlet
                && let Some(stream) = fs.stream_at(PortRef::new(id, port))
            {
                upstream.push(stream.from.unit);
            }
        }
    }
    Ok(tears)
}

/// Solves an eligible project from automatic guesses or a compatible seed,
/// using the project's recycle method and standard result postprocessing.
///
/// A successful solve may return no next seed if any tear lacks a usable fluid
/// guess. An incompatible seed or failed solve returns a failure to the caller.
pub fn solve_project_with_recycle_seed(
    project: &Project,
    package: &PreparedPackage,
    seed: Option<&RecycleStudySeed>,
    progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
) -> Result<(ResultSet, Option<RecycleStudySeed>), SolveFailure> {
    let ids = supported_tears(project).map_err(failure)?;
    let layout = recycle_study_layout(&project.flowsheet, &ids, &project.subflowsheets);
    let package_id = recycle_study_package_fingerprint(project, package, &ids)
        .ok_or_else(|| failure("Could not identify the property packages of the tear streams."))?;
    if let Some(seed) = seed {
        if seed.package != package_id {
            return Err(failure(
                "Recycle study seed uses a different property package.",
            ));
        }
        if seed.layout != layout || !seed.tears.keys().copied().eq(ids.iter().map(|id| id.0)) {
            return Err(failure(
                "Recycle study seed does not match the current tear layout or process dependencies.",
            ));
        }
    }
    solve_with_seed_and_postprocessing(
        project,
        package,
        seed,
        progress,
        solved_at_unix_s,
        |calc, packages| {
            let solved: BTreeSet<_> = calc
                .recycle
                .iter()
                .flat_map(|r| r.tear_residuals.keys().copied())
                .chain(
                    calc.block_recycles
                        .values()
                        .flat_map(|r| r.tears.iter().map(|(id, _)| StreamId(*id))),
                )
                .collect();
            if solved != ids {
                return None;
            }
            let tears = ids
                .iter()
                .map(|id| {
                    let guess = TearGuess::from_stream(
                        calc.streams.get(id)?,
                        packages
                            .for_stream(calc, *id)
                            .package()
                            .component_ids()
                            .len(),
                    )?;
                    Some((id.0, guess))
                })
                .collect::<Option<_>>()?;
            Some(RecycleStudySeed {
                package: package_id,
                layout,
                tears,
            })
        },
    )
}

impl RecycleStudySeed {
    pub(crate) fn guesses(
        &self,
        project: &Project,
        packages: &PreparedPackageLibrary<'_>,
        progress: &mut impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<BTreeMap<StreamId, MaterialStream>, SolveFailure> {
        let tree = SubflowsheetTree::new(&project.subflowsheets);
        let total = project.flowsheet.units().count();
        self.tears
            .iter()
            .map(|(&id, guess)| {
                let id = StreamId(id);
                let stream = project.flowsheet.stream(id).expect("checked tear");
                let unit = stream.to.unit;
                // Continuation excludes explicit cutters. Implicit transitions
                // store their tear states on the receiving side.
                let package = packages
                    .get(tree.package_id_for_unit(unit))
                    .ok_or_else(|| failure(format!("{id}: missing tear property package")))?
                    .package();
                let count = package.component_ids().len();
                if progress(SolveProgress {
                    unit,
                    iteration: 0,
                    completed: 0,
                    total,
                })
                .is_break()
                {
                    return Err(SolveFailure {
                        recycle: None,
                        cancelled: true,
                        ..failure("Calculation cancelled; no results were produced.")
                    });
                }
                if !guess.is_valid(count) {
                    return Err(failure(format!(
                        "{id}: invalid recycle study starting guess."
                    )));
                }
                let state = guess
                    .state
                    .as_ref()
                    .map(|state| {
                        package.ph_from(
                            &state.mole_fractions,
                            state.pressure_pa,
                            state.molar_enthalpy_j_mol,
                            state.temperature_k,
                        )
                    })
                    .transpose()
                    .map_err(|error| {
                        failure(format!(
                            "{id}: could not rebuild recycle study starting guess: {error}"
                        ))
                    })?;
                Ok((
                    id,
                    MaterialStream {
                        molar_flow_mol_s: guess.molar_flow_mol_s,
                        state,
                        particles: vec![],
                    },
                ))
            })
            .collect()
    }
}

impl TearGuess {
    fn from_stream(stream: &MaterialStream, count: usize) -> Option<Self> {
        if !stream.particles.is_empty() {
            return None;
        }
        let guess = Self {
            molar_flow_mol_s: stream.molar_flow_mol_s,
            state: stream.state.as_ref().map(|state| FluidGuess {
                mole_fractions: state.mole_fractions.clone(),
                pressure_pa: state.pressure_pa,
                molar_enthalpy_j_mol: state.enthalpy(),
                temperature_k: state.temperature_k,
            }),
        };
        guess.is_valid(count).then_some(guess)
    }

    fn is_valid(&self, count: usize) -> bool {
        self.molar_flow_mol_s.is_finite()
            && self.molar_flow_mol_s >= 0.0
            && self.state.as_ref().map_or_else(
                || self.molar_flow_mol_s == 0.0,
                |state| {
                    state.pressure_pa.is_finite()
                        && state.pressure_pa > 0.0
                        && state.temperature_k.is_finite()
                        && state.temperature_k > 0.0
                        && state.molar_enthalpy_j_mol.is_finite()
                        && state.mole_fractions.len() == count
                        && state.mole_fractions.iter().all(|x| (0.0..=1.0).contains(x))
                        && (state.mole_fractions.iter().sum::<f64>() - 1.0).abs()
                            <= COMPOSITION_SUM_TOLERANCE
                },
            )
    }
}

fn failure(message: impl Into<String>) -> SolveFailure {
    SolveFailure {
        unit: None,
        field: None,
        module_target: None,
        message: message.into(),
        recycle: None,
        cancelled: false,
    }
}
