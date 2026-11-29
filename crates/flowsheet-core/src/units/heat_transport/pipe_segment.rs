//! Adiabatic constant-bore pipe with specified Darcy friction (#183).

use std::f64::consts::PI;

use property_packages::{EquilibriumPhase, EquilibriumState};
use thermo_types::{Phase, ValidityStatus};

use crate::engine::{MaterialStream, empty};
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional, check_value};
use crate::units::rotating::STANDARD_GRAVITY_M_S2;
use crate::units::{CalcContext, UnitOutput};

const MAX_RELATIVE_DENSITY_CHANGE: f64 = 0.05;

/// A steady, full, constant-diameter pipe carrying one liquid phase.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PipeSegmentSpec {
    /// Length along the pipe in m.
    pub length_m: Option<f64>,
    /// Inside diameter in m.
    pub inside_diameter_m: Option<f64>,
    /// Dimensionless Darcy friction factor at the operating flow.
    pub darcy_friction_factor: Option<f64>,
    /// Outlet minus inlet elevation in m.
    pub elevation_change_m: f64,
    /// Explicit constant hydraulic density in kg/m³. If unset, use the
    /// package's engineering liquid density at the inlet.
    pub reference_density_kg_m3: Option<f64>,
}

impl PipeSegmentSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_optional(&mut issues, "pipe length", self.length_m, Sign::Positive);
        check_optional(
            &mut issues,
            "inside diameter",
            self.inside_diameter_m,
            Sign::Positive,
        );
        check_optional(
            &mut issues,
            "Darcy friction factor",
            self.darcy_friction_factor,
            Sign::NonNegative,
        );
        check_value(
            &mut issues,
            "elevation change",
            self.elevation_change_m,
            Sign::Any,
        );
        if self.length_m.is_some_and(|length| {
            length.is_finite() && length > 0.0 && self.elevation_change_m.abs() > length
        }) {
            issues.push(SpecIssue {
                field: "absolute elevation change relative to pipe length",
                problem: SpecProblem::OutOfRange,
            });
        }
        if let Some(density) = self.reference_density_kg_m3 {
            check_value(&mut issues, "reference density", density, Sign::Positive);
        }
        issues
    }
}

pub(super) fn calculate(
    spec: &PipeSegmentSpec,
    inlet: &MaterialStream,
    energy: &[Option<f64>],
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    if let Some(issue) = spec.issues().first() {
        return Err(format!("{} {}", issue.field, issue.problem));
    }
    if energy.first().copied().flatten().is_some_and(|q| q != 0.0) {
        return Err("adiabatic pipe segment cannot accept nonzero heat duty".into());
    }
    let flow = inlet.molar_flow_mol_s;
    if !flow.is_finite() || flow < 0.0 {
        return Err("pipe segment requires finite, nonnegative inlet flow".into());
    }
    if flow == 0.0 {
        return Ok(UnitOutput::new(
            vec![empty()],
            0.0,
            vec!["Zero inlet flow: the pipe outlet is empty.".into()],
        ));
    }

    let state = inlet
        .state
        .as_ref()
        .ok_or("pipe inlet has no thermodynamic state")?;
    let liquid = liquid_phase(state, "inlet")?;
    let density = match spec.reference_density_kg_m3 {
        Some(density) => density,
        None => engineering_density(liquid, "inlet", ctx)?,
    };
    let mass_flow = inlet.mass_flow_kg_s();
    if !mass_flow.is_finite() || mass_flow <= 0.0 {
        return Err("pipe segment requires a finite, positive inlet mass flow".into());
    }
    let diameter = spec.inside_diameter_m.expect("validated diameter");
    let length = spec.length_m.expect("validated length");
    let friction_factor = spec.darcy_friction_factor.expect("validated Darcy factor");
    let area = PI / 4.0 * diameter.powi(2);
    let velocity = mass_flow / density / area;
    if !area.is_finite() || !velocity.is_finite() || velocity <= 0.0 {
        return Err("pipe segment requires a finite bore area and positive finite velocity".into());
    }
    let friction_drop = friction_factor * (length / diameter) * (0.5 * density * velocity.powi(2));
    let elevation_energy = STANDARD_GRAVITY_M_S2 * spec.elevation_change_m;
    let pressure = state.pressure_pa - friction_drop - density * elevation_energy;
    if !pressure.is_finite() || pressure <= 0.0 {
        return Err("pipe segment requires a finite, positive absolute outlet pressure".into());
    }

    let potential_energy_change_w = mass_flow * elevation_energy;
    let enthalpy = state.enthalpy() - potential_energy_change_w / flow;
    if !enthalpy.is_finite() {
        return Err("pipe segment requires finite outlet enthalpy".into());
    }
    let outlet = if pressure == state.pressure_pa && elevation_energy == 0.0 {
        state.clone()
    } else {
        ctx.ph(&state.mole_fractions, pressure, enthalpy)
            .map_err(|err| format!("pipe outlet PH flash: {err}"))?
    };
    let outlet_liquid = liquid_phase(&outlet, "outlet")?;
    check_density_change(
        liquid.state.mass_density,
        outlet_liquid.state.mass_density,
        "thermodynamic",
    )?;
    if spec.reference_density_kg_m3.is_none() {
        check_density_change(
            density,
            engineering_density(outlet_liquid, "outlet", ctx)?,
            "engineering",
        )?;
    }

    let mut result = UnitOutput::new(
        vec![MaterialStream {
            molar_flow_mol_s: flow,
            state: Some(outlet),
        }],
        0.0,
        vec![],
    );
    result.potential_energy_change_w = potential_energy_change_w;
    Ok(result)
}

fn liquid_phase<'a>(
    state: &'a EquilibriumState,
    end: &str,
) -> Result<&'a EquilibriumPhase, String> {
    match state.phases.as_slice() {
        [phase] if phase.phase == Phase::Liquid && phase.phase_fraction > 0.0 => Ok(phase),
        _ => Err(format!("pipe {end} must be a single liquid phase")),
    }
}

fn engineering_density(
    phase: &EquilibriumPhase,
    end: &str,
    ctx: &CalcContext,
) -> Result<f64, String> {
    let property = ctx
        .package()
        .engineering_liquid_density(
            &phase.composition,
            phase.state.temperature_k,
            phase.state.pressure_pa,
        )
        .map_err(|err| {
            format!(
                "pipe {end} engineering liquid density: {err}. Supply a reference density for a qualified incompressible liquid."
            )
        })?;
    if property.validity != ValidityStatus::WithinDeclaredDomain {
        return Err(format!(
            "pipe {end} engineering liquid density is outside its qualified domain"
        ));
    }
    Ok(property.mass_density)
}

fn check_density_change(inlet: f64, outlet: f64, basis: &str) -> Result<(), String> {
    let change = (outlet / inlet - 1.0).abs();
    if inlet <= 0.0 || outlet <= 0.0 || !change.is_finite() || change > MAX_RELATIVE_DENSITY_CHANGE
    {
        return Err(format!(
            "pipe segment requires valid {basis} liquid densities with at most 5% change between endpoints"
        ));
    }
    Ok(())
}
