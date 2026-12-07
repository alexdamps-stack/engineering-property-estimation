//! FEL-1/FEL-2 sizing of the single-stage compressor at a solved design point.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use flowsheet_core::{
    Calculation, Flowsheet, MaterialStream, PortRef, SolveProgress, UnitId, UnitKind,
};
use property_packages::{EquilibriumPhase, EquilibriumState, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{Phase, ValidityStatus};

use crate::project::solve_project_with_analysis;
use crate::{PreparedPackage, Project, ResultSet, SolveFailure};

/// User-supplied sizing assumptions. Enter margins as fractions (0.10 is 10%).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompressorSizingBasis {
    /// Additional flow at the same inlet state, discharge pressure and efficiency.
    pub capacity_margin_fraction: f64,
    /// Additional rating above driver shaft load at design flow.
    pub driver_margin_fraction: f64,
    /// Compressor shaft power divided by driver shaft power, in (0, 1].
    pub transmission_efficiency: f64,
    /// User-supplied maximum for the raw compressor discharge, K.
    pub max_discharge_temperature_k: Option<f64>,
    /// Target temperature for a separate, zero-pressure-drop aftercooler, K.
    pub aftercooler_target_temperature_k: Option<f64>,
}

/// Failure to establish the single-stage sizing point. The project solve still succeeds.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum CompressorSizingError {
    InvalidBasis {
        field: &'static str,
        requirement: &'static str,
    },
    MissingData(&'static str),
    OutsideDomain(&'static str),
}

/// Heat removal at the design flow for the downstream aftercooler.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AftercoolerScreen {
    NotSpecified,
    Estimated { heat_removed_w: f64 },
    Unavailable { reason: String },
}

/// Preliminary single-point capacity and driver shaft rating in SI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompressorSizing {
    pub basis: CompressorSizingBasis,
    pub inlet_pressure_pa: f64,
    pub inlet_temperature_k: f64,
    pub discharge_pressure_pa: f64,
    pub discharge_temperature_k: f64,
    /// Discharge absolute pressure divided by inlet absolute pressure.
    pub pressure_ratio: f64,
    pub isentropic_efficiency: f64,
    pub inlet_molar_flow_mol_s: f64,
    pub design_molar_flow_mol_s: f64,
    /// Actual volume per second at solved suction conditions.
    pub inlet_actual_flow_m3_s: f64,
    /// Actual suction volume per second including capacity margin.
    pub design_inlet_actual_flow_m3_s: f64,
    pub operating_compressor_shaft_power_w: f64,
    pub design_compressor_shaft_power_w: f64,
    /// Mechanical power delivered by the driver to the transmission at design flow.
    pub design_driver_shaft_load_w: f64,
    /// Minimum continuous mechanical output rating at the driver shaft.
    pub minimum_driver_nameplate_shaft_power_w: f64,
    /// User limit minus the solved raw discharge temperature, K.
    /// A negative value indicates an exceedance.
    pub discharge_temperature_headroom_k: Option<f64>,
    pub aftercooler: AftercoolerScreen,
    pub diagnostics: Vec<String>,
}

pub type CompressorSizingReports =
    BTreeMap<UnitId, Result<CompressorSizing, CompressorSizingError>>;

/// Runs the normal project solve, then screens each requested compressor using
/// the final solved streams and its active property package. Sizing inputs and
/// outputs belong to this call. The returned project snapshot can be used or
/// saved exactly as for [`crate::solve_project`].
pub fn solve_project_with_compressor_sizing(
    project: &Project,
    package: &PreparedPackage,
    progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
    requests: &BTreeMap<UnitId, CompressorSizingBasis>,
) -> Result<(ResultSet, CompressorSizingReports), SolveFailure> {
    solve_project_with_analysis(
        project,
        package,
        progress,
        solved_at_unix_s,
        |calc, alternate| {
            requests
                .iter()
                .map(|(&unit, &basis)| {
                    let active_package = if calc.unit_uses_alternate_package(unit) {
                        alternate
                    } else {
                        Some(package)
                    };
                    let report = active_package
                        .ok_or(CompressorSizingError::MissingData(
                            "The compressor's alternate property package is unavailable.",
                        ))
                        .and_then(|active| {
                            screen(&project.flowsheet, calc, active.package(), unit, basis)
                        });
                    (unit, report)
                })
                .collect()
        },
    )
}

impl CompressorSizingBasis {
    fn validate(self) -> Result<(), CompressorSizingError> {
        let invalid =
            |field, requirement| CompressorSizingError::InvalidBasis { field, requirement };
        for (field, value) in [
            ("capacity_margin_fraction", self.capacity_margin_fraction),
            ("driver_margin_fraction", self.driver_margin_fraction),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(invalid(field, "must be finite and nonnegative"));
            }
        }
        if !positive(self.transmission_efficiency) || self.transmission_efficiency > 1.0 {
            return Err(invalid(
                "transmission_efficiency",
                "must be finite and in (0, 1]",
            ));
        }
        for (field, temperature) in [
            (
                "max_discharge_temperature_k",
                self.max_discharge_temperature_k,
            ),
            (
                "aftercooler_target_temperature_k",
                self.aftercooler_target_temperature_k,
            ),
        ] {
            if temperature.is_some_and(|t| !positive(t)) {
                return Err(invalid(field, "must be finite and positive in K"));
            }
        }
        Ok(())
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn screen(
    flowsheet: &Flowsheet,
    calc: &Calculation,
    package: &dyn FlowsheetPackage,
    unit: UnitId,
    basis: CompressorSizingBasis,
) -> Result<CompressorSizing, CompressorSizingError> {
    use CompressorSizingError::{MissingData, OutsideDomain};

    basis.validate()?;
    let node = flowsheet
        .unit(unit)
        .ok_or(MissingData("Compressor unit does not exist."))?;
    if node.kind != UnitKind::Compressor {
        return Err(OutsideDomain(
            "Sizing requires a single-stage Compressor unit.",
        ));
    }
    let solved_stream = |port| -> Option<&MaterialStream> {
        let stream = flowsheet.stream_at(PortRef::new(unit, port))?;
        calc.streams.get(&stream.id)
    };
    let inlet =
        solved_stream(0).ok_or(MissingData("Solved compressor inlet stream is missing."))?;
    let flow = inlet.molar_flow_mol_s;
    if !positive(flow) {
        return Err(OutsideDomain("Sizing requires positive finite inlet flow."));
    }
    let suction = inlet
        .state
        .as_ref()
        .ok_or(MissingData("Solved inlet state is missing."))?;
    let discharge = solved_stream(1)
        .and_then(|stream| stream.state.as_ref())
        .ok_or(MissingData("Solved discharge state is missing."))?;
    let rotating = calc
        .units
        .get(&unit)
        .and_then(|result| result.rotating.as_ref())
        .ok_or(MissingData(
            "Solved compressor shaft performance is missing.",
        ))?;
    let mut diagnostics = Vec::new();
    let inlet_phase = gas_phase(suction, "Suction", &mut diagnostics).map_err(OutsideDomain)?;
    gas_phase(discharge, "Discharge", &mut diagnostics).map_err(OutsideDomain)?;
    let inlet_actual_flow = flow * inlet_phase.state.molar_volume;
    let ratio = discharge.pressure_pa / suction.pressure_pa;
    let shaft_power = rotating.power_w();
    if !positive(inlet_actual_flow) {
        return Err(MissingData(
            "Positive finite package suction volume is required.",
        ));
    }
    if !positive(suction.pressure_pa)
        || !ratio.is_finite()
        || ratio <= 1.0
        || !positive(shaft_power)
    {
        return Err(OutsideDomain(
            "Sizing requires positive shaft work and a finite pressure ratio above one.",
        ));
    }
    if !positive(suction.temperature_k) || !positive(discharge.temperature_k) {
        return Err(MissingData(
            "Positive finite suction and discharge temperatures are required.",
        ));
    }

    let capacity_factor = 1.0 + basis.capacity_margin_fraction;
    let design_flow = flow * capacity_factor;
    let design_actual_flow = inlet_actual_flow * capacity_factor;
    let design_shaft_power = shaft_power * capacity_factor;
    let design_driver_load = design_shaft_power / basis.transmission_efficiency;
    let minimum_nameplate = design_driver_load * (1.0 + basis.driver_margin_fraction);
    if ![design_flow, design_actual_flow, minimum_nameplate]
        .into_iter()
        .all(positive)
    {
        return Err(OutsideDomain(
            "The sizing basis produces a non-finite design capacity or rating.",
        ));
    }

    let headroom = basis
        .max_discharge_temperature_k
        .map(|limit| limit - discharge.temperature_k);
    match headroom {
        None => diagnostics.push("No maximum raw discharge temperature was supplied.".into()),
        Some(value) if value < 0.0 => diagnostics.push(
            "The raw compressor discharge exceeds its temperature limit upstream of any aftercooler.".into(),
        ),
        _ => {}
    }
    let aftercooler = match basis.aftercooler_target_temperature_k {
        None => AftercoolerScreen::NotSpecified,
        Some(target) => aftercooler(package, discharge, design_flow, target, &mut diagnostics)
            .map_or_else(
                |reason| AftercoolerScreen::Unavailable { reason },
                |heat_removed_w| AftercoolerScreen::Estimated { heat_removed_w },
            ),
    };

    Ok(CompressorSizing {
        basis,
        inlet_pressure_pa: suction.pressure_pa,
        inlet_temperature_k: suction.temperature_k,
        discharge_pressure_pa: discharge.pressure_pa,
        discharge_temperature_k: discharge.temperature_k,
        pressure_ratio: ratio,
        isentropic_efficiency: rotating.efficiency,
        inlet_molar_flow_mol_s: flow,
        design_molar_flow_mol_s: design_flow,
        inlet_actual_flow_m3_s: inlet_actual_flow,
        design_inlet_actual_flow_m3_s: design_actual_flow,
        operating_compressor_shaft_power_w: shaft_power,
        design_compressor_shaft_power_w: design_shaft_power,
        design_driver_shaft_load_w: design_driver_load,
        minimum_driver_nameplate_shaft_power_w: minimum_nameplate,
        discharge_temperature_headroom_k: headroom,
        aftercooler,
        diagnostics,
    })
}

fn gas_phase<'a>(
    state: &'a EquilibriumState,
    location: &str,
    diagnostics: &mut Vec<String>,
) -> Result<&'a EquilibriumPhase, &'static str> {
    let mut phases = state
        .phases
        .iter()
        .filter(|phase| phase.phase_fraction > 0.0);
    let Some(phase) = phases.next() else {
        return Err("The package did not return a populated phase.");
    };
    if phase.phase == Phase::Liquid || phases.next().is_some() {
        return Err("Sizing requires a single vapor or supercritical phase.");
    }
    if phase.state.validity == ValidityStatus::Extrapolated {
        return Err("The package flagged a phase as outside its declared model domain.");
    }
    if phase.state.validity == ValidityStatus::Unassessed {
        diagnostics.push(format!(
            "{location} phase validity is unassessed by the property package."
        ));
    }
    diagnostics.extend(
        state
            .diagnostics
            .iter()
            .map(|d| format!("{location} [{}] {}", d.code, d.message)),
    );
    Ok(phase)
}

fn aftercooler(
    package: &dyn FlowsheetPackage,
    discharge: &EquilibriumState,
    design_flow: f64,
    target: f64,
    diagnostics: &mut Vec<String>,
) -> Result<f64, String> {
    if target > discharge.temperature_k {
        return Err(
            "Target temperature exceeds raw discharge temperature and requires heating.".into(),
        );
    }
    if target == discharge.temperature_k {
        return Ok(0.0);
    }
    let cooled = package
        .tp(&discharge.mole_fractions, target, discharge.pressure_pa)
        .map_err(|error| {
            format!("Aftercooler target state unavailable from the active package: {error}")
        })?;
    gas_phase(&cooled, "Aftercooler outlet", diagnostics)?;
    let duty = design_flow * (discharge.enthalpy() - cooled.enthalpy());
    if !positive(duty) {
        return Err("The colder target did not yield positive finite heat removal.".into());
    }
    Ok(duty)
}
