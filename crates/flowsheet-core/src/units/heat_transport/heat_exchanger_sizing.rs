//! Preliminary sensible-heat sizing of the two-stream exchanger.

use property_packages::{EquilibriumState, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use crate::{Calculation, Flowsheet, PortRef, UnitId, UnitKind};

const PROFILE_INTERVALS: u32 = 16;

/// User-supplied FEL design basis. An unset field requests a missing-data
/// diagnostic, so entering a basis does not block the material/energy solve.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatExchangerSizingBasis {
    /// Overall design U on the same area basis as the result, W/(m² K).
    pub overall_u_w_m2_k: Option<f64>,
    /// Arrangement factor applied to the counterflow LMTD, in (0, 1].
    pub correction_factor: Option<f64>,
    /// Required minimum local counterflow approach, K.
    pub minimum_approach_k: Option<f64>,
    /// Permitted deviation from each side's linear temperature profile, K.
    pub maximum_profile_deviation_k: Option<f64>,
    /// Additional surface area as a fraction of the calculated area.
    pub area_margin_fraction: Option<f64>,
}

impl HeatExchangerSizingBasis {
    /// Numeric values for validating project serialization.
    pub fn numbers(self) -> [Option<f64>; 5] {
        [
            self.overall_u_w_m2_k,
            self.correction_factor,
            self.minimum_approach_k,
            self.maximum_profile_deviation_k,
            self.area_margin_fraction,
        ]
    }

    fn validate(self) -> Result<DesignBasis, HeatExchangerSizingIssue> {
        let value = |data: Option<f64>, label, range, valid: fn(f64) -> bool| {
            let v = data.ok_or_else(|| {
                HeatExchangerSizingIssue::missing(format!("Enter {label} ({range})."))
            })?;
            if !v.is_finite() || !valid(v) {
                return Err(HeatExchangerSizingIssue::InvalidBasis {
                    message: format!("{label} must be finite and {range}."),
                });
            }
            Ok(v)
        };
        Ok(DesignBasis {
            u: value(
                self.overall_u_w_m2_k,
                "overall design U",
                "positive in W/(m² K)",
                |v| v > 0.0,
            )?,
            factor: value(
                self.correction_factor,
                "the LMTD correction factor",
                "in (0, 1]",
                |v| v > 0.0 && v <= 1.0,
            )?,
            approach: value(
                self.minimum_approach_k,
                "the minimum local approach",
                "positive in K",
                |v| v > 0.0,
            )?,
            profile_deviation: value(
                self.maximum_profile_deviation_k,
                "the maximum temperature profile deviation",
                "nonnegative in K",
                |v| v >= 0.0,
            )?,
            area_margin: value(
                self.area_margin_fraction,
                "the area margin fraction",
                "nonnegative",
                |v| v >= 0.0,
            )?,
        })
    }
}

struct DesignBasis {
    u: f64,
    factor: f64,
    approach: f64,
    profile_deviation: f64,
    area_margin: f64,
}

/// Reason the optional FEL calculation could not report an area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeatExchangerSizingIssue {
    MissingData { message: String },
    InvalidBasis { message: String },
    Infeasible { message: String },
    OutsideDomain { message: String },
    ProfileUnavailable { message: String },
}

impl HeatExchangerSizingIssue {
    fn missing(message: impl Into<String>) -> Self {
        Self::MissingData {
            message: message.into(),
        }
    }

    fn infeasible(message: String) -> Self {
        Self::Infeasible { message }
    }

    fn outside_domain(message: impl Into<String>) -> Self {
        Self::OutsideDomain {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::MissingData { message }
            | Self::InvalidBasis { message }
            | Self::Infeasible { message }
            | Self::OutsideDomain { message }
            | Self::ProfileUnavailable { message } => message,
        }
    }
}

/// Sensible-duty estimate for a counterflow reference with a user-supplied F.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatExchangerSizingEstimate {
    pub hot_end_approach_k: f64,
    pub cold_end_approach_k: f64,
    pub minimum_sampled_approach_k: f64,
    /// Position of the lowest sampled approach, 0 at the cold end.
    pub minimum_approach_duty_fraction: f64,
    pub maximum_sampled_profile_deviation_k: f64,
    pub counterflow_lmtd_k: f64,
    pub corrected_lmtd_k: f64,
    /// Effective conductance on the counterflow temperature basis, F·U·A.
    pub effective_ua_w_k: f64,
    /// Required conductance on the corrected temperature basis, U·A.
    pub required_ua_w_k: f64,
    pub calculated_area_m2: f64,
    pub area_with_margin_m2: f64,
}

impl HeatExchangerSizingEstimate {
    /// Numeric values for validating project serialization.
    pub fn numbers(self) -> [f64; 11] {
        [
            self.hot_end_approach_k,
            self.cold_end_approach_k,
            self.minimum_sampled_approach_k,
            self.minimum_approach_duty_fraction,
            self.maximum_sampled_profile_deviation_k,
            self.counterflow_lmtd_k,
            self.corrected_lmtd_k,
            self.effective_ua_w_k,
            self.required_ua_w_k,
            self.calculated_area_m2,
            self.area_with_margin_m2,
        ]
    }
}

/// Sizes a two-stream exchanger from the final solved streams and internal
/// duty. Pass the same topology and the unit's own package from that solve.
/// The estimate and diagnostic do not participate in flowsheet balances.
pub fn size_heat_exchanger(
    fs: &Flowsheet,
    calc: &Calculation,
    unit: UnitId,
    package: &dyn FlowsheetPackage,
    basis: HeatExchangerSizingBasis,
) -> Result<HeatExchangerSizingEstimate, HeatExchangerSizingIssue> {
    let basis = basis.validate()?;
    if fs
        .unit(unit)
        .is_none_or(|u| u.kind != UnitKind::HeatExchanger)
    {
        return Err(HeatExchangerSizingIssue::outside_domain(
            "Sizing requires a two-stream heat exchanger.",
        ));
    }
    let duty = calc
        .units
        .get(&unit)
        .and_then(|u| u.transferred_duty_w)
        .ok_or_else(|| HeatExchangerSizingIssue::missing("Solved internal duty is missing."))?;
    if !duty.is_finite() || duty <= 0.0 {
        return Err(HeatExchangerSizingIssue::outside_domain(
            "Sizing requires positive hot-to-cold transferred duty.",
        ));
    }
    let endpoint = |port, label| {
        fs.stream_at(PortRef::new(unit, port))
            .and_then(|link| calc.streams.get(&link.id))
            .filter(|s| s.molar_flow_mol_s.is_finite() && s.molar_flow_mol_s > 0.0)
            .and_then(|s| s.state.as_ref())
            .ok_or_else(|| {
                HeatExchangerSizingIssue::missing(format!("Missing flowing {label} state."))
            })
    };
    let hot = Profile::new(
        "Hot side",
        endpoint(2, "hot outlet")?,
        endpoint(0, "hot inlet")?,
    )?;
    let cold = Profile::new(
        "Cold side",
        endpoint(1, "cold inlet")?,
        endpoint(3, "cold outlet")?,
    )?;
    let cold_end = hot.cold.temperature_k - cold.cold.temperature_k;
    let hot_end = hot.hot.temperature_k - cold.hot.temperature_k;
    check_approach(cold_end, 0.0, basis.approach)?;
    check_approach(hot_end, 1.0, basis.approach)?;
    let profile = check_profile([cold_end, hot_end], &basis, |fraction| {
        Ok([
            hot.sample(package, fraction)?,
            cold.sample(package, fraction)?,
        ])
    })?;
    let sizing = calculate_area(duty, cold_end, hot_end, &basis, profile);
    if sizing.numbers().into_iter().any(|v| !v.is_finite())
        || [
            sizing.corrected_lmtd_k,
            sizing.effective_ua_w_k,
            sizing.calculated_area_m2,
        ]
        .into_iter()
        .any(|v| v <= 0.0)
    {
        return Err(HeatExchangerSizingIssue::outside_domain(
            "The supplied design basis gives a conductance or area outside the numeric range.",
        ));
    }
    Ok(sizing)
}

struct Profile<'a> {
    label: &'static str,
    cold: &'a EquilibriumState,
    hot: &'a EquilibriumState,
    phase: Phase,
}

impl<'a> Profile<'a> {
    fn new(
        label: &'static str,
        cold: &'a EquilibriumState,
        hot: &'a EquilibriumState,
    ) -> Result<Self, HeatExchangerSizingIssue> {
        let phase = supported_phase(cold, label, 0.0)?;
        let profile = Self {
            label,
            cold,
            hot,
            phase,
        };
        profile.check_phase(hot, 1.0)?;
        if hot.temperature_k <= cold.temperature_k
            || ![cold.enthalpy(), hot.enthalpy()]
                .into_iter()
                .all(f64::is_finite)
            || hot.enthalpy() <= cold.enthalpy()
        {
            return Err(HeatExchangerSizingIssue::outside_domain(format!(
                "{label} requires a positive sensible temperature and enthalpy rise from the cold end to the hot end."
            )));
        }
        Ok(profile)
    }

    fn check_phase(
        &self,
        state: &EquilibriumState,
        at: f64,
    ) -> Result<(), HeatExchangerSizingIssue> {
        if supported_phase(state, self.label, at)? != self.phase {
            return Err(HeatExchangerSizingIssue::outside_domain(format!(
                "{} changes phase at {:.2}% of duty from the cold end.",
                self.label,
                at * 100.0,
            )));
        }
        Ok(())
    }

    fn sample(
        &self,
        package: &dyn FlowsheetPackage,
        at: f64,
    ) -> Result<(f64, f64), HeatExchangerSizingIssue> {
        let pressure = interpolate(self.cold.pressure_pa, self.hot.pressure_pa, at);
        let enthalpy = interpolate(self.cold.enthalpy(), self.hot.enthalpy(), at);
        let state = package
            .ph_from(
                &self.cold.mole_fractions,
                pressure,
                enthalpy,
                interpolate(self.cold.temperature_k, self.hot.temperature_k, at),
            )
            .map_err(|error| {
                let message = format!(
                    "{} PH profile at {:.2}% of duty from the cold end: {error}",
                    self.label,
                    100.0 * at,
                );
                match error {
                    CalculationError::MissingParameter(_) => {
                        HeatExchangerSizingIssue::missing(message)
                    }
                    CalculationError::OutsideValidityDomain(_) => {
                        HeatExchangerSizingIssue::outside_domain(message)
                    }
                    _ => HeatExchangerSizingIssue::ProfileUnavailable { message },
                }
            })?;
        self.check_phase(&state, at)?;
        let linear = interpolate(self.cold.temperature_k, self.hot.temperature_k, at);
        Ok((state.temperature_k, (state.temperature_k - linear).abs()))
    }
}

fn supported_phase(
    state: &EquilibriumState,
    side: &str,
    at: f64,
) -> Result<Phase, HeatExchangerSizingIssue> {
    let location = || format!("{side} at {:.2}% of duty from the cold end", at * 100.0);
    if !state.temperature_k.is_finite() || state.temperature_k <= 0.0 {
        return Err(HeatExchangerSizingIssue::outside_domain(format!(
            "{} has an invalid temperature.",
            location(),
        )));
    }
    let mut active = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    let phase = active.next().ok_or_else(|| {
        HeatExchangerSizingIssue::missing(format!("{} has no active phase data.", location()))
    })?;
    if active.next().is_some() || !matches!(phase.phase, Phase::Liquid | Phase::Vapor) {
        return Err(HeatExchangerSizingIssue::outside_domain(format!(
            "{} requires a single liquid or vapor phase.",
            location(),
        )));
    }
    if phase.state.validity == ValidityStatus::Extrapolated {
        return Err(HeatExchangerSizingIssue::outside_domain(format!(
            "{} uses extrapolated properties.",
            location(),
        )));
    }
    Ok(phase.phase)
}

fn interpolate(cold: f64, hot: f64, fraction: f64) -> f64 {
    (1.0 - fraction) * cold + fraction * hot
}

fn check_approach(gap: f64, at: f64, required: f64) -> Result<(), HeatExchangerSizingIssue> {
    if !gap.is_finite() || gap < required {
        return Err(HeatExchangerSizingIssue::infeasible(format!(
            "Approach {gap:.6} K at {:.2}% of duty from the cold end is below the required {required} K.",
            at * 100.0,
        )));
    }
    Ok(())
}

struct ProfileSummary {
    minimum_approach: f64,
    minimum_at: f64,
    maximum_deviation: f64,
}

fn check_profile(
    [cold_end, hot_end]: [f64; 2],
    basis: &DesignBasis,
    mut sample: impl FnMut(f64) -> Result<[(f64, f64); 2], HeatExchangerSizingIssue>,
) -> Result<ProfileSummary, HeatExchangerSizingIssue> {
    let mut profile = ProfileSummary {
        minimum_approach: cold_end.min(hot_end),
        minimum_at: if cold_end <= hot_end { 0.0 } else { 1.0 },
        maximum_deviation: 0.0,
    };
    let mut deviation_at = 0.0;
    for i in 1..PROFILE_INTERVALS {
        let at = f64::from(i) / f64::from(PROFILE_INTERVALS);
        let [(hot, hot_deviation), (cold, cold_deviation)] = sample(at)?;
        let gap = hot - cold;
        check_approach(gap, at, basis.approach)?;
        if gap < profile.minimum_approach {
            profile.minimum_approach = gap;
            profile.minimum_at = at;
        }
        let deviation = hot_deviation.max(cold_deviation);
        if deviation > profile.maximum_deviation {
            profile.maximum_deviation = deviation;
            deviation_at = at;
        }
    }
    if profile.maximum_deviation > basis.profile_deviation {
        return Err(HeatExchangerSizingIssue::outside_domain(format!(
            "Temperature profile departs from linear by {:.6} K at {:.2}% of duty from the cold end (limit {} K).",
            profile.maximum_deviation,
            deviation_at * 100.0,
            basis.profile_deviation,
        )));
    }
    Ok(profile)
}

fn calculate_area(
    duty: f64,
    cold_end: f64,
    hot_end: f64,
    basis: &DesignBasis,
    profile: ProfileSummary,
) -> HeatExchangerSizingEstimate {
    let lo = cold_end.min(hot_end);
    let hi = cold_end.max(hot_end);
    let lmtd = if hi == lo {
        lo
    } else {
        let delta = hi - lo;
        // ln_1p preserves precision at nearly equal terminal approaches.
        let ratio = delta / lo;
        let log_ratio = if ratio.is_finite() {
            ratio.ln_1p()
        } else {
            hi.ln() - lo.ln()
        };
        delta / log_ratio
    };
    let corrected = lmtd * basis.factor;
    let required_ua = duty / corrected;
    let area = required_ua / basis.u;
    HeatExchangerSizingEstimate {
        hot_end_approach_k: hot_end,
        cold_end_approach_k: cold_end,
        minimum_sampled_approach_k: profile.minimum_approach,
        minimum_approach_duty_fraction: profile.minimum_at,
        maximum_sampled_profile_deviation_k: profile.maximum_deviation,
        counterflow_lmtd_k: lmtd,
        corrected_lmtd_k: corrected,
        effective_ua_w_k: duty / lmtd,
        required_ua_w_k: required_ua,
        calculated_area_m2: area,
        area_with_margin_m2: area * (1.0 + basis.area_margin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> HeatExchangerSizingBasis {
        HeatExchangerSizingBasis {
            overall_u_w_m2_k: Some(200.0),
            correction_factor: Some(0.8),
            minimum_approach_k: Some(5.0),
            maximum_profile_deviation_k: Some(1.0),
            area_margin_fraction: Some(0.25),
        }
    }

    #[test]
    fn logarithmic_mean_and_area_match_analytical_results() {
        let basis = input().validate().unwrap();
        let close = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-10);
        for (cold, hot, lmtd) in [
            (20.0, 40.0, 20.0 / 2.0_f64.ln()),
            (20.0, 20.0, 20.0),
            (20.0, 20.0_f64.next_up(), 20.0),
        ] {
            let profile = check_profile([cold, hot], &basis, |at| {
                Ok([(300.0 + interpolate(cold, hot, at), 0.0), (300.0, 0.0)])
            })
            .unwrap();
            let result = calculate_area(40_000.0, cold, hot, &basis, profile);
            close(result.counterflow_lmtd_k, lmtd);
            close(result.corrected_lmtd_k, 0.8 * lmtd);
            close(result.effective_ua_w_k, 40_000.0 / lmtd);
            close(result.required_ua_w_k, 50_000.0 / lmtd);
            close(result.calculated_area_m2, 250.0 / lmtd);
            close(result.area_with_margin_m2, 312.5 / lmtd);
        }
    }

    #[test]
    fn missing_and_invalid_basis_are_distinct() {
        use HeatExchangerSizingIssue::{InvalidBasis, MissingData};
        assert!(matches!(
            HeatExchangerSizingBasis::default().validate(),
            Err(MissingData { .. })
        ));
        let input = input();
        for invalid in [
            HeatExchangerSizingBasis {
                overall_u_w_m2_k: Some(0.0),
                ..input
            },
            HeatExchangerSizingBasis {
                overall_u_w_m2_k: Some(f64::NAN),
                ..input
            },
            HeatExchangerSizingBasis {
                correction_factor: Some(0.0),
                ..input
            },
            HeatExchangerSizingBasis {
                correction_factor: Some(1.01),
                ..input
            },
            HeatExchangerSizingBasis {
                minimum_approach_k: Some(0.0),
                ..input
            },
            HeatExchangerSizingBasis {
                maximum_profile_deviation_k: Some(-1.0),
                ..input
            },
            HeatExchangerSizingBasis {
                area_margin_fraction: Some(f64::INFINITY),
                ..input
            },
            HeatExchangerSizingBasis {
                area_margin_fraction: Some(-0.2),
                ..input
            },
        ] {
            assert!(matches!(invalid.validate(), Err(InvalidBasis { .. })));
        }
    }

    #[test]
    fn positive_terminal_differences_do_not_mask_an_interior_pinch_or_crossover() {
        let basis = input().validate().unwrap();
        for gap in [4.9, 0.0, -0.5] {
            let result = check_profile([10.0, 10.0], &basis, |at| {
                let gap = if at == 0.5 { gap } else { 10.0 };
                Ok([(300.0 + gap, 0.0), (300.0, 0.0)])
            });
            assert!(
                matches!(result, Err(HeatExchangerSizingIssue::Infeasible { message }) if message.contains("50.00%"))
            );
        }
        assert!(check_approach(5.0, 0.0, basis.approach).is_ok());
        assert!(check_approach(0.0, 0.0, basis.approach).is_err());
    }

    #[test]
    fn curved_but_thermally_feasible_profile_is_outside_the_lmtd_basis() {
        let basis = input().validate().unwrap();
        let result = check_profile([10.0, 10.0], &basis, |at| {
            let departure = if at == 0.5 { 3.0 } else { 0.0 };
            Ok([(310.0 + departure, departure), (300.0, 0.0)])
        });
        assert!(
            matches!(result, Err(HeatExchangerSizingIssue::OutsideDomain { message }) if message.contains("departs from linear"))
        );
    }
}
