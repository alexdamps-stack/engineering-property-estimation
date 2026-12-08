//! Preliminary constant-diameter shell sizing from an accepted MESH profile.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use thermo_models::RootSelection;
use thermo_types::CalculationError;

use super::packing::PackedStages;
use super::stages::Stage;
use crate::units::CalcContext;
use DistillationSizingResult::{
    Estimated, InvalidBasis, MissingData, OutsideValidityDomain, Unavailable,
};

/// User-supplied capacity and height basis for the optional FEL column screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistillationSizingSpec {
    /// Limiting superficial vapor velocity in m/s on the selected area basis.
    pub allowable_vapor_velocity_m_s: Option<f64>,
    /// Fraction of limiting velocity to use for design, in (0, 1].
    pub capacity_fraction: Option<f64>,
    /// Area used by the velocity basis divided by gross shell area, in (0, 1].
    pub vapor_area_fraction: Option<f64>,
    /// Total axial allowance for space outside the contacting section, in m.
    pub non_contacting_height_m: Option<f64>,
    pub height_basis: DistillationHeightBasis,
}

/// How the preliminary internal contacting height is determined.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DistillationHeightBasis {
    /// Convert equilibrium contacting stages to physical trays by overall efficiency.
    Trays {
        tray_spacing_m: Option<f64>,
        overall_tray_efficiency: Option<f64>,
    },
    /// Use the bed height already resolved by the column's HETP specification.
    Packed,
}

impl DistillationSizingSpec {
    /// Set numeric inputs for project file validation.
    pub fn numbers(self) -> impl Iterator<Item = f64> {
        let tray = match self.height_basis {
            DistillationHeightBasis::Trays {
                tray_spacing_m,
                overall_tray_efficiency,
            } => [tray_spacing_m, overall_tray_efficiency],
            DistillationHeightBasis::Packed => [None, None],
        };
        [
            self.allowable_vapor_velocity_m_s,
            self.capacity_fraction,
            self.vapor_area_fraction,
            self.non_contacting_height_m,
        ]
        .into_iter()
        .chain(tray)
        .flatten()
    }
}

/// Outcome of the optional sizing screen, independent of the MESH solve status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum DistillationSizingResult {
    Estimated { estimate: DistillationShellEstimate },
    MissingData { message: String },
    InvalidBasis { message: String },
    OutsideValidityDomain { message: String },
    Unavailable { message: String },
}

/// Vapor-load-based estimate of a single circular column shell.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistillationShellEstimate {
    /// One-based MESH stage. The last stage identifies vapor returned by the reboiler.
    pub controlling_stage: usize,
    pub controlling_vapor_mol_s: f64,
    pub controlling_vapor_m3_s: f64,
    /// Velocity limit after applying the capacity fraction, in m/s.
    pub design_vapor_velocity_m_s: f64,
    pub shell_area_m2: f64,
    pub shell_inside_diameter_m: f64,
    /// Physical tray count, absent for a packed bed.
    pub actual_trays: Option<u32>,
    pub contacting_height_m: f64,
    /// Contacting height plus the user-specified axial allowance.
    pub shell_straight_height_m: f64,
}

impl DistillationShellEstimate {
    /// Floating-point result quantities for project file validation.
    pub fn numbers(self) -> [f64; 7] {
        [
            self.controlling_vapor_mol_s,
            self.controlling_vapor_m3_s,
            self.design_vapor_velocity_m_s,
            self.shell_area_m2,
            self.shell_inside_diameter_m,
            self.contacting_height_m,
            self.shell_straight_height_m,
        ]
    }
}

pub(super) fn calculate(
    spec: DistillationSizingSpec,
    stages: &[Stage],
    bed: Option<PackedStages>,
    ctx: &CalcContext<'_>,
) -> DistillationSizingResult {
    screen(spec, stages, bed, |stage| {
        ctx.package()
            .homogeneous(
                &stage.y,
                stage.temperature_k,
                stage.pressure_pa,
                RootSelection::LargestVolume,
            )
            .map(|properties| properties.molar_volume)
    })
    .map_or_else(|issue| issue, |estimate| Estimated { estimate })
}

fn required(
    field: &str,
    value: Option<f64>,
    valid: impl FnOnce(f64) -> bool,
    range: &str,
) -> Result<f64, DistillationSizingResult> {
    let value = value.ok_or_else(|| MissingData {
        message: format!("{field} is required"),
    })?;
    if value.is_finite() && valid(value) {
        Ok(value)
    } else {
        Err(InvalidBasis {
            message: format!("{field} must be finite and {range}"),
        })
    }
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn screen(
    spec: DistillationSizingSpec,
    stages: &[Stage],
    bed: Option<PackedStages>,
    molar_volume: impl Fn(&Stage) -> Result<f64, CalculationError>,
) -> Result<DistillationShellEstimate, DistillationSizingResult> {
    let fraction = |x: f64| x > 0.0 && x <= 1.0;
    let allowable = required(
        "allowable_vapor_velocity_m_s",
        spec.allowable_vapor_velocity_m_s,
        |x| x > 0.0,
        "positive",
    )?;
    let capacity = required(
        "capacity_fraction",
        spec.capacity_fraction,
        fraction,
        "in (0, 1]",
    )?;
    let area = required(
        "vapor_area_fraction",
        spec.vapor_area_fraction,
        fraction,
        "in (0, 1]",
    )?;
    let allowance = required(
        "non_contacting_height_m",
        spec.non_contacting_height_m,
        |x| x >= 0.0,
        "nonnegative",
    )?;
    let internal = stages.len().saturating_sub(2);
    if internal == 0 {
        return Err(MissingData {
            message: "no solved contacting stages".into(),
        });
    }
    let (actual_trays, contacting_height_m) = match (spec.height_basis, bed) {
        (
            DistillationHeightBasis::Trays {
                tray_spacing_m,
                overall_tray_efficiency,
            },
            None,
        ) => {
            let spacing = required("tray_spacing_m", tray_spacing_m, |x| x > 0.0, "positive")?;
            let efficiency = required(
                "overall_tray_efficiency",
                overall_tray_efficiency,
                fraction,
                "in (0, 1]",
            )?;
            let trays = (internal as f64 / efficiency).ceil();
            if trays > f64::from(u32::MAX) {
                return Err(OutsideValidityDomain {
                    message: "physical tray count exceeds the supported integer range".into(),
                });
            }
            (Some(trays as u32), trays * spacing)
        }
        (DistillationHeightBasis::Packed, Some(bed)) => (None, bed.packed_height_m),
        _ => {
            return Err(InvalidBasis {
                message: "height_basis must match the column internals".into(),
            });
        }
    };

    // Sample total vapor leaving the contacting stages (including any vapor
    // side draw before removal) and the bottom reboiler return. The condenser
    // product is outside the shell screen.
    let mut controlling = None;
    for (index, stage) in stages.iter().enumerate().skip(1) {
        let number = index + 1;
        let flow = stage.vapor_out_mol_s();
        let volume = molar_volume(stage).map_err(|error| {
            let message = format!("stage {number} vapor molar volume: {error}");
            match error {
                CalculationError::MissingParameter(_) => MissingData { message },
                CalculationError::OutsideValidityDomain(_) => OutsideValidityDomain { message },
                _ => Unavailable { message },
            }
        })?;
        let load = flow * volume;
        if ![flow, volume, load].into_iter().all(positive_finite) {
            return Err(OutsideValidityDomain {
                message: format!(
                    "stage {number} must have finite positive vapor flow, molar volume and volumetric load"
                ),
            });
        }
        if controlling.is_none_or(|(_, _, largest)| load > largest) {
            controlling = Some((number, flow, load));
        }
    }
    let (controlling_stage, controlling_vapor_mol_s, controlling_vapor_m3_s) =
        controlling.expect("contacting stages are present");
    let design_vapor_velocity_m_s = allowable * capacity;
    let shell_area_m2 = (controlling_vapor_m3_s / design_vapor_velocity_m_s) / area;
    let estimate = DistillationShellEstimate {
        controlling_stage,
        controlling_vapor_mol_s,
        controlling_vapor_m3_s,
        design_vapor_velocity_m_s,
        shell_area_m2,
        shell_inside_diameter_m: 2.0 * (shell_area_m2 / PI).sqrt(),
        actual_trays,
        contacting_height_m,
        shell_straight_height_m: contacting_height_m + allowance,
    };
    if estimate.numbers().into_iter().all(positive_finite) {
        Ok(estimate)
    } else {
        Err(OutsideValidityDomain {
            message: "the specified basis does not yield finite positive shell dimensions".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::columns::packing::{PackedSectionBasis, PackedSectionSpec, StageRounding};

    fn stage(vapor_mol_s: f64, vapor_draw_mol_s: f64) -> Stage {
        let mut stage = Stage::equilibrium(300.0, 100_000.0, 100.0, vapor_mol_s, vec![], vec![]);
        stage.vapor_draw_mol_s = vapor_draw_mol_s;
        stage
    }

    fn tray_basis() -> DistillationSizingSpec {
        DistillationSizingSpec {
            allowable_vapor_velocity_m_s: Some(2.0),
            capacity_fraction: Some(0.5),
            vapor_area_fraction: Some(0.5),
            non_contacting_height_m: Some(1.2),
            height_basis: DistillationHeightBasis::Trays {
                tray_spacing_m: Some(0.6),
                overall_tray_efficiency: Some(0.75),
            },
        }
    }

    #[test]
    fn maximum_actual_vapor_volume_controls_shell_area_and_height_uses_physical_trays() {
        let stages = [
            stage(500.0, 0.0),
            stage(100.0, 0.0),
            stage(50.0, 50.0),
            stage(250.0, 0.0),
        ];
        let result = screen(tray_basis(), &stages, None, |stage| {
            Ok(match stage.vapor_mol_s {
                100.0 => 0.02,
                50.0 => 0.04,
                250.0 => 0.01,
                _ => panic!("condenser must be excluded"),
            })
        })
        .unwrap();
        assert_eq!(result.controlling_stage, 3);
        assert_eq!(result.controlling_vapor_mol_s, 100.0);
        assert_eq!(result.controlling_vapor_m3_s, 4.0);
        assert_eq!(result.design_vapor_velocity_m_s, 1.0);
        assert_eq!(result.shell_area_m2, 8.0);
        assert!((result.shell_inside_diameter_m - (32.0 / PI).sqrt()).abs() < 1e-14);
        assert_eq!(result.actual_trays, Some(3));
        assert!((result.contacting_height_m - 1.8).abs() < 1e-14);
        assert!((result.shell_straight_height_m - 3.0).abs() < 1e-14);
    }

    #[test]
    fn reboiler_return_can_control_packed_shell_and_height_matches_resolved_bed() {
        let bed = PackedSectionSpec {
            hetp_m: Some(0.5),
            basis: PackedSectionBasis::PackedHeight {
                height_m: Some(1.1),
                rounding: StageRounding::Nearest,
            },
            ..Default::default()
        }
        .resolve()
        .unwrap();
        let basis = DistillationSizingSpec {
            height_basis: DistillationHeightBasis::Packed,
            ..tray_basis()
        };
        let stages = [
            stage(0.0, 0.0),
            stage(60.0, 0.0),
            stage(70.0, 0.0),
            stage(80.0, 0.0),
        ];
        let result = screen(basis, &stages, Some(bed), |_| Ok(0.01)).unwrap();
        assert_eq!(result.controlling_stage, 4);
        assert_eq!(result.controlling_vapor_m3_s, 0.8);
        assert_eq!(result.actual_trays, None);
        assert_eq!(result.contacting_height_m, 1.1);
        assert!((result.shell_straight_height_m - 2.3).abs() < 1e-14);
    }

    #[test]
    fn invalid_or_missing_inputs_are_diagnosed_before_getting_vapor_properties() {
        let stages = [stage(0.0, 0.0), stage(1.0, 0.0), stage(1.0, 0.0)];
        for basis in [
            DistillationSizingSpec {
                allowable_vapor_velocity_m_s: Some(f64::NAN),
                ..tray_basis()
            },
            DistillationSizingSpec {
                allowable_vapor_velocity_m_s: Some(0.0),
                ..tray_basis()
            },
            DistillationSizingSpec {
                capacity_fraction: Some(1.01),
                ..tray_basis()
            },
            DistillationSizingSpec {
                vapor_area_fraction: Some(0.0),
                ..tray_basis()
            },
            DistillationSizingSpec {
                non_contacting_height_m: Some(-1.0),
                ..tray_basis()
            },
            DistillationSizingSpec {
                height_basis: DistillationHeightBasis::Packed,
                ..tray_basis()
            },
            DistillationSizingSpec {
                height_basis: DistillationHeightBasis::Trays {
                    tray_spacing_m: Some(0.5),
                    overall_tray_efficiency: Some(0.0),
                },
                ..tray_basis()
            },
        ] {
            assert!(matches!(
                screen(basis, &stages, None, |_| unreachable!()),
                Err(InvalidBasis { .. })
            ));
        }
        let incomplete = DistillationSizingSpec {
            allowable_vapor_velocity_m_s: None,
            ..tray_basis()
        };
        assert_eq!(
            screen(incomplete, &stages, None, |_| unreachable!()),
            Err(MissingData {
                message: "allowable_vapor_velocity_m_s is required".into()
            })
        );
    }

    #[test]
    fn missing_stage_volume_and_out_of_domain_results_have_stage_context() {
        let stages = [stage(0.0, 0.0), stage(1.0, 0.0), stage(1.0, 0.0)];
        assert!(matches!(
            screen(tray_basis(), &stages, None, |_| Err(
                CalculationError::MissingParameter("test volume".into())
            )),
            Err(MissingData { message }) if message.contains("stage 2") && message.contains("test volume")
        ));
        assert!(matches!(
            screen(tray_basis(), &stages, None, |_| Ok(0.0)),
            Err(OutsideValidityDomain { message }) if message.contains("stage 2")
        ));
        assert!(matches!(
            screen(tray_basis(), &stages, None, |_| Ok(f64::MAX)),
            Err(OutsideValidityDomain { message }) if message.contains("shell dimensions")
        ));
    }
}
