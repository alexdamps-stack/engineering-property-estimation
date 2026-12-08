//! Equal utilization of terminal enthalpy capacity on one side of the exchanger.

use super::{
    CalcContext,
    ExchangerPassDirection::{Cold, Hot},
    ExchangerPassSpec,
    ExchangerPassThermal::{AutomaticDuty, Duty},
    MaterialStream, MultiStreamExchangerSpec, calculate_pass, flash_outlet_temperature,
    outlet_conditions, terminal_approach_met,
};

#[derive(Default)]
pub(super) struct DutySum {
    sum: f64,
    correction: f64,
    roundoff_w: f64,
}

impl DutySum {
    pub(super) fn add(&mut self, duty_w: f64) {
        let next = self.sum + duty_w;
        // Neumaier summation retains the low bits even when the new duty is
        // larger than the running sum or cancels it.
        self.correction += if self.sum.abs() >= duty_w.abs() {
            (self.sum - next) + duty_w
        } else {
            (duty_w - next) + self.sum
        };
        self.sum = next;
        // Scale by the magnitudes before cancellation. Two machine epsilons
        // per term allow for the difference and product that form a duty
        // and the compensated total, well within the engine's balance budget.
        self.roundoff_w += (2.0 * f64::EPSILON) * duty_w.abs();
    }

    pub(super) fn total(&self) -> f64 {
        self.sum + self.correction
    }
}

pub(super) fn solve(
    spec: &MultiStreamExchangerSpec,
    inlets: &[MaterialStream],
    fixed: DutySum,
    ctx: &CalcContext,
) -> Result<Vec<(usize, MaterialStream, f64)>, String> {
    let automatic = spec
        .passes
        .iter()
        .enumerate()
        .filter(|(_, pass)| pass.thermal == AutomaticDuty);
    let direction = automatic
        .clone()
        .next()
        .ok_or("requires automatic passes")?
        .1
        .direction;
    let mut required_w = -fixed.total();
    if required_w.abs() <= fixed.roundoff_w {
        required_w = 0.0;
    }
    if !direction.allows_duty(required_w) {
        return Err(format!(
            "remaining signed duty {required_w} W has the wrong sign for automatic {direction:?} passes"
        ));
    }

    // Every automatic outlet must meet the approach to every flowing inlet
    // on the other side of its terminal.
    let opposing_temperatures = spec
        .passes
        .iter()
        .zip(inlets)
        .filter(|(pass, inlet)| pass.direction != direction && inlet.molar_flow_mol_s > 0.0)
        .filter_map(|(_, inlet)| inlet.state.as_ref().map(|state| state.temperature_k));
    let opposing_inlet_k = match direction {
        Hot => opposing_temperatures.reduce(f64::max),
        Cold => opposing_temperatures.reduce(f64::min),
    }
    .ok_or("requires a flowing opposite-direction pass")?;
    let minimum_k = spec.minimum_approach_k;
    let limit_k = match direction {
        Hot => opposing_inlet_k + minimum_k,
        Cold => opposing_inlet_k - minimum_k,
    };
    if required_w != 0.0 && (!limit_k.is_finite() || limit_k <= 0.0) {
        return Err("the limiting terminal temperature must be finite and positive".into());
    }
    let mut limits = Vec::new();
    let mut capacity = DutySum::default();
    for (i, &pass) in automatic {
        let inlet = &inlets[i];
        if inlet.molar_flow_mol_s <= 0.0 || !inlet.molar_flow_mol_s.is_finite() {
            return Err(format!(
                "pass {} requires finite positive inlet flow",
                i + 1
            ));
        }
        let (outlet, duty) = if required_w == 0.0 {
            calculate_pass(
                ExchangerPassSpec {
                    thermal: Duty(Some(0.0)),
                    ..pass
                },
                inlet,
                inlets,
                0.0,
                ctx,
            )
            .map_err(|error| format!("pass {} at zero duty: {error}", i + 1))?
        } else {
            terminal_capacity(
                pass,
                inlet,
                inlets,
                limit_k,
                opposing_inlet_k,
                minimum_k,
                ctx,
            )
            .map_err(|error| format!("pass {} terminal capacity at {limit_k} K: {error}", i + 1))?
        };
        capacity.add(duty);
        limits.push((i, outlet, duty));
    }

    let capacity_w = capacity.total();
    if !capacity_w.is_finite() {
        return Err("total terminal duty capacity is nonfinite".into());
    }
    let excess_w = required_w.abs() - capacity_w.abs();
    let roundoff_w = fixed.roundoff_w + capacity.roundoff_w;
    if excess_w > roundoff_w {
        return Err(format!(
            "requires {:.6} W but the automatic passes have only {:.6} W of total terminal duty capacity (short by {excess_w:.3e} W)",
            required_w.abs(),
            capacity_w.abs(),
        ));
    }
    if excess_w >= -roundoff_w {
        // Includes the zero-duty case. At full utilization reuse the exact
        // terminal TP states, avoiding a PH round trip at the approach bound.
        return Ok(limits);
    }

    let fraction = required_w / capacity_w;
    limits
        .into_iter()
        .map(|(i, _, capacity)| {
            let pass = ExchangerPassSpec {
                thermal: Duty(Some(fraction * capacity)),
                ..spec.passes[i]
            };
            let (outlet, duty) = calculate_pass(pass, &inlets[i], inlets, 0.0, ctx)
                .map_err(|error| format!("pass {} at allocated duty: {error}", i + 1))?;
            Ok((i, outlet, duty))
        })
        .collect()
}

fn terminal_capacity(
    pass: ExchangerPassSpec,
    inlet: &MaterialStream,
    inlets: &[MaterialStream],
    limit_k: f64,
    opposing_inlet_k: f64,
    minimum_k: f64,
    ctx: &CalcContext,
) -> Result<(MaterialStream, f64), String> {
    let (state, pressure) = outlet_conditions(pass, inlet)?;
    let flow = inlet.molar_flow_mol_s;
    let (outlet, duty) = flash_outlet_temperature(state, pressure, flow, limit_k, ctx)?;
    if !duty.is_finite() {
        return Err("duty is not finite".into());
    }
    if pass.direction.allows_duty(duty) {
        return Ok((
            MaterialStream {
                particles: Vec::new(),
                molar_flow_mol_s: flow,
                state: Some(outlet),
            },
            duty,
        ));
    }

    // At a pinch the exact limiting temperature can require duty in the
    // wrong direction. Keep the actual isenthalpic outlet if it meets the
    // same terminal tolerance, including any pressure drop.
    let (outlet, duty) = calculate_pass(
        ExchangerPassSpec {
            thermal: Duty(Some(0.0)),
            ..pass
        },
        inlet,
        inlets,
        0.0,
        ctx,
    )?;
    let meets_approach = outlet.state.as_ref().is_some_and(|state| {
        let temperature = state.temperature_k;
        match pass.direction {
            Hot => terminal_approach_met(temperature, opposing_inlet_k, minimum_k),
            Cold => terminal_approach_met(opposing_inlet_k, temperature, minimum_k),
        }
    });
    if !meets_approach {
        return Err(format!(
            "zero-duty outlet violates the minimum terminal approach of {minimum_k} K"
        ));
    }
    Ok((outlet, duty))
}
