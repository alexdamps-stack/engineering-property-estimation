//! Equal utilization of terminal enthalpy capacity on one side of the exchanger.

use super::{
    CalcContext,
    ExchangerPassDirection::{Cold, Hot},
    ExchangerPassSpec,
    ExchangerPassThermal::{AutomaticDuty, Duty, OutletTemperature},
    MaterialStream, MultiStreamExchangerSpec, calculate_pass,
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
    let limit_k = match direction {
        Hot => opposing_temperatures
            .reduce(f64::max)
            .map(|t| t + spec.minimum_approach_k),
        Cold => opposing_temperatures
            .reduce(f64::min)
            .map(|t| t - spec.minimum_approach_k),
    }
    .ok_or("requires a flowing opposite-direction pass")?;

    let thermal = if required_w == 0.0 {
        Duty(Some(0.0))
    } else {
        if !limit_k.is_finite() || limit_k <= 0.0 {
            return Err("the limiting terminal temperature must be finite and positive".into());
        }
        OutletTemperature(Some(limit_k))
    };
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
        let (outlet, duty) = calculate_pass(
            ExchangerPassSpec { thermal, ..pass },
            inlet,
            inlets,
            0.0,
            ctx,
        )
        .map_err(|error| {
            if required_w == 0.0 {
                format!("pass {} at zero duty: {error}", i + 1)
            } else {
                format!("pass {} terminal capacity at {limit_k} K: {error}", i + 1)
            }
        })?;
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
