//! FEL-1/FEL-2 vertical gravity separator screen.

use property_packages::{EquilibriumState, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use crate::engine::MaterialStream;

/// User-qualified criteria for one steady, three-phase operating point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseSeparatorSizingSpec {
    /// Souders–Brown K for the proposed service and internals, m/s.
    pub vapor_k_m_s: f64,
    /// Unobstructed fraction of the full vessel area available to vapor.
    pub vapor_open_area_fraction: f64,
    /// Minimum light and heavy liquid residence times, respectively, s.
    pub light_retention_s: f64,
    pub heavy_retention_s: f64,
    /// Available working layer depths in the cylindrical section, m.
    pub light_working_depth_m: f64,
    pub heavy_working_depth_m: f64,
    /// Independent phase design-flow multipliers, each at least 1.
    pub vapor_flow_factor: f64,
    pub light_flow_factor: f64,
    pub heavy_flow_factor: f64,
    /// Optional user-qualified densities at separator outlet conditions, kg/m³.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_density_kg_m3: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy_density_kg_m3: Option<f64>,
}

impl ThreePhaseSeparatorSizingSpec {
    /// Numeric values for finite-number validation of project records.
    pub fn numbers(self) -> impl Iterator<Item = f64> {
        self.criteria()
            .into_iter()
            .map(|(_, value)| value)
            .chain(self.light_density_kg_m3)
            .chain(self.heavy_density_kg_m3)
    }

    fn criteria(self) -> [(&'static str, f64); 9] {
        [
            ("vapor K (m/s)", self.vapor_k_m_s),
            ("vapor open area fraction", self.vapor_open_area_fraction),
            ("light retention time (s)", self.light_retention_s),
            ("heavy retention time (s)", self.heavy_retention_s),
            ("light working depth (m)", self.light_working_depth_m),
            ("heavy working depth (m)", self.heavy_working_depth_m),
            ("vapor flow factor", self.vapor_flow_factor),
            ("light liquid flow factor", self.light_flow_factor),
            ("heavy liquid flow factor", self.heavy_flow_factor),
        ]
    }

    fn validate(self) -> Result<(), SizingIssue> {
        for (field, value) in self.criteria().into_iter().chain(
            [
                ("light liquid density (kg/m³)", self.light_density_kg_m3),
                ("heavy liquid density (kg/m³)", self.heavy_density_kg_m3),
            ]
            .into_iter()
            .filter_map(|(name, value)| value.map(|v| (name, v))),
        ) {
            if !positive(value) {
                return Err(SizingIssue::InvalidBasis(format!(
                    "{field} must be finite and positive"
                )));
            }
        }
        if self.vapor_open_area_fraction > 1.0 {
            return Err(SizingIssue::InvalidBasis(
                "vapor open area fraction must be at most 1".into(),
            ));
        }
        for (field, value) in self.criteria().into_iter().skip(6) {
            if value < 1.0 {
                return Err(SizingIssue::InvalidBasis(format!(
                    "{field} must be at least 1"
                )));
            }
        }
        Ok(())
    }
}

/// The area constraint that controls the cylinder diameter. Exact ties
/// are resolved in field order (vapor, light holdup, heavy holdup).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeparatorSizingConstraint {
    VaporDisengagement,
    LightLiquidHoldup,
    HeavyLiquidHoldup,
}

/// Provenance of an engineering liquid density used in the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeparatorLiquidDensitySource {
    UserSpecified,
    PackageEngineering,
}

/// One operating-point load and its matched full vessel area requirement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeparatorLiquidHoldup {
    pub density_kg_m3: f64,
    pub density_source: SeparatorLiquidDensitySource,
    pub design_flow_m3_s: f64,
    pub required_working_volume_m3: f64,
    pub required_vessel_area_m2: f64,
}

/// Preliminary area and diameter for a vertical circular cylinder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseSeparatorEstimate {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub vapor_density_kg_m3: f64,
    /// The flash supplies vapor properties without a declared validation domain.
    pub vapor_properties_unassessed: bool,
    pub vapor_design_flow_m3_s: f64,
    pub allowable_vapor_velocity_m_s: f64,
    pub required_open_vapor_area_m2: f64,
    pub vapor_required_vessel_area_m2: f64,
    pub light: SeparatorLiquidHoldup,
    pub heavy: SeparatorLiquidHoldup,
    pub governing_constraint: SeparatorSizingConstraint,
    pub required_vessel_area_m2: f64,
    pub minimum_inside_diameter_m: f64,
}

/// Why an optional sizing result could not be calculated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "reason",
    content = "message",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SizingIssue {
    InvalidBasis(String),
    MissingData(String),
    OutsideDomain(String),
}

/// FEL-1/FEL-2 screen at one steady operating point. Failure here leaves
/// the separator's thermodynamic calculation usable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ThreePhaseSeparatorSizing {
    VerticalGravityHoldup(ThreePhaseSeparatorEstimate),
    Unavailable(SizingIssue),
}

impl ThreePhaseSeparatorSizing {
    /// Numeric results for finite-number validation of saved snapshots.
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        match self {
            Self::VerticalGravityHoldup(r) => Some(r.numbers()),
            Self::Unavailable(_) => None,
        }
        .into_iter()
        .flatten()
    }
}

impl ThreePhaseSeparatorEstimate {
    fn numbers(&self) -> [f64; 17] {
        [
            self.temperature_k,
            self.pressure_pa,
            self.vapor_density_kg_m3,
            self.vapor_design_flow_m3_s,
            self.allowable_vapor_velocity_m_s,
            self.required_open_vapor_area_m2,
            self.vapor_required_vessel_area_m2,
            self.light.density_kg_m3,
            self.light.design_flow_m3_s,
            self.light.required_working_volume_m3,
            self.light.required_vessel_area_m2,
            self.heavy.density_kg_m3,
            self.heavy.design_flow_m3_s,
            self.heavy.required_working_volume_m3,
            self.heavy.required_vessel_area_m2,
            self.required_vessel_area_m2,
            self.minimum_inside_diameter_m,
        ]
    }
}

pub(super) fn screen(
    spec: ThreePhaseSeparatorSizingSpec,
    outlets: &[MaterialStream],
    package: &dyn FlowsheetPackage,
) -> ThreePhaseSeparatorSizing {
    match screen_operating_point(spec, outlets, package) {
        Ok(estimate) => ThreePhaseSeparatorSizing::VerticalGravityHoldup(estimate),
        Err(issue) => ThreePhaseSeparatorSizing::Unavailable(issue),
    }
}

fn screen_operating_point(
    spec: ThreePhaseSeparatorSizingSpec,
    outlets: &[MaterialStream],
    package: &dyn FlowsheetPackage,
) -> Result<ThreePhaseSeparatorEstimate, SizingIssue> {
    spec.validate()?;
    let vapor = outlet_state(&outlets[0], Phase::Vapor, "vapor")?;
    let light = outlet_state(&outlets[1], Phase::Liquid, "light liquid")?;
    let heavy = outlet_state(&outlets[2], Phase::Liquid, "heavy liquid")?;

    let vapor_properties = &vapor.phases[0].state;
    let light = liquid_load(
        package,
        &outlets[1],
        light,
        spec.light_density_kg_m3,
        "light liquid",
    )?;
    let heavy = liquid_load(
        package,
        &outlets[2],
        heavy,
        spec.heavy_density_kg_m3,
        "heavy liquid",
    )?;
    let mut estimate = size(
        spec,
        vapor.temperature_k,
        vapor.pressure_pa,
        vapor_properties.mass_density,
        outlets[0].molar_flow_mol_s * vapor_properties.molar_volume,
        light,
        heavy,
    )?;
    estimate.vapor_properties_unassessed = vapor_properties.validity == ValidityStatus::Unassessed;
    Ok(estimate)
}

fn outlet_state<'a>(
    outlet: &'a MaterialStream,
    phase: Phase,
    name: &str,
) -> Result<&'a EquilibriumState, SizingIssue> {
    let state = outlet
        .state
        .as_ref()
        .filter(|_| positive(outlet.molar_flow_mol_s))
        .ok_or_else(|| SizingIssue::MissingData(format!("no flowing {name} phase")))?;
    if state.phases.len() != 1
        || state.phases[0].phase != phase
        || state.phases[0].state.validity == ValidityStatus::Extrapolated
    {
        return Err(SizingIssue::OutsideDomain(format!(
            "{name} outlet requires a single {name} phase with non-extrapolated properties"
        )));
    }
    if state
        .diagnostics
        .iter()
        .any(|d| d.code == "VLLE-NEAR-PLAIT-POINT")
    {
        return Err(SizingIssue::OutsideDomain(
            "the flash reports a near-plait-point liquid split".into(),
        ));
    }
    Ok(state)
}

#[derive(Clone, Copy)]
struct LiquidLoad {
    density_kg_m3: f64,
    density_source: SeparatorLiquidDensitySource,
    flow_m3_s: f64,
}

fn liquid_load(
    package: &dyn FlowsheetPackage,
    stream: &MaterialStream,
    state: &EquilibriumState,
    specified_density: Option<f64>,
    name: &str,
) -> Result<LiquidLoad, SizingIssue> {
    let mass_flow = stream.molar_flow_mol_s * state.molar_mass_kg_mol();
    let (density_kg_m3, density_source) = if let Some(density) = specified_density {
        (density, SeparatorLiquidDensitySource::UserSpecified)
    } else {
        let property = package
            .engineering_liquid_density(
                &state.mole_fractions,
                state.temperature_k,
                state.pressure_pa,
            )
            .map_err(|error| {
                let message = format!(
                    "{name} engineering density: {error}. Supply a qualified density at the outlet conditions."
                );
                match error {
                    CalculationError::OutsideValidityDomain(_) => SizingIssue::OutsideDomain(message),
                    _ => SizingIssue::MissingData(message),
                }
            })?;
        if property.validity != ValidityStatus::WithinDeclaredDomain {
            return Err(SizingIssue::OutsideDomain(format!(
                "{name} engineering density is outside its qualified domain. Supply a qualified density at the outlet conditions."
            )));
        }
        (
            property.mass_density,
            SeparatorLiquidDensitySource::PackageEngineering,
        )
    };
    Ok(LiquidLoad {
        density_kg_m3,
        density_source,
        flow_m3_s: mass_flow / density_kg_m3,
    })
}

fn size(
    spec: ThreePhaseSeparatorSizingSpec,
    temperature_k: f64,
    pressure_pa: f64,
    vapor_density_kg_m3: f64,
    vapor_flow_m3_s: f64,
    light: LiquidLoad,
    heavy: LiquidLoad,
) -> Result<ThreePhaseSeparatorEstimate, SizingIssue> {
    if [
        temperature_k,
        pressure_pa,
        vapor_density_kg_m3,
        vapor_flow_m3_s,
        light.density_kg_m3,
        light.flow_m3_s,
        heavy.density_kg_m3,
        heavy.flow_m3_s,
    ]
    .into_iter()
    .any(|v| !positive(v))
    {
        return Err(SizingIssue::MissingData(
            "outlet conditions, densities and operating volumetric flows must be finite and positive".into(),
        ));
    }
    if vapor_density_kg_m3 >= light.density_kg_m3 || light.density_kg_m3 >= heavy.density_kg_m3 {
        return Err(SizingIssue::OutsideDomain(
            "vertical gravity screen requires vapor density < light liquid density < heavy liquid density".into(),
        ));
    }

    // At a common K, light-liquid droplets set the lower vapor velocity limit.
    let allowable_vapor_velocity_m_s = spec.vapor_k_m_s
        * ((light.density_kg_m3 - vapor_density_kg_m3) / vapor_density_kg_m3).sqrt();
    let vapor_design_flow_m3_s = vapor_flow_m3_s * spec.vapor_flow_factor;
    let required_open_vapor_area_m2 = vapor_design_flow_m3_s / allowable_vapor_velocity_m_s;
    let vapor_required_vessel_area_m2 = required_open_vapor_area_m2 / spec.vapor_open_area_fraction;
    let light = light.holdup(
        spec.light_flow_factor,
        spec.light_retention_s,
        spec.light_working_depth_m,
    );
    let heavy = heavy.holdup(
        spec.heavy_flow_factor,
        spec.heavy_retention_s,
        spec.heavy_working_depth_m,
    );
    use SeparatorSizingConstraint::{HeavyLiquidHoldup, LightLiquidHoldup, VaporDisengagement};
    let (governing_constraint, required_vessel_area_m2) = if vapor_required_vessel_area_m2
        >= light.required_vessel_area_m2
        && vapor_required_vessel_area_m2 >= heavy.required_vessel_area_m2
    {
        (VaporDisengagement, vapor_required_vessel_area_m2)
    } else if light.required_vessel_area_m2 >= heavy.required_vessel_area_m2 {
        (LightLiquidHoldup, light.required_vessel_area_m2)
    } else {
        (HeavyLiquidHoldup, heavy.required_vessel_area_m2)
    };
    let result = ThreePhaseSeparatorEstimate {
        temperature_k,
        pressure_pa,
        vapor_density_kg_m3,
        vapor_properties_unassessed: false,
        vapor_design_flow_m3_s,
        allowable_vapor_velocity_m_s,
        required_open_vapor_area_m2,
        vapor_required_vessel_area_m2,
        light,
        heavy,
        governing_constraint,
        required_vessel_area_m2,
        minimum_inside_diameter_m: 2.0 * (required_vessel_area_m2 / std::f64::consts::PI).sqrt(),
    };
    if result.numbers().into_iter().any(|v| !positive(v)) {
        return Err(SizingIssue::OutsideDomain(
            "sizing arithmetic exceeded the representable positive range".into(),
        ));
    }
    Ok(result)
}

impl LiquidLoad {
    fn holdup(
        self,
        flow_factor: f64,
        retention_s: f64,
        working_depth_m: f64,
    ) -> SeparatorLiquidHoldup {
        let design_flow_m3_s = self.flow_m3_s * flow_factor;
        let required_working_volume_m3 = design_flow_m3_s * retention_s;
        SeparatorLiquidHoldup {
            density_kg_m3: self.density_kg_m3,
            density_source: self.density_source,
            design_flow_m3_s,
            required_working_volume_m3,
            required_vessel_area_m2: required_working_volume_m3 / working_depth_m,
        }
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> ThreePhaseSeparatorSizingSpec {
        ThreePhaseSeparatorSizingSpec {
            vapor_k_m_s: 0.1,
            vapor_open_area_fraction: 0.5,
            light_retention_s: 100.0,
            heavy_retention_s: 100.0,
            light_working_depth_m: 1.0,
            heavy_working_depth_m: 0.5,
            vapor_flow_factor: 1.5,
            light_flow_factor: 2.0,
            heavy_flow_factor: 1.25,
            light_density_kg_m3: None,
            heavy_density_kg_m3: None,
        }
    }

    fn liquid(density_kg_m3: f64, flow_m3_s: f64) -> LiquidLoad {
        LiquidLoad {
            density_kg_m3,
            density_source: SeparatorLiquidDensitySource::UserSpecified,
            flow_m3_s,
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
    }

    #[test]
    fn vertical_screen_sizes_each_constraint_and_compares_full_areas() {
        let spec = basis();
        let light = liquid(500.0, 0.01);
        let heavy = liquid(1000.0, 0.004);
        let r = size(spec, 300.0, 1e5, 50.0, 0.4, light, heavy).unwrap();
        close(r.allowable_vapor_velocity_m_s, 0.3);
        close(r.vapor_design_flow_m3_s, 0.6);
        close(r.required_open_vapor_area_m2, 2.0);
        close(r.vapor_required_vessel_area_m2, 4.0);
        close(r.light.design_flow_m3_s, 0.02);
        close(r.light.required_working_volume_m3, 2.0);
        close(r.light.required_vessel_area_m2, 2.0);
        close(r.heavy.design_flow_m3_s, 0.005);
        close(r.heavy.required_working_volume_m3, 0.5);
        close(r.heavy.required_vessel_area_m2, 1.0);
        assert_eq!(
            r.governing_constraint,
            SeparatorSizingConstraint::VaporDisengagement
        );
        close(r.required_vessel_area_m2, 4.0);
        close(r.minimum_inside_diameter_m, 2.256_758_334_191_025);

        let r = size(spec, 300.0, 1e5, 50.0, 0.1, light, heavy).unwrap();
        assert_eq!(
            r.governing_constraint,
            SeparatorSizingConstraint::LightLiquidHoldup
        );
        close(r.required_vessel_area_m2, 2.0);

        let r = size(spec, 300.0, 1e5, 50.0, 0.1, light, liquid(1000.0, 0.02)).unwrap();
        assert_eq!(
            r.governing_constraint,
            SeparatorSizingConstraint::HeavyLiquidHoldup
        );
        close(r.required_vessel_area_m2, 5.0);
    }

    #[test]
    fn rejects_invalid_criteria_and_density_order_or_numerical_range() {
        for invalid in [
            ThreePhaseSeparatorSizingSpec {
                vapor_k_m_s: f64::NAN,
                ..basis()
            },
            ThreePhaseSeparatorSizingSpec {
                vapor_open_area_fraction: 1.01,
                ..basis()
            },
            ThreePhaseSeparatorSizingSpec {
                heavy_flow_factor: 0.99,
                ..basis()
            },
            ThreePhaseSeparatorSizingSpec {
                light_retention_s: 0.0,
                ..basis()
            },
            ThreePhaseSeparatorSizingSpec {
                heavy_working_depth_m: f64::INFINITY,
                ..basis()
            },
            ThreePhaseSeparatorSizingSpec {
                light_density_kg_m3: Some(-1.0),
                ..basis()
            },
        ] {
            assert!(matches!(
                invalid.validate(),
                Err(SizingIssue::InvalidBasis(_))
            ));
        }
        let light = liquid(500.0, 0.01);
        let heavy = liquid(1000.0, 0.004);
        for (gas_density, gas_flow, light, heavy) in [
            (500.0, 0.4, light, heavy),
            (50.0, 0.4, heavy, light),
            (50.0, f64::MAX, light, heavy),
        ] {
            assert!(matches!(
                size(basis(), 300.0, 1e5, gas_density, gas_flow, light, heavy),
                Err(SizingIssue::OutsideDomain(_))
            ));
        }
    }
}
