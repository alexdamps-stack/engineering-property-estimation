//! Steady-state three-phase separator and liquid-liquid decanter.

use property_packages::{EquilibriumState, PhaseRole};
use thermo_types::Phase;

use crate::engine::{MaterialStream, empty};
use crate::unit::{SeparatorThermal, Sign, SpecIssue, check_optional, check_value};
use crate::units::{CalcContext, UnitOutput};

use super::ThreePhaseSeparatorSizingSpec;

/// Thermal mode and pressure loss of a multiphase flash vessel.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiphaseSeparatorSpec {
    /// Adiabatic, specified outlet temperature, or specified signed duty.
    pub thermal: SeparatorThermal,
    /// Pressure loss in Pa, subtracted from the inlet absolute pressure.
    pub pressure_drop_pa: f64,
    /// Optional post-flash FEL basis for the three-phase separator.
    pub sizing: Option<ThreePhaseSeparatorSizingSpec>,
}

impl Default for MultiphaseSeparatorSpec {
    fn default() -> Self {
        Self {
            thermal: SeparatorThermal::Adiabatic,
            pressure_drop_pa: 0.0,
            sizing: None,
        }
    }
}

impl MultiphaseSeparatorSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_value(
            &mut issues,
            "pressure drop",
            self.pressure_drop_pa,
            Sign::NonNegative,
        );
        match self.thermal {
            SeparatorThermal::Adiabatic => {}
            SeparatorThermal::OutletTemperature(t) => {
                check_optional(&mut issues, "outlet temperature", t, Sign::Positive);
            }
            SeparatorThermal::Duty(q) => check_optional(&mut issues, "duty", q, Sign::Any),
        }
        issues
    }
}

pub(super) fn calculate(
    spec: &MultiphaseSeparatorSpec,
    inputs: &[MaterialStream],
    ctx: &CalcContext<'_>,
    vapor_outlet: bool,
) -> Result<UnitOutput, String> {
    let inlet = &inputs[0];
    let n = inlet.molar_flow_mol_s;
    let liquid_offset = usize::from(vapor_outlet);
    let mut outlets = vec![empty(); liquid_offset + 2];
    if n == 0.0 {
        return Ok(UnitOutput::new(
            outlets,
            0.0,
            vec!["Zero inlet flow: the vessel outlets are empty and no duty is applied.".into()],
        ));
    }

    let state = inlet
        .state
        .as_ref()
        .ok_or("vessel inlet has no thermodynamic state")?;
    let p = state.pressure_pa - spec.pressure_drop_pa;
    if !p.is_finite() || p <= 0.0 {
        return Err("pressure drop leaves nonpositive absolute outlet pressure".into());
    }
    let z = &state.mole_fractions;
    let h = state.enthalpy();
    let (flash, duty) = match spec.thermal {
        SeparatorThermal::Adiabatic => (ctx.vlle_ph(z, p, h)?, 0.0),
        SeparatorThermal::Duty(Some(q)) => (ctx.vlle_ph(z, p, h + q / n)?, q),
        SeparatorThermal::OutletTemperature(Some(t)) => {
            let flash = ctx.vlle(z, t, p)?;
            let q = n * (flash.state.enthalpy() - h);
            (flash, q)
        }
        _ => return Err("missing vessel thermal specification".into()),
    };

    let mut warnings = Vec::new();
    for (phase, role) in flash.state.phases.iter().zip(flash.roles) {
        if phase.phase_fraction == 0.0 {
            continue;
        }
        let index = match (role, phase.phase) {
            (_, Phase::Supercritical) if !vapor_outlet => {
                return Err(
                    "a supercritical phase forms in the decanter; use a three-phase separator"
                        .into(),
                );
            }
            (PhaseRole::Vapor, _) if !vapor_outlet => {
                return Err("vapor forms in the decanter; use a three-phase separator".into());
            }
            (_, Phase::Supercritical) => {
                warnings.push(
                    "Single supercritical fluid routed to the vapor outlet; phase label retained."
                        .into(),
                );
                0
            }
            (PhaseRole::Vapor, _) => 0,
            (PhaseRole::Liquid | PhaseRole::LightLiquid, _) => liquid_offset,
            (PhaseRole::HeavyLiquid, _) => liquid_offset + 1,
        };
        let mut single = phase.clone();
        single.phase_fraction = 1.0;
        outlets[index] = MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: n * phase.phase_fraction,
            state: Some(EquilibriumState {
                mole_fractions: phase.composition.clone(),
                phases: vec![single],
                ..flash.state.clone()
            }),
        };
    }
    Ok(UnitOutput::new(outlets, duty, warnings))
}
