//! Prescribed steady relief case with an ideal, choked gas nozzle (#184).

use property_packages::EquilibriumState;
use thermo_types::{MOLAR_GAS_CONSTANT, Phase, ValidityStatus};

use crate::engine::MaterialStream;
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional};
use crate::units::{CalcContext, UnitOutput};

// Three translational degrees of freedom give the classical monatomic limit.
const MAX_GAMMA: f64 = 5.0 / 3.0;
const MAX_IDEAL_Z_DEVIATION: f64 = 0.02;

/// A drawing or an explicitly enabled ideal choked-gas case.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ReliefValveSpec {
    /// Default for legacy drawings with no sizing basis.
    #[default]
    DrawingOnly,
    /// The inlet carries the prescribed relief load and stagnation conditions.
    ChokedIdealGas {
        /// Discharge receiver pressure, absolute Pa.
        back_pressure_pa: Option<f64>,
        /// Ideal-gas cp/cv, assumed constant over the nozzle expansion.
        heat_capacity_ratio: Option<f64>,
    },
}

/// Ideal nozzle estimate for the specified relief case.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReliefValveEstimate {
    /// Ideal sonic throat area for the prescribed flow, m².
    pub ideal_throat_area_m2: f64,
    /// Maximum absolute back pressure for ideal choking, Pa.
    pub critical_back_pressure_pa: f64,
}

impl ReliefValveSpec {
    pub(super) fn issues(self) -> Vec<SpecIssue> {
        let Self::ChokedIdealGas {
            back_pressure_pa,
            heat_capacity_ratio,
        } = self
        else {
            return vec![SpecIssue {
                field: "relief sizing basis",
                problem: SpecProblem::Missing,
            }];
        };
        let mut issues = Vec::new();
        check_optional(
            &mut issues,
            "absolute back pressure",
            back_pressure_pa,
            Sign::Positive,
        );
        const GAMMA_FIELD: &str = "ideal-gas heat capacity ratio (1 < cp/cv ≤ 5/3)";
        check_optional(&mut issues, GAMMA_FIELD, heat_capacity_ratio, Sign::Any);
        if heat_capacity_ratio.is_some_and(|k| k.is_finite() && (k <= 1.0 || k > MAX_GAMMA)) {
            issues.push(SpecIssue {
                field: GAMMA_FIELD,
                problem: SpecProblem::OutOfRange,
            });
        }
        issues
    }
}

pub(super) fn calculate(
    spec: ReliefValveSpec,
    inlet: &MaterialStream,
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    if let Some(issue) = spec.issues().first() {
        return Err(format!("{} {}", issue.field, issue.problem));
    }
    let ReliefValveSpec::ChokedIdealGas {
        back_pressure_pa: Some(back_pressure_pa),
        heat_capacity_ratio: Some(gamma),
    } = spec
    else {
        unreachable!("validated relief specification");
    };

    let flow = inlet.molar_flow_mol_s;
    if !flow.is_finite() || flow <= 0.0 {
        return Err(
            "relief sizing requires a finite, positive prescribed inlet relief load".into(),
        );
    }
    let state = inlet.state.as_ref().ok_or("relief inlet has no state")?;
    check_vapor(state, "inlet")?;
    if back_pressure_pa >= state.pressure_pa {
        return Err("relief back pressure must be below the absolute inlet pressure".into());
    }

    // NASA Glenn's perfect-gas isentropic ratios at Mach 1. log1p preserves
    // the pressure ratio as gamma approaches 1 from above.
    let delta = (gamma - 1.0) / 2.0;
    let critical_ratio = (-0.5 * gamma * (delta.ln_1p() / delta)).exp();
    let throat_pressure_pa = state.pressure_pa * critical_ratio;
    let throat_temperature_k = state.temperature_k / (1.0 + delta);
    if back_pressure_pa > throat_pressure_pa {
        return Err(format!(
            "subcritical relief flow is unsupported: back pressure exceeds the ideal choking limit of {throat_pressure_pa:.6e} Pa absolute"
        ));
    }

    let throat = ctx
        .tp(
            &state.mole_fractions,
            throat_temperature_k,
            throat_pressure_pa,
        )
        .map_err(|err| format!("relief ideal throat TP flash: {err}"))?;
    check_vapor(&throat, "ideal throat")?;

    // The sonic mass flux is rho* a*, with both properties on the ideal-gas
    // basis. The package supplies the composition's mass per mole.
    let mass_flow_kg_s = inlet.mass_flow_kg_s();
    let molar_mass = mass_flow_kg_s / flow;
    let gas_constant = MOLAR_GAS_CONSTANT / molar_mass;
    let mass_flux = throat_pressure_pa * (gamma / (gas_constant * throat_temperature_k)).sqrt();
    let area = mass_flow_kg_s / mass_flux;
    if !area.is_finite() || area <= 0.0 {
        return Err("relief sizing requires a finite, positive ideal throat area".into());
    }

    // The downstream flowsheet stream represents bulk equilibrium after the
    // jet dissipates, with negligible bulk kinetic and potential energy changes.
    let outlet = ctx
        .ph(&state.mole_fractions, back_pressure_pa, state.enthalpy())
        .map_err(|err| format!("relief discharge PH flash: {err}"))?;
    check_vapor(&outlet, "bulk discharge")?;

    let mut output = UnitOutput::new(
        vec![MaterialStream {
            molar_flow_mol_s: flow,
            state: Some(outlet),
        }],
        0.0,
        vec!["Ideal nozzle estimate for the prescribed relief case. Valve selection and certified capacity require a separate basis.".into()],
    );
    output.relief_valve = Some(ReliefValveEstimate {
        ideal_throat_area_m2: area,
        critical_back_pressure_pa: throat_pressure_pa,
    });
    Ok(output)
}

fn check_vapor(state: &EquilibriumState, location: &str) -> Result<(), String> {
    let phase = match state.phases.as_slice() {
        [phase] if phase.phase == Phase::Vapor && phase.phase_fraction > 0.0 => phase,
        _ => return Err(format!("relief {location} must be single-phase vapor")),
    };
    if phase.state.validity == ValidityStatus::Extrapolated {
        return Err(format!(
            "relief {location} uses extrapolated package properties"
        ));
    }
    let z = phase.state.compressibility;
    // An applicability screen, not a bound on the ideal-nozzle estimate's error.
    if !z.is_finite() || (z - 1.0).abs() > MAX_IDEAL_Z_DEVIATION {
        return Err(format!(
            "relief {location} requires gas compressibility Z within {MAX_IDEAL_Z_DEVIATION} of unity"
        ));
    }
    Ok(())
}
