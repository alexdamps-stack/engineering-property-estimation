//! FEL-1/FEL-2 capacity on a constant, single-liquid-phase outlet basis.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use thermo_types::{Phase, ValidityStatus};

use crate::{MaterialStream, units::CalcContext};

/// Optional tank sizing inputs. Missing fields are reported by the sizing
/// screen independently of the material and energy balance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TankSizingSpec {
    /// Full-throughput hold-up or storage interval, s.
    pub interval_s: Option<f64>,
    /// Ratio of usable working volume to total internal volume, in (0, 1].
    pub working_fill_fraction: Option<f64>,
    /// Interior shape and dimension prescribed by the designer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<TankGeometry>,
}

/// Prescribed interior geometry for estimating dimensions from capacity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TankGeometry {
    /// Constant-diameter vertical cylinder with flat ends.
    VerticalFlatEndCylinder { inside_diameter_m: Option<f64> },
}

impl TankSizingSpec {
    /// Specified numerical values for project serialization checks.
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        let diameter = self.geometry.and_then(|g| match g {
            TankGeometry::VerticalFlatEndCylinder { inside_diameter_m } => inside_diameter_m,
        });
        [self.interval_s, self.working_fill_fraction, diameter]
            .into_iter()
            .flatten()
    }

    fn validated(&self) -> Result<(f64, f64, Option<f64>), String> {
        let interval = required_positive(self.interval_s, "Storage / hold-up interval (s)")?;
        let fill = required_positive(self.working_fill_fraction, "Working fill fraction")?;
        if fill > 1.0 {
            return Err("Working fill fraction must be at most 1.".into());
        }
        let diameter = match self.geometry {
            Some(TankGeometry::VerticalFlatEndCylinder { inside_diameter_m }) => {
                Some(required_positive(inside_diameter_m, "Inside diameter (m)")?)
            }
            None => None,
        };
        Ok((interval, fill, diameter))
    }
}

fn required_positive(value: Option<f64>, field: &str) -> Result<f64, String> {
    let value = value.ok_or_else(|| format!("{field} is required."))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{field} must be finite and positive."));
    }
    Ok(value)
}

/// Capacity estimate for the specified interval at the solved tank outlet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum TankSizing {
    Calculated(TankSizingValues),
    Unavailable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TankSizingValues {
    pub interval_s: f64,
    pub working_fill_fraction: f64,
    pub outlet_liquid_flow_m3_s: f64,
    pub working_volume_m3: f64,
    pub total_volume_m3: f64,
    pub density_basis: String,
    pub density_validity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_flat_end_cylinder: Option<TankCylinderDimensions>,
}

/// Internal dimensions of the prescribed vertical flat-ended cylinder.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TankCylinderDimensions {
    pub inside_diameter_m: f64,
    pub inside_height_m: f64,
}

impl TankSizingValues {
    /// Numerical values for project serialization checks.
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.interval_s,
            self.working_fill_fraction,
            self.outlet_liquid_flow_m3_s,
            self.working_volume_m3,
            self.total_volume_m3,
        ]
        .into_iter()
        .chain(
            self.vertical_flat_end_cylinder
                .into_iter()
                .flat_map(|d| [d.inside_diameter_m, d.inside_height_m]),
        )
    }
}

pub(super) fn estimate(
    spec: TankSizingSpec,
    outlet: &MaterialStream,
    ctx: &CalcContext,
) -> TankSizing {
    match sizing_values(spec, outlet, ctx) {
        Ok(values) => TankSizing::Calculated(values),
        Err(reason) => TankSizing::Unavailable { reason },
    }
}

fn sizing_values(
    spec: TankSizingSpec,
    outlet: &MaterialStream,
    ctx: &CalcContext,
) -> Result<TankSizingValues, String> {
    let (interval_s, working_fill_fraction, diameter) = spec.validated()?;
    if outlet.molar_flow_mol_s <= 0.0 {
        return Err("Tank sizing requires positive outlet throughput.".into());
    }
    let state = outlet.state.as_ref().ok_or("Missing tank outlet state.")?;
    let mut phases = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    let phase = phases
        .next()
        .filter(|p| p.phase == Phase::Liquid && phases.next().is_none())
        .ok_or("Tank sizing is limited to a single liquid phase at the tank outlet.")?;
    let density = ctx
        .package()
        .engineering_liquid_density(
            &phase.composition,
            phase.state.temperature_k,
            phase.state.pressure_pa,
        )
        .map_err(|e| format!("Outlet engineering liquid density: {e}"))?;
    let density_validity = match density.validity {
        ValidityStatus::WithinDeclaredDomain => "within declared domain",
        ValidityStatus::Unassessed => "unassessed",
        ValidityStatus::Extrapolated => {
            return Err("Outlet engineering liquid density is outside its declared domain.".into());
        }
    };
    let outlet_liquid_flow_m3_s = outlet.molar_flow_mol_s * density.molar_volume;
    let working_volume_m3 = outlet_liquid_flow_m3_s * interval_s;
    let total_volume_m3 = working_volume_m3 / working_fill_fraction;
    let vertical_flat_end_cylinder = diameter.map(|inside_diameter_m| TankCylinderDimensions {
        inside_diameter_m,
        inside_height_m: total_volume_m3 / (PI / 4.0 * inside_diameter_m) / inside_diameter_m,
    });
    let values = TankSizingValues {
        interval_s,
        working_fill_fraction,
        outlet_liquid_flow_m3_s,
        working_volume_m3,
        total_volume_m3,
        density_basis: format!(
            "{} v{} ({} {})",
            density.model.identifier,
            density.model.implementation_version,
            density.data.identifier,
            density.data.version
        ),
        density_validity: density_validity.into(),
        vertical_flat_end_cylinder,
    };
    if values.numbers().any(|v| !v.is_finite() || v <= 0.0) {
        return Err("Tank capacity or dimensions are outside the numerical range.".into());
    }
    Ok(values)
}
