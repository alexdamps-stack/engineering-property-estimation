//! FEL cross-section from a specified combined superficial liquid loading.

use serde::{Deserialize, Serialize};
use thermo_types::ValidityStatus;

use super::{StageFlows, StageProperties};

/// User-supplied hydraulic basis. Blank fields leave the sizing incomplete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractorSizingSpec {
    /// Permissible sum of extract and raffinate superficial velocities, m/s,
    /// both based on the gross internal cross-section of the contactor.
    pub permissible_combined_velocity_m_s: Option<f64>,
    /// Multiplier on both solved phase loads, dimensionless and at least one.
    pub liquid_load_factor: Option<f64>,
}

/// Actual outgoing liquid volume rates evaluated at one solved stage.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractorStageLoad {
    pub extract_m3_s: f64,
    pub raffinate_m3_s: f64,
}

/// Preliminary contact-section dimensions for a user-supplied loading limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractorSizingEstimate {
    pub permissible_combined_velocity_m_s: f64,
    pub liquid_load_factor: f64,
    /// Unfactored stage loads, ordered from the feed end.
    pub stage_loads: Vec<ExtractorStageLoad>,
    /// One-based stage number from the feed end, first in case of a tie.
    pub controlling_stage: usize,
    pub required_cross_section_m2: f64,
    pub equivalent_inside_diameter_m: f64,
    /// Gross geometric packed section volume, when a packed height was resolved.
    pub packed_section_volume_m3: Option<f64>,
}

impl ExtractorSizingEstimate {
    /// Numeric values for the project file's finiteness checks.
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [
            self.permissible_combined_velocity_m_s,
            self.liquid_load_factor,
            self.required_cross_section_m2,
            self.equivalent_inside_diameter_m,
        ]
        .into_iter()
        .chain(self.packed_section_volume_m3)
        .chain(
            self.stage_loads
                .iter()
                .flat_map(|load| [load.extract_m3_s, load.raffinate_m3_s]),
        )
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

impl ExtractorSizingSpec {
    /// Validate the basis independently of the equilibrium specification.
    fn basis(self) -> Result<(f64, f64), String> {
        let velocity = self.permissible_combined_velocity_m_s;
        let factor = self.liquid_load_factor;
        let (Some(velocity), Some(factor)) = (velocity, factor) else {
            return Err(
                "LLX-SIZING-MISSING-BASIS: enter permissible combined liquid velocity (m/s) and liquid load factor"
                    .into(),
            );
        };
        if !positive(velocity) {
            return Err(
                "LLX-SIZING-INVALID-BASIS: permissible combined liquid velocity (m/s) must be finite and positive"
                    .into(),
            );
        }
        if !factor.is_finite() || factor < 1.0 {
            return Err(
                "LLX-SIZING-INVALID-BASIS: liquid load factor must be finite and at least 1".into(),
            );
        }
        Ok((velocity, factor))
    }
}

pub(super) fn estimate(
    spec: ExtractorSizingSpec,
    stages: &[StageFlows],
    properties: &[StageProperties],
    packed_height_m: Option<f64>,
    warnings: &mut Vec<String>,
) -> Result<ExtractorSizingEstimate, String> {
    let (velocity, factor) = spec.basis()?;
    let mut loads = Vec::with_capacity(stages.len());
    let mut first_unassessed_stage = None;
    for (index, (stage, props)) in stages.iter().zip(properties).enumerate() {
        let number = index + 1;
        for (phase, state) in [("extract", &props.extract), ("raffinate", &props.raffinate)] {
            if !positive(state.molar_volume) || !positive(state.mass_density) {
                return Err(format!(
                    "LLX-SIZING-MISSING-PROPERTY: stage {number} {phase} needs positive finite liquid molar volume and density"
                ));
            }
            match state.validity {
                ValidityStatus::Extrapolated => {
                    return Err(format!(
                        "LLX-SIZING-OUTSIDE-DOMAIN: stage {number} {phase} properties are extrapolated"
                    ));
                }
                ValidityStatus::Unassessed => {
                    first_unassessed_stage.get_or_insert(number);
                }
                ValidityStatus::WithinDeclaredDomain => {}
            }
        }
        if props.extract.mass_density == props.raffinate.mass_density {
            return Err(format!(
                "LLX-SIZING-OUTSIDE-DOMAIN: stage {number} has equal liquid densities"
            ));
        }
        loads.push(ExtractorStageLoad {
            extract_m3_s: stage.extract_total() * props.extract.molar_volume,
            raffinate_m3_s: stage.raffinate_total() * props.raffinate.molar_volume,
        });
    }
    let result = size_loads(velocity, factor, loads, packed_height_m)?;
    if let Some(stage) = first_unassessed_stage {
        warnings.push(format!(
            "LLX-SIZING-UNASSESSED-PROPERTIES: package validity is unassessed for liquid properties, first seen at stage {stage}"
        ));
    }
    Ok(result)
}

fn size_loads(
    velocity: f64,
    factor: f64,
    stage_loads: Vec<ExtractorStageLoad>,
    packed_height_m: Option<f64>,
) -> Result<ExtractorSizingEstimate, String> {
    let mut peak_m3_s = 0.0;
    let mut controlling_stage = 0;
    for (index, load) in stage_loads.iter().enumerate() {
        let stage = index + 1;
        let total = load.extract_m3_s + load.raffinate_m3_s;
        if !positive(load.extract_m3_s) || !positive(load.raffinate_m3_s) || !positive(total) {
            return Err(format!(
                "LLX-SIZING-OUTSIDE-DOMAIN: stage {stage} needs two positive finite liquid volume rates and a finite combined load"
            ));
        }
        if total > peak_m3_s {
            peak_m3_s = total;
            controlling_stage = stage;
        }
    }
    let area = peak_m3_s * factor / velocity;
    let diameter = 2.0 * (area / std::f64::consts::PI).sqrt();
    let volume = packed_height_m.map(|height| height * area);
    if !positive(area) || !positive(diameter) || volume.is_some_and(|v| !positive(v)) {
        return Err(
            "LLX-SIZING-OUTSIDE-DOMAIN: calculated dimensions must be finite and positive".into(),
        );
    }
    Ok(ExtractorSizingEstimate {
        permissible_combined_velocity_m_s: velocity,
        liquid_load_factor: factor,
        stage_loads,
        controlling_stage,
        required_cross_section_m2: area,
        equivalent_inside_diameter_m: diameter,
        packed_section_volume_m3: volume,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_paired_stage_load_sets_dimensions() {
        let stage_loads = vec![
            ExtractorStageLoad {
                extract_m3_s: 0.001,
                raffinate_m3_s: 0.006,
            },
            ExtractorStageLoad {
                extract_m3_s: 0.005,
                raffinate_m3_s: 0.003,
            },
            ExtractorStageLoad {
                extract_m3_s: 0.003,
                raffinate_m3_s: 0.005,
            },
        ];
        let estimate = size_loads(0.01, 1.25, stage_loads.clone(), Some(4.0)).unwrap();
        assert_eq!(estimate.stage_loads, stage_loads);
        assert_eq!(estimate.controlling_stage, 2);
        assert!((estimate.required_cross_section_m2 - 1.0).abs() < 1e-12);
        assert!(
            (estimate.equivalent_inside_diameter_m - std::f64::consts::FRAC_2_SQRT_PI).abs()
                < 1e-12
        );
        assert!((estimate.packed_section_volume_m3.unwrap() - 4.0).abs() < 1e-12);
    }

    #[test]
    fn invalid_or_missing_basis_is_diagnosed() {
        let basis = ExtractorSizingSpec {
            permissible_combined_velocity_m_s: Some(0.01),
            liquid_load_factor: Some(1.0),
        };
        assert!(basis.basis().is_ok());
        assert!(
            ExtractorSizingSpec::default()
                .basis()
                .unwrap_err()
                .contains("MISSING-BASIS")
        );
        for velocity in [0.0, -0.01, f64::INFINITY, f64::NAN] {
            let bad = ExtractorSizingSpec {
                permissible_combined_velocity_m_s: Some(velocity),
                ..basis
            };
            assert!(bad.basis().unwrap_err().contains("INVALID-BASIS"));
        }
        for factor in [0.99, f64::INFINITY, f64::NAN] {
            let bad = ExtractorSizingSpec {
                liquid_load_factor: Some(factor),
                ..basis
            };
            assert!(bad.basis().unwrap_err().contains("INVALID-BASIS"));
        }
    }

    #[test]
    fn absent_or_nonfinite_liquid_load_and_overflow_are_outside_domain() {
        for extract_m3_s in [0.0, f64::NAN, f64::MAX] {
            let loads = vec![ExtractorStageLoad {
                extract_m3_s,
                raffinate_m3_s: 0.006,
            }];
            let error = size_loads(0.01, 1.25, loads, None).unwrap_err();
            assert!(error.contains("OUTSIDE-DOMAIN"));
        }
    }
}
