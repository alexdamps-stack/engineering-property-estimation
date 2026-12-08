//! FEL-1/FEL-2 screening of a single control-valve liquid operating case.

use flowsheet_core::{Calculation, MaterialStream, PortRef, UnitKind};
use property_packages::{EquilibriumPhase, FlowsheetPackage, SaturationKind};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use crate::{EngineeringDensityResult, PreparedPackage, Project, ResultSet};

const WATER_REFERENCE_DENSITY_KG_M3: f64 = 999.0;
const KV_PER_CV: f64 = 0.865;
const MAX_DENSITY_CHANGE_FRACTION: f64 = 0.05;

/// User-supplied basis for a line-sized valve with no attached fittings.
/// The service must be turbulent and effectively incompressible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlValveSizingBasis {
    /// Source and applicability of the factors and turbulent-flow assumption.
    pub reference: String,
    /// Lower bound on the candidate's liquid pressure recovery factor, F_L.
    pub liquid_pressure_recovery_factor: f64,
    /// Lower bound on incipient cavitation ratio x_Fz for the proposed service.
    pub incipient_cavitation_ratio: f64,
    /// Fraction of solved flow added to obtain design flow, finite and >= 0.
    pub flow_margin_fraction: f64,
    /// Reserve subtracted from the limiting differential pressure, Pa.
    pub pressure_margin_pa: f64,
}

impl ControlValveSizingBasis {
    pub(crate) fn numbers(&self) -> [f64; 4] {
        [
            self.liquid_pressure_recovery_factor,
            self.incipient_cavitation_ratio,
            self.flow_margin_fraction,
            self.pressure_margin_pa,
        ]
    }

    fn validate(&self) -> Result<(), ControlValveSizingIssue> {
        let [recovery, cavitation, flow, pressure] = self.numbers();
        if self.reference.trim().is_empty() {
            return Err(issue(
                IssueKind::InvalidBasis,
                "Provide a reference for the sizing basis.",
            ));
        }
        for (factor, name) in [
            (recovery, "liquid pressure recovery factor"),
            (cavitation, "incipient cavitation ratio"),
        ] {
            if !(factor > 0.0 && factor <= 1.0) {
                return Err(issue(
                    IssueKind::InvalidBasis,
                    format!("{name} must be in (0, 1]."),
                ));
            }
        }
        if [flow, pressure]
            .into_iter()
            .any(|v| !v.is_finite() || v < 0.0)
        {
            return Err(issue(
                IssueKind::InvalidBasis,
                "Flow and pressure margins must be finite and nonnegative.",
            ));
        }
        Ok(())
    }
}

/// A control-valve sizing attempt on a successful pressure let-down solve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlValveSizingResult {
    /// Snapshot of the input basis, omitted only if a number was non-finite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<ControlValveSizingBasis>,
    pub outcome: Result<ControlValveEstimate, ControlValveSizingIssue>,
}

/// Required flow coefficient for turbulent, nonflashing liquid service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlValveEstimate {
    pub inlet_pressure_pa: f64,
    pub outlet_pressure_pa: f64,
    pub inlet_bubble_pressure_pa: f64,
    pub outlet_bubble_pressure_pa: f64,
    pub pressure_drop_pa: f64,
    pub conservative_choke_limit_pa: f64,
    pub incipient_cavitation_limit_pa: f64,
    pub allowable_pressure_drop_pa: f64,
    pub inlet_density: EngineeringDensityResult,
    pub outlet_density: EngineeringDensityResult,
    pub operating_flow_m3_s: f64,
    pub design_flow_m3_s: f64,
    /// Required operating K_v, m³/h of reference water at a drop of 1 bar.
    pub operating_kv_m3_h: f64,
    /// Required design K_v, m³/h of reference water at a drop of 1 bar.
    pub design_kv_m3_h: f64,
    /// Required design C_v, US gal/min of reference water at a drop of 1 psi.
    pub design_cv_us_gpm: f64,
}

impl ControlValveEstimate {
    pub(crate) fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.inlet_pressure_pa,
            self.outlet_pressure_pa,
            self.inlet_bubble_pressure_pa,
            self.outlet_bubble_pressure_pa,
            self.pressure_drop_pa,
            self.conservative_choke_limit_pa,
            self.incipient_cavitation_limit_pa,
            self.allowable_pressure_drop_pa,
            self.operating_flow_m3_s,
            self.design_flow_m3_s,
            self.operating_kv_m3_h,
            self.design_kv_m3_h,
            self.design_cv_us_gpm,
        ]
        .into_iter()
        .chain(self.inlet_density.density_kg_m3)
        .chain(self.outlet_density.density_kg_m3)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlValveSizingIssue {
    pub kind: ControlValveSizingIssueKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlValveSizingIssueKind {
    InvalidBasis,
    MissingData,
    OutsideDomain,
    PropertyEvaluationFailed,
    NumericalRange,
}

use ControlValveSizingIssueKind as IssueKind;

fn issue(kind: IssueKind, message: impl Into<String>) -> ControlValveSizingIssue {
    ControlValveSizingIssue {
        kind,
        message: message.into(),
    }
}

fn property_issue(property: &str, error: CalculationError) -> ControlValveSizingIssue {
    let kind = match error {
        CalculationError::UnsupportedCapability(_) | CalculationError::MissingParameter(_) => {
            IssueKind::MissingData
        }
        CalculationError::OutsideValidityDomain(_) => IssueKind::OutsideDomain,
        _ => IssueKind::PropertyEvaluationFailed,
    };
    issue(kind, format!("{property}: {error}"))
}

pub(crate) fn attach_results(
    results: &mut ResultSet,
    project: &Project,
    calc: &Calculation,
    package: &PreparedPackage,
    alternate: Option<&PreparedPackage>,
) {
    for (&id, basis) in &project.control_valve_sizing {
        if !project
            .flowsheet
            .unit(id)
            .is_some_and(|unit| unit.kind == UnitKind::Valve)
        {
            continue;
        }
        let Some(result) = results.units.get_mut(&id) else {
            continue;
        };
        let stream = |port| {
            let connection = project.flowsheet.stream_at(PortRef::new(id, port))?;
            calc.streams.get(&connection.id)
        };
        let sizing_package = alternate
            .filter(|_| calc.unit_uses_alternate_package(id))
            .unwrap_or(package);
        result.control_valve_sizing = Some(assess(
            basis,
            stream(0),
            stream(1),
            sizing_package.package(),
        ));
    }
}

fn assess(
    basis: &ControlValveSizingBasis,
    inlet: Option<&MaterialStream>,
    outlet: Option<&MaterialStream>,
    package: &dyn FlowsheetPackage,
) -> ControlValveSizingResult {
    ControlValveSizingResult {
        basis: basis
            .numbers()
            .into_iter()
            .all(f64::is_finite)
            .then(|| basis.clone()),
        outcome: estimate(basis, inlet, outlet, package),
    }
}

fn estimate(
    basis: &ControlValveSizingBasis,
    inlet: Option<&MaterialStream>,
    outlet: Option<&MaterialStream>,
    package: &dyn FlowsheetPackage,
) -> Result<ControlValveEstimate, ControlValveSizingIssue> {
    basis.validate()?;
    let (Some(inlet), Some(outlet)) = (inlet, outlet) else {
        return Err(issue(
            IssueKind::MissingData,
            "Sizing requires a solved inlet and outlet.",
        ));
    };
    let liquid_in = single_liquid(inlet, "inlet")?;
    let liquid_out = single_liquid(outlet, "outlet")?;
    let p1 = liquid_in.state.pressure_pa;
    let p2 = liquid_out.state.pressure_pa;
    let dp = p1 - p2;
    if !(p1.is_finite() && p2 > 0.0 && dp > 0.0) {
        return Err(issue(
            IssueKind::OutsideDomain,
            "Sizing requires positive absolute pressures and a positive valve pressure drop.",
        ));
    }

    let bubble = |phase: &EquilibriumPhase, end: &str| {
        let property = format!("Valve {end} bubble pressure");
        let point = package
            .saturation_pressure(
                &phase.composition,
                phase.state.temperature_k,
                SaturationKind::Bubble,
            )
            .map_err(|error| property_issue(&property, error))?;
        if point.second_liquid.is_some() {
            return Err(issue(
                IssueKind::OutsideDomain,
                format!("{property} has a second liquid phase."),
            ));
        }
        if !positive_finite(point.pressure_pa) {
            return Err(issue(
                IssueKind::PropertyEvaluationFailed,
                format!("{property} must be finite and positive."),
            ));
        }
        Ok(point.pressure_pa)
    };
    let pv1 = bubble(liquid_in, "inlet")?;
    let limits = differential_pressure_limits(basis, p1, p2, pv1)?;
    let pv2 = bubble(liquid_out, "outlet")?;
    if pv2 >= p2 {
        return Err(issue(
            IssueKind::OutsideDomain,
            "Solved outlet pressure is at or below its bubble pressure.",
        ));
    }

    let density = |phase: &EquilibriumPhase, end: &str| {
        let property = format!("Valve {end} engineering liquid density");
        let evaluation = package.engineering_liquid_density(
            &phase.composition,
            phase.state.temperature_k,
            phase.state.pressure_pa,
        );
        match evaluation {
            Ok(ref d)
                if d.validity == ValidityStatus::WithinDeclaredDomain
                    && positive_finite(d.mass_density)
                    && positive_finite(d.molar_volume) =>
            {
                Ok((
                    d.mass_density,
                    d.molar_volume,
                    EngineeringDensityResult::from_evaluation(&evaluation),
                ))
            }
            Ok(_) => Err(issue(
                IssueKind::OutsideDomain,
                format!("{property} must be positive and within its declared domain."),
            )),
            Err(error) => Err(property_issue(&property, error)),
        }
    };
    let (rho1, molar_volume, inlet_density) = density(liquid_in, "inlet")?;
    let (rho2, _, outlet_density) = density(liquid_out, "outlet")?;
    let density_change = (rho2 / rho1 - 1.0).abs();
    if density_change > MAX_DENSITY_CHANGE_FRACTION {
        return Err(issue(
            IssueKind::OutsideDomain,
            format!(
                "Engineering liquid density changes by {:.3}% across the valve. The screen allows at most 5%.",
                density_change * 100.0
            ),
        ));
    }

    let q = inlet.molar_flow_mol_s * molar_volume;
    let q_design = q * (1.0 + basis.flow_margin_fraction);
    let kv_operating = kv(q, rho1, dp);
    let kv_design = kv(q_design, rho1, dp);
    let cv_design = kv_design / KV_PER_CV;
    if ![q, q_design, kv_operating, kv_design, cv_design]
        .into_iter()
        .all(positive_finite)
    {
        return Err(issue(
            IssueKind::NumericalRange,
            "Valve sizing flow or coefficient is outside the numerical range.",
        ));
    }
    Ok(ControlValveEstimate {
        inlet_pressure_pa: p1,
        outlet_pressure_pa: p2,
        inlet_bubble_pressure_pa: pv1,
        outlet_bubble_pressure_pa: pv2,
        pressure_drop_pa: dp,
        conservative_choke_limit_pa: limits.choke,
        incipient_cavitation_limit_pa: limits.cavitation,
        allowable_pressure_drop_pa: limits.allowable,
        inlet_density,
        outlet_density,
        operating_flow_m3_s: q,
        design_flow_m3_s: q_design,
        operating_kv_m3_h: kv_operating,
        design_kv_m3_h: kv_design,
        design_cv_us_gpm: cv_design,
    })
}

fn single_liquid<'a>(
    stream: &'a MaterialStream,
    end: &str,
) -> Result<&'a EquilibriumPhase, ControlValveSizingIssue> {
    if !positive_finite(stream.molar_flow_mol_s) {
        return Err(issue(
            IssueKind::OutsideDomain,
            format!("Valve {end} must have positive flow."),
        ));
    }
    let state = stream.state.as_ref().ok_or_else(|| {
        issue(
            IssueKind::MissingData,
            format!("Valve {end} equilibrium state is unavailable."),
        )
    })?;
    let mut phases = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    match (phases.next(), phases.next()) {
        (Some(p), None) if p.phase == Phase::Liquid => Ok(p),
        _ => Err(issue(
            IssueKind::OutsideDomain,
            format!("Valve {end} must be a single equilibrium liquid phase."),
        )),
    }
}

struct PressureLimits {
    choke: f64,
    cavitation: f64,
    allowable: f64,
}

fn differential_pressure_limits(
    basis: &ControlValveSizingBasis,
    inlet_pa: f64,
    outlet_pa: f64,
    inlet_bubble_pa: f64,
) -> Result<PressureLimits, ControlValveSizingIssue> {
    if outlet_pa <= inlet_bubble_pa {
        return Err(issue(
            IssueKind::OutsideDomain,
            "Outlet pressure is at or below the inlet bubble pressure used in the flashing screen.",
        ));
    }
    let headroom = inlet_pa - inlet_bubble_pa;
    let choke = basis.liquid_pressure_recovery_factor.powi(2) * headroom;
    let cavitation = basis.incipient_cavitation_ratio * headroom;
    let allowable = choke.min(cavitation) - basis.pressure_margin_pa;
    let drop = inlet_pa - outlet_pa;
    if drop >= allowable {
        return Err(issue(
            IssueKind::OutsideDomain,
            format!(
                "Valve drop {drop:.6e} Pa must be below the screened limit {allowable:.6e} Pa after reserve (incipient cavitation {cavitation:.6e} Pa, conservative choking {choke:.6e} Pa)."
            ),
        ));
    }
    Ok(PressureLimits {
        choke,
        cavitation,
        allowable,
    })
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn kv(flow_m3_s: f64, density_kg_m3: f64, drop_pa: f64) -> f64 {
    (flow_m3_s * 3600.0) * (density_kg_m3 / WATER_REFERENCE_DENSITY_KG_M3 / (drop_pa / 1e5)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_flow_and_pressure_scaling() {
        assert_eq!(kv(0.01, 999.0, 1e5), 36.0);
        assert_eq!(kv(0.01, 999.0, 4e5), 18.0);
        assert_eq!(kv(0.01, 999.0 / 4.0, 1e5), 18.0);
    }

    #[test]
    fn conservative_choke_limit_and_reserve_are_strict() {
        let basis = ControlValveSizingBasis {
            reference: "Analytical case".into(),
            liquid_pressure_recovery_factor: 0.5,
            incipient_cavitation_ratio: 0.6,
            flow_margin_fraction: 0.0,
            pressure_margin_pa: 1e4,
        };
        let limits = differential_pressure_limits(&basis, 1e6, 9e5, 2e5).unwrap();
        assert_eq!(limits.choke, 2e5);
        assert_eq!(limits.cavitation, 4.8e5);
        assert_eq!(limits.allowable, 1.9e5);
        assert!(differential_pressure_limits(&basis, 1e6, 8.1e5, 2e5).is_err());
        assert!(differential_pressure_limits(&basis, 1e6, 2e5, 2e5).is_err());
        assert!(
            ControlValveSizingBasis {
                liquid_pressure_recovery_factor: f64::NAN,
                ..basis.clone()
            }
            .validate()
            .is_err()
        );
        assert!(
            ControlValveSizingBasis {
                incipient_cavitation_ratio: 1.01,
                ..basis
            }
            .validate()
            .is_err()
        );
    }
}
