//! User-criteria FEL shell screen of an accepted petroleum fractionator solve.

use property_packages::RootSelection;
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, ValidityStatus};

use super::distillation::DistillationColumnResult;
use super::petroleum::PetroleumFractionatorSpec;
use super::stages::Stage;
use super::{CalcContext, ColumnInternals};

/// User-selected limits on interstage traffic, at actual stage conditions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumSizingBasis {
    /// Maximum vapor velocity in the specified effective area, m/s.
    pub vapor_velocity_limit_m_s: f64,
    /// Maximum liquid velocity in the specified effective area, m/s.
    pub liquid_velocity_limit_m_s: f64,
    /// Effective vapor area divided by inside shell area, in (0, 1].
    pub vapor_area_fraction: f64,
    /// Effective liquid area divided by inside shell area, in (0, 1].
    pub liquid_area_fraction: f64,
    /// Multiplier on both operating volume flows, at least 1.
    pub traffic_multiplier: f64,
    pub height: PetroleumSizingHeight,
    /// Combined non-contacting axial shell allowance, m.
    pub axial_allowance_m: f64,
}

/// Basis for converting the installed contacting section to an axial length.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PetroleumSizingHeight {
    Trays {
        tray_spacing_m: f64,
        overall_tray_efficiency: f64,
    },
    /// Use the solved packed bed height from the column specification.
    PackedBed,
}

impl PetroleumSizingBasis {
    /// Numeric fields for project persistence validation.
    pub fn numbers(self) -> impl Iterator<Item = f64> {
        let tray_numbers = match self.height {
            PetroleumSizingHeight::Trays {
                tray_spacing_m,
                overall_tray_efficiency,
            } => Some([tray_spacing_m, overall_tray_efficiency]),
            PetroleumSizingHeight::PackedBed => None,
        };
        [
            self.vapor_velocity_limit_m_s,
            self.liquid_velocity_limit_m_s,
            self.vapor_area_fraction,
            self.liquid_area_fraction,
            self.traffic_multiplier,
            self.axial_allowance_m,
        ]
        .into_iter()
        .chain(tray_numbers.into_iter().flatten())
    }

    fn hydraulic_issues(self) -> impl Iterator<Item = &'static str> {
        [
            (
                positive(self.vapor_velocity_limit_m_s),
                "vapor_velocity_limit_m_s must be finite and positive",
            ),
            (
                positive(self.liquid_velocity_limit_m_s),
                "liquid_velocity_limit_m_s must be finite and positive",
            ),
            (
                fraction(self.vapor_area_fraction),
                "vapor_area_fraction must be in (0, 1]",
            ),
            (
                fraction(self.liquid_area_fraction),
                "liquid_area_fraction must be in (0, 1]",
            ),
            (
                self.traffic_multiplier.is_finite() && self.traffic_multiplier >= 1.0,
                "traffic_multiplier must be finite and at least 1",
            ),
        ]
        .into_iter()
        .filter_map(|(valid, message)| (!valid).then_some(message))
    }
}

/// Phase and originating stage of the controlling interstage load.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PetroleumSizingPhase {
    Vapor,
    Liquid,
}

/// One interstage stream. End stages appear only for reflux and boilup.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumSizingLoad {
    /// One-based originating stage, including the condenser as stage 1.
    pub stage: usize,
    pub phase: PetroleumSizingPhase,
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub molar_flow_mol_s: f64,
    pub actual_flow_m3_s: f64,
    pub required_shell_area_m2: f64,
}

impl PetroleumSizingLoad {
    fn numbers(self) -> [f64; 5] {
        [
            self.temperature_k,
            self.pressure_pa,
            self.molar_flow_mol_s,
            self.actual_flow_m3_s,
            self.required_shell_area_m2,
        ]
    }
}

/// Separate pump-around demand, at the converged operating point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumPumpAroundDemand {
    pub pump_around: usize,
    pub draw_stage: u16,
    pub return_stage: u16,
    pub circulation_mol_s: f64,
    pub cooling_duty_w: f64,
}

/// Separate side-stripper demand, at the converged operating point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumSideStripperDemand {
    pub side_stripper: usize,
    pub side_product: u16,
    pub draw_stage: u16,
    pub return_stage: u16,
    pub equilibrium_stages: u16,
    pub draw_mol_s: f64,
    pub vapor_return_mol_s: f64,
    pub reboiler_duty_w: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PetroleumSizingIssue {
    InvalidBasis,
    MissingData,
    OutsideValidityDomain,
    PropertyEvaluationFailed,
    VolumeValidityUnassessed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumSizingDiagnostic {
    pub issue: PetroleumSizingIssue,
    pub stage: Option<usize>,
    pub phase: Option<PetroleumSizingPhase>,
    pub message: String,
}

/// Uniform inside diameter and axial envelope of the main process shell.
/// Side-section figures are operating demands for separate equipment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetroleumSizingResult {
    pub main_shell_inside_diameter_m: Option<f64>,
    pub controlling_load: Option<PetroleumSizingLoad>,
    pub interstage_loads: Vec<PetroleumSizingLoad>,
    /// `None` for packed internals or unresolved tray height.
    pub actual_trays: Option<u32>,
    pub contacting_height_m: Option<f64>,
    pub main_shell_axial_length_m: Option<f64>,
    pub pump_arounds: Vec<PetroleumPumpAroundDemand>,
    pub side_strippers: Vec<PetroleumSideStripperDemand>,
    pub diagnostics: Vec<PetroleumSizingDiagnostic>,
}

impl PetroleumSizingResult {
    /// Numeric fields for project persistence validation.
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [
            self.main_shell_inside_diameter_m,
            self.contacting_height_m,
            self.main_shell_axial_length_m,
        ]
        .into_iter()
        .flatten()
        .chain(
            self.controlling_load
                .into_iter()
                .flat_map(PetroleumSizingLoad::numbers),
        )
        .chain(
            self.interstage_loads
                .iter()
                .copied()
                .flat_map(PetroleumSizingLoad::numbers),
        )
        .chain(
            self.pump_arounds
                .iter()
                .flat_map(|p| [p.circulation_mol_s, p.cooling_duty_w]),
        )
        .chain(
            self.side_strippers
                .iter()
                .flat_map(|s| [s.draw_mol_s, s.vapor_return_mol_s, s.reboiler_duty_w]),
        )
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn fraction(value: f64) -> bool {
    positive(value) && value <= 1.0
}

fn diagnostic(
    issue: PetroleumSizingIssue,
    message: impl Into<String>,
) -> PetroleumSizingDiagnostic {
    PetroleumSizingDiagnostic {
        issue,
        stage: None,
        phase: None,
        message: message.into(),
    }
}

fn heights(
    basis: PetroleumSizingBasis,
    internals: ColumnInternals,
    packed_height_m: Option<f64>,
    result: &mut PetroleumSizingResult,
) {
    use PetroleumSizingIssue::{InvalidBasis, MissingData, OutsideValidityDomain};
    let height = match (basis.height, internals) {
        (
            PetroleumSizingHeight::Trays {
                tray_spacing_m,
                overall_tray_efficiency,
            },
            ColumnInternals::Trays(ideal),
        ) => {
            if !positive(tray_spacing_m) || !fraction(overall_tray_efficiency) {
                result.diagnostics.push(diagnostic(InvalidBasis, "tray_spacing_m must be finite and positive and overall_tray_efficiency must be in (0, 1]"));
                return;
            }
            let actual = (f64::from(ideal) / overall_tray_efficiency).ceil();
            if actual > f64::from(u32::MAX) {
                result.diagnostics.push(diagnostic(
                    OutsideValidityDomain,
                    "actual tray count exceeds the supported range",
                ));
                return;
            }
            result.actual_trays = Some(actual as u32);
            actual * tray_spacing_m
        }
        (PetroleumSizingHeight::PackedBed, ColumnInternals::Packed(_)) => {
            let Some(height) = packed_height_m else {
                result.diagnostics.push(diagnostic(
                    MissingData,
                    "solved packed bed height is unavailable",
                ));
                return;
            };
            height
        }
        _ => {
            result.diagnostics.push(diagnostic(
                InvalidBasis,
                "height criterion must match the column internals",
            ));
            return;
        }
    };
    if !positive(height) {
        result.diagnostics.push(diagnostic(
            OutsideValidityDomain,
            "contacting section height is outside the finite positive range",
        ));
        return;
    }
    result.contacting_height_m = Some(height);
    if !basis.axial_allowance_m.is_finite() || basis.axial_allowance_m < 0.0 {
        result.diagnostics.push(diagnostic(
            InvalidBasis,
            "axial_allowance_m must be finite and nonnegative",
        ));
        return;
    }
    let length = height + basis.axial_allowance_m;
    if positive(length) {
        result.main_shell_axial_length_m = Some(length);
    } else {
        result.diagnostics.push(diagnostic(
            OutsideValidityDomain,
            "main shell axial length exceeds the finite range",
        ));
    }
}

fn load(
    basis: PetroleumSizingBasis,
    stage: &Stage,
    stage_number: usize,
    phase: PetroleumSizingPhase,
    volume: impl FnOnce(&[f64], RootSelection) -> Result<f64, CalculationError>,
) -> Result<PetroleumSizingLoad, PetroleumSizingDiagnostic> {
    use PetroleumSizingIssue::{MissingData, OutsideValidityDomain, PropertyEvaluationFailed};
    let issue_at_stage = |issue, message| PetroleumSizingDiagnostic {
        issue,
        stage: Some(stage_number),
        phase: Some(phase),
        message,
    };
    let (flow, composition, root, limit, area_fraction) = match phase {
        PetroleumSizingPhase::Vapor => (
            stage.vapor_mol_s,
            &stage.y,
            RootSelection::LargestVolume,
            basis.vapor_velocity_limit_m_s,
            basis.vapor_area_fraction,
        ),
        PetroleumSizingPhase::Liquid => (
            stage.liquid_mol_s,
            &stage.x,
            RootSelection::SmallestVolume,
            basis.liquid_velocity_limit_m_s,
            basis.liquid_area_fraction,
        ),
    };
    let molar_volume = volume(composition, root).map_err(|e| {
        let issue = match e {
            CalculationError::UnsupportedCapability(_) | CalculationError::MissingParameter(_) => {
                MissingData
            }
            CalculationError::OutsideValidityDomain(_) => OutsideValidityDomain,
            _ => PropertyEvaluationFailed,
        };
        issue_at_stage(issue, e.to_string())
    })?;
    let actual_flow = flow * molar_volume;
    let area = actual_flow * basis.traffic_multiplier / limit / area_fraction;
    if ![
        stage.temperature_k,
        stage.pressure_pa,
        flow,
        molar_volume,
        actual_flow,
        area,
    ]
    .into_iter()
    .all(positive)
    {
        return Err(issue_at_stage(
            OutsideValidityDomain,
            "interstage traffic or required area is outside the finite positive range".into(),
        ));
    }
    Ok(PetroleumSizingLoad {
        stage: stage_number,
        phase,
        temperature_k: stage.temperature_k,
        pressure_pa: stage.pressure_pa,
        molar_flow_mol_s: flow,
        actual_flow_m3_s: actual_flow,
        required_shell_area_m2: area,
    })
}

fn hydraulics(
    basis: PetroleumSizingBasis,
    stages: Option<&[Stage]>,
    result: &mut PetroleumSizingResult,
    mut volume: impl FnMut(&Stage, &[f64], RootSelection) -> Result<f64, CalculationError>,
) {
    use PetroleumSizingPhase::{Liquid, Vapor};
    let issues: Vec<_> = basis.hydraulic_issues().collect();
    if !issues.is_empty() {
        result.diagnostics.extend(
            issues
                .into_iter()
                .map(|message| diagnostic(PetroleumSizingIssue::InvalidBasis, message)),
        );
        return;
    }
    let Some(stages) = stages.filter(|s| s.len() >= 3) else {
        result.diagnostics.push(diagnostic(
            PetroleumSizingIssue::MissingData,
            "accepted interstage profile is unavailable",
        ));
        return;
    };
    let mut complete = true;
    for (index, stage) in stages.iter().enumerate() {
        // Drop condenser vapor and bottom liquid product. Retain the reflux and
        // bottom vapor entering the contacting section, including steam-bottom mode.
        for phase in [Liquid, Vapor] {
            if (index == 0 && phase == Vapor) || (index + 1 == stages.len() && phase == Liquid) {
                continue;
            }
            match load(basis, stage, index + 1, phase, |x, root| {
                volume(stage, x, root)
            }) {
                Ok(load) => result.interstage_loads.push(load),
                Err(issue) => {
                    complete = false;
                    result.diagnostics.push(issue);
                }
            }
        }
    }
    if complete {
        // Retain the first load (stage order, liquid before vapor) on an exact tie.
        let controlling_load = result.interstage_loads.iter().copied().reduce(|a, b| {
            if b.required_shell_area_m2 > a.required_shell_area_m2 {
                b
            } else {
                a
            }
        });
        result.controlling_load = controlling_load;
        result.main_shell_inside_diameter_m = controlling_load
            .map(|load| 2.0 * load.required_shell_area_m2.sqrt() / std::f64::consts::PI.sqrt());
    }
}

pub(super) fn screen(
    spec: &PetroleumFractionatorSpec,
    basis: PetroleumSizingBasis,
    accepted: &DistillationColumnResult,
    stages: Option<&[Stage]>,
    ctx: &CalcContext<'_>,
) -> PetroleumSizingResult {
    let mut result = PetroleumSizingResult::default();
    heights(basis, spec.internals, accepted.packed_height_m, &mut result);
    let mut unassessed = false;
    hydraulics(basis, stages, &mut result, |stage, x, root| {
        let state = ctx
            .package()
            .homogeneous(x, stage.temperature_k, stage.pressure_pa, root)?;
        match state.validity {
            ValidityStatus::WithinDeclaredDomain => Ok(state.molar_volume),
            ValidityStatus::Extrapolated => Err(CalculationError::OutsideValidityDomain(
                "package returned an extrapolated phase volume".into(),
            )),
            // Cubic homogeneous evaluation enforces its computational envelope.
            // Preserve its unassessed qualification for the accepted phase volume.
            ValidityStatus::Unassessed => {
                unassessed = true;
                Ok(state.molar_volume)
            }
        }
    });
    if unassessed {
        result.diagnostics.push(diagnostic(
            PetroleumSizingIssue::VolumeValidityUnassessed,
            "package phase volumes have unassessed validity for the service",
        ));
    }
    result.pump_arounds = spec
        .pump_arounds
        .iter()
        .zip(&accepted.pump_around_duties_w)
        .enumerate()
        .map(|(i, (pump, &duty))| PetroleumPumpAroundDemand {
            pump_around: i + 1,
            draw_stage: pump.draw_stage,
            return_stage: pump.return_stage,
            circulation_mol_s: pump.molar_flow_mol_s.expect("solved pump-around flow"),
            cooling_duty_w: duty,
        })
        .collect();
    result.side_strippers = spec
        .side_strippers
        .iter()
        .zip(&accepted.side_strippers)
        .enumerate()
        .map(|(i, (stripper, profile))| PetroleumSideStripperDemand {
            side_stripper: i + 1,
            side_product: stripper.product,
            draw_stage: spec.product(usize::from(stripper.product) - 1).stage,
            return_stage: stripper.return_stage,
            equilibrium_stages: stripper.stages,
            draw_mol_s: profile.draw_mol_s,
            vapor_return_mol_s: profile.vapor_return_mol_s,
            reboiler_duty_w: profile.reboiler_duty_w,
        })
        .collect();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use PetroleumSizingPhase::{Liquid, Vapor};

    fn basis() -> PetroleumSizingBasis {
        PetroleumSizingBasis {
            vapor_velocity_limit_m_s: 2.0,
            liquid_velocity_limit_m_s: 0.1,
            vapor_area_fraction: 0.8,
            liquid_area_fraction: 0.1,
            traffic_multiplier: 1.25,
            height: PetroleumSizingHeight::Trays {
                tray_spacing_m: 0.5,
                overall_tray_efficiency: 0.6,
            },
            axial_allowance_m: 2.0,
        }
    }

    fn stages() -> [Stage; 4] {
        let stage = |l, v| Stage::equilibrium(400.0, 100_000.0, l, v, vec![1.0], vec![1.0]);
        // The large terminal product flows must not enter the calculation.
        [
            stage(20.0, 1e5),
            stage(100.0, 70.0),
            stage(80.0, 95.0),
            stage(1e5, 120.0),
        ]
    }

    fn phase_volume(root: RootSelection) -> f64 {
        match root {
            RootSelection::SmallestVolume => 1e-4,
            RootSelection::LargestVolume => 0.02,
            _ => panic!("expected an explicit phase root"),
        }
    }

    #[test]
    fn checks_interstage_flows_and_both_phases_at_their_effective_areas() {
        let mut result = PetroleumSizingResult::default();
        hydraulics(basis(), Some(&stages()), &mut result, |_, _, root| {
            Ok(phase_volume(root))
        });
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.interstage_loads.len(), 6);
        assert_eq!(result.interstage_loads[0].phase, Liquid);
        let controlling = result.controlling_load.unwrap();
        assert_eq!((controlling.stage, controlling.phase), (4, Vapor));
        assert_eq!(controlling.actual_flow_m3_s, 2.4);
        assert!((controlling.required_shell_area_m2 - 1.875).abs() < 1e-12);
        let expected = (7.5 / std::f64::consts::PI).sqrt();
        assert!((result.main_shell_inside_diameter_m.unwrap() - expected).abs() < 1e-12);

        let mut result = PetroleumSizingResult::default();
        let liquid_controlled = PetroleumSizingBasis {
            liquid_velocity_limit_m_s: 0.05,
            ..basis()
        };
        hydraulics(
            liquid_controlled,
            Some(&stages()),
            &mut result,
            |_, _, root| Ok(phase_volume(root)),
        );
        let controlling = result.controlling_load.unwrap();
        assert_eq!((controlling.stage, controlling.phase), (2, Liquid));
        assert!((controlling.required_shell_area_m2 - 2.5).abs() < 1e-12);
    }

    #[test]
    fn resolves_tray_and_packed_heights_and_validates_geometry() {
        let mut result = PetroleumSizingResult::default();
        heights(basis(), ColumnInternals::Trays(2), None, &mut result);
        assert_eq!(result.actual_trays, Some(4));
        assert_eq!(result.contacting_height_m, Some(2.0));
        assert_eq!(result.main_shell_axial_length_m, Some(4.0));

        let mut result = PetroleumSizingResult::default();
        let packed = PetroleumSizingBasis {
            height: PetroleumSizingHeight::PackedBed,
            ..basis()
        };
        let internals = ColumnInternals::Packed(Default::default());
        heights(packed, internals, Some(3.0), &mut result);
        assert_eq!(result.actual_trays, None);
        assert_eq!(result.main_shell_axial_length_m, Some(5.0));

        let mut result = PetroleumSizingResult::default();
        heights(packed, internals, None, &mut result);
        assert_eq!(
            result.diagnostics[0].issue,
            PetroleumSizingIssue::MissingData
        );
        heights(packed, ColumnInternals::Trays(2), None, &mut result);
        assert_eq!(
            result.diagnostics[1].issue,
            PetroleumSizingIssue::InvalidBasis
        );
        assert_eq!(result.main_shell_axial_length_m, None);
    }

    #[test]
    fn invalid_basis_and_incomplete_traffic_withhold_diameter() {
        let mut result = PetroleumSizingResult::default();
        let invalid = PetroleumSizingBasis {
            vapor_velocity_limit_m_s: 0.0,
            liquid_velocity_limit_m_s: f64::NAN,
            vapor_area_fraction: f64::INFINITY,
            liquid_area_fraction: 1.1,
            traffic_multiplier: 0.99,
            ..basis()
        };
        hydraulics(invalid, Some(&stages()), &mut result, |_, _, _| {
            panic!("invalid basis")
        });
        assert_eq!(result.diagnostics.len(), 5);
        assert!(
            result
                .diagnostics
                .iter()
                .all(|d| d.issue == PetroleumSizingIssue::InvalidBasis)
        );
        assert_eq!(result.main_shell_inside_diameter_m, None);

        let mut result = PetroleumSizingResult::default();
        let mut stages = stages();
        stages[2].temperature_k = 450.0;
        hydraulics(basis(), Some(&stages), &mut result, |stage, _, root| {
            if stage.temperature_k == 450.0 {
                return match root {
                    RootSelection::SmallestVolume => {
                        Err(CalculationError::MissingParameter("test volume".into()))
                    }
                    _ => Err(CalculationError::OutsideValidityDomain(
                        "test volume".into(),
                    )),
                };
            }
            Ok(phase_volume(root))
        });
        assert_eq!(result.interstage_loads.len(), 4);
        assert_eq!(result.diagnostics[0].stage, Some(3));
        assert_eq!(result.diagnostics[0].phase, Some(Liquid));
        assert_eq!(
            result.diagnostics[0].issue,
            PetroleumSizingIssue::MissingData
        );
        assert_eq!(
            result.diagnostics[1].issue,
            PetroleumSizingIssue::OutsideValidityDomain
        );
        assert_eq!(result.controlling_load, None);
        assert_eq!(result.main_shell_inside_diameter_m, None);
    }
}
