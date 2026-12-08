//! Preliminary sizing of a vertical gravity vapor/liquid separator.

use std::f64::consts::PI;

use property_packages::{EngineeringLiquidDensity, EquilibriumPhase, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use crate::MaterialStream;

/// User-supplied vapor capacity basis, in m/s.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaporVelocityBasis {
    /// Allowable superficial vapor velocity at the operating point.
    AllowableVelocityMps(Option<f64>),
    /// Service-specific design K, including any needed derating.
    SoudersBrownKMps(Option<f64>),
}

/// Optional separator design basis. Unset values produce sizing diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeparatorSizingSpec {
    pub vapor_velocity: VaporVelocityBasis,
    /// Required liquid holdup time, s.
    pub liquid_holdup_s: Option<f64>,
    /// Working liquid volume divided by gross internal vessel volume, in (0, 1).
    pub liquid_operating_fraction: Option<f64>,
}

impl Default for SeparatorSizingSpec {
    fn default() -> Self {
        Self {
            vapor_velocity: VaporVelocityBasis::AllowableVelocityMps(None),
            liquid_holdup_s: None,
            liquid_operating_fraction: None,
        }
    }
}

impl SeparatorSizingSpec {
    /// Set numeric values for project serialization checks.
    pub fn numbers(self) -> impl Iterator<Item = f64> {
        let value = match self.vapor_velocity {
            VaporVelocityBasis::AllowableVelocityMps(value)
            | VaporVelocityBasis::SoudersBrownKMps(value) => value,
        };
        [value, self.liquid_holdup_s, self.liquid_operating_fraction]
            .into_iter()
            .flatten()
    }

    /// Evaluate the two sizing criteria independently using solved outlets.
    pub fn evaluate(
        self,
        vapor: Option<&MaterialStream>,
        liquid: Option<&MaterialStream>,
        package: &dyn FlowsheetPackage,
    ) -> SeparatorSizingResult {
        let vapor_phase = outlet_phase(vapor, Phase::Vapor);
        let liquid_density = outlet_phase(liquid, Phase::Liquid).and_then(|(flow, phase)| {
            let density = package
                .engineering_liquid_density(
                    &phase.composition,
                    phase.state.temperature_k,
                    phase.state.pressure_pa,
                )
                .map_err(SizingIssue::liquid_density)?;
            if density.validity == ValidityStatus::Extrapolated {
                return Err(SizingIssue::OutsideDomain(
                    "Engineering liquid density is extrapolated.".into(),
                ));
            }
            Ok((flow, density))
        });
        SeparatorSizingResult {
            scope: SeparatorSizingScope::VerticalGravityFel,
            vapor: self.vapor_estimate(vapor_phase, &liquid_density),
            liquid: self.liquid_estimate(liquid_density),
        }
    }

    fn vapor_estimate(
        self,
        phase: Result<(f64, &EquilibriumPhase), SizingIssue>,
        liquid: &Result<(f64, EngineeringLiquidDensity), SizingIssue>,
    ) -> Result<VaporDisengagement, SizingIssue> {
        let (velocity, use_k) = match self.vapor_velocity {
            VaporVelocityBasis::AllowableVelocityMps(value) => {
                (required_positive(value, "Allowable vapor velocity")?, false)
            }
            VaporVelocityBasis::SoudersBrownKMps(value) => {
                (required_positive(value, "Souders–Brown K")?, true)
            }
        };
        let (flow, phase) = phase?;
        if phase.state.validity == ValidityStatus::Extrapolated {
            return Err(SizingIssue::OutsideDomain(
                "Package vapor properties are extrapolated.".into(),
            ));
        }
        let flow_m3_s = flow * phase.state.molar_volume;
        let (velocity, density_basis) = if use_k {
            let (_, density) = liquid.as_ref().map_err(Clone::clone)?;
            let velocity =
                velocity_from_k(velocity, phase.state.mass_density, density.mass_density)?;
            (
                velocity,
                Some(SoudersBrownDensities {
                    vapor_kg_m3: phase.state.mass_density,
                    liquid_kg_m3: density.mass_density,
                    liquid_model: density.model.identifier.clone(),
                    liquid_domain_assessed: density.validity
                        == ValidityStatus::WithinDeclaredDomain,
                }),
            )
        } else {
            (velocity, None)
        };
        let area = vapor_area(flow_m3_s, velocity)?;
        Ok(VaporDisengagement {
            flow_m3_s,
            allowable_velocity_mps: velocity,
            minimum_free_area_m2: area,
            equivalent_diameter_m: 2.0 * area.sqrt() / PI.sqrt(),
            vapor_domain_assessed: phase.state.validity == ValidityStatus::WithinDeclaredDomain,
            density_basis,
        })
    }

    fn liquid_estimate(
        self,
        liquid: Result<(f64, EngineeringLiquidDensity), SizingIssue>,
    ) -> Result<LiquidHoldup, SizingIssue> {
        let time = required_positive(self.liquid_holdup_s, "Liquid holdup time")?;
        let fraction =
            required_positive(self.liquid_operating_fraction, "Liquid operating fraction")?;
        if fraction >= 1.0 {
            return Err(SizingIssue::InvalidBasis(
                "Liquid operating fraction must be less than one.".into(),
            ));
        }
        let (flow, density) = liquid?;
        let flow_m3_s = computed_positive(flow * density.molar_volume, "Liquid volumetric flow")?;
        let working_volume_m3 = computed_positive(flow_m3_s * time, "Liquid working volume")?;
        Ok(LiquidHoldup {
            flow_m3_s,
            working_volume_m3,
            minimum_gross_volume_m3: computed_positive(
                working_volume_m3 / fraction,
                "Gross internal volume",
            )?,
            density_kg_m3: computed_positive(density.mass_density, "Engineering liquid density")?,
            density_model: density.model.identifier,
            density_domain_assessed: density.validity == ValidityStatus::WithinDeclaredDomain,
        })
    }
}

/// Engineering scope of the screening results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeparatorSizingScope {
    VerticalGravityFel,
}

/// SI outputs and independent diagnostics for the two sizing criteria.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeparatorSizingResult {
    pub scope: SeparatorSizingScope,
    pub vapor: Result<VaporDisengagement, SizingIssue>,
    pub liquid: Result<LiquidHoldup, SizingIssue>,
}

impl SeparatorSizingResult {
    /// Numeric values for validating stored results.
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.vapor
            .iter()
            .flat_map(|v| {
                [
                    v.flow_m3_s,
                    v.allowable_velocity_mps,
                    v.minimum_free_area_m2,
                    v.equivalent_diameter_m,
                ]
                .into_iter()
                .chain(
                    v.density_basis
                        .iter()
                        .flat_map(|d| [d.vapor_kg_m3, d.liquid_kg_m3]),
                )
            })
            .chain(self.liquid.iter().flat_map(|l| {
                [
                    l.flow_m3_s,
                    l.working_volume_m3,
                    l.minimum_gross_volume_m3,
                    l.density_kg_m3,
                ]
            }))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaporDisengagement {
    pub flow_m3_s: f64,
    pub allowable_velocity_mps: f64,
    pub minimum_free_area_m2: f64,
    /// Diameter of a circular opening of the required free area.
    pub equivalent_diameter_m: f64,
    pub vapor_domain_assessed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_basis: Option<SoudersBrownDensities>,
}

/// Density inputs used to convert a design K to allowable velocity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoudersBrownDensities {
    pub vapor_kg_m3: f64,
    pub liquid_kg_m3: f64,
    pub liquid_model: String,
    pub liquid_domain_assessed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquidHoldup {
    pub flow_m3_s: f64,
    pub working_volume_m3: f64,
    pub minimum_gross_volume_m3: f64,
    pub density_kg_m3: f64,
    pub density_model: String,
    pub density_domain_assessed: bool,
}

/// Why one sizing criterion could not be evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingIssue {
    MissingBasis(String),
    InvalidBasis(String),
    AbsentPhase(String),
    MissingData(String),
    OutsideDomain(String),
    NumericalFailure(String),
}

impl SizingIssue {
    fn liquid_density(error: CalculationError) -> Self {
        let message = format!("Engineering liquid density unavailable ({error}).");
        match error {
            CalculationError::InvalidInput(_) | CalculationError::OutsideValidityDomain(_) => {
                Self::OutsideDomain(message)
            }
            CalculationError::NonConvergence(_) | CalculationError::NumericalFailure(_) => {
                Self::NumericalFailure(message)
            }
            CalculationError::MissingParameter(_) | CalculationError::UnsupportedCapability(_) => {
                Self::MissingData(message)
            }
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::MissingBasis(message)
            | Self::InvalidBasis(message)
            | Self::AbsentPhase(message)
            | Self::MissingData(message)
            | Self::OutsideDomain(message)
            | Self::NumericalFailure(message) => message,
        }
    }
}

fn outlet_phase(
    outlet: Option<&MaterialStream>,
    expected: Phase,
) -> Result<(f64, &EquilibriumPhase), SizingIssue> {
    let label = if expected == Phase::Vapor {
        "Vapor"
    } else {
        "Liquid"
    };
    let outlet = outlet
        .ok_or_else(|| SizingIssue::MissingData(format!("{label} outlet result is missing.")))?;
    let flow = outlet.molar_flow_mol_s;
    if flow == 0.0 {
        return Err(SizingIssue::AbsentPhase(format!(
            "{label} outlet has zero flow."
        )));
    }
    let flow = computed_positive(flow, &format!("{label} molar flow"))?;
    let state = outlet
        .state
        .as_ref()
        .ok_or_else(|| SizingIssue::MissingData(format!("{label} outlet state is missing.")))?;
    match state.phases.as_slice() {
        [phase] if phase.phase == expected => Ok((flow, phase)),
        _ => Err(SizingIssue::OutsideDomain(format!(
            "{label} outlet has an unexpected phase state. This screen requires the corresponding single phase."
        ))),
    }
}

fn required_positive(value: Option<f64>, label: &str) -> Result<f64, SizingIssue> {
    let value = value.ok_or_else(|| SizingIssue::MissingBasis(format!("{label} is required.")))?;
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(SizingIssue::InvalidBasis(format!(
            "{label} must be finite and greater than zero."
        )))
    }
}

fn computed_positive(value: f64, label: &str) -> Result<f64, SizingIssue> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(SizingIssue::NumericalFailure(format!(
            "{label} is outside the positive finite numerical range."
        )))
    }
}

fn velocity_from_k(k: f64, vapor_density: f64, liquid_density: f64) -> Result<f64, SizingIssue> {
    let vapor_density = computed_positive(vapor_density, "Package vapor density")?;
    let liquid_density = computed_positive(liquid_density, "Engineering liquid density")?;
    if liquid_density <= vapor_density {
        return Err(SizingIssue::OutsideDomain(
            "The Souders–Brown screen requires liquid density greater than vapor density.".into(),
        ));
    }
    let velocity = k * ((liquid_density - vapor_density) / vapor_density).sqrt();
    computed_positive(velocity, "Souders–Brown allowable velocity")
}

fn vapor_area(flow_m3_s: f64, velocity_mps: f64) -> Result<f64, SizingIssue> {
    let flow_m3_s = computed_positive(flow_m3_s, "Vapor volumetric flow")?;
    computed_positive(flow_m3_s / velocity_mps, "Vapor free area")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gas_capacity_on_a_known_density_ratio() {
        let velocity = velocity_from_k(0.25, 10.0, 100.0).unwrap();
        assert_eq!(velocity, 0.75);
        assert_eq!(vapor_area(1.5, velocity), Ok(2.0));
        for liquid in [10.0, 9.0] {
            assert!(matches!(
                velocity_from_k(0.25, 10.0, liquid),
                Err(SizingIssue::OutsideDomain(_))
            ));
        }
        assert!(matches!(
            vapor_area(f64::MAX, 0.5),
            Err(SizingIssue::NumericalFailure(_))
        ));
    }

    #[test]
    fn basis_validation_handles_unset_and_nonfinite_values() {
        for value in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert!(matches!(
                required_positive(Some(value), "Test"),
                Err(SizingIssue::InvalidBasis(_))
            ));
        }
        assert!(matches!(
            required_positive(None, "Test"),
            Err(SizingIssue::MissingBasis(_))
        ));
    }
}
