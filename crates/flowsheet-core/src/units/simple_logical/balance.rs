//! Signed envelopes over the converged process calculation.

use std::collections::BTreeSet;

use crate::engine::{COMPONENT_TOLERANCE, SCALED_ENERGY_TOLERANCE};
use crate::{
    Balance, Calculation, Flowsheet, PortDirection, PortMedium, StreamId, UnitCalculation, UnitId,
    UnitKind, UnitSpec,
};

/// Balance specification (#215).
#[derive(Debug, Clone, PartialEq)]
pub enum BalanceSpec {
    /// Read-only signed references to solved results.
    Audit { references: Vec<AuditReference> },
    /// Close the signed total molar flow across a material-stream envelope.
    SolveTotalMolarFlow(super::BalanceSolveSpec),
    /// Old drawing-only block with an inlet and outlet, retained on reload.
    Legacy,
}

impl Default for BalanceSpec {
    fn default() -> Self {
        Self::Audit { references: vec![] }
    }
}

/// Direction across the audited envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditDirection {
    In,
    Out,
}

impl AuditDirection {
    fn sign(self) -> f64 {
        match self {
            Self::In => -1.0,
            Self::Out => 1.0,
        }
    }
}

/// A result to read without changing topology or consuming a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AuditSource {
    Material(StreamId),
    Energy(StreamId),
    /// Unit contributions based on positive inflow: unstreamed net duty,
    /// external material exchange, elevation work and net reaction generation.
    UnitTerms(UnitId),
}

impl AuditSource {
    /// Whether the topology contains a process result of the requested kind.
    pub fn is_available(self, fs: &Flowsheet) -> bool {
        match self {
            Self::Material(id) => fs.stream_medium(id) == Some(PortMedium::Material),
            Self::Energy(id) => fs.stream_medium(id) == Some(PortMedium::Energy),
            Self::UnitTerms(id) => fs.unit(id).is_some_and(|u| {
                !matches!(u.kind, UnitKind::Balance | UnitKind::Adjust)
                    && !u.kind.is_boundary()
                    && u.kind.calculation_status() == crate::CalculationStatus::Calculated
            }),
        }
    }
}

impl std::fmt::Display for AuditSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Material(id) => write!(f, "material stream {id}"),
            Self::Energy(id) => write!(f, "energy stream {id}"),
            Self::UnitTerms(id) => write!(f, "process terms of {id}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditReference {
    pub source: AuditSource,
    pub direction: AuditDirection,
}

impl BalanceSpec {
    /// Reads this group's specification from a unit.
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match spec {
            UnitSpec::SimpleLogical(super::SimpleLogicalSpec::Balance(spec)) => Some(spec),
            _ => None,
        }
    }

    /// Signed envelope references, if this is a configured mode.
    pub fn references(&self) -> &[AuditReference] {
        match self {
            Self::Audit { references } => references,
            Self::SolveTotalMolarFlow(solve) => &solve.references,
            Self::Legacy => &[],
        }
    }

    /// First invalid reference or the configuration needed for a legacy block.
    pub fn reference_error(&self, fs: &Flowsheet) -> Option<String> {
        if matches!(self, Self::Legacy) {
            return Some("disconnect the legacy ports and switch to Audit mode".into());
        }
        let mut seen = BTreeSet::new();
        for r in self.references() {
            if matches!(self, Self::SolveTotalMolarFlow(_))
                && !matches!(r.source, AuditSource::Material(_))
            {
                return Some(
                    "Total molar flow solve supports only material stream references".into(),
                );
            }
            if !seen.insert(r.source) {
                return Some(format!("duplicate balance reference to {}", r.source));
            }
            if !r.source.is_available(fs) {
                return Some(format!("unavailable balance reference to {}", r.source));
            }
        }
        None
    }
}

pub(crate) fn audit(
    fs: &Flowsheet,
    report: &Calculation,
    references: &[AuditReference],
    count: usize,
) -> Result<UnitCalculation, String> {
    let mut components = vec![0.0; count];
    let mut particles = crate::particles::ParticleBalance::default();
    let mut energy = 0.0;
    let mut flow_scale = 0.0;
    let mut energy_scale = 0.0;
    let mut thermal_scale = 0.0;
    let mut incompatible_reference = None;
    let mut flowing_particles = false;
    for r in references {
        let sign = r.direction.sign();
        let (flows, enthalpy) = match r.source {
            AuditSource::Material(id) => {
                let s = report
                    .streams
                    .get(&id)
                    .ok_or_else(|| format!("missing result for {id}"))?;
                particles.add(s, r.direction == AuditDirection::Out)?;
                flowing_particles |= s.has_flowing_particles();
                if s.molar_flow_mol_s > 0.0
                    && let Some(state) = &s.state
                    && let Err(e) = crate::particles::require_particle_carrier_reference(state)
                {
                    incompatible_reference = Some(format!("{id}: {e}"));
                }
                thermal_scale += s.thermal_scale_w();
                (s.component_flows_mol_s(count), s.enthalpy_flow_w())
            }
            AuditSource::Energy(id) => {
                let s = report
                    .energy_streams
                    .get(&id)
                    .ok_or_else(|| format!("missing result for {id}"))?;
                (vec![], s.duty_w)
            }
            AuditSource::UnitTerms(id) => {
                let u = fs.unit(id).expect("validated unit reference");
                let result = report
                    .units
                    .get(&id)
                    .ok_or_else(|| format!("missing result for {id}"))?;
                // Remove the duties represented by connected streams. The
                // audit counts those only when explicitly referenced.
                let mut duty = result.duty_w;
                if let Some(balance) = &result.balance {
                    duty -= balance.potential_energy_change_w;
                }
                for port in fs.unit_ports(u).energy {
                    if let Some(id) = port.stream {
                        let q = report
                            .energy_streams
                            .get(&id)
                            .ok_or_else(|| format!("missing result for {id}"))?
                            .duty_w;
                        duty -= match port.direction {
                            PortDirection::Inlet => q,
                            PortDirection::Outlet => -q,
                        };
                    }
                }
                let mut flows = vec![0.0; count];
                if let Some(exchange) = &result.material_exchange {
                    flows.copy_from_slice(&exchange.component_flows_mol_s);
                    duty += exchange.enthalpy_flow_w;
                }
                if let Some(reaction) = result.balance.as_ref().and_then(|b| b.reaction.as_ref()) {
                    for (n, generation) in flows.iter_mut().zip(&reaction.terms.generation_mol_s) {
                        *n += generation;
                    }
                    duty -= reaction.terms.standard_reaction_enthalpy_w;
                }
                (flows, duty)
            }
        };
        for (residual, flow) in components.iter_mut().zip(flows) {
            *residual += sign * flow;
            flow_scale += flow.abs();
        }
        energy += sign * enthalpy;
        energy_scale += enthalpy.abs();
    }
    if flowing_particles && let Some(message) = incompatible_reference {
        return Err(message);
    }
    let max_scaled = components
        .iter()
        .map(|n| n.abs() / flow_scale.max(f64::MIN_POSITIVE))
        .fold(0.0_f64, f64::max);
    let scaled_energy = energy / energy_scale.max(thermal_scale).max(1.0);
    let (particle_residuals, max_scaled_particle_residual) = particles.finish()?;
    if components.iter().any(|n| !n.is_finite())
        || [energy, energy_scale, thermal_scale, flow_scale]
            .iter()
            .any(|v| !v.is_finite())
    {
        return Err("nonfinite balance audit term or residual".into());
    }
    let mut warnings = vec![];
    if max_scaled > COMPONENT_TOLERANCE || scaled_energy.abs() > SCALED_ENERGY_TOLERANCE {
        warnings
            .push("Balance audit failed to close within component and energy tolerances.".into());
    }
    if max_scaled_particle_residual > COMPONENT_TOLERANCE {
        warnings.push(
            "Balance audit failed to close dry class or retained-liquid mass within tolerance."
                .into(),
        );
    }
    Ok(UnitCalculation {
        balance: Some(Balance {
            particle_reaction: None,
            component_residuals_mol_s: components,
            max_scaled_component_residual: max_scaled,
            particle_residuals,
            max_scaled_particle_residual,
            energy_residual_w: energy,
            scaled_energy_residual: scaled_energy,
            potential_energy_change_w: 0.0,
            reaction: None,
        }),
        warnings,
        ..Default::default()
    })
}
