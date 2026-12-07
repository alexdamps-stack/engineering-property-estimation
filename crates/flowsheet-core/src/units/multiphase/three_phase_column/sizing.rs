//! Preliminary uniform shell diameter from a supplied gross-area vapor velocity limit.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use thermo_types::ValidityStatus;

use super::{Block, BlockProperties, total};

/// User-supplied FEL-1/FEL-2 basis. Unset values produce a sizing diagnostic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThreePhaseColumnSizingBasis {
    /// Limiting superficial vapor velocity, m/s, on gross internal shell area.
    /// The limit must apply to the selected internals and all stage phase loads.
    pub vapor_velocity_limit_m_s: Option<f64>,
    /// Fraction of the supplied limit to use, in (0, 1].
    pub velocity_fraction: Option<f64>,
    /// Factor applied to the solved vapor load for design, at least 1.
    pub vapor_load_factor: Option<f64>,
}

/// Outcome of an enabled sizing screen. Unavailable sizing leaves the
/// equilibrium solution and its streams usable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ThreePhaseColumnSizing {
    Screened(ThreePhaseColumnSizingScreen),
    Unavailable { message: String },
}

/// Actual phase volumes leaving one equilibrium stage at its solved state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseStageLoads {
    pub stage: usize,
    pub vapor_m3_s: f64,
    /// The only liquid on a VLE stage, or the light liquid on a VLLE stage.
    pub liquid_m3_s: f64,
    pub heavy_liquid_m3_s: Option<f64>,
}

impl ThreePhaseStageLoads {
    pub fn total_liquid_m3_s(&self) -> f64 {
        self.liquid_m3_s + self.heavy_liquid_m3_s.unwrap_or(0.0)
    }
}

/// Vapor-load screen for a circular contacting shell, with decanter throughput
/// reported separately. Stage N vapor is reboiler boilup into the shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseColumnSizingScreen {
    pub controlling_stage: usize,
    pub design_vapor_m3_s: f64,
    pub allowable_vapor_velocity_m_s: f64,
    pub gross_shell_area_m2: f64,
    pub shell_inside_diameter_m: f64,
    /// Stages 2..N, including reboiler boilup and bottoms. Stage 1 is the decanter.
    pub stage_loads: Vec<ThreePhaseStageLoads>,
    /// Total phase throughput at the decanter state, before reflux/product splits.
    pub decanter_light_m3_s: f64,
    pub decanter_heavy_m3_s: f64,
    /// One-based stages where the package flagged a phase as extrapolated.
    pub extrapolated_stages: Vec<usize>,
}

impl ThreePhaseColumnSizingScreen {
    /// Numeric values checked by the project serializer.
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [
            self.design_vapor_m3_s,
            self.allowable_vapor_velocity_m_s,
            self.gross_shell_area_m2,
            self.shell_inside_diameter_m,
            self.decanter_light_m3_s,
            self.decanter_heavy_m3_s,
        ]
        .into_iter()
        .chain(self.stage_loads.iter().flat_map(|stage| {
            [stage.vapor_m3_s, stage.liquid_m3_s]
                .into_iter()
                .chain(stage.heavy_liquid_m3_s)
        }))
    }
}

fn input(
    value: Option<f64>,
    name: &str,
    valid: impl Fn(f64) -> bool,
    domain: &str,
) -> Result<f64, String> {
    let value = value.ok_or_else(|| format!("Enter {name}."))?;
    if !value.is_finite() || !valid(value) {
        return Err(format!("{name} must be finite and {domain}."));
    }
    Ok(value)
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn phase_load(stage: usize, phase: &str, mol_s: f64, molar_volume: f64) -> Result<f64, String> {
    if !positive_finite(molar_volume) {
        return Err(format!(
            "Stage {stage} lacks a finite positive {phase} molar volume from the property package."
        ));
    }
    let m3_s = mol_s * molar_volume;
    if !positive_finite(m3_s) {
        return Err(format!(
            "Stage {stage} {phase} flow is outside the positive finite volumetric-load domain."
        ));
    }
    Ok(m3_s)
}

fn stage_loads(
    stage: usize,
    b: &Block,
    p: &BlockProperties,
) -> Result<ThreePhaseStageLoads, String> {
    let vapor = phase_load(stage, "vapor", total(&b.v), p.second.molar_volume)?;
    let first = phase_load(stage, "liquid", total(&b.l), p.first.molar_volume)?;
    let (liquid, heavy) = if let Some(third) = &p.third {
        let second = phase_load(stage, "second liquid", total(&b.l2), third.molar_volume)?;
        if p.first.mass_density <= third.mass_density {
            (first, Some(second))
        } else {
            (second, Some(first))
        }
    } else {
        (first, None)
    };
    let loads = ThreePhaseStageLoads {
        stage,
        vapor_m3_s: vapor,
        liquid_m3_s: liquid,
        heavy_liquid_m3_s: heavy,
    };
    if !loads.total_liquid_m3_s().is_finite() {
        return Err(format!(
            "Stage {stage} total liquid load exceeds the finite range."
        ));
    }
    Ok(loads)
}

fn screen(
    basis: ThreePhaseColumnSizingBasis,
    stages: impl Iterator<Item = Result<ThreePhaseStageLoads, String>>,
    decanter: impl FnOnce() -> Result<[f64; 2], String>,
) -> Result<ThreePhaseColumnSizingScreen, String> {
    let limit = input(
        basis.vapor_velocity_limit_m_s,
        "Gross-area vapor velocity limit (m/s)",
        |v| v > 0.0,
        "greater than zero",
    )?;
    let fraction = input(
        basis.velocity_fraction,
        "Velocity fraction",
        |v| v > 0.0 && v <= 1.0,
        "in (0, 1]",
    )?;
    let load_factor = input(
        basis.vapor_load_factor,
        "Vapor load factor",
        |v| v >= 1.0,
        "at least 1",
    )?;
    let allowable = limit * fraction;
    if !positive_finite(allowable) {
        return Err("Derated vapor velocity is outside the positive finite range.".into());
    }
    let stage_loads = stages.collect::<Result<Vec<_>, _>>()?;
    // Keep the first (topmost) stage in a tie.
    let controlling = stage_loads
        .iter()
        .rev()
        .max_by(|a, b| a.vapor_m3_s.total_cmp(&b.vapor_m3_s))
        .ok_or("No solved column vapor loads are available.")?;
    let design_vapor_m3_s = controlling.vapor_m3_s * load_factor;
    let gross_shell_area_m2 = design_vapor_m3_s / allowable;
    if !positive_finite(gross_shell_area_m2) {
        return Err("Calculated shell area is outside the positive finite range.".into());
    }
    let [decanter_light_m3_s, decanter_heavy_m3_s] = decanter()?;
    Ok(ThreePhaseColumnSizingScreen {
        controlling_stage: controlling.stage,
        design_vapor_m3_s,
        allowable_vapor_velocity_m_s: allowable,
        gross_shell_area_m2,
        shell_inside_diameter_m: gross_shell_area_m2.sqrt() * (4.0 / PI).sqrt(),
        stage_loads,
        decanter_light_m3_s,
        decanter_heavy_m3_s,
        extrapolated_stages: Vec::new(),
    })
}

pub(super) fn evaluate(
    basis: ThreePhaseColumnSizingBasis,
    decoded: &[Block],
    properties: &[BlockProperties],
) -> ThreePhaseColumnSizing {
    let stages = decoded
        .iter()
        .zip(properties)
        .enumerate()
        .skip(1)
        .map(|(index, (b, p))| stage_loads(index + 1, b, p));
    let decanter = || {
        let b = &decoded[0];
        let p = &properties[0];
        Ok([
            phase_load(
                1,
                "decanter light liquid",
                total(&b.l),
                p.first.molar_volume,
            )?,
            phase_load(
                1,
                "decanter heavy liquid",
                total(&b.v),
                p.second.molar_volume,
            )?,
        ])
    };
    match screen(basis, stages, decanter) {
        Ok(mut result) => {
            result.extrapolated_stages = properties
                .iter()
                .enumerate()
                .filter_map(|(index, phases)| {
                    [&phases.first, &phases.second]
                        .into_iter()
                        .chain(phases.third.as_ref())
                        .any(|phase| phase.validity == ValidityStatus::Extrapolated)
                        .then_some(index + 1)
                })
                .collect();
            ThreePhaseColumnSizing::Screened(result)
        }
        Err(message) => ThreePhaseColumnSizing::Unavailable { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> ThreePhaseColumnSizingBasis {
        ThreePhaseColumnSizingBasis {
            vapor_velocity_limit_m_s: Some(2.0),
            velocity_fraction: Some(0.75),
            vapor_load_factor: Some(1.25),
        }
    }

    #[test]
    fn highest_actual_vapor_volume_controls_gross_shell_area() {
        // Stage 2 has a higher vapor molar rate, but stage 3 has a larger volume.
        let stage = |stage, vapor_m3_s, liquid_m3_s, heavy_liquid_m3_s| {
            Ok(ThreePhaseStageLoads {
                stage,
                vapor_m3_s,
                liquid_m3_s,
                heavy_liquid_m3_s,
            })
        };
        let stages = [
            stage(2, phase_load(2, "vapor", 160.0, 0.02).unwrap(), 0.03, None),
            stage(
                3,
                phase_load(3, "vapor", 120.0, 0.04).unwrap(),
                0.02,
                Some(0.01),
            ),
            stage(4, phase_load(4, "vapor", 120.0, 0.04).unwrap(), 0.04, None),
        ];
        let result = screen(basis(), stages.into_iter(), || Ok([0.06, 0.05])).unwrap();
        assert_eq!(result.controlling_stage, 3);
        assert_eq!(result.allowable_vapor_velocity_m_s, 1.5);
        assert!((result.design_vapor_m3_s - 6.0).abs() < 1e-14);
        assert!((result.gross_shell_area_m2 - 4.0).abs() < 1e-14);
        assert!((result.shell_inside_diameter_m - 4.0 / PI.sqrt()).abs() < 1e-14);
        assert!((result.stage_loads[1].total_liquid_m3_s() - 0.03).abs() < 1e-14);
        assert_eq!(
            [result.decanter_light_m3_s, result.decanter_heavy_m3_s],
            [0.06, 0.05]
        );
    }

    #[test]
    fn missing_invalid_and_unrepresentable_sizing_inputs_are_diagnosed() {
        let error = |basis| screen(basis, std::iter::empty(), || unreachable!()).unwrap_err();
        assert!(error(ThreePhaseColumnSizingBasis::default()).contains("Enter"));
        for invalid in [0.0, -1.0, f64::INFINITY, f64::NAN] {
            assert!(
                error(ThreePhaseColumnSizingBasis {
                    vapor_velocity_limit_m_s: Some(invalid),
                    ..basis()
                })
                .contains("velocity limit")
            );
        }
        assert!(
            error(ThreePhaseColumnSizingBasis {
                velocity_fraction: Some(1.01),
                ..basis()
            })
            .contains("Velocity fraction")
        );
        assert!(
            error(ThreePhaseColumnSizingBasis {
                vapor_load_factor: Some(0.99),
                ..basis()
            })
            .contains("Vapor load factor")
        );
        assert!(
            error(ThreePhaseColumnSizingBasis {
                vapor_velocity_limit_m_s: Some(f64::from_bits(1)),
                velocity_fraction: Some(0.25),
                ..basis()
            })
            .contains("outside the positive finite range")
        );
        assert!(error(basis()).contains("No solved column vapor loads"));
        assert!(
            phase_load(4, "second liquid", 4.0, f64::NAN)
                .unwrap_err()
                .contains("Stage 4")
        );
        assert!(
            phase_load(4, "vapor", f64::MAX, 2.0)
                .unwrap_err()
                .contains("outside")
        );
    }
}
