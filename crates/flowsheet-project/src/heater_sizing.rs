//! Optional FEL-1/FEL-2 thermal surface estimate for a solved utility heater.

use flowsheet_core::{Flowsheet, PortRef, UnitId, UnitKind, UtilityService};
use thermo_types::{CalculationError as Error, InputError};

use crate::{
    Currency, Fingerprints, ResultSet, StateResult, UtilityCatalog, UtilityPhase, UtilityProfileId,
    UtilityState, evaluate_utility,
};

/// User-supplied countercurrent thermal basis. See `docs/heater-sizing.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaterSizingBasis {
    /// Effective overall heat transfer coefficient, W/(m² K), on the reported area basis.
    pub effective_u_w_m2_k: f64,
    /// Required minimum terminal hot-to-cold temperature difference, K.
    pub minimum_approach_k: f64,
    /// Additional design duty divided by solved duty, dimensionless (0.10 for 10%).
    pub duty_margin_fraction: f64,
}

impl HeaterSizingBasis {
    fn validate(self) -> Result<(), Error> {
        for (value, label) in [
            (
                self.effective_u_w_m2_k,
                "effective overall heat transfer coefficient",
            ),
            (self.minimum_approach_k, "minimum temperature approach"),
            (self.duty_margin_fraction, "duty margin fraction"),
        ] {
            if !value.is_finite() {
                return Err(InputError::NonFinite(label).into());
            }
        }
        if self.effective_u_w_m2_k <= 0.0 {
            return Err(
                InputError::NotPositive("effective overall heat transfer coefficient").into(),
            );
        }
        if self.minimum_approach_k <= 0.0 {
            return Err(InputError::NotPositive("minimum temperature approach").into());
        }
        if self.duty_margin_fraction < 0.0 {
            return Err(InputError::Negative("duty margin fraction").into());
        }
        Ok(())
    }
}

/// Supported utility temperature assumptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaterUtilityMode {
    CountercurrentLiquidWater,
    IsothermalSteamCondensation,
}

/// Preliminary thermal surface and utility demand at fixed terminal temperatures.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaterSizingEstimate {
    pub basis: HeaterSizingBasis,
    pub mode: HeaterUtilityMode,
    pub utility_profile: UtilityProfileId,
    pub process_inlet_k: f64,
    pub process_outlet_k: f64,
    pub utility_supply_k: f64,
    pub utility_return_k: f64,
    pub hot_end_approach_k: f64,
    pub cold_end_approach_k: f64,
    pub lmtd_k: f64,
    pub solved_duty_w: f64,
    pub design_duty_w: f64,
    pub design_utility_mass_flow_kg_s: f64,
    pub design_surface_m2: f64,
}

impl ResultSet {
    /// Screens a Heater with current process results and the live utility catalog.
    /// Pass fingerprints of the current flowsheet and project inputs. This
    /// on-demand result has no effect on process specifications or balances.
    pub fn size_heater(
        &self,
        flowsheet: &Flowsheet,
        utilities: &UtilityCatalog,
        fingerprints: &Fingerprints,
        heater: UnitId,
        basis: HeaterSizingBasis,
    ) -> Result<HeaterSizingEstimate, Error> {
        basis.validate()?;
        if !flowsheet
            .unit(heater)
            .is_some_and(|unit| unit.kind == UnitKind::Heater)
        {
            return Err(Error::UnsupportedCapability(
                "thermal sizing applies to a Heater".into(),
            ));
        }
        require_current(self.unit_currency(heater, fingerprints), "heater duty")?;
        let process_state = |port, label| {
            let stream = flowsheet
                .stream_at(PortRef::new(heater, port))
                .ok_or_else(|| Error::MissingParameter(format!("connect the heater {label}")))?;
            require_current(
                self.stream_currency(flowsheet, stream.id, fingerprints),
                label,
            )?;
            self.streams
                .get(&stream.id)
                .and_then(|stream| stream.state.as_ref())
                .ok_or_else(|| Error::MissingParameter(format!("heater {label} state")))
        };
        let inlet = process_state(0, "process inlet")?;
        let outlet = process_state(1, "process outlet")?;
        let q = self.units[&heater].duty_w;
        if !q.is_finite() || q <= 0.0 {
            return Err(Error::OutsideValidityDomain(
                "heater sizing requires positive solved duty".into(),
            ));
        }
        let energy = flowsheet
            .stream_at(PortRef::new(heater, 2))
            .ok_or_else(|| {
                Error::MissingParameter("connect an Energy source to heater port Q".into())
            })?;
        if !flowsheet
            .unit(energy.from.unit)
            .is_some_and(|unit| unit.kind == UnitKind::EnergySource)
        {
            return Err(Error::UnsupportedCapability(
                "heater sizing requires a utility Energy source at port Q".into(),
            ));
        }
        let profile_id = utilities
            .effective_profile(flowsheet, energy.id)
            .ok_or_else(|| {
                Error::MissingParameter(
                    "assign a utility profile to the heater energy stream".into(),
                )
            })?;
        let profile = utilities
            .profile(profile_id)
            .ok_or_else(|| Error::MissingParameter("heater utility profile".into()))?;
        validate_process(inlet, outlet)?;
        let mode = match (profile.service, profile.supply, profile.return_state) {
            (
                UtilityService::Water,
                UtilityState::TemperaturePressure { .. },
                UtilityState::TemperaturePressure { .. },
            ) => HeaterUtilityMode::CountercurrentLiquidWater,
            (
                UtilityService::SteamLp | UtilityService::SteamMp | UtilityService::SteamHp,
                UtilityState::SaturatedSteam { pressure_pa: supply }
                    | UtilityState::WetSteam { pressure_pa: supply, .. },
                UtilityState::SaturatedCondensate { pressure_pa: outlet },
            ) if supply == outlet => HeaterUtilityMode::IsothermalSteamCondensation,
            _ => return Err(Error::UnsupportedCapability(
                "use liquid water at specified temperature and pressure, or saturated/wet steam returning saturated condensate at the same pressure".into(),
            )),
        };
        let utility = evaluate_utility(profile)?;
        let supply_k = utility.supply.temperature.value();
        let return_k = utility.return_state.temperature.value();
        if mode == HeaterUtilityMode::CountercurrentLiquidWater
            && (utility.supply.phase != UtilityPhase::Liquid
                || utility.return_state.phase != UtilityPhase::Liquid
                || supply_k <= return_k
                || utility.supply.pressure.value() < utility.return_state.pressure.value())
        {
            return Err(Error::OutsideValidityDomain(
                "liquid utility water must cool with constant or decreasing pressure".into(),
            ));
        }
        require_current(
            self.stream_currency(flowsheet, energy.id, fingerprints),
            "utility duty",
        )?;
        let energy_duty = self
            .energy_streams
            .get(&energy.id)
            .ok_or_else(|| Error::MissingParameter("solved energy-stream duty".into()))?;
        let mass_flow = utility.infer_mass_rate(flowsheet, energy.id, energy_duty, fingerprints)?;
        let hot_end = supply_k - outlet.temperature_k;
        let cold_end = return_k - inlet.temperature_k;
        let lmtd_k = terminal_lmtd(hot_end, cold_end, basis.minimum_approach_k)?;
        let margin_factor = 1.0 + basis.duty_margin_fraction;
        let design_duty_w = margin_factor * q;
        let design_utility_mass_flow_kg_s = margin_factor * mass_flow.utility.value();
        let design_surface_m2 = (design_duty_w / lmtd_k) / basis.effective_u_w_m2_k;
        if [
            design_duty_w,
            design_surface_m2,
            design_utility_mass_flow_kg_s,
        ]
        .into_iter()
        .any(|value| !value.is_finite() || value <= 0.0)
        {
            return Err(InputError::NumericalRange.into());
        }
        Ok(HeaterSizingEstimate {
            basis,
            mode,
            utility_profile: profile_id,
            process_inlet_k: inlet.temperature_k,
            process_outlet_k: outlet.temperature_k,
            utility_supply_k: supply_k,
            utility_return_k: return_k,
            hot_end_approach_k: hot_end,
            cold_end_approach_k: cold_end,
            lmtd_k,
            solved_duty_w: q,
            design_duty_w,
            design_utility_mass_flow_kg_s,
            design_surface_m2,
        })
    }
}

fn require_current(currency: Currency, label: &str) -> Result<(), Error> {
    match currency {
        Currency::Current => Ok(()),
        Currency::Missing => Err(Error::MissingParameter(format!("solve for {label}"))),
        Currency::Stale => Err(Error::UnsupportedCapability(format!(
            "{label} result is stale, solve the current project"
        ))),
    }
}

fn validate_process(inlet: &StateResult, outlet: &StateResult) -> Result<(), Error> {
    for state in [inlet, outlet] {
        if !state.temperature_k.is_finite() || state.temperature_k <= 0.0 {
            return Err(Error::OutsideValidityDomain(
                "invalid process temperature".into(),
            ));
        }
    }
    match (inlet.phases.as_slice(), outlet.phases.as_slice()) {
        ([a], [b]) if a.label == b.label && matches!(a.label.as_str(), "liquid" | "vapor")
            && a.validity != "extrapolated" && b.validity != "extrapolated" => {}
        _ => return Err(Error::OutsideValidityDomain(
            "heater sizing requires matching single liquid or vapor process phases at both ends within the property package domain".into(),
        )),
    }
    if outlet.temperature_k <= inlet.temperature_k {
        return Err(Error::OutsideValidityDomain(
            "heater sizing requires sensible process heating".into(),
        ));
    }
    Ok(())
}

fn terminal_lmtd(hot_end: f64, cold_end: f64, minimum: f64) -> Result<f64, Error> {
    let low = hot_end.min(cold_end);
    if low < minimum {
        return Err(Error::OutsideValidityDomain(format!(
            "heater terminal pinch: hot-end approach {hot_end:.3} K, cold-end approach \
             {cold_end:.3} K, required minimum {minimum:.3} K"
        )));
    }
    let high = hot_end.max(cold_end);
    let spread = high - low;
    if spread == 0.0 {
        return Ok(low);
    }
    let relative_spread = spread / low;
    let log_ratio = if relative_spread.is_finite() {
        relative_spread.ln_1p()
    } else {
        high.ln() - low.ln()
    };
    Ok(spread / log_ratio)
}
