//! Optional FEL-1/2 surface screening from a solved Cooler and a utility profile.

use flowsheet_core::{Flowsheet, PortMedium, PortRef, StreamId, UnitId, UnitKind};
use thermo_types::{CalculationError as Error, InputError};

use crate::{
    Currency, Fingerprints, ResultSet, StateResult, UtilityCatalog, UtilityMassBasis, UtilityPhase,
    UtilityRates, UtilityStateResult, evaluate_utility,
};

/// Explicit preliminary design basis. Effective U must refer to the area
/// basis of interest and account for any fouling allowance assumed by the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolerSizingBasis {
    pub effective_u_w_m2_k: f64,
    pub minimum_approach_k: f64,
    /// Additional duty as a fraction of solved load (0.15 for 15%).
    pub duty_margin_fraction: f64,
}

impl CoolerSizingBasis {
    pub fn validate(self) -> Result<(), Error> {
        for (value, name, allow_zero) in [
            (self.effective_u_w_m2_k, "effective U (W/(m² K))", false),
            (self.minimum_approach_k, "minimum approach (K)", false),
            (self.duty_margin_fraction, "duty margin fraction", true),
        ] {
            if !value.is_finite() {
                return Err(InputError::NonFinite(name).into());
            }
            if value < 0.0 {
                return Err(InputError::Negative(name).into());
            }
            if value == 0.0 && !allow_zero {
                return Err(InputError::NotPositive(name).into());
            }
        }
        Ok(())
    }
}

/// Process-side heat-transfer regime admitted by the area screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoolerProcessRegime {
    Sensible,
    IsothermalCondensation,
}

/// Counterflow LMTD estimate at the supplied design basis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolerSurface {
    pub process_regime: CoolerProcessRegime,
    pub lmtd_k: f64,
    pub design_ua_w_k: f64,
    pub design_area_m2: f64,
}

/// FEL-1/2 result. Duty and rate can be available even when the thermal
/// profile is outside the surface method's domain.
#[derive(Debug, Clone, PartialEq)]
pub struct CoolerSizing {
    pub basis: CoolerSizingBasis,
    /// Signed process duty, negative for cooling.
    pub process_duty_w: f64,
    /// Positive utility load including the explicit duty margin.
    pub design_heat_removal_w: f64,
    pub process_inlet_temperature_k: f64,
    pub process_outlet_temperature_k: f64,
    pub utility_supply_temperature_k: f64,
    pub utility_return_temperature_k: f64,
    pub hot_end_approach_k: f64,
    pub cold_end_approach_k: f64,
    /// Utility mass rate at solved duty, on the profile's stated mass basis.
    pub operating_utility_rates: UtilityRates,
    pub utility_mass_basis: UtilityMassBasis,
    pub surface: Result<CoolerSurface, Error>,
}

/// Identifies the Cooler on a heat-rejection connection to an energy sink.
pub fn cooler_on_utility_stream(fs: &Flowsheet, id: StreamId) -> Option<UnitId> {
    let stream = fs.stream(id)?;
    (fs.stream_medium(id) == Some(PortMedium::Energy)
        && fs.unit(stream.from.unit)?.kind == UnitKind::Cooler
        && fs.unit(stream.to.unit)?.kind == UnitKind::EnergySink)
        .then_some(stream.from.unit)
}

/// Screens one current result using the effective supply/return profile.
/// The calculation reads the latest utility profile on each call.
pub fn size_cooler(
    fs: &Flowsheet,
    utilities: &UtilityCatalog,
    results: &ResultSet,
    fingerprints: &Fingerprints,
    energy_stream: StreamId,
    basis: CoolerSizingBasis,
) -> Result<CoolerSizing, Error> {
    basis.validate()?;
    let cooler = cooler_on_utility_stream(fs, energy_stream).ok_or_else(|| {
        Error::UnsupportedCapability("connect a Cooler heat outlet to an Energy sink".into())
    })?;
    let solve_required = || Error::MissingParameter("solve the current Cooler and streams".into());
    if results.unit_currency(cooler, fingerprints) != Currency::Current
        || results.stream_currency(fs, energy_stream, fingerprints) != Currency::Current
    {
        return Err(solve_required());
    }
    let energy = results
        .energy_streams
        .get(&energy_stream)
        .ok_or_else(solve_required)?;
    // Positive along the heat-rejection connection, negative into the Cooler.
    let duty = -energy.duty_w;
    if !duty.is_finite() || duty >= 0.0 {
        return Err(Error::OutsideValidityDomain(
            "surface sizing requires a finite, nonzero heat load out of the Cooler".into(),
        ));
    }
    let process = |port| {
        let id = fs
            .stream_at(PortRef::new(cooler, port))
            .ok_or_else(|| Error::MissingParameter("connect both Cooler material ports".into()))?
            .id;
        if results.stream_currency(fs, id, fingerprints) != Currency::Current {
            return Err(solve_required());
        }
        results
            .streams
            .get(&id)
            .and_then(|stream| stream.state.as_ref())
            .ok_or_else(|| {
                Error::MissingParameter("Cooler material endpoint has no solved phase state".into())
            })
    };
    let inlet = process(0)?;
    let outlet = process(1)?;
    if [inlet, outlet]
        .into_iter()
        .any(|state| !state.temperature_k.is_finite() || state.temperature_k <= 0.0)
    {
        return Err(Error::OutsideValidityDomain(
            "invalid process endpoint temperature".into(),
        ));
    }
    let profile = utilities
        .effective_profile(fs, energy_stream)
        .and_then(|id| utilities.profile(id))
        .ok_or_else(|| {
            Error::MissingParameter("assign a utility supply and return profile".into())
        })?;
    let utility = evaluate_utility(profile)?;
    let operating_utility_rates =
        utility.infer_mass_rate(fs, energy_stream, energy, fingerprints)?;
    let design_heat_removal_w = (-duty) * (1.0 + basis.duty_margin_fraction);
    if !design_heat_removal_w.is_finite() {
        return Err(InputError::NumericalRange.into());
    }
    let supply = utility.supply.temperature.value();
    let return_temperature = utility.return_state.temperature.value();
    let hot_end = inlet.temperature_k - return_temperature;
    let cold_end = outlet.temperature_k - supply;
    let surface = (|| {
        let lmtd_k = log_mean_approach(hot_end, cold_end, basis.minimum_approach_k)?;
        let regime = process_regime(inlet, outlet)?;
        check_utility_profile(utility.supply, utility.return_state)?;
        let design_ua_w_k = design_heat_removal_w / lmtd_k;
        let design_area_m2 = design_ua_w_k / basis.effective_u_w_m2_k;
        if [design_ua_w_k, design_area_m2]
            .into_iter()
            .any(|value| !value.is_finite() || value <= 0.0)
        {
            return Err(InputError::NumericalRange.into());
        }
        Ok(CoolerSurface {
            process_regime: regime,
            lmtd_k,
            design_ua_w_k,
            design_area_m2,
        })
    })();
    Ok(CoolerSizing {
        basis,
        process_duty_w: duty,
        design_heat_removal_w,
        process_inlet_temperature_k: inlet.temperature_k,
        process_outlet_temperature_k: outlet.temperature_k,
        utility_supply_temperature_k: supply,
        utility_return_temperature_k: return_temperature,
        hot_end_approach_k: hot_end,
        cold_end_approach_k: cold_end,
        operating_utility_rates,
        utility_mass_basis: utility.mass_basis,
        surface,
    })
}

fn log_mean_approach(hot: f64, cold: f64, minimum: f64) -> Result<f64, Error> {
    let low = hot.min(cold);
    let high = hot.max(cold);
    if !hot.is_finite() || !cold.is_finite() || low < minimum {
        return Err(Error::OutsideValidityDomain(format!(
            "counterflow terminal approaches are {hot:.4} K (hot end) and {cold:.4} K (cold end). Both must meet {minimum:.4} K"
        )));
    }
    let difference = high - low;
    if difference == 0.0 {
        return Ok(low);
    }
    let ratio_minus_one = difference / low;
    let log_ratio = if ratio_minus_one.is_finite() {
        ratio_minus_one.ln_1p()
    } else {
        high.ln() - low.ln()
    };
    Ok(difference / log_ratio)
}

fn process_regime(inlet: &StateResult, outlet: &StateResult) -> Result<CoolerProcessRegime, Error> {
    if [inlet, outlet]
        .into_iter()
        .flat_map(|state| &state.phases)
        .any(|phase| phase.validity == "extrapolated")
    {
        return Err(Error::OutsideValidityDomain(
            "a process endpoint is outside its property model's declared domain".into(),
        ));
    }
    let single_phase = match (inlet.phases.as_slice(), outlet.phases.as_slice()) {
        ([a], [b]) => a.label == b.label && matches!(a.label.as_str(), "liquid" | "vapor"),
        _ => false,
    };
    if single_phase && inlet.temperature_k > outlet.temperature_k {
        return Ok(CoolerProcessRegime::Sensible);
    }
    if inlet.mole_fractions.len() == 1
        && outlet.mole_fractions.len() == 1
        && inlet.pressure_pa == outlet.pressure_pa
        && (inlet.temperature_k - outlet.temperature_k).abs() <= 1e-6
        && matches!(inlet.vapor_fraction.zip(outlet.vapor_fraction), Some((a, b)) if a > b)
    {
        return Ok(CoolerProcessRegime::IsothermalCondensation);
    }
    Err(Error::OutsideValidityDomain(
        "process profile requires zoning or path verification. Area covers sensible cooling and pure-fluid isothermal condensation only".into(),
    ))
}

fn check_utility_profile(
    supply: UtilityStateResult,
    return_state: UtilityStateResult,
) -> Result<(), Error> {
    if return_state.temperature > supply.temperature
        && supply.phase == return_state.phase
        && supply.phase != UtilityPhase::WetSteam
        && supply.humidity_ratio_kg_kg_dry_air == return_state.humidity_ratio_kg_kg_dry_air
    {
        return Ok(());
    }
    if supply.temperature == return_state.temperature
        && supply.pressure == return_state.pressure
        && matches!(supply.quality_mass_fraction.zip(return_state.quality_mass_fraction), Some((a, b)) if a < b)
    {
        return Ok(());
    }
    Err(Error::OutsideValidityDomain(
        "utility profile requires zoning or path verification. Area covers sensible warming and isothermal boiling only".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_log_mean_handles_equal_nearly_equal_and_pinched_ends() {
        assert_eq!(log_mean_approach(25.0, 25.0, 25.0).unwrap(), 25.0);
        assert!((log_mean_approach(25.0 + 1e-10, 25.0, 5.0).unwrap() - 25.0).abs() < 1e-10);
        let expected = 20.0 / 2.0_f64.ln();
        assert!((log_mean_approach(20.0, 40.0, 5.0).unwrap() - expected).abs() < 1e-12);
        for cold in [-1.0, 0.0, 4.9, f64::NAN] {
            assert!(matches!(
                log_mean_approach(20.0, cold, 5.0),
                Err(Error::OutsideValidityDomain(_))
            ));
        }
    }

    #[test]
    fn invalid_design_basis_is_reported_in_si() {
        let valid = CoolerSizingBasis {
            effective_u_w_m2_k: 300.0,
            minimum_approach_k: 5.0,
            duty_margin_fraction: 0.0,
        };
        assert!(valid.validate().is_ok());
        for invalid in [
            CoolerSizingBasis {
                effective_u_w_m2_k: 0.0,
                ..valid
            },
            CoolerSizingBasis {
                effective_u_w_m2_k: f64::INFINITY,
                ..valid
            },
            CoolerSizingBasis {
                minimum_approach_k: -1.0,
                ..valid
            },
            CoolerSizingBasis {
                duty_margin_fraction: -0.01,
                ..valid
            },
            CoolerSizingBasis {
                duty_margin_fraction: f64::NAN,
                ..valid
            },
        ] {
            assert!(matches!(invalid.validate(), Err(Error::InvalidInput(_))));
        }
    }
}
