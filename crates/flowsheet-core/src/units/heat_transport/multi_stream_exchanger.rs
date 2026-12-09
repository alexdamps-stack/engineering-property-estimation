//! Steady-state multi-stream exchanger with a shared countercurrent core (#181).

use property_packages::EquilibriumState;

use crate::engine::{MaterialStream, empty};
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional, check_value};
use crate::units::{CalcContext, UnitOutput};

mod allocation;
mod sizing;
mod zones;
pub use sizing::{
    MultiStreamExchangerSizing, MultiStreamExchangerSizingBasis, MultiStreamExchangerSizingError,
    MultiStreamExchangerZoneSizing,
};
pub use zones::ExchangerZonePinch;

/// Largest number of passes of a multi-stream exchanger.
pub const MAX_PASSES: u16 = 12;
const TERMINAL_TOLERANCE_K: f64 = 1e-9;

/// Heat transfer direction of one material pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExchangerPassDirection {
    /// Duty into the pass is zero or negative.
    Hot,
    /// Duty into the pass is zero or positive.
    Cold,
}

impl ExchangerPassDirection {
    fn allows_duty(self, duty: f64) -> bool {
        match self {
            Self::Hot => duty <= 0.0,
            Self::Cold => duty >= 0.0,
        }
    }
}

/// Thermal specification of one material pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExchangerPassThermal {
    /// Specified outlet temperature in K.
    OutletTemperature(Option<f64>),
    /// Specified duty in W, positive into the pass.
    Duty(Option<f64>),
    /// Set the outlet temperature from the hot-minus-cold difference to
    /// an opposite-direction inlet at the same terminal.
    TerminalApproach {
        /// One-based pass number of the reference inlet.
        reference_pass: u16,
        /// Specified nonnegative temperature difference in K.
        approach_k: Option<f64>,
    },
    /// Determine the duty from the other passes by closing the heat balance.
    Balance,
    /// Share the remaining duty with other automatic passes on the same side
    /// in proportion to their terminal enthalpy capacities.
    AutomaticDuty,
}

/// Specifications for one independent inlet/outlet pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExchangerPassSpec {
    /// Whether the pass supplies or receives heat.
    pub direction: ExchangerPassDirection,
    /// Temperature, duty, terminal approach, heat balance, or automatic duty allocation.
    pub thermal: ExchangerPassThermal,
    /// Pressure loss in Pa, subtracted from the inlet absolute pressure.
    pub pressure_drop_pa: f64,
}

/// Adiabatic exchanger with 2 to [`MAX_PASSES`] independent material passes.
/// Each numbered inlet feeds its matching outlet without mixing.
/// The minimum approach applies at both terminals of the shared countercurrent
/// core, with an optional internal zone check.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiStreamExchangerSpec {
    /// Pass specifications in port order.
    pub passes: Vec<ExchangerPassSpec>,
    /// Minimum permitted hot-minus-cold temperature difference in K.
    pub minimum_approach_k: f64,
    /// Also check the balanced full-span zone profiles in explicit mode.
    pub check_internal_zones: bool,
}

impl Default for MultiStreamExchangerSpec {
    fn default() -> Self {
        Self::with_pass_count(3)
    }
}

impl MultiStreamExchangerSpec {
    /// Initialize numbered passes with one hot pass and the last pass balancing.
    /// The pass count is checked during specification validation.
    pub fn with_pass_count(count: u16) -> Self {
        let passes = (0..count)
            .map(|i| ExchangerPassSpec {
                direction: if i == 0 {
                    ExchangerPassDirection::Hot
                } else {
                    ExchangerPassDirection::Cold
                },
                thermal: if i + 1 == count {
                    ExchangerPassThermal::Balance
                } else {
                    ExchangerPassThermal::OutletTemperature(None)
                },
                pressure_drop_pa: 0.0,
            })
            .collect();
        Self {
            passes,
            minimum_approach_k: 0.0,
            check_internal_zones: false,
        }
    }

    /// Whether the calculation checks full-span zone profiles. Automatic duty
    /// allocation always requires this check.
    pub fn uses_internal_zones(&self) -> bool {
        self.check_internal_zones
            || self
                .passes
                .iter()
                .any(|p| p.thermal == ExchangerPassThermal::AutomaticDuty)
    }

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        use ExchangerPassDirection::{Cold, Hot};
        use ExchangerPassThermal::{
            AutomaticDuty, Balance, Duty, OutletTemperature, TerminalApproach,
        };

        if !(2..=usize::from(MAX_PASSES)).contains(&self.passes.len()) {
            return vec![SpecIssue {
                field: "passes",
                problem: SpecProblem::CountOutOfRange,
            }];
        }

        let mut issues = Vec::new();
        check_value(
            &mut issues,
            "minimum approach",
            self.minimum_approach_k,
            Sign::NonNegative,
        );
        let balances = self.passes.iter().filter(|p| p.thermal == Balance).count();
        let mut automatic = self
            .passes
            .iter()
            .filter(|p| p.thermal == AutomaticDuty)
            .peekable();
        match automatic.next() {
            Some(first)
                if balances != 0
                    || automatic.peek().is_none()
                    || automatic.any(|p| p.direction != first.direction) =>
            {
                issues.push(SpecIssue {
                    field: "automatic duty specification (requires at least two automatic passes on one side and no heat-balance pass)",
                    problem: SpecProblem::OutOfRange,
                });
            }
            None if balances != 1 => {
                issues.push(SpecIssue {
                    field: "balancing pass count (exactly one required)",
                    problem: SpecProblem::CountOutOfRange,
                });
            }
            _ => {}
        }
        for (direction, field) in [(Hot, "hot pass"), (Cold, "cold pass")] {
            if !self.passes.iter().any(|p| p.direction == direction) {
                issues.push(SpecIssue {
                    field,
                    problem: SpecProblem::Missing,
                });
            }
        }
        for (pass, &(temperature, duty, drop, approach, reference)) in
            self.passes.iter().zip(&PASS_FIELDS)
        {
            match pass.thermal {
                OutletTemperature(t) => check_optional(&mut issues, temperature, t, Sign::Positive),
                Duty(Some(q)) if q.is_finite() && !pass.direction.allows_duty(q) => {
                    issues.push(SpecIssue {
                        field: duty,
                        problem: SpecProblem::ContradictsUnitKind,
                    });
                }
                Duty(q) => check_optional(&mut issues, duty, q, Sign::Any),
                TerminalApproach {
                    reference_pass,
                    approach_k,
                } => {
                    check_optional(&mut issues, approach, approach_k, Sign::NonNegative);
                    let opposite = reference_pass
                        .checked_sub(1)
                        .and_then(|i| self.passes.get(usize::from(i)))
                        .is_some_and(|p| p.direction != pass.direction);
                    if !opposite {
                        issues.push(SpecIssue {
                            field: reference,
                            problem: SpecProblem::Missing,
                        });
                    }
                }
                Balance | AutomaticDuty => {}
            }
            check_value(&mut issues, drop, pass.pressure_drop_pa, Sign::NonNegative);
        }
        issues
    }
}

// SpecIssue stores static field names; include the same one-based indices as the ports.
macro_rules! pass_fields {
    ($($number:literal),+) => {
        [$(
            (
                concat!("pass ", $number, " outlet temperature"),
                concat!("pass ", $number, " duty"),
                concat!("pass ", $number, " pressure drop"),
                concat!("pass ", $number, " fixed terminal approach"),
                concat!("pass ", $number, " valid opposite-direction reference inlet"),
            ),
        )+]
    };
}
const PASS_FIELDS: [(&str, &str, &str, &str, &str); MAX_PASSES as usize] =
    pass_fields!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);

pub(super) fn calculate(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    use ExchangerPassThermal::{AutomaticDuty, Balance};

    if let Some(issue) = spec.issues().first() {
        return Err(format!("{} {}", issue.field, issue.problem));
    }
    if inlets.len() != spec.passes.len() {
        return Err("multi-stream exchanger requires one inlet per pass".into());
    }

    let balance = spec.passes.iter().position(|p| p.thermal == Balance);
    // Visit the fixed passes first and the explicit balance pass last.
    let order = (0..inlets.len())
        .filter(|&i| !matches!(spec.passes[i].thermal, Balance | AutomaticDuty))
        .chain(balance);
    let mut outlets = vec![empty(); inlets.len()];
    let mut warnings = Vec::new();
    let mut net_duty = 0.0;
    let mut fixed = allocation::DutySum::default();
    let mut transferred_duty = 0.0;
    for i in order {
        let pass = spec.passes[i];
        let (outlet, duty) = calculate_pass(pass, &inlets[i], inlets, -net_duty, ctx)
            .map_err(|error| format!("pass {} {error}", i + 1))?;
        if outlet.state.is_none() {
            warnings.push(format!(
                "Zero inlet flow on pass {}. The pass was bypassed with an empty outlet.",
                i + 1
            ));
        }
        if balance.is_none() {
            fixed.add(duty);
            net_duty = fixed.total();
        } else {
            net_duty += duty;
        }
        if pass.direction == ExchangerPassDirection::Hot {
            transferred_duty -= duty;
        }
        if !net_duty.is_finite() || !transferred_duty.is_finite() {
            return Err(format!(
                "pass {} causes a nonfinite total exchanger duty",
                i + 1
            ));
        }
        outlets[i] = outlet;
    }

    if balance.is_none() {
        for (i, outlet, duty) in allocation::solve(spec, inlets, fixed, ctx)
            .map_err(|error| format!("automatic duty allocation: {error}"))?
        {
            if spec.passes[i].direction == ExchangerPassDirection::Hot {
                transferred_duty -= duty;
                if !transferred_duty.is_finite() {
                    return Err(format!(
                        "pass {} causes a nonfinite total exchanger duty",
                        i + 1
                    ));
                }
            }
            outlets[i] = outlet;
        }
    }
    check_terminals(spec, inlets, &outlets)?;
    let zone_pinch = if spec.uses_internal_zones() {
        zones::check(spec, inlets, &outlets, ctx)?
    } else {
        None
    };
    let mut result = UnitOutput::new(outlets, 0.0, warnings);
    result.transferred_duty_w = Some(transferred_duty);
    result.exchanger_zone_pinch = zone_pinch;
    Ok(result)
}

fn calculate_pass(
    pass: ExchangerPassSpec,
    inlet: &MaterialStream,
    inlets: &[MaterialStream],
    balance_duty: f64,
    ctx: &CalcContext,
) -> Result<(MaterialStream, f64), String> {
    use ExchangerPassThermal::{Balance, Duty, OutletTemperature, TerminalApproach};

    let flow = inlet.molar_flow_mol_s;
    if !flow.is_finite() || flow < 0.0 {
        return Err("requires finite, nonnegative inlet flow".into());
    }
    if flow == 0.0 {
        return if matches!(pass.thermal, Duty(Some(0.0))) {
            Ok((empty(), 0.0))
        } else {
            Err("requires an explicitly specified zero duty at zero inlet flow".into())
        };
    }

    let (state, pressure) = outlet_conditions(pass, inlet)?;
    let h_in = state.enthalpy();
    let z = &state.mole_fractions;
    let thermal = match pass.thermal {
        Balance => Duty(Some(balance_duty)),
        TerminalApproach {
            reference_pass,
            approach_k: Some(delta),
        } => {
            let reference = &inlets[usize::from(reference_pass - 1)];
            if reference.molar_flow_mol_s <= 0.0 || !reference.molar_flow_mol_s.is_finite() {
                return Err(format!(
                    "reference inlet on pass {reference_pass} must have positive flow"
                ));
            }
            let t = reference
                .state
                .as_ref()
                .ok_or_else(|| {
                    format!("reference inlet on pass {reference_pass} has no thermodynamic state")
                })?
                .temperature_k;
            let target = match pass.direction {
                ExchangerPassDirection::Hot => t + delta,
                ExchangerPassDirection::Cold => t - delta,
            };
            if !target.is_finite() || target <= 0.0 {
                return Err(
                    "fixed approach requires a finite, positive absolute outlet temperature".into(),
                );
            }
            OutletTemperature(Some(target))
        }
        specified => specified,
    };
    let (outlet, duty) = match thermal {
        OutletTemperature(Some(t)) => {
            let (outlet, duty) = flash_outlet_temperature(state, pressure, flow, t, ctx)?;
            check_duty(pass, duty)?;
            (outlet, duty)
        }
        Duty(Some(duty)) => {
            check_duty(pass, duty)?;
            // Preserve the equilibrium state when both pressure and enthalpy are unchanged.
            let outlet = if duty == 0.0 && pass.pressure_drop_pa == 0.0 {
                state.clone()
            } else {
                ctx.ph_from(z, pressure, h_in + duty / flow, state.temperature_k)
                    .map_err(|e| format!("PH flash failed ({e})"))?
            };
            (outlet, duty)
        }
        _ => return Err("is missing a thermal specification".into()),
    };
    Ok((
        MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: flow,
            state: Some(outlet),
        },
        duty,
    ))
}

fn outlet_conditions(
    pass: ExchangerPassSpec,
    inlet: &MaterialStream,
) -> Result<(&EquilibriumState, f64), String> {
    let state = inlet
        .state
        .as_ref()
        .ok_or("inlet has no thermodynamic state")?;
    let pressure = state.pressure_pa - pass.pressure_drop_pa;
    if !pressure.is_finite() || pressure <= 0.0 {
        return Err(
            "requires a finite, positive absolute outlet pressure after pressure drop".into(),
        );
    }
    if !state.temperature_k.is_finite() || !state.enthalpy().is_finite() {
        return Err("requires finite inlet temperature and enthalpy".into());
    }
    Ok((state, pressure))
}

fn flash_outlet_temperature(
    inlet: &EquilibriumState,
    pressure_pa: f64,
    flow_mol_s: f64,
    temperature_k: f64,
    ctx: &CalcContext,
) -> Result<(EquilibriumState, f64), String> {
    let outlet = ctx
        .tp(&inlet.mole_fractions, temperature_k, pressure_pa)
        .map_err(|e| format!("TP flash failed ({e})"))?;
    let duty = flow_mol_s * (outlet.enthalpy() - inlet.enthalpy());
    Ok((outlet, duty))
}

fn check_duty(pass: ExchangerPassSpec, duty: f64) -> Result<(), String> {
    let label = if pass.thermal == ExchangerPassThermal::Balance {
        "balancing duty"
    } else {
        "duty"
    };
    if !duty.is_finite() {
        return Err(format!("{label} is not finite"));
    }
    if !pass.direction.allows_duty(duty) {
        return Err(match pass.direction {
            ExchangerPassDirection::Hot => format!("{label} must be nonpositive for a hot pass"),
            ExchangerPassDirection::Cold => format!("{label} must be nonnegative for a cold pass"),
        });
    }
    Ok(())
}

fn check_terminals(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    outlets: &[MaterialStream],
) -> Result<(), String> {
    use ExchangerPassDirection::{Cold, Hot};

    let flowing = spec
        .passes
        .iter()
        .zip(inlets)
        .zip(outlets)
        .enumerate()
        .filter_map(|(i, ((pass, inlet), outlet))| {
            Some((
                i + 1,
                pass.direction,
                inlet.state.as_ref()?.temperature_k,
                outlet.state.as_ref()?.temperature_k,
            ))
        });
    let min = spec.minimum_approach_k;
    for (hot, _, hot_in, hot_out) in flowing.clone().filter(|p| p.1 == Hot) {
        for (cold, _, cold_in, cold_out) in flowing.clone().filter(|p| p.1 == Cold) {
            if !terminal_approach_met(hot_in, cold_out, min)
                || !terminal_approach_met(hot_out, cold_in, min)
            {
                return Err(format!(
                    "hot pass {hot} and cold pass {cold} violate the minimum terminal approach of {min} K"
                ));
            }
        }
    }
    Ok(())
}

fn terminal_approach_met(hot_k: f64, cold_k: f64, minimum_k: f64) -> bool {
    hot_k - cold_k >= minimum_k - TERMINAL_TOLERANCE_K
}

#[cfg(test)]
mod tests {
    use super::*;
    use property_packages::CubicPackage;
    use thermo_data::ComponentDatabase;
    use thermo_models::{CubicModel, CubicVariant};
    use thermo_types::{ComponentId, Composition, CompositionBasis, NormalizationPolicy};

    fn pure_fluid(component: &str) -> CubicPackage {
        let composition = Composition::new(
            CompositionBasis::Mole,
            vec![(ComponentId::new(component).unwrap(), 1.0)],
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        let model = CubicModel::new(
            &ComponentDatabase::embedded().unwrap(),
            &composition,
            CubicVariant::PengRobinson,
            vec![vec![0.0]],
            component,
        )
        .unwrap();
        CubicPackage::new(model, Default::default())
    }

    #[test]
    fn defaults_report_missing_temperature_by_pass_number() {
        let spec = MultiStreamExchangerSpec::default();
        assert_eq!(spec.passes.len(), 3);
        assert_eq!(spec.passes[0].direction, ExchangerPassDirection::Hot);
        assert_eq!(spec.passes[2].direction, ExchangerPassDirection::Cold);
        assert_eq!(spec.passes[2].thermal, ExchangerPassThermal::Balance);
        let issues = spec.issues();
        assert_eq!(
            issues.iter().map(|issue| issue.field).collect::<Vec<_>>(),
            ["pass 1 outlet temperature", "pass 2 outlet temperature"]
        );
        assert!(
            issues
                .iter()
                .all(|issue| issue.problem == SpecProblem::Missing)
        );

        let mut largest = MultiStreamExchangerSpec::with_pass_count(MAX_PASSES);
        largest.passes.last_mut().unwrap().pressure_drop_pa = f64::INFINITY;
        assert_eq!(
            largest.issues().last(),
            Some(&SpecIssue {
                field: "pass 12 pressure drop",
                problem: SpecProblem::NotFinite,
            })
        );
    }

    #[test]
    fn checks_all_flowing_terminal_pairs_at_zero_duty() {
        use ExchangerPassDirection::{Cold, Hot};
        use ExchangerPassThermal::{Balance, Duty};

        let package = pure_fluid("methane");
        let ctx = CalcContext::new(&package, None);
        let mut inlets = [300.0, 350.0, 305.0, 325.0].map(|t| MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: 1.0,
            state: Some(ctx.tp(&[1.0], t, 100_000.0).unwrap()),
        });
        let mut spec = MultiStreamExchangerSpec {
            passes: [
                (Cold, Balance),
                (Hot, Duty(Some(0.0))),
                (Cold, Duty(Some(0.0))),
                (Hot, Duty(Some(0.0))),
            ]
            .map(|(direction, thermal)| ExchangerPassSpec {
                direction,
                thermal,
                pressure_drop_pa: 0.0,
            })
            .to_vec(),
            minimum_approach_k: 20.0,
            check_internal_zones: true,
        };
        let result = calculate(&spec, &inlets, &ctx).unwrap();
        assert_eq!(result.duty_w, 0.0);
        assert_eq!(result.transferred_duty_w, Some(0.0));
        let pinch = result.exchanger_zone_pinch.unwrap();
        assert_eq!((pinch.hot_pass, pinch.cold_pass), (4, 3));
        assert_eq!(pinch.temperature_difference_k, 20.0);

        spec.minimum_approach_k = 21.0;
        let error = calculate(&spec, &inlets, &ctx).unwrap_err();
        assert!(error.contains("hot pass 4 and cold pass 3"), "{error}");

        // A splitter can supply a state at zero flow. The exchanger still bypasses it.
        inlets[3].molar_flow_mol_s = 0.0;
        let result = calculate(&spec, &inlets, &ctx).unwrap();
        assert!(result.outlets[3].state.is_none());
        assert!(result.warnings[0].contains("pass 4"));
        assert_eq!(result.exchanger_zone_pinch.unwrap().hot_pass, 2);

        inlets[1].molar_flow_mol_s = 0.0;
        assert_eq!(
            calculate(&spec, &inlets, &ctx).unwrap().transferred_duty_w,
            Some(0.0)
        );
    }

    #[test]
    fn automatic_duty_accepts_zero_and_rounds_to_full_terminal_capacity() {
        use ExchangerPassThermal::{AutomaticDuty, OutletTemperature};

        let methane = pure_fluid("methane");
        let ctx = CalcContext::new(&methane, None);
        let mut inlets =
            [(400.0, 2.0), (300.0, 1.0), (300.0, 1.0)].map(|(t, flow)| MaterialStream {
                particles: Vec::new(),
                molar_flow_mol_s: flow,
                state: Some(ctx.tp(&[1.0], t, 100_000.0).unwrap()),
            });
        let mut spec = MultiStreamExchangerSpec::default();
        spec.passes[1].thermal = AutomaticDuty;
        spec.passes[2].thermal = AutomaticDuty;

        // At 2 mol/s hot flow the enthalpy changes match exactly at full
        // exchange. Also approach this limit from one representable flow
        // above and below, where the solution should reuse the terminal TP.
        for (hot_flow, hot_out, cold_out, gap) in [
            (2.0, 400.0, 300.0, 100.0),
            (2.0, 300.0, 400.0, 0.0),
            (2.0_f64.next_down(), 300.0, 400.0, 0.0),
            (2.0_f64.next_up(), 300.0, 400.0, 0.0),
        ] {
            inlets[0].molar_flow_mol_s = hot_flow;
            spec.passes[0].thermal = OutletTemperature(Some(hot_out));
            let result = calculate(&spec, &inlets, &ctx).unwrap();
            for outlet in &result.outlets[1..] {
                assert_eq!(outlet.state.as_ref().unwrap().temperature_k, cold_out);
            }
            assert_eq!(
                result
                    .exchanger_zone_pinch
                    .unwrap()
                    .temperature_difference_k,
                gap
            );
            crate::engine::balance(&inlets, &result.outlets, result.duty_w, 0.0, None, 1, None)
                .unwrap();
        }

        // A five-epsilon relative overload exceeds the combined four-epsilon
        // roundoff allowance for the requested and terminal duties.
        inlets[0].molar_flow_mol_s = 2.0 + 10.0 * f64::EPSILON;
        let error = calculate(&spec, &inlets, &ctx).unwrap_err();
        assert!(error.contains("total terminal duty capacity"), "{error}");
    }

    #[test]
    fn propane_plateaus_limit_internal_approach_despite_feasible_terminals() {
        use ExchangerPassThermal::{AutomaticDuty, Balance, OutletTemperature};

        let propane = pure_fluid("propane");
        let ctx = CalcContext::new(&propane, None);
        // Helgeson and Sage's Antoine correlation (NIST Chemistry WebBook,
        // https://webbook.nist.gov/cgi/cbook.cgi?ID=C74986&Mask=4&Type=ANTOINE).
        // Simultaneous condensation and evaporation give a gap equal to the
        // difference between these independently estimated saturation points.
        let saturation_k = |bar: f64| 1149.36 / (4.53678 - bar.log10()) - 24.906;
        for hot_bar in [6.0, 12.0] {
            let inlets =
                [(345.0, hot_bar), (245.0, 10.0)].map(|(temperature, bar)| MaterialStream {
                    particles: Vec::new(),
                    molar_flow_mol_s: 1.0,
                    state: Some(ctx.tp(&[1.0], temperature, bar * 1e5).unwrap()),
                });
            let mut spec = MultiStreamExchangerSpec::with_pass_count(2);
            spec.passes[0].thermal = Balance;
            spec.passes[1].thermal = OutletTemperature(Some(330.0));
            spec.minimum_approach_k = 10.0;
            let terminals = calculate(&spec, &inlets, &ctx).unwrap();
            assert!(terminals.exchanger_zone_pinch.is_none());
            let hot_out = terminals.outlets[0].state.as_ref().unwrap().temperature_k;
            assert!(hot_out - 245.0 > 10.0, "{hot_out}");
            assert_eq!(terminals.duty_w, 0.0);
            let net_w: f64 = terminals
                .outlets
                .iter()
                .zip(&inlets)
                .map(|(outlet, inlet)| outlet.enthalpy_flow_w() - inlet.enthalpy_flow_w())
                .sum();
            assert!(net_w.abs() < 1e-5, "{net_w}");

            // Divide the same hot stream between two identical automatic
            // passes. Each has half the terminal capacity and takes half the
            // duty. The same interior pinch must fail even with the optional
            // zone flag off.
            let mut automatic = spec.clone();
            automatic.passes[0].thermal = AutomaticDuty;
            automatic.passes.push(automatic.passes[0]);
            let mut half_hot = inlets[0].clone();
            half_hot.molar_flow_mol_s *= 0.5;
            let automatic_inlets = [half_hot.clone(), inlets[1].clone(), half_hot];
            let error = calculate(&automatic, &automatic_inlets, &ctx).unwrap_err();
            assert!(
                error.contains("minimum internal zone approach of 10 K"),
                "{error}"
            );

            spec.check_internal_zones = true;
            let error = calculate(&spec, &inlets, &ctx).unwrap_err();
            assert!(
                error.contains("minimum internal zone approach of 10 K"),
                "{error}"
            );
            spec.minimum_approach_k = 0.0;
            let outcome = calculate(&spec, &inlets, &ctx);
            if hot_bar < 10.0 {
                let error = outcome.unwrap_err();
                assert!(error.contains("hot pass 1 and cold pass 2"), "{error}");
                assert!(
                    error.contains("minimum internal zone approach of 0 K: -"),
                    "{error}"
                );
            } else {
                let result = outcome.unwrap();
                let pinch = result.exchanger_zone_pinch.unwrap();
                assert_eq!((pinch.hot_pass, pinch.cold_pass), (1, 2));
                assert!((0.0..1.0).contains(&pinch.duty_fraction) && pinch.duty_fraction > 0.0);
                let expected = saturation_k(hot_bar) - saturation_k(10.0);
                assert!(
                    (pinch.temperature_difference_k - expected).abs() < 0.5,
                    "{pinch:?}"
                );
                assert_eq!(result.transferred_duty_w, terminals.transferred_duty_w);
            }
        }
    }

    #[test]
    fn resolves_propane_pinch_between_the_original_duty_planes() {
        use ExchangerPassThermal::Duty;

        // The independent teqp/Cantera pure-propane PR reference supplies
        // both ends of the 280 K saturation plateau on this enthalpy basis.
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../validation/fixtures/ph-v1.json"
        ))
        .unwrap();
        let saturation = fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == "propane-saturation-0.0" && case["variant"] == "PR")
            .unwrap();
        let pressure = saturation["p"].as_f64().unwrap();
        let saturated_liquid_h = saturation["liquid_h"].as_f64().unwrap();
        let saturated_vapor_h = saturation["vapor_h"].as_f64().unwrap();

        // At this pressure the cold pass reaches its bubble point at
        // f = 0.322 and the hot pass reaches its dew point at f = 0.330.
        // Their common 280 K plateau lies entirely between the old planes
        // f = 0.3125 and f = 0.34375.
        let duty_w = 3600.0;
        let hot_flow = 1.5;
        let hot_span = duty_w / hot_flow;
        let cold_bubble = 0.322;
        let hot_dew = 0.330;
        let cold_in_h = saturated_liquid_h - cold_bubble * duty_w;
        let hot_in_h = saturated_vapor_h + (1.0 - hot_dew) * hot_span;
        let propane = pure_fluid("propane");
        let ctx = CalcContext::new(&propane, None);
        let temperature = |enthalpy| ctx.ph(&[1.0], pressure, enthalpy).unwrap().temperature_k;
        let inlets =
            [(hot_flow, hot_in_h), (1.0, cold_in_h)].map(|(flow, enthalpy)| MaterialStream {
                particles: Vec::new(),
                molar_flow_mol_s: flow,
                state: Some(ctx.ph(&[1.0], pressure, enthalpy).unwrap()),
            });
        let mut spec = MultiStreamExchangerSpec::with_pass_count(2);
        spec.passes[0].thermal = Duty(Some(-duty_w));
        spec.minimum_approach_k = 0.2;
        let terminals = calculate(&spec, &inlets, &ctx).unwrap();
        assert!(terminals.exchanger_zone_pinch.is_none());

        // On either side of the overlap, one temperature stays on its
        // plateau while the other moves away. The nearest old planes
        // therefore give the tightest old-grid gaps. The reference values
        // use the pure PR enthalpy departure and the NASA7 integral.
        for (fraction, expected_gap) in [(10.0 / 32.0, 0.301_104), (11.0 / 32.0, 0.438_951)] {
            let hot = temperature(hot_in_h - (1.0 - fraction) * hot_span);
            let cold = temperature(cold_in_h + fraction * duty_w);
            let gap = hot - cold;
            assert!(
                gap > spec.minimum_approach_k && (gap - expected_gap).abs() < 1e-4,
                "{fraction}: {gap} K"
            );
        }

        spec.check_internal_zones = true;
        let error = calculate(&spec, &inlets, &ctx).unwrap_err();
        assert!(
            error.contains("minimum internal zone approach of 0.2 K"),
            "{error}"
        );

        spec.minimum_approach_k = 0.0;
        let result = calculate(&spec, &inlets, &ctx).unwrap();
        let pinch = result.exchanger_zone_pinch.unwrap();
        assert_eq!((pinch.hot_pass, pinch.cold_pass), (1, 2));
        assert!(pinch.temperature_difference_k.abs() < 1e-6, "{pinch:?}");
        assert!(
            (cold_bubble - 1e-6..=hot_dew + 1e-6).contains(&pinch.duty_fraction),
            "{pinch:?}"
        );
        assert_eq!(result.transferred_duty_w, terminals.transferred_duty_w);
        crate::engine::balance(&inlets, &result.outlets, result.duty_w, 0.0, None, 1, None)
            .unwrap();
    }
}
