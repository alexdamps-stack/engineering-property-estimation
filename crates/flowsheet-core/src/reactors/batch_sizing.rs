//! Preliminary working-volume screen for a cyclic batch reactor.

use property_packages::{EquilibriumState, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use super::{Feed, contents};

/// Optional design basis. An incomplete basis produces a sizing diagnostic
/// while the reactor continues to solve on its normal average-flow basis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BatchSizingSpec {
    /// Time between charges in each vessel, including reaction and turnaround.
    pub cycle_time_s: Option<f64>,
    /// Identical vessels sharing the modeled average inlet flow equally.
    pub parallel_vessels: Option<u32>,
    /// Maximum occupied fraction of the internal volume, strictly between 0 and 1.
    pub fill_fraction: Option<f64>,
    pub volume_basis: Option<BatchVolumeBasis>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BatchVolumeBasis {
    /// User-supplied peak occupied charge volume over the cycle per mole charged.
    SpecifiedPeak {
        peak_m3_per_mol_charged: Option<f64>,
    },
    /// Maximum of the inlet charge and accepted reaction points, using the
    /// package's engineering liquid density in qualified single-liquid states.
    SampledLiquidTrajectory,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum BatchPeakSource {
    Specified,
    InletCharge,
    ReactionSample { reaction_elapsed_s: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum BatchSizingResult {
    Estimated {
        cycle_time_s: f64,
        parallel_vessels: u32,
        fill_fraction: f64,
        average_inlet_mol_s: f64,
        charge_mol_per_vessel: f64,
        peak_source: BatchPeakSource,
        peak_m3_per_mol_charged: f64,
        peak_occupied_volume_m3_per_vessel: f64,
        minimum_internal_volume_m3_per_vessel: f64,
    },
    MissingInput {
        field: String,
    },
    InvalidInput {
        field: String,
        requirement: String,
    },
    OutOfDomain {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

pub(super) fn estimate(
    basis: BatchSizingSpec,
    average_inlet_mol_s: f64,
    reaction_time_s: f64,
    sampled_peak: impl FnOnce() -> Result<(f64, BatchPeakSource), BatchSizingResult>,
) -> BatchSizingResult {
    calculate(basis, average_inlet_mol_s, reaction_time_s, sampled_peak)
        .unwrap_or_else(|diagnostic| diagnostic)
}

fn calculate(
    basis: BatchSizingSpec,
    average_inlet_mol_s: f64,
    reaction_time_s: f64,
    sampled_peak: impl FnOnce() -> Result<(f64, BatchPeakSource), BatchSizingResult>,
) -> Result<BatchSizingResult, BatchSizingResult> {
    let cycle_time_s = required(basis.cycle_time_s, "cycle_time_s")?;
    let parallel_vessels = required(basis.parallel_vessels, "parallel_vessels")?;
    let fill_fraction = required(basis.fill_fraction, "fill_fraction")?;
    let volume_basis = required(basis.volume_basis, "volume_basis")?;
    if !positive(cycle_time_s) || cycle_time_s < reaction_time_s {
        return Err(invalid(
            "cycle_time_s",
            "must be finite, positive and at least the reaction time",
        ));
    }
    if parallel_vessels == 0 {
        return Err(invalid("parallel_vessels", "must be a positive integer"));
    }
    if !positive(fill_fraction) || fill_fraction >= 1.0 {
        return Err(invalid(
            "fill_fraction",
            "must be finite and strictly between 0 and 1",
        ));
    }
    if !positive(average_inlet_mol_s) {
        return Err(BatchSizingResult::Unavailable {
            reason: "a positive solved average inlet molar flow is required".into(),
        });
    }
    let (peak_m3_per_mol_charged, peak_source) = match volume_basis {
        BatchVolumeBasis::SpecifiedPeak {
            peak_m3_per_mol_charged,
        } => {
            let peak = required(peak_m3_per_mol_charged, "peak_m3_per_mol_charged")?;
            if !positive(peak) {
                return Err(invalid(
                    "peak_m3_per_mol_charged",
                    "must be finite and positive",
                ));
            }
            (peak, BatchPeakSource::Specified)
        }
        BatchVolumeBasis::SampledLiquidTrajectory => sampled_peak()?,
    };
    let charge_mol_per_vessel = average_inlet_mol_s * (cycle_time_s / f64::from(parallel_vessels));
    let peak_occupied_volume_m3_per_vessel = charge_mol_per_vessel * peak_m3_per_mol_charged;
    let minimum_internal_volume_m3_per_vessel = peak_occupied_volume_m3_per_vessel / fill_fraction;
    if ![
        charge_mol_per_vessel,
        peak_occupied_volume_m3_per_vessel,
        minimum_internal_volume_m3_per_vessel,
    ]
    .into_iter()
    .all(positive)
    {
        return Err(BatchSizingResult::OutOfDomain {
            reason: "the charge or volume exceeds the representable positive SI range".into(),
        });
    }
    Ok(BatchSizingResult::Estimated {
        cycle_time_s,
        parallel_vessels,
        fill_fraction,
        average_inlet_mol_s,
        charge_mol_per_vessel,
        peak_source,
        peak_m3_per_mol_charged,
        peak_occupied_volume_m3_per_vessel,
        minimum_internal_volume_m3_per_vessel,
    })
}

fn required<T>(value: Option<T>, field: &str) -> Result<T, BatchSizingResult> {
    value.ok_or_else(|| BatchSizingResult::MissingInput {
        field: field.into(),
    })
}

fn invalid(field: &str, requirement: &str) -> BatchSizingResult {
    BatchSizingResult::InvalidInput {
        field: field.into(),
        requirement: requirement.into(),
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// Volume per initial mole, accounting for the changing total amount.
fn sampled_volume(
    package: &dyn FlowsheetPackage,
    state: &EquilibriumState,
    total_moles_per_mol_charged: f64,
    source: BatchPeakSource,
) -> Result<f64, BatchSizingResult> {
    let location = match source {
        BatchPeakSource::InletCharge => "at the inlet charge".into(),
        BatchPeakSource::ReactionSample { reaction_elapsed_s } => {
            format!("at reaction time {reaction_elapsed_s:.6e} s")
        }
        BatchPeakSource::Specified => unreachable!("specified volume does not use a package"),
    };
    let outside = |reason| BatchSizingResult::OutOfDomain {
        reason: format!("{reason} {location}"),
    };
    // Positive phases only. A zero-phase record does not occupy vessel volume.
    let mut present = state
        .phases
        .iter()
        .filter(|phase| phase.phase_fraction > 0.0);
    let Some(phase) = present.next() else {
        return Err(outside("no occupied liquid phase"));
    };
    if phase.phase != Phase::Liquid || present.next().is_some() {
        return Err(outside("sampled sizing requires a single liquid phase"));
    }
    if phase.state.validity == ValidityStatus::Extrapolated {
        return Err(outside("the liquid phase state is extrapolated"));
    }
    let density = package
        .engineering_liquid_density(
            &phase.composition,
            phase.state.temperature_k,
            phase.state.pressure_pa,
        )
        .map_err(|error| {
            let reason = format!("engineering liquid density {location}: {error}");
            match error {
                CalculationError::OutsideValidityDomain(_) => {
                    BatchSizingResult::OutOfDomain { reason }
                }
                _ => BatchSizingResult::Unavailable { reason },
            }
        })?;
    if density.validity != ValidityStatus::WithinDeclaredDomain {
        return Err(outside("engineering liquid density is unqualified"));
    }
    let normalized_volume = total_moles_per_mol_charged * density.molar_volume;
    if !positive(normalized_volume) {
        return Err(outside(
            "the normalized liquid volume is not finite and positive",
        ));
    }
    Ok(normalized_volume)
}

pub(super) fn sampled_peak(
    feed: &Feed,
    points: &[(f64, Vec<f64>)],
    isothermal: Option<f64>,
) -> Result<(f64, BatchPeakSource), BatchSizingResult> {
    let mut source = BatchPeakSource::InletCharge;
    let mut peak = sampled_volume(feed.pkg, feed.state, 1.0, source)?;
    for (time, point) in points {
        let amounts = &point[..feed.flows.len()];
        let enthalpy = *point.last().expect("batch formation-basis enthalpy");
        let state = contents(feed, amounts, isothermal, enthalpy, feed.state.pressure_pa).map_err(
            |error| BatchSizingResult::Unavailable {
                reason: format!("batch contents at reaction time {time:.6e} s: {error}"),
            },
        )?;
        let sample = BatchPeakSource::ReactionSample {
            reaction_elapsed_s: *time,
        };
        let volume = sampled_volume(feed.pkg, &state, amounts.iter().sum(), sample)?;
        if volume > peak {
            peak = volume;
            source = sample;
        }
    }
    Ok((peak, source))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> BatchSizingSpec {
        BatchSizingSpec {
            cycle_time_s: Some(600.0),
            parallel_vessels: Some(3),
            fill_fraction: Some(0.75),
            volume_basis: Some(BatchVolumeBasis::SpecifiedPeak {
                peak_m3_per_mol_charged: Some(0.003),
            }),
        }
    }

    fn screen(basis: BatchSizingSpec, flow: f64) -> BatchSizingResult {
        estimate(basis, flow, 300.0, || {
            panic!("specified basis needs no package")
        })
    }

    #[test]
    fn scales_cycle_charge_and_peak_volume_per_vessel() {
        let BatchSizingResult::Estimated {
            charge_mol_per_vessel,
            peak_occupied_volume_m3_per_vessel,
            minimum_internal_volume_m3_per_vessel,
            ..
        } = screen(basis(), 2.0)
        else {
            panic!("expected sizing estimate");
        };
        assert_eq!(charge_mol_per_vessel, 400.0);
        assert!((peak_occupied_volume_m3_per_vessel - 1.2).abs() < 1e-14);
        assert!((minimum_internal_volume_m3_per_vessel - 1.6).abs() < 1e-14);
    }

    #[test]
    fn reports_missing_invalid_unavailable_and_overflow_bases() {
        let missing = BatchSizingSpec {
            parallel_vessels: None,
            ..basis()
        };
        assert_eq!(
            screen(missing, 2.0),
            BatchSizingResult::MissingInput {
                field: "parallel_vessels".into()
            }
        );
        for (invalid, field) in [
            (
                BatchSizingSpec {
                    cycle_time_s: Some(299.0),
                    ..basis()
                },
                "cycle_time_s",
            ),
            (
                BatchSizingSpec {
                    cycle_time_s: Some(f64::INFINITY),
                    ..basis()
                },
                "cycle_time_s",
            ),
            (
                BatchSizingSpec {
                    parallel_vessels: Some(0),
                    ..basis()
                },
                "parallel_vessels",
            ),
            (
                BatchSizingSpec {
                    fill_fraction: Some(0.0),
                    ..basis()
                },
                "fill_fraction",
            ),
            (
                BatchSizingSpec {
                    fill_fraction: Some(1.0),
                    ..basis()
                },
                "fill_fraction",
            ),
            (
                BatchSizingSpec {
                    volume_basis: Some(BatchVolumeBasis::SpecifiedPeak {
                        peak_m3_per_mol_charged: Some(-1.0),
                    }),
                    ..basis()
                },
                "peak_m3_per_mol_charged",
            ),
        ] {
            assert!(matches!(
                screen(invalid, 2.0),
                BatchSizingResult::InvalidInput { field: invalid, .. } if invalid == field
            ));
        }
        assert!(matches!(
            screen(basis(), 0.0),
            BatchSizingResult::Unavailable { .. }
        ));
        assert!(matches!(
            screen(basis(), f64::MAX),
            BatchSizingResult::OutOfDomain { .. }
        ));
    }
}
