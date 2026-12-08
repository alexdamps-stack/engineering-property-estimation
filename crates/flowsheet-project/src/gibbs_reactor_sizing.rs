//! FEL working volume from an independently specified time at a solved Gibbs reactor inlet.

use flowsheet_core::{PortRef, UnitId, UnitKind};
use serde::{Deserialize, Serialize};

use crate::{Currency, Project, Provenance, ResultSet};

/// Single-phase volumetric flow at actual solved inlet conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GibbsVolumetricBasis {
    /// Mass flow divided by the solved package vapor density.
    InletVapor,
    /// Volumetric flow on the active package's engineering liquid density.
    InletLiquid,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GibbsReactorSizingBasis {
    /// Independent target in seconds on the selected inlet flow basis.
    pub residence_time_s: f64,
    pub volumetric_basis: GibbsVolumetricBasis,
    /// Extra throughput at unchanged inlet conditions (0.10 represents 10%).
    pub capacity_margin_fraction: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum GibbsReactorSizingError {
    InvalidBasis {
        field: &'static str,
        requirement: &'static str,
    },
    MissingData(&'static str),
    StaleResults,
    OutsideDomain(&'static str),
    PropertyUnavailable(String),
}

/// Preliminary fluid working volume at one steady-state inlet design point, in SI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GibbsReactorSizing {
    pub basis: GibbsReactorSizingBasis,
    pub reactor_id: u64,
    pub inlet_stream_id: u64,
    pub solved_at_unix_s: u64,
    pub inlet_temperature_k: f64,
    pub inlet_pressure_pa: f64,
    pub inlet_property_package: Provenance,
    pub volumetric_flow_method: String,
    pub inlet_volumetric_flow_m3_s: f64,
    pub design_inlet_volumetric_flow_m3_s: f64,
    pub working_volume_m3: f64,
    pub diagnostics: Vec<String>,
}

/// Screens a Gibbs reactor from a current [`crate::solve_project`] result, including
/// a current saved snapshot. The project and snapshot are read-only and the screen
/// invokes no property evaluations on the solved state.
pub fn size_gibbs_reactor(
    project: &Project,
    results: &ResultSet,
    reactor: UnitId,
    basis: GibbsReactorSizingBasis,
) -> Result<GibbsReactorSizing, GibbsReactorSizingError> {
    use GibbsReactorSizingError::{InvalidBasis, MissingData, OutsideDomain, PropertyUnavailable};

    if !positive(basis.residence_time_s) {
        return Err(InvalidBasis {
            field: "residence_time_s",
            requirement: "Supply an independent, finite residence time greater than zero in s.",
        });
    }
    if !basis.capacity_margin_fraction.is_finite() || basis.capacity_margin_fraction < 0.0 {
        return Err(InvalidBasis {
            field: "capacity_margin_fraction",
            requirement: "Supply a finite, nonnegative fraction.",
        });
    }

    let fs = &project.flowsheet;
    let unit = fs
        .unit(reactor)
        .ok_or(MissingData("Unit does not exist."))?;
    if unit.kind != UnitKind::GibbsReactor {
        return Err(OutsideDomain("Sizing requires a Gibbs reactor."));
    }
    let inlet = fs
        .stream_at(PortRef::new(reactor, 0))
        .ok_or(MissingData("Connect the Gibbs reactor material inlet."))?
        .id;
    let current = project.fingerprints();
    let checks = [
        results.unit_currency(reactor, &current),
        results.stream_currency(fs, inlet, &current),
    ];
    if checks.contains(&Currency::Missing) {
        return Err(MissingData("Solve the reactor and its inlet stream first."));
    }
    if checks.contains(&Currency::Stale) {
        return Err(GibbsReactorSizingError::StaleResults);
    }
    let stream = results
        .streams
        .get(&inlet)
        .ok_or(MissingData("Solved inlet material stream is missing."))?;
    if !positive(stream.molar_flow_mol_s) || !positive(stream.mass_flow_kg_s) {
        return Err(OutsideDomain("The inlet must have positive finite flow."));
    }
    let state = stream
        .state
        .as_ref()
        .ok_or(MissingData("Solved inlet thermodynamic state is missing."))?;
    if !positive(state.temperature_k) || !positive(state.pressure_pa) {
        return Err(OutsideDomain(
            "The inlet requires positive finite absolute T and P.",
        ));
    }
    let [phase] = state.phases.as_slice() else {
        return Err(if state.phases.is_empty() {
            MissingData("Solved inlet phase is missing.")
        } else {
            OutsideDomain("Sizing requires a single-phase inlet.")
        });
    };
    if phase.validity == "extrapolated" {
        return Err(OutsideDomain(
            "The inlet phase properties are extrapolated.",
        ));
    }

    let mut diagnostics = stream.warnings.clone();
    if phase.validity != "within declared domain" {
        diagnostics.push("Inlet phase model validity is unassessed.".into());
    }
    let (flow, method) = match (basis.volumetric_basis, phase.label.as_str()) {
        (GibbsVolumetricBasis::InletVapor, "vapor") => {
            if !positive(phase.density_kg_m3) {
                return Err(MissingData(
                    "Positive finite package vapor density is required.",
                ));
            }
            (
                stream.mass_flow_kg_s / phase.density_kg_m3,
                "Solved package vapor density".into(),
            )
        }
        (GibbsVolumetricBasis::InletLiquid, "liquid") => {
            let density = phase
                .engineering_liquid_density
                .as_ref()
                .ok_or(MissingData(
                    "Engineering liquid density is absent from the inlet result.",
                ))?;
            if density.validity.as_deref() == Some("extrapolated") {
                return Err(OutsideDomain(
                    "The engineering liquid density is extrapolated.",
                ));
            }
            let mass_density = density
                .density_kg_m3
                .ok_or_else(|| PropertyUnavailable(density.basis.clone()))?;
            if !positive(mass_density) {
                return Err(MissingData(
                    "Positive finite engineering liquid density is required.",
                ));
            }
            let flow = stream
                .engineering_liquid_volume_flow_m3_s
                .ok_or(MissingData(
                    "Solved engineering liquid volumetric flow is missing.",
                ))?;
            if density.validity.as_deref() != Some("within declared domain") {
                diagnostics.push("Engineering liquid density validity is unassessed.".into());
            }
            (flow, density.basis.clone())
        }
        _ => {
            return Err(OutsideDomain(
                "The inlet phase does not match the selected volume basis.",
            ));
        }
    };
    let design_flow = flow * (1.0 + basis.capacity_margin_fraction);
    let volume = basis.residence_time_s * design_flow;
    if ![flow, design_flow, volume].into_iter().all(positive) {
        return Err(OutsideDomain(
            "Throughput or working volume is outside the positive finite numerical range.",
        ));
    }

    diagnostics.push(
        "FEL-1/FEL-2 fluid working volume. The supplied time sets the screen independently of equilibrium. Verify kinetics and reactor configuration separately.".into(),
    );
    Ok(GibbsReactorSizing {
        basis,
        reactor_id: reactor.0,
        inlet_stream_id: inlet.0,
        solved_at_unix_s: results.solved_at_unix_s,
        inlet_temperature_k: state.temperature_k,
        inlet_pressure_pa: state.pressure_pa,
        inlet_property_package: stream
            .provenance
            .as_ref()
            .unwrap_or(&results.provenance)
            .clone(),
        volumetric_flow_method: method,
        inlet_volumetric_flow_m3_s: flow,
        design_inlet_volumetric_flow_m3_s: design_flow,
        working_volume_m3: volume,
        diagnostics,
    })
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
