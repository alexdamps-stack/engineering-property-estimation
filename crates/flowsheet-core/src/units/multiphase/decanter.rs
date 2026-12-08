//! Report-only FEL-1/FEL-2 sizing of a horizontal gravity decanter.

use property_packages::{EquilibriumState, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use super::MultiphaseSeparatorSpec;
use crate::MaterialStream;

/// Flash and optional sizing specification for a standalone decanter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DecanterSpec {
    pub vessel: MultiphaseSeparatorSpec,
    pub sizing: Option<DecanterSizingBasis>,
}

/// Liquid identity by outlet port of the solved decanter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecanterLiquid {
    Light,
    Heavy,
}

impl DecanterLiquid {
    pub const fn other(self) -> Self {
        match self {
            Self::Light => Self::Heavy,
            Self::Heavy => Self::Light,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "light liquid",
            Self::Heavy => "heavy liquid",
        }
    }
}

/// SI inputs for an ideal plug-flow settling and working-liquid inventory basis.
/// Optional values let an incomplete sizing draft be saved and solved.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecanterSizingBasis {
    /// The other outlet liquid is the dispersed phase.
    pub continuous_phase: Option<DecanterLiquid>,
    /// Positive vertical settling or rising speed at the design conditions.
    pub settling_velocity_m_s: Option<f64>,
    pub light_holdup_s: Option<f64>,
    pub heavy_holdup_s: Option<f64>,
    /// Multiplies both liquid loads for design. At least one.
    pub load_factor: Option<f64>,
    /// Additional margin on interface area. At least one.
    pub area_factor: Option<f64>,
    /// User-supplied density at outlet conditions. If absent, use package engineering density.
    pub light_density_kg_m3: Option<f64>,
    /// User-supplied density at outlet conditions. If absent, use package engineering density.
    pub heavy_density_kg_m3: Option<f64>,
}

impl DecanterSizingBasis {
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.settling_velocity_m_s,
            self.light_holdup_s,
            self.heavy_holdup_s,
            self.load_factor,
            self.area_factor,
            self.light_density_kg_m3,
            self.heavy_density_kg_m3,
        ]
        .into_iter()
        .flatten()
    }
}

/// Basis and working inventory for a single outlet liquid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecanterLiquidLoad {
    pub density_kg_m3: f64,
    pub density_basis: String,
    pub solved_volumetric_flow_m3_s: f64,
    pub design_volumetric_flow_m3_s: f64,
    pub holdup_time_s: f64,
    pub working_holdup_m3: f64,
}

impl DecanterLiquidLoad {
    fn new(density: f64, source: String, mass_flow: f64, factor: f64, time: f64) -> Self {
        let solved = mass_flow / density;
        let design = solved * factor;
        Self {
            density_kg_m3: density,
            density_basis: source,
            solved_volumetric_flow_m3_s: solved,
            design_volumetric_flow_m3_s: design,
            holdup_time_s: time,
            working_holdup_m3: design * time,
        }
    }
}

/// Ideal settling area and liquid inventory targets at one solved condition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecanterEstimate {
    /// Screening model and estimate scope.
    pub method: String,
    pub continuous_phase: DecanterLiquid,
    pub dispersed_phase: DecanterLiquid,
    pub settling_velocity_m_s: f64,
    pub load_factor: f64,
    pub area_factor: f64,
    pub light: DecanterLiquidLoad,
    pub heavy: DecanterLiquidLoad,
    /// Minimum projected horizontal light/heavy interface area with the area factor applied.
    pub required_interface_area_m2: f64,
    /// Sum of both working liquid inventories.
    pub total_working_holdup_m3: f64,
}

impl DecanterEstimate {
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.settling_velocity_m_s,
            self.load_factor,
            self.area_factor,
            self.required_interface_area_m2,
            self.total_working_holdup_m3,
        ]
        .into_iter()
        .chain([&self.light, &self.heavy].into_iter().flat_map(|load| {
            [
                load.density_kg_m3,
                load.solved_volumetric_flow_m3_s,
                load.design_volumetric_flow_m3_s,
                load.holdup_time_s,
                load.working_holdup_m3,
            ]
        }))
    }
}

/// A report-only sizing diagnostic. The flash and its balances still succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecanterSizingIssue {
    MissingData(String),
    InvalidBasis(String),
    OutsideDomain(String),
}

impl std::fmt::Display for DecanterSizingIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (label, reason) = match self {
            Self::MissingData(reason) => ("Missing sizing data", reason),
            Self::InvalidBasis(reason) => ("Invalid sizing basis", reason),
            Self::OutsideDomain(reason) => ("Outside sizing domain", reason),
        };
        write!(f, "{label}: {reason}")
    }
}

pub type DecanterSizingResult = Result<DecanterEstimate, DecanterSizingIssue>;

use DecanterSizingIssue::{InvalidBasis, MissingData, OutsideDomain};

pub(crate) fn size(
    basis: &DecanterSizingBasis,
    outlets: &[MaterialStream],
    package: &dyn FlowsheetPackage,
) -> DecanterSizingResult {
    let continuous_phase = basis
        .continuous_phase
        .ok_or_else(|| MissingData("select the continuous liquid".into()))?;
    let velocity = basis_value(basis.settling_velocity_m_s, "settling velocity (m/s)", 0.0)?;
    let light_time = basis_value(basis.light_holdup_s, "light liquid holdup time (s)", 0.0)?;
    let heavy_time = basis_value(basis.heavy_holdup_s, "heavy liquid holdup time (s)", 0.0)?;
    let load_factor = basis_value(basis.load_factor, "design load factor", 1.0)?;
    let area_factor = basis_value(basis.area_factor, "interface area factor", 1.0)?;
    let [light, heavy] = outlets else {
        return Err(OutsideDomain("two liquid outlets are required".into()));
    };
    let light_state = liquid_state(DecanterLiquid::Light, light)?;
    let heavy_state = liquid_state(DecanterLiquid::Heavy, heavy)?;
    let liquid = |phase: DecanterLiquid,
                  stream: &MaterialStream,
                  state: &EquilibriumState,
                  prescribed_density: Option<f64>,
                  time: f64| {
        let name = phase.label();
        let (density, source) = if let Some(value) = prescribed_density {
            if !positive(value) {
                return Err(InvalidBasis(format!(
                    "{name} density (kg/m³) must be finite and positive"
                )));
            }
            (value, "user supplied at outlet conditions".into())
        } else {
            let d = package
                .engineering_liquid_density(
                    &state.mole_fractions,
                    state.temperature_k,
                    state.pressure_pa,
                )
                .map_err(|error| match error {
                    CalculationError::UnsupportedCapability(_)
                    | CalculationError::MissingParameter(_) => {
                        MissingData(format!("{name} engineering density: {error}"))
                    }
                    _ => OutsideDomain(format!("{name} engineering density: {error}")),
                })?;
            let validity = match d.validity {
                ValidityStatus::WithinDeclaredDomain => "within declared domain",
                ValidityStatus::Unassessed => "validity unassessed",
                ValidityStatus::Extrapolated => {
                    return Err(OutsideDomain(format!(
                        "{name} engineering density is extrapolated"
                    )));
                }
            };
            (
                d.mass_density,
                format!(
                    "{} v{} ({} {}, {validity})",
                    d.model.identifier,
                    d.model.implementation_version,
                    d.data.identifier,
                    d.data.version
                ),
            )
        };
        Ok(DecanterLiquidLoad::new(
            density,
            source,
            stream.mass_flow_kg_s(),
            load_factor,
            time,
        ))
    };
    let light = liquid(
        DecanterLiquid::Light,
        light,
        light_state,
        basis.light_density_kg_m3,
        light_time,
    )?;
    let heavy = liquid(
        DecanterLiquid::Heavy,
        heavy,
        heavy_state,
        basis.heavy_density_kg_m3,
        heavy_time,
    )?;
    estimate(
        continuous_phase,
        velocity,
        load_factor,
        area_factor,
        light,
        heavy,
    )
}

fn liquid_state(
    phase: DecanterLiquid,
    outlet: &MaterialStream,
) -> Result<&EquilibriumState, DecanterSizingIssue> {
    outlet
        .state
        .as_ref()
        .filter(|state| {
            positive(outlet.molar_flow_mol_s)
                && state.phases.len() == 1
                && state.phases[0].phase == Phase::Liquid
        })
        .ok_or_else(|| {
            OutsideDomain(format!(
                "{} outlet has no positive single-liquid load",
                phase.label()
            ))
        })
}

fn estimate(
    continuous_phase: DecanterLiquid,
    velocity: f64,
    load_factor: f64,
    area_factor: f64,
    light: DecanterLiquidLoad,
    heavy: DecanterLiquidLoad,
) -> DecanterSizingResult {
    if heavy.density_kg_m3 <= light.density_kg_m3 {
        return Err(OutsideDomain(
            "heavy liquid density must exceed light liquid density".into(),
        ));
    }
    let continuous_load = match continuous_phase {
        DecanterLiquid::Light => &light,
        DecanterLiquid::Heavy => &heavy,
    };
    // At constant width and continuous depth, the crossing time h/u must
    // fit within the horizontal hydraulic residence time A*h/Qc.
    let result = DecanterEstimate {
        method: "Ideal horizontal gravity settling (FEL-1/FEL-2)".into(),
        continuous_phase,
        dispersed_phase: continuous_phase.other(),
        settling_velocity_m_s: velocity,
        load_factor,
        area_factor,
        required_interface_area_m2: continuous_load.design_volumetric_flow_m3_s / velocity
            * area_factor,
        total_working_holdup_m3: light.working_holdup_m3 + heavy.working_holdup_m3,
        light,
        heavy,
    };
    if !result.numbers().all(positive) {
        return Err(OutsideDomain(
            "loads, area and holdups must be finite and positive".into(),
        ));
    }
    Ok(result)
}

fn basis_value(
    value: Option<f64>,
    quantity: &str,
    minimum: f64,
) -> Result<f64, DecanterSizingIssue> {
    let value = value.ok_or_else(|| MissingData(format!("enter {quantity}")))?;
    if !positive(value) || value < minimum {
        let requirement = if minimum == 0.0 {
            "positive"
        } else {
            "at least one"
        };
        return Err(InvalidBasis(format!(
            "{quantity} must be finite and {requirement}"
        )));
    }
    Ok(value)
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_area_follows_continuous_load_and_inventory_uses_both_loads() {
        let light = DecanterLiquidLoad::new(800.0, "test".into(), 8.0, 1.25, 60.0);
        let heavy = DecanterLiquidLoad::new(1000.0, "test".into(), 20.0, 1.25, 120.0);
        for (continuous, area) in [(DecanterLiquid::Light, 3.75), (DecanterLiquid::Heavy, 7.5)] {
            let result =
                estimate(continuous, 0.005, 1.25, 1.5, light.clone(), heavy.clone()).unwrap();
            assert_eq!(result.dispersed_phase, continuous.other());
            assert!((result.required_interface_area_m2 - area).abs() < 1e-12);
            assert!((result.light.working_holdup_m3 - 0.75).abs() < 1e-12);
            assert!((result.heavy.working_holdup_m3 - 3.0).abs() < 1e-12);
            assert!((result.total_working_holdup_m3 - 3.75).abs() < 1e-12);
        }
    }

    #[test]
    fn sizing_values_require_finite_positive_inputs_and_margins_of_at_least_one() {
        assert!(matches!(
            basis_value(None, "velocity", 0.0),
            Err(MissingData(_))
        ));
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                basis_value(Some(value), "velocity", 0.0),
                Err(InvalidBasis(_))
            ));
        }
        assert!(matches!(
            basis_value(Some(0.9), "margin", 1.0),
            Err(InvalidBasis(_))
        ));
        assert_eq!(basis_value(Some(1.0), "margin", 1.0), Ok(1.0));
    }
}
