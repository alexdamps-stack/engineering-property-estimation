//! Adiabatic constant-bore pipe with specified Darcy friction (#183).

use std::f64::consts::PI;

use property_packages::{EquilibriumPhase, EquilibriumState};
use thermo_types::{MOLAR_GAS_CONSTANT, Phase, ValidityStatus};

use crate::engine::{MaterialStream, empty};
use crate::numerics::integrate;
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional, check_value};
use crate::units::rotating::STANDARD_GRAVITY_M_S2;
use crate::units::{CalcContext, UnitOutput};

const MAX_RELATIVE_DENSITY_CHANGE: f64 = 0.05;
const MAX_GAS_MACH: f64 = 0.2;
const MAX_HOMOGENEOUS_INERTIA: f64 = 0.04;

/// Hydraulic and thermodynamic assumptions of the segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PipeFlowModel {
    /// Constant hydraulic density and negligible change in kinetic energy.
    IncompressibleLiquid {
        /// Hydraulic density in kg/m³. If unset, use the package's
        /// engineering liquid density at the inlet.
        reference_density_kg_m3: Option<f64>,
    },
    /// Variable package vapor density, with acceleration neglected in
    /// momentum and kinetic energy changes neglected in the energy balance.
    LowMachGas,
    /// Package vapor–liquid equilibrium with equal phase velocities and
    /// negligible acceleration and change in kinetic energy.
    HomogeneousVaporLiquid,
}

impl Default for PipeFlowModel {
    fn default() -> Self {
        Self::IncompressibleLiquid {
            reference_density_kg_m3: None,
        }
    }
}

/// A steady, adiabatic, full, constant-diameter pipe at uniform grade.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PipeSegmentSpec {
    pub flow_model: PipeFlowModel,
    /// Length along the pipe in m.
    pub length_m: Option<f64>,
    /// Inside diameter in m.
    pub inside_diameter_m: Option<f64>,
    /// Dimensionless Darcy friction factor at the operating flow.
    pub darcy_friction_factor: Option<f64>,
    /// Outlet minus inlet elevation in m.
    pub elevation_change_m: f64,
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
        if let PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3: Some(density),
        } = self.flow_model
        {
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
    let mass_flow = inlet.mass_flow_kg_s();
    if !mass_flow.is_finite() || mass_flow <= 0.0 {
        return Err("pipe segment requires a finite, positive inlet mass flow".into());
    }
    let diameter = spec.inside_diameter_m.expect("validated diameter");
    let length = spec.length_m.expect("validated length");
    let friction_factor = spec.darcy_friction_factor.expect("validated Darcy factor");
    let area = PI / 4.0 * diameter.powi(2);
    let friction_length_ratio = friction_factor * (length / diameter);
    let elevation_energy = STANDARD_GRAVITY_M_S2 * spec.elevation_change_m;
    let potential_energy_change_w = mass_flow * elevation_energy;
    let enthalpy_change = -potential_energy_change_w / flow;
    let outlet = match spec.flow_model {
        PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3,
        } => {
            let liquid = liquid_phase(state, "inlet")?;
            let density = match reference_density_kg_m3 {
                Some(density) => density,
                None => engineering_density(liquid, "inlet", ctx)?,
            };
            let velocity = mass_flow / density / area;
            if !area.is_finite() || !velocity.is_finite() || velocity <= 0.0 {
                return Err(
                    "pipe segment requires a finite bore area and positive finite velocity".into(),
                );
            }
            let friction_drop = friction_length_ratio * (0.5 * density * velocity.powi(2));
            let pressure = state.pressure_pa - friction_drop - density * elevation_energy;
            if !pressure.is_finite() || pressure <= 0.0 {
                return Err(
                    "pipe segment requires a finite, positive absolute outlet pressure".into(),
                );
            }
            let outlet = flash_at(state, pressure, enthalpy_change, "pipe outlet", ctx)?;
            let outlet_liquid = liquid_phase(&outlet, "outlet")?;
            check_density_change(
                liquid.state.mass_density,
                outlet_liquid.state.mass_density,
                "thermodynamic",
            )?;
            if reference_density_kg_m3.is_none() {
                check_density_change(
                    density,
                    engineering_density(outlet_liquid, "outlet", ctx)?,
                    "engineering",
                )?;
            }
            outlet
        }
        model @ (PipeFlowModel::LowMachGas | PipeFlowModel::HomogeneousVaporLiquid) => {
            variable_density_outlet(
                model,
                state,
                mass_flow / area,
                friction_length_ratio,
                elevation_energy,
                enthalpy_change,
                ctx,
            )?
        }
    };

    let mut result = UnitOutput::new(
        vec![MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: flow,
            state: Some(outlet),
        }],
        0.0,
        vec![],
    );
    result.potential_energy_change_w = potential_energy_change_w;
    Ok(result)
}

fn flash_at(
    inlet: &EquilibriumState,
    pressure: f64,
    enthalpy_change: f64,
    location: &str,
    ctx: &CalcContext,
) -> Result<EquilibriumState, String> {
    if !pressure.is_finite() || pressure <= 0.0 {
        return Err(format!(
            "{location} requires a finite, positive absolute pressure"
        ));
    }
    let enthalpy = inlet.enthalpy() + enthalpy_change;
    if !enthalpy.is_finite() {
        return Err(format!("{location} requires finite enthalpy"));
    }
    if pressure == inlet.pressure_pa && enthalpy_change == 0.0 {
        Ok(inlet.clone())
    } else {
        ctx.ph(&inlet.mole_fractions, pressure, enthalpy)
            .map_err(|err| format!("{location} PH flash: {err}"))
    }
}

fn variable_density_outlet(
    model: PipeFlowModel,
    inlet: &EquilibriumState,
    mass_flux: f64,
    friction_length_ratio: f64,
    elevation_energy: f64,
    enthalpy_change: f64,
    ctx: &CalcContext,
) -> Result<EquilibriumState, String> {
    let pipe = match model {
        PipeFlowModel::LowMachGas => "gas pipe",
        PipeFlowModel::HomogeneousVaporLiquid => "vapor–liquid pipe",
        PipeFlowModel::IncompressibleLiquid { .. } => unreachable!("constant-density pipe"),
    };
    if !mass_flux.is_finite() || mass_flux <= 0.0 || !friction_length_ratio.is_finite() {
        return Err(format!(
            "{pipe} requires finite positive mass flux and finite fL/D"
        ));
    }
    let temperature_interval = ctx.package().temperature_interval();
    let density_at = |state: &EquilibriumState, location: &str| match model {
        PipeFlowModel::LowMachGas => gas_density(state, mass_flux, temperature_interval, location),
        PipeFlowModel::HomogeneousVaporLiquid => {
            homogeneous_density(state, mass_flux, temperature_interval, location, ctx)
        }
        PipeFlowModel::IncompressibleLiquid { .. } => unreachable!("constant-density pipe"),
    };
    let p_in = inlet.pressure_pa;
    if !p_in.is_finite() || p_in <= 0.0 {
        return Err(format!(
            "{pipe} inlet requires finite positive absolute pressure"
        ));
    }
    let inlet_density = density_at(inlet, &format!("{pipe} inlet"))?;
    if friction_length_ratio == 0.0 && elevation_energy == 0.0 {
        return Ok(inlet.clone());
    }

    // Integrate p/p_in over x/L. In the steady 1-D momentum equation
    // (Chapman et al., DOE report 861668, eq. A.2.2), omit the acceleration
    // term and convert Fanning friction to Darcy. Density comes from the
    // package at h(x) = h_in - M g dz (x/L), with negligible kinetic energy change.
    let mut last_rejected_state = None;
    let points = integrate(
        |fraction, p| {
            let location = format!("{pipe} at {:.4}% of length", 100.0 * fraction);
            let density = if fraction == 0.0 {
                Ok(inlet_density)
            } else {
                flash_at(
                    inlet,
                    p[0] * p_in,
                    fraction * enthalpy_change,
                    &location,
                    ctx,
                )
                .map_err(|error| match model {
                    PipeFlowModel::HomogeneousVaporLiquid => format!(
                        "{error}. Phase appearance and disappearance are outside this model."
                    ),
                    _ => error,
                })
                .and_then(|state| density_at(&state, &location))
            };
            match density {
                Ok(rho) => {
                    let velocity = mass_flux / rho;
                    let gradient = -(rho / p_in)
                        * (elevation_energy + 0.5 * friction_length_ratio * velocity.powi(2));
                    Ok(vec![gradient])
                }
                Err(err) => {
                    last_rejected_state = Some(err.clone());
                    Err(err)
                }
            }
        },
        0.0,
        1.0,
        vec![1.0],
        1e-8,
        &[1e-10],
        256,
    )
    .map_err(|err| match last_rejected_state {
        Some(state) => {
            format!("{pipe} pressure integration failed: {err}. Last rejected state: {state}")
        }
        None => format!("{pipe} pressure integration failed: {err}"),
    })?;
    let pressure = points.last().expect("integration has a final point").1[0] * p_in;
    let location = format!("{pipe} outlet");
    let outlet = flash_at(inlet, pressure, enthalpy_change, &location, ctx)?;
    density_at(&outlet, &location)?;
    Ok(outlet)
}

fn homogeneous_density(
    state: &EquilibriumState,
    mass_flux: f64,
    temperature_interval: [f64; 2],
    location: &str,
    ctx: &CalcContext,
) -> Result<f64, String> {
    let (specific_volume, molar_volume) =
        homogeneous_volumes(state, temperature_interval, location)?;
    let p = state.pressure_pa;
    let dp = p * 1e-5;
    let dh = MOLAR_GAS_CONSTANT * state.temperature_k * 1e-5;
    let probe = |pressure, enthalpy_change| {
        let trial =
            flash_at(state, pressure, enthalpy_change, location, ctx).map_err(|error| {
                format!(
                    "{error}. The homogeneous inertia check needs two-phase PH derivatives. Phase appearance and disappearance are outside this model."
                )
            })?;
        homogeneous_volumes(&trial, temperature_interval, location).map(|(v, _)| v)
    };
    // With equal velocities, momentum flux includes G² v. The omitted
    // acceleration is G² dv/dx and the omitted kinetic energy change is
    // G² v dv/dx per unit mass. Check both PH derivatives separately to
    // bound their coefficients without relying on cancellation.
    let dv_dp = (probe(p + dp, 0.0)? - probe(p - dp, 0.0)?) / (2.0 * dp);
    let dv_dh = (probe(p, dh)? - probe(p, -dh)?) / (2.0 * dh);
    let enthalpy_contribution = molar_volume * dv_dh;
    let inertia = mass_flux.powi(2) * (dv_dp.abs() + enthalpy_contribution.abs());
    if !inertia.is_finite() || dv_dp + enthalpy_contribution >= 0.0 {
        return Err(format!(
            "{location} requires a finite, positive equilibrium compressibility"
        ));
    }
    if inertia > MAX_HOMOGENEOUS_INERTIA {
        return Err(format!(
            "{location} exceeds the {MAX_HOMOGENEOUS_INERTIA} homogeneous inertia limit"
        ));
    }
    Ok(specific_volume.recip())
}

/// Specific (m³/kg) and molar (m³/mol) equilibrium mixture volumes.
fn homogeneous_volumes(
    state: &EquilibriumState,
    [t_min, t_max]: [f64; 2],
    location: &str,
) -> Result<(f64, f64), String> {
    let (liquid, vapor) = match state.phases.as_slice() {
        [a, b] if a.phase == Phase::Liquid && b.phase == Phase::Vapor => (a, b),
        [a, b] if b.phase == Phase::Liquid && a.phase == Phase::Vapor => (b, a),
        _ => {
            return Err(format!(
                "{location} requires one vapor and one liquid phase. Phase appearance and disappearance are outside this model."
            ));
        }
    };
    if !(t_min..=t_max).contains(&state.temperature_k)
        || [liquid, vapor].iter().any(|phase| {
            phase.state.validity == ValidityStatus::Extrapolated
                || ![
                    phase.phase_fraction,
                    phase.state.molar_volume,
                    phase.state.mass_density,
                ]
                .into_iter()
                .all(|value| value.is_finite() && value > 0.0)
        })
        || liquid.state.mass_density <= vapor.state.mass_density
    {
        return Err(format!(
            "{location} requires valid equilibrium phases with positive holdup and a denser liquid"
        ));
    }
    // Lee et al. (2017), eq. (17): add phase volumes and masses.
    // The package returns mole fractions of phases, whereas quality is mass-based.
    let liquid_volume = liquid.phase_fraction * liquid.state.molar_volume;
    let vapor_volume = vapor.phase_fraction * vapor.state.molar_volume;
    let molar_volume = liquid_volume + vapor_volume;
    let molar_mass =
        liquid_volume * liquid.state.mass_density + vapor_volume * vapor.state.mass_density;
    let specific_volume = molar_volume / molar_mass;
    if !specific_volume.is_finite() || specific_volume <= 0.0 {
        return Err(format!(
            "{location} requires finite positive mixture specific volume"
        ));
    }
    Ok((specific_volume, molar_volume))
}

fn gas_density(
    state: &EquilibriumState,
    mass_flux: f64,
    [t_min, t_max]: [f64; 2],
    location: &str,
) -> Result<f64, String> {
    let [phase] = state.phases.as_slice() else {
        return Err(format!("{location} must be a single vapor phase"));
    };
    if phase.phase != Phase::Vapor || phase.phase_fraction != 1.0 {
        return Err(format!("{location} must be a single vapor phase"));
    }
    let gas = &phase.state;
    // Cubic and NRTL-IG vapor properties leave model qualification unassessed.
    // Use the package's computational envelope and reject explicit extrapolation.
    if gas.validity == ValidityStatus::Extrapolated
        || !(t_min..=t_max).contains(&state.temperature_k)
    {
        return Err(format!(
            "{location} is outside the package's computational domain"
        ));
    }
    if !(0.8..=1.2).contains(&gas.compressibility) {
        return Err(format!(
            "{location} requires vapor compressibility Z between 0.8 and 1.2"
        ));
    }
    let rho = gas.mass_density;
    let velocity = mass_flux / rho;
    if !rho.is_finite() || rho <= 0.0 || !velocity.is_finite() || velocity <= 0.0 {
        return Err(format!(
            "{location} requires finite positive vapor density and velocity"
        ));
    }
    let sound = gas
        .speed_of_sound
        .filter(|sound| sound.is_finite() && *sound > 0.0)
        .ok_or_else(|| format!("{location} requires a positive package vapor speed of sound"))?;
    if velocity / sound > MAX_GAS_MACH {
        return Err(format!(
            "{location} exceeds the Mach {MAX_GAS_MACH} limit for the low-Mach gas model"
        ));
    }
    Ok(rho)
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
