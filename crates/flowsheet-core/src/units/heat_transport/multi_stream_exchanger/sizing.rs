//! FEL thermal sizing on the full-span countercurrent duty coordinate.

use std::fmt;

use property_packages::FlowsheetPackage;

use crate::engine::{Calculation, empty};
use crate::{PortRef, UnitId, UnitSpec};

use super::{CalcContext, ExchangerZonePinch, zones};
use crate::units::HeatTransportSpec;

/// User-supplied thermal design basis for the solved operating point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultiStreamExchangerSizingBasis {
    /// Constant service overall U in W/(m² K), on a single-counted equivalent
    /// hot-to-cold surface basis. Include films, wall and any design fouling or
    /// extended-surface effectiveness in the supplied U.
    pub overall_u_w_m2_k: f64,
    /// Nonnegative additional area divided by base area (0.15 means 15%).
    pub area_margin_fraction: f64,
}

/// One full-span interval between adjacent assessed duty planes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultiStreamExchangerZoneSizing {
    pub cold_end: ExchangerZonePinch,
    pub hot_end: ExchangerZonePinch,
    pub transferred_duty_w: f64,
    pub effective_lmtd_k: f64,
    pub effective_ua_w_k: f64,
    pub base_effective_area_m2: f64,
}

/// Preliminary thermal screen on the full-span minimum-approach envelope.
/// Area is an equivalent aggregate heat-transfer surface on the supplied U
/// basis. Pass layout, surface distribution and hydraulic rating require a
/// separate equipment design.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiStreamExchangerSizing {
    pub basis: MultiStreamExchangerSizingBasis,
    pub transferred_duty_w: f64,
    pub minimum_required_approach_k: f64,
    /// Tightest sampled approach for positive duty.
    pub pinch: Option<ExchangerZonePinch>,
    pub zones: Vec<MultiStreamExchangerZoneSizing>,
    pub effective_ua_w_k: f64,
    pub base_effective_area_m2: f64,
    pub design_effective_area_m2: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MultiStreamExchangerSizingError {
    InvalidBasis(&'static str),
    MissingData(String),
    OutOfDomain(String),
    UnresolvedProfile(String),
    InfeasiblePinch {
        pinch: ExchangerZonePinch,
        minimum_approach_k: f64,
    },
    ZeroDrivingForce(ExchangerZonePinch),
}

impl fmt::Display for MultiStreamExchangerSizingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBasis(reason) => write!(f, "Invalid exchanger sizing basis. {reason}"),
            Self::MissingData(reason) => write!(f, "Missing exchanger sizing data. {reason}"),
            Self::OutOfDomain(reason) => write!(f, "Exchanger sizing outside its domain. {reason}"),
            Self::UnresolvedProfile(reason) => write!(f, "Unresolved exchanger profile. {reason}"),
            Self::InfeasiblePinch {
                pinch,
                minimum_approach_k,
            } => write!(
                f,
                "The {minimum_approach_k} K minimum approach is violated. Hot pass {} and cold pass {} have a {:.6} K gap at {:.4}% duty from the cold end.",
                pinch.hot_pass,
                pinch.cold_pass,
                pinch.temperature_difference_k,
                pinch.duty_fraction * 100.0,
            ),
            Self::ZeroDrivingForce(pinch) => write!(
                f,
                "Positive duty requires a resolvable driving force for finite area. Hot pass {} and cold pass {} have a {:.6} K gap at {:.4}% duty from the cold end.",
                pinch.hot_pass,
                pinch.cold_pass,
                pinch.temperature_difference_k,
                pinch.duty_fraction * 100.0,
            ),
        }
    }
}

impl std::error::Error for MultiStreamExchangerSizingError {}

type SizingError = MultiStreamExchangerSizingError;

impl Calculation {
    /// Screen an already solved exchanger. Supply the same package instance
    /// used for this unit, including its alternate region package if applicable.
    pub fn size_multi_stream_exchanger(
        &self,
        unit: UnitId,
        package: &dyn FlowsheetPackage,
        basis: MultiStreamExchangerSizingBasis,
    ) -> Result<MultiStreamExchangerSizing, MultiStreamExchangerSizingError> {
        if !basis.overall_u_w_m2_k.is_finite() || basis.overall_u_w_m2_k <= 0.0 {
            return Err(SizingError::InvalidBasis(
                "Overall U must be finite and positive in W/(m² K).",
            ));
        }
        if !basis.area_margin_fraction.is_finite() || basis.area_margin_fraction < 0.0 {
            return Err(SizingError::InvalidBasis(
                "Area margin must be a finite, nonnegative fraction.",
            ));
        }
        let topology = self.saved_topology();
        let exchanger = topology
            .unit(unit)
            .ok_or_else(|| SizingError::MissingData(format!("Unit {unit:?} was not solved.")))?;
        let UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)) =
            self.effective_spec(exchanger)
        else {
            return Err(SizingError::OutOfDomain(format!(
                "{} is not a multi-stream exchanger.",
                exchanger.name
            )));
        };
        let duty = self
            .units
            .get(&unit)
            .and_then(|result| result.transferred_duty_w)
            .ok_or_else(|| {
                SizingError::MissingData("Solved internal duty is unavailable.".into())
            })?;
        let mut result = MultiStreamExchangerSizing {
            basis,
            transferred_duty_w: duty,
            minimum_required_approach_k: spec.minimum_approach_k,
            pinch: None,
            zones: Vec::new(),
            effective_ua_w_k: 0.0,
            base_effective_area_m2: 0.0,
            design_effective_area_m2: 0.0,
        };
        if duty == 0.0 {
            return Ok(result);
        }
        if !duty.is_finite() || duty < 0.0 {
            return Err(SizingError::OutOfDomain(
                "Internal duty must be finite and nonnegative in W.".into(),
            ));
        }
        if !self.matches_unit_package(unit, package) {
            return Err(SizingError::MissingData(
                "The property package used to solve the exchanger is required.".into(),
            ));
        }

        let mut inlets = Vec::with_capacity(spec.passes.len());
        let mut outlets = Vec::with_capacity(spec.passes.len());
        for i in 0..spec.passes.len() {
            let inlet_port = topology.stream_at(PortRef::new(unit, 2 * i));
            if inlet_port.is_some_and(|stream| {
                self.recycle
                    .as_ref()
                    .is_some_and(|recycle| recycle.tear_residuals.contains_key(&stream.id))
            }) {
                return Err(SizingError::OutOfDomain(format!(
                    "Pass {} inlet is a recycle tear. The inlet state used by its last unit solve is unavailable.",
                    i + 1,
                )));
            }
            let inlet = inlet_port
                .and_then(|stream| self.streams.get(&stream.id))
                .ok_or_else(|| SizingError::MissingData(format!("Pass {} inlet.", i + 1)))?;
            if inlet.molar_flow_mol_s == 0.0 {
                inlets.push(empty());
                outlets.push(empty());
                continue;
            }
            let outlet = topology
                .stream_at(PortRef::new(unit, 2 * i + 1))
                .and_then(|stream| self.streams.get(&stream.id))
                .ok_or_else(|| SizingError::MissingData(format!("Pass {} outlet.", i + 1)))?;
            if inlet.state.is_none() || outlet.state.is_none() {
                return Err(SizingError::MissingData(format!(
                    "Pass {} requires both solved thermodynamic states.",
                    i + 1,
                )));
            }
            inlets.push(inlet.clone());
            outlets.push(outlet.clone());
        }
        let ctx = CalcContext::new(package, None);
        let assessment = zones::assess(spec, &inlets, &outlets, &ctx)
            .map_err(SizingError::UnresolvedProfile)?
            .ok_or_else(|| {
                SizingError::MissingData("Flowing hot and cold profiles are required.".into())
            })?;
        populate_sizing(&mut result, &assessment)?;
        Ok(result)
    }
}

fn populate_sizing(
    result: &mut MultiStreamExchangerSizing,
    assessment: &zones::ZoneAssessment,
) -> Result<(), SizingError> {
    let pinch = assessment.pinch;
    if !zones::meets_minimum(pinch, result.minimum_required_approach_k) {
        return Err(SizingError::InfeasiblePinch {
            pinch,
            minimum_approach_k: result.minimum_required_approach_k,
        });
    }
    if pinch.temperature_difference_k <= zones::INTERIOR_TOLERANCE_K {
        return Err(SizingError::ZeroDrivingForce(pinch));
    }
    result.pinch = Some(pinch);
    result.zones = assessment
        .planes
        .windows(2)
        .map(|planes| {
            size_zone(
                planes[0].pinch,
                planes[1].pinch,
                result.transferred_duty_w,
                result.basis.overall_u_w_m2_k,
            )
        })
        .collect::<Result<_, _>>()?;
    result.effective_ua_w_k = result.zones.iter().map(|zone| zone.effective_ua_w_k).sum();
    result.base_effective_area_m2 = result
        .zones
        .iter()
        .map(|zone| zone.base_effective_area_m2)
        .sum();
    result.design_effective_area_m2 =
        result.base_effective_area_m2 * (1.0 + result.basis.area_margin_fraction);
    if !result.effective_ua_w_k.is_finite() || !result.design_effective_area_m2.is_finite() {
        return Err(SizingError::OutOfDomain(
            "Total conductance or design area exceeds the numeric range.".into(),
        ));
    }
    Ok(())
}

fn size_zone(
    cold_end: ExchangerZonePinch,
    hot_end: ExchangerZonePinch,
    total_duty_w: f64,
    overall_u_w_m2_k: f64,
) -> Result<MultiStreamExchangerZoneSizing, SizingError> {
    let transferred_duty_w = total_duty_w * (hot_end.duty_fraction - cold_end.duty_fraction);
    let effective_lmtd_k = log_mean(
        cold_end.temperature_difference_k,
        hot_end.temperature_difference_k,
    );
    let effective_ua_w_k = transferred_duty_w / effective_lmtd_k;
    let base_effective_area_m2 = effective_ua_w_k / overall_u_w_m2_k;
    if [transferred_duty_w, effective_ua_w_k, base_effective_area_m2]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err(SizingError::OutOfDomain(format!(
            "Zone duty, conductance or area is outside the positive numeric range between {:.4}% and {:.4}% duty.",
            cold_end.duty_fraction * 100.0,
            hot_end.duty_fraction * 100.0,
        )));
    }
    Ok(MultiStreamExchangerZoneSizing {
        cold_end,
        hot_end,
        transferred_duty_w,
        effective_lmtd_k,
        effective_ua_w_k,
        base_effective_area_m2,
    })
}

fn log_mean(a: f64, b: f64) -> f64 {
    let high = a.max(b);
    let low = a.min(b);
    let difference = high - low;
    let relative_difference = difference / high;
    if relative_difference == 0.0 {
        high
    } else if relative_difference < 0.5 {
        difference / -(-relative_difference).ln_1p()
    } else {
        difference / (high.ln() - low.ln())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(fraction: f64, gap_k: f64) -> ExchangerZonePinch {
        ExchangerZonePinch {
            temperature_difference_k: gap_k,
            duty_fraction: fraction,
            hot_pass: 1,
            cold_pass: 2,
        }
    }

    #[test]
    fn constant_and_linear_gaps_integrate_to_analytical_conductance() {
        let total_duty = 16_000.0;
        let u = 200.0;
        let constant = size_zone(plane(0.25, 20.0), plane(0.5, 20.0), total_duty, u).unwrap();
        assert_eq!(constant.transferred_duty_w, 4_000.0);
        assert_eq!(constant.effective_lmtd_k, 20.0);
        assert_eq!(constant.effective_ua_w_k, 200.0);
        assert_eq!(constant.base_effective_area_m2, 1.0);

        // For ΔT(f) = 10 + 30 f, integrate dQ/ΔT across both zones.
        let a = size_zone(plane(0.0, 10.0), plane(1.0 / 3.0, 20.0), total_duty, u).unwrap();
        let b = size_zone(plane(1.0 / 3.0, 20.0), plane(1.0, 40.0), total_duty, u).unwrap();
        let expected = total_duty * 4.0_f64.ln() / 30.0;
        assert!((a.effective_ua_w_k + b.effective_ua_w_k - expected).abs() < 1e-10);
        assert!((a.base_effective_area_m2 + b.base_effective_area_m2 - expected / u).abs() < 1e-12);
        assert!((log_mean(20.0, 20.0_f64.next_up()) - 20.0).abs() < 1e-14);
    }

    #[test]
    fn reports_unrepresentable_zone_area() {
        let error = size_zone(
            plane(0.0, 10.0),
            plane(1.0, 20.0),
            16_000.0,
            f64::MIN_POSITIVE,
        )
        .unwrap_err();
        assert!(matches!(error, SizingError::OutOfDomain(_)));
    }
}
