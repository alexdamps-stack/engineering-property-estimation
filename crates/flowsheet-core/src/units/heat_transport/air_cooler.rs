//! Dry-air cooler with specified duty, outlet temperature, terminal approach or UA (#179).

use property_packages::EquilibriumState;

use crate::engine::{MaterialStream, empty};
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional, check_value};
use crate::units::{CalcContext, UnitOutput};

const DRY_AIR_CP_J_KG_K: f64 = 1005.0;
const TERMINAL_TOLERANCE_K: f64 = 1e-9;
const RATING_RELATIVE_TOLERANCE: f64 = 1e-8;

/// The process-side thermal specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AirCoolerThermal {
    /// Process outlet temperature in K.
    OutletTemperature(Option<f64>),
    /// Signed process duty in W, zero or negative for cooling.
    Duty(Option<f64>),
    /// Process outlet temperature minus ambient air inlet temperature in K.
    ColdEndApproach(Option<f64>),
    /// Process inlet temperature minus exchanger air outlet temperature before fan heat in K.
    HotEndApproach(Option<f64>),
    /// Effective overall conductance in W/K on a countercurrent LMTD basis.
    Ua(Option<f64>),
}

impl Default for AirCoolerThermal {
    fn default() -> Self {
        Self::OutletTemperature(None)
    }
}

/// Steady-state air cooler with prescribed dry-air flow and a constant air
/// heat capacity of 1005 J/(kg K).
///
/// With heat transfer or a fixed terminal approach, the process outlet must be
/// at least as warm as ambient and the exchanger air outlet at most as warm as
/// the process inlet. UA rating uses an assigned effective conductance and
/// requires strictly positive terminal differences for nonzero heat transfer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AirCoolerSpec {
    /// Process-side thermal mode.
    pub thermal: AirCoolerThermal,
    /// Process pressure loss in Pa.
    pub pressure_drop_pa: f64,
    /// Ambient air inlet temperature in K.
    pub ambient_temperature_k: Option<f64>,
    /// Dry-air mass flow in kg/s.
    pub air_mass_flow_kg_s: Option<f64>,
    /// Assigned parasitic fan power in W, dissipated into the air after the exchanger.
    pub fan_power_w: f64,
}

impl AirCoolerSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        match self.thermal {
            AirCoolerThermal::OutletTemperature(t) => {
                check_optional(&mut issues, "outlet temperature", t, Sign::Positive);
            }
            AirCoolerThermal::Duty(Some(q)) if q.is_finite() && q > 0.0 => {
                issues.push(SpecIssue {
                    field: "duty",
                    problem: SpecProblem::ContradictsUnitKind,
                });
            }
            AirCoolerThermal::Duty(q) => check_optional(&mut issues, "duty", q, Sign::Any),
            AirCoolerThermal::ColdEndApproach(delta) => {
                check_optional(&mut issues, "cold-end approach", delta, Sign::NonNegative);
            }
            AirCoolerThermal::HotEndApproach(delta) => {
                check_optional(&mut issues, "hot-end approach", delta, Sign::NonNegative);
            }
            AirCoolerThermal::Ua(ua) => {
                check_optional(&mut issues, "effective UA", ua, Sign::NonNegative);
            }
        }
        check_value(
            &mut issues,
            "pressure drop",
            self.pressure_drop_pa,
            Sign::NonNegative,
        );
        check_optional(
            &mut issues,
            "ambient temperature",
            self.ambient_temperature_k,
            Sign::Positive,
        );
        check_optional(
            &mut issues,
            "air mass flow",
            self.air_mass_flow_kg_s,
            Sign::Positive,
        );
        check_value(
            &mut issues,
            "fan power",
            self.fan_power_w,
            Sign::NonNegative,
        );
        issues
    }

    /// Discharge air temperature in K after fan heat. Pass the solved, signed
    /// process duty in W. Missing or invalid air inputs, invalid duty or a
    /// nonfinite discharge temperature yield `None`.
    pub fn air_outlet_temperature_k(&self, process_duty_w: f64) -> Option<f64> {
        self.air_temperature_k(process_duty_w, self.fan_power_w)
    }

    /// Exchanger air outlet temperature in K before fan heat. Pass the solved,
    /// signed process duty in W. Invalid air inputs or duty and a nonfinite
    /// outlet temperature yield `None`.
    pub fn pre_fan_air_outlet_temperature_k(&self, process_duty_w: f64) -> Option<f64> {
        self.air_temperature_k(process_duty_w, 0.0)
    }

    fn air_temperature_k(&self, process_duty_w: f64, fan_power_w: f64) -> Option<f64> {
        let ambient = self.ambient_temperature_k?;
        let air_mass_flow = self.air_mass_flow_kg_s?;
        if !ambient.is_finite()
            || ambient <= 0.0
            || !air_mass_flow.is_finite()
            || air_mass_flow <= 0.0
            || !fan_power_w.is_finite()
            || fan_power_w < 0.0
            || !process_duty_w.is_finite()
            || process_duty_w > 0.0
        {
            return None;
        }

        let capacity = air_mass_flow * DRY_AIR_CP_J_KG_K;
        let rise = |power: f64| {
            if capacity.is_finite() {
                power / capacity
            } else {
                (power / air_mass_flow) / DRY_AIR_CP_J_KG_K
            }
        };
        let temperature = ambient + rise(-process_duty_w) + rise(fan_power_w);
        temperature.is_finite().then_some(temperature)
    }
}

pub(super) fn calculate(
    spec: &AirCoolerSpec,
    inlet: &MaterialStream,
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    use AirCoolerThermal::{ColdEndApproach, Duty, HotEndApproach, OutletTemperature, Ua};

    if let Some(issue) = spec.issues().first() {
        return Err(format!("air cooler {} {}", issue.field, issue.problem));
    }

    let fixed_approach = matches!(spec.thermal, ColdEndApproach(_) | HotEndApproach(_));
    let flow = inlet.molar_flow_mol_s;
    let mut output = if flow == 0.0 {
        if fixed_approach {
            return Err("air cooler fixed approach requires positive process inlet flow".into());
        }
        UnitOutput::new(
            vec![empty()],
            0.0,
            vec![
                "Zero process inlet flow. The process outlet is empty and process duty is zero."
                    .into(),
            ],
        )
    } else {
        if !flow.is_finite() || flow < 0.0 {
            return Err("air cooler needs a finite nonnegative process inlet flow".into());
        }
        let state = inlet
            .state
            .as_ref()
            .ok_or("air cooler process inlet has no thermodynamic state")?;
        let pressure = state.pressure_pa - spec.pressure_drop_pa;
        if !pressure.is_finite() || pressure <= 0.0 {
            return Err(
                "air cooler pressure drop leaves nonpositive absolute outlet pressure".into(),
            );
        }
        let z = &state.mole_fractions;
        let h_in = state.enthalpy();
        let ambient = spec
            .ambient_temperature_k
            .ok_or("missing ambient temperature")?;
        let thermal = match spec.thermal {
            Ua(Some(0.0)) => Duty(Some(0.0)),
            ColdEndApproach(Some(delta)) => OutletTemperature(Some(ambient + delta)),
            HotEndApproach(Some(delta)) => {
                let air_rise = (state.temperature_k - ambient) - delta;
                if air_rise < 0.0 {
                    return Err("air cooler hot-end approach would add heat to the process".into());
                }
                let air_flow = spec.air_mass_flow_kg_s.ok_or("missing air mass flow")?;
                let duty = -(air_rise * DRY_AIR_CP_J_KG_K) * air_flow;
                if !duty.is_finite() {
                    return Err("air cooler process duty is nonfinite".into());
                }
                Duty(Some(duty))
            }
            specified => specified,
        };
        let (outlet, duty) = match thermal {
            OutletTemperature(Some(t)) => {
                let outlet = ctx.tp(z, t, pressure)?;
                let enthalpy_change = outlet.enthalpy() - h_in;
                if enthalpy_change > 0.0 {
                    return Err(
                        "air cooler thermal specification would add heat to the process".into(),
                    );
                }
                let duty = flow * enthalpy_change;
                (outlet, duty)
            }
            // Unchanged pressure and enthalpy fix the PH state exactly.
            Duty(Some(q)) if q == 0.0 && spec.pressure_drop_pa == 0.0 => (state.clone(), 0.0),
            Duty(Some(q)) => (ctx.ph(z, pressure, h_in + q / flow)?, q),
            Ua(Some(ua)) => rate_ua(spec, ctx, state, pressure, flow, ua)?,
            _ => return Err("missing air cooler thermal specification".into()),
        };
        if !duty.is_finite() {
            return Err("air cooler process duty is nonfinite".into());
        }
        if duty < 0.0 || fixed_approach {
            let tolerance = if fixed_approach {
                TERMINAL_TOLERANCE_K
            } else {
                0.0
            };
            let cold_gap = outlet.temperature_k - ambient;
            if cold_gap < -tolerance {
                return Err(
                    "air cooler process outlet temperature falls below ambient air temperature"
                        .into(),
                );
            }
            if duty < 0.0 && state.temperature_k <= ambient {
                return Err(
                    "air cooler process inlet must be warmer than ambient air to transfer heat"
                        .into(),
                );
            }
            let air_outlet = spec
                .pre_fan_air_outlet_temperature_k(duty)
                .ok_or("air cooler exchanger air outlet temperature is nonfinite")?;
            let hot_gap = state.temperature_k - air_outlet;
            if hot_gap < -tolerance {
                return Err(
                    "air cooler exchanger air outlet temperature exceeds the process inlet limit"
                        .into(),
                );
            }
            let approach_error = match spec.thermal {
                ColdEndApproach(Some(delta)) => cold_gap - delta,
                HotEndApproach(Some(delta)) => hot_gap - delta,
                _ => 0.0,
            };
            if !approach_error.is_finite() || approach_error.abs() > tolerance {
                return Err("air cooler did not attain the specified terminal approach".into());
            }
        }

        UnitOutput::new(
            vec![MaterialStream {
                molar_flow_mol_s: flow,
                state: Some(outlet),
            }],
            duty,
            vec![],
        )
    };

    spec.air_outlet_temperature_k(output.duty_w)
        .ok_or("air cooler discharge air temperature is nonfinite")?;
    output.energy = vec![Some(spec.fan_power_w)];
    Ok(output)
}

fn rate_ua(
    spec: &AirCoolerSpec,
    ctx: &CalcContext,
    inlet: &EquilibriumState,
    pressure: f64,
    flow: f64,
    ua: f64,
) -> Result<(EquilibriumState, f64), String> {
    let ambient = spec
        .ambient_temperature_k
        .ok_or("missing ambient temperature")?;
    let inlet_gap = inlet.temperature_k - ambient;
    if inlet_gap <= 0.0 {
        return Err(
            "air cooler process inlet must be warmer than ambient air for UA rating".into(),
        );
    }
    let air_flow = spec.air_mass_flow_kg_s.ok_or("missing air mass flow")?;
    let z = &inlet.mole_fractions;
    let h_in = inlet.enthalpy();
    let zero_duty_outlet_k = if pressure == inlet.pressure_pa {
        inlet.temperature_k
    } else {
        ctx.ph(z, pressure, h_in)?.temperature_k
    };
    let cold_gap = zero_duty_outlet_k - ambient;
    if cold_gap <= 0.0 {
        return Err("air cooler has no positive cold-end approach at zero duty".into());
    }

    // Limit heat rejection by the two terminals and by the process package's
    // temperature domain. The zero-duty LMTD also bounds the driving force.
    let floor = ambient.max(ctx.package().temperature_interval()[0]);
    let coldest = ctx.tp(z, floor, pressure)?;
    let process_limit = flow * (h_in - coldest.enthalpy());
    let air_limit = (inlet_gap * DRY_AIR_CP_J_KG_K) * air_flow;
    let mut low: f64 = 0.0;
    let mut high = process_limit
        .min(air_limit)
        .min(ua * log_mean(inlet_gap, cold_gap));
    if !high.is_finite() || high <= 0.0 {
        return Err("air cooler UA rating has no finite positive duty range".into());
    }

    // Solve in heat rejection so PH can represent a two-phase process outlet.
    // Crossing either terminal is on the high-duty side of the bracket.
    for _ in 0..96 {
        let heat = low.midpoint(high);
        if heat <= low || heat >= high {
            break;
        }
        let outlet = ctx.ph(z, pressure, h_in - heat / flow)?;
        let air_out = spec
            .pre_fan_air_outlet_temperature_k(-heat)
            .ok_or("air cooler exchanger air outlet temperature is nonfinite")?;
        let hot_gap = inlet.temperature_k - air_out;
        let cold_gap = outlet.temperature_k - ambient;
        if hot_gap <= 0.0 || cold_gap <= 0.0 {
            high = heat;
            continue;
        }
        let mean = log_mean(hot_gap, cold_gap);
        let required_mean = heat / ua;
        if (required_mean - mean).abs() <= RATING_RELATIVE_TOLERANCE * mean {
            return Ok((outlet, -heat));
        }
        if required_mean > mean {
            high = heat;
        } else {
            low = heat;
        }
    }
    Err("air cooler UA rating could not close the heat-transfer equation within the feasible duty range".into())
}

/// Positive terminal differences only. Use log1p near equal temperatures.
fn log_mean(a: f64, b: f64) -> f64 {
    let high = a.max(b);
    let low = a.min(b);
    let difference = high - low;
    if difference == 0.0 {
        return high;
    }
    let relative = difference / high;
    if relative <= 0.5 {
        difference / -(-relative).ln_1p()
    } else {
        difference / (high.ln() - low.ln())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::balance;
    use property_packages::{CubicPackage, FlowsheetPackage};
    use std::sync::Arc;
    use thermo_data::ComponentDatabase;
    use thermo_models::{CubicModel, CubicVariant};
    use thermo_types::{
        CalculationError, ComponentId, Composition, CompositionBasis, NormalizationPolicy,
    };

    fn package() -> CubicPackage {
        let composition = Composition::new(
            CompositionBasis::Mole,
            vec![
                (ComponentId::new("methane").unwrap(), 0.8),
                (ComponentId::new("nitrogen").unwrap(), 0.2),
            ],
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        let model = CubicModel::new(
            &ComponentDatabase::embedded().unwrap(),
            &composition,
            CubicVariant::PengRobinson,
            vec![vec![0.0; 2]; 2],
            "synthetic stream with zero binary interaction for air-cooler tests",
        )
        .unwrap();
        CubicPackage::new(model, Default::default())
    }

    fn process_inlet(ctx: &CalcContext) -> MaterialStream {
        MaterialStream {
            molar_flow_mol_s: 40.0,
            state: Some(ctx.tp(&[0.8, 0.2], 420.0, 2.0e6).unwrap()),
        }
    }

    fn spec() -> AirCoolerSpec {
        AirCoolerSpec {
            thermal: AirCoolerThermal::Duty(Some(-50_250.0)),
            pressure_drop_pa: 50_000.0,
            ambient_temperature_k: Some(300.0),
            air_mass_flow_kg_s: Some(2.0),
            fan_power_w: 10_050.0,
        }
    }

    // Use a single-phase state for metadata, with an independent linear
    // caloric law h = cp (T - 300 K) for the analytical rating case.
    #[derive(Debug)]
    struct ConstantCp(EquilibriumState, Arc<()>);

    impl ConstantCp {
        const CP: f64 = 30.0;
    }

    impl FlowsheetPackage for ConstantCp {
        fn identity(&self) -> &Arc<()> {
            &self.1
        }
        fn component_ids(&self) -> Vec<&str> {
            vec!["methane", "nitrogen"]
        }
        fn temperature_interval(&self) -> [f64; 2] {
            [250.0, 500.0]
        }
        fn validate_composition(&self, _: &[f64]) -> Result<(), CalculationError> {
            Ok(())
        }
        fn tp(&self, z: &[f64], t: f64, p: f64) -> Result<EquilibriumState, CalculationError> {
            let mut state = self.0.clone();
            state.temperature_k = t;
            state.pressure_pa = p;
            state.mole_fractions = z.to_vec();
            state.phases[0].state.temperature_k = t;
            state.phases[0].state.pressure_pa = p;
            state.phases[0].state.enthalpy = Self::CP * (t - 300.0);
            state.phases[0].state.cp = Self::CP;
            Ok(state)
        }
        fn ph(&self, z: &[f64], p: f64, h: f64) -> Result<EquilibriumState, CalculationError> {
            self.tp(z, 300.0 + h / Self::CP, p)
        }
        fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
            Err(CalculationError::UnsupportedCapability(
                "test package".into(),
            ))
        }
    }

    #[test]
    fn ua_rating_agrees_with_analytical_countercurrent_effectiveness() {
        let template = process_inlet(&CalcContext::new(&package(), None))
            .state
            .unwrap();
        let pkg = ConstantCp(template, Arc::new(()));
        let ctx = CalcContext::new(&pkg, None);
        let mut inlet = process_inlet(&ctx);
        let air_capacity = 2010.0;
        let ua = 2010.0;
        let spec = AirCoolerSpec {
            thermal: AirCoolerThermal::Ua(Some(ua)),
            ..spec()
        };

        // Solution of the countercurrent energy ODEs with constant heat
        // capacity rates, including the equal-capacity (Cr = 1) limit.
        for flow in [33.5, 67.0, 134.0] {
            inlet.molar_flow_mol_s = flow;
            let process_capacity = flow * ConstantCp::CP;
            let c_min = process_capacity.min(air_capacity);
            let cr = c_min / process_capacity.max(air_capacity);
            let ntu = ua / c_min;
            let effectiveness = if cr == 1.0 {
                ntu / (1.0 + ntu)
            } else {
                let exp = (-ntu * (1.0 - cr)).exp();
                (1.0 - exp) / (1.0 - cr * exp)
            };
            let heat = effectiveness * c_min * 120.0;

            let output = calculate(&spec, &inlet, &ctx).unwrap();
            let outlet = output.outlets[0].state.as_ref().unwrap();
            let pre_fan = spec
                .pre_fan_air_outlet_temperature_k(output.duty_w)
                .unwrap();
            let discharge = spec.air_outlet_temperature_k(output.duty_w).unwrap();
            assert!((output.duty_w + heat).abs() < 0.002);
            assert!((outlet.temperature_k - (420.0 - heat / process_capacity)).abs() < 2e-6);
            assert!((pre_fan - (300.0 + heat / air_capacity)).abs() < 2e-6);
            assert!(outlet.temperature_k > 300.0 && pre_fan < 420.0);
            assert!(
                (air_capacity * (discharge - 300.0) + output.duty_w - spec.fan_power_w).abs()
                    < 1e-8
            );
            assert_eq!(output.energy, [Some(spec.fan_power_w)]);
            balance(
                std::slice::from_ref(&inlet),
                &output.outlets,
                output.duty_w,
                output.potential_energy_change_w,
                None,
                2,
                None,
            )
            .unwrap();
        }
    }

    #[test]
    fn sensible_air_reference_and_process_balance_in_both_modes() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        let ph = calculate(&spec, &inlet, &ctx).unwrap();
        let state = ph.outlets[0].state.as_ref().unwrap();
        spec.thermal = AirCoolerThermal::OutletTemperature(Some(state.temperature_k));
        let tp = calculate(&spec, &inlet, &ctx).unwrap();

        for output in [ph, tp] {
            // With the assigned constant cp, 50,250 W into 2 kg/s of dry air
            // raises its temperature 25 K by hand calculation. The 10,050 W
            // downstream fan adds 5 K to the air that entered at 300 K.
            assert!((output.duty_w + 50_250.0).abs() < 1e-4);
            assert!((spec.air_outlet_temperature_k(output.duty_w).unwrap() - 330.0).abs() < 1e-7);
            assert_eq!(output.energy, [Some(10_050.0)]);
            let state = output.outlets[0].state.as_ref().unwrap();
            assert!((state.pressure_pa - 1.95e6).abs() < 1e-6);
            assert!(state.temperature_k < 420.0);
            balance(
                std::slice::from_ref(&inlet),
                &output.outlets,
                output.duty_w,
                0.0,
                None,
                2,
                None,
            )
            .unwrap();
        }
    }

    #[test]
    fn fixed_approaches_attain_their_endpoints_and_balance_signed_duty() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        spec.thermal = AirCoolerThermal::ColdEndApproach(Some(80.0));
        let cold = calculate(&spec, &inlet, &ctx).unwrap();
        let cold_outlet = cold.outlets[0].state.as_ref().unwrap();
        assert!((cold_outlet.temperature_k - 380.0).abs() < 1e-9);
        assert!(cold_outlet.convergence.scaled_energy_residual.is_none());

        spec.thermal = AirCoolerThermal::HotEndApproach(Some(95.0));
        let hot = calculate(&spec, &inlet, &ctx).unwrap();
        let hot_outlet = hot.outlets[0].state.as_ref().unwrap();
        assert!(hot_outlet.convergence.scaled_energy_residual.is_some());
        // The 95 K difference fixes the pre-fan outlet at 325 K and the air
        // gains 2 kg/s * 1005 J/(kg K) * 25 K = 50,250 W in the exchanger.
        assert!((hot.duty_w + 50_250.0).abs() < 1e-9);
        assert!((spec.pre_fan_air_outlet_temperature_k(hot.duty_w).unwrap() - 325.0).abs() < 1e-9);

        for output in [cold, hot] {
            let outlet = output.outlets[0].state.as_ref().unwrap();
            let air_outlet = spec
                .pre_fan_air_outlet_temperature_k(output.duty_w)
                .unwrap();
            let discharge = spec.air_outlet_temperature_k(output.duty_w).unwrap();
            assert!(outlet.temperature_k > 300.0 && air_outlet < 420.0);
            assert!((outlet.pressure_pa - 1.95e6).abs() < 1e-6);
            assert!(output.duty_w < 0.0);
            assert!((output.duty_w + 2010.0 * (air_outlet - 300.0)).abs() < 1e-8);
            assert!((discharge - air_outlet - 5.0).abs() < 1e-9);
            assert_eq!(output.energy, [Some(10_050.0)]);
            balance(
                std::slice::from_ref(&inlet),
                &output.outlets,
                output.duty_w,
                0.0,
                None,
                2,
                None,
            )
            .unwrap();
        }
    }

    #[test]
    fn fixed_approaches_accept_zero_gaps_during_heat_rejection() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        spec.thermal = AirCoolerThermal::ColdEndApproach(Some(0.0));
        let cold = calculate(&spec, &inlet, &ctx).unwrap();
        assert!(cold.duty_w < 0.0);
        assert!((cold.outlets[0].state.as_ref().unwrap().temperature_k - 300.0).abs() < 1e-9);

        spec.thermal = AirCoolerThermal::HotEndApproach(Some(0.0));
        spec.air_mass_flow_kg_s = Some(0.5);
        let hot = calculate(&spec, &inlet, &ctx).unwrap();
        assert!((hot.duty_w + 60_300.0).abs() < 1e-9);
        assert!((spec.pre_fan_air_outlet_temperature_k(hot.duty_w).unwrap() - 420.0).abs() < 1e-9);
        assert!((spec.air_outlet_temperature_k(hot.duty_w).unwrap() - 440.0).abs() < 1e-9);

        spec.air_mass_flow_kg_s = Some(-cold.duty_w / (1005.0 * 120.0));
        let both = calculate(&spec, &inlet, &ctx).unwrap();
        assert!((both.duty_w - cold.duty_w).abs() < 1e-8);
    }

    #[test]
    fn fixed_approaches_reject_heat_addition_and_crossing_at_opposite_end() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();

        for thermal in [
            AirCoolerThermal::ColdEndApproach(Some(130.0)),
            AirCoolerThermal::HotEndApproach(Some(130.0)),
        ] {
            spec.thermal = thermal;
            assert!(
                calculate(&spec, &inlet, &ctx)
                    .unwrap_err()
                    .contains("add heat")
            );
        }

        spec.thermal = AirCoolerThermal::HotEndApproach(Some(0.0));
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("below ambient")
        );
        spec.air_mass_flow_kg_s = Some(0.1);
        spec.thermal = AirCoolerThermal::ColdEndApproach(Some(80.0));
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("process inlet limit")
        );
    }

    #[test]
    fn fixed_approaches_require_flow_and_feasible_terminal_gaps_at_zero_duty() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        spec.ambient_temperature_k = Some(420.0);
        spec.pressure_drop_pa = 0.0;
        for thermal in [
            AirCoolerThermal::ColdEndApproach(Some(0.0)),
            AirCoolerThermal::HotEndApproach(Some(0.0)),
        ] {
            spec.thermal = thermal;
            assert!(
                calculate(&spec, &empty(), &ctx)
                    .unwrap_err()
                    .contains("positive process inlet flow")
            );
            let output = calculate(&spec, &inlet, &ctx).unwrap();
            assert!(output.duty_w.abs() < f64::EPSILON);
            assert_eq!(output.energy, [Some(10_050.0)]);
        }

        spec.pressure_drop_pa = 50_000.0;
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("below ambient")
        );
        spec.ambient_temperature_k = Some(300.0);
        spec.thermal = AirCoolerThermal::HotEndApproach(Some(120.0));
        let zero = calculate(&spec, &inlet, &ctx).unwrap();
        assert!(zero.duty_w.abs() < f64::EPSILON);
        assert!((zero.outlets[0].enthalpy_flow_w() - inlet.enthalpy_flow_w()).abs() < 1e-4);
    }

    #[test]
    fn fixed_approaches_require_a_finite_nonnegative_temperature_difference() {
        let mut spec = spec();
        for (delta, problem) in [
            (None, SpecProblem::Missing),
            (Some(-1.0), SpecProblem::Negative),
            (Some(f64::NAN), SpecProblem::NotFinite),
            (Some(f64::INFINITY), SpecProblem::NotFinite),
        ] {
            for (thermal, field) in [
                (
                    AirCoolerThermal::ColdEndApproach(delta),
                    "cold-end approach",
                ),
                (AirCoolerThermal::HotEndApproach(delta), "hot-end approach"),
            ] {
                spec.thermal = thermal;
                assert_eq!(spec.issues(), [SpecIssue { field, problem }]);
            }
        }
    }

    #[test]
    fn zero_process_flow_preserves_fan_reporting() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let spec = spec();
        let output = calculate(&spec, &empty(), &ctx).unwrap();

        assert!(output.outlets[0].molar_flow_mol_s.abs() < f64::EPSILON);
        assert!(output.outlets[0].state.is_none());
        assert!(output.duty_w.abs() < f64::EPSILON);
        assert_eq!(output.energy, [Some(10_050.0)]);
        assert!((spec.air_outlet_temperature_k(output.duty_w).unwrap() - 305.0).abs() < 1e-12);
    }

    #[test]
    fn zero_heat_transfer_allows_isenthalpic_pressure_drop_below_ambient() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let spec = AirCoolerSpec {
            thermal: AirCoolerThermal::Duty(Some(0.0)),
            ambient_temperature_k: Some(450.0),
            ..spec()
        };
        let output = calculate(&spec, &inlet, &ctx).unwrap();

        let state = output.outlets[0].state.as_ref().unwrap();
        assert!((state.pressure_pa - 1.95e6).abs() < 1e-6);
        assert!(state.temperature_k < 450.0);
        assert!((output.outlets[0].enthalpy_flow_w() - inlet.enthalpy_flow_w()).abs() < 1e-4);
        assert!(output.duty_w.abs() < f64::EPSILON);
    }

    #[test]
    fn rejects_process_heating_and_nonpositive_outlet_pressure() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        spec.thermal = AirCoolerThermal::OutletTemperature(Some(440.0));
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("add heat")
        );
        spec.pressure_drop_pa = 2.0e6;
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("outlet pressure")
        );
    }

    #[test]
    fn enforces_terminal_bounds_before_fan_heat() {
        let pkg = package();
        let ctx = CalcContext::new(&pkg, None);
        let inlet = process_inlet(&ctx);
        let mut spec = spec();
        spec.thermal = AirCoolerThermal::OutletTemperature(Some(299.0));
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("below ambient")
        );
        spec.thermal = AirCoolerThermal::OutletTemperature(Some(300.0));
        assert!(calculate(&spec, &inlet, &ctx).is_ok());

        spec.thermal = AirCoolerThermal::Duty(Some(-50_250.0));
        spec.ambient_temperature_k = Some(410.0);
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("below ambient")
        );
        spec.ambient_temperature_k = Some(300.0);
        spec.air_mass_flow_kg_s = Some(0.4);
        assert!(
            calculate(&spec, &inlet, &ctx)
                .unwrap_err()
                .contains("process inlet limit")
        );
        spec.thermal = AirCoolerThermal::Duty(Some(-60_300.0));
        spec.air_mass_flow_kg_s = Some(0.5);
        assert!(calculate(&spec, &inlet, &ctx).is_ok());

        spec.thermal = AirCoolerThermal::Duty(Some(-50_250.0));
        spec.air_mass_flow_kg_s = Some(2.0);
        spec.fan_power_w = 241_200.0;
        let output = calculate(&spec, &inlet, &ctx).unwrap();
        assert!((spec.air_outlet_temperature_k(output.duty_w).unwrap() - 445.0).abs() < 1e-12);
    }

    #[test]
    fn validates_required_values_and_input_ranges() {
        let default = AirCoolerSpec::default();
        assert_eq!(default.thermal, AirCoolerThermal::OutletTemperature(None));
        assert!(default.fan_power_w.abs() < f64::EPSILON);
        assert_eq!(
            default
                .issues()
                .iter()
                .map(|issue| issue.problem)
                .collect::<Vec<_>>(),
            [SpecProblem::Missing; 3]
        );

        let mut spec = spec();
        spec.thermal = AirCoolerThermal::Duty(Some(1.0));
        spec.pressure_drop_pa = f64::INFINITY;
        spec.ambient_temperature_k = Some(0.0);
        spec.air_mass_flow_kg_s = Some(f64::NAN);
        spec.fan_power_w = -1.0;
        assert_eq!(
            spec.issues()
                .iter()
                .map(|issue| issue.problem)
                .collect::<Vec<_>>(),
            [
                SpecProblem::ContradictsUnitKind,
                SpecProblem::NotFinite,
                SpecProblem::NotPositive,
                SpecProblem::NotFinite,
                SpecProblem::Negative,
            ]
        );
        assert!(spec.air_outlet_temperature_k(-50_250.0).is_none());
    }
}
