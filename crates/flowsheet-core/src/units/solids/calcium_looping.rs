//! Steady-state calcium loop with three explicit solid formula-unit flows.
//! See examples/stress-tests/calcium-looping.md for equations and provenance.

use super::{CalcContext, UnitOutput};
use crate::{MaterialStream, SpecIssue, SpecProblem, engine::MaterialExchange};
use thermo_data::Component;
use thermo_types::Temperature;

pub(super) const REFERENCE_K: f64 = 298.15;
// Battery-limit gas temperature is within the qualified cubic package range.
const GAS_DELIVERY_K: f64 = 500.0;
// CaO, calcite, anhydrite, in this order throughout.
pub(super) const FORMATION: [f64; 3] = [-635_090.0, -1_206_870.0, -1_434_100.0];
pub(super) const HEAT_CAPACITY: [f64; 3] = [50.0, 110.0, 115.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalciumLoopingSpec {
    pub carbonator_temperature_k: f64,
    pub calciner_temperature_k: f64,
    pub calcium_to_co2_ratio: f64,
    pub oxide_utilization: f64,
    pub sulfate_removal: f64,
    pub calcination: f64,
    pub purge_fraction: f64,
    pub nitrogen_carryover: f64,
}

impl Default for CalciumLoopingSpec {
    fn default() -> Self {
        Self {
            carbonator_temperature_k: 875.0,
            calciner_temperature_k: 1210.0,
            calcium_to_co2_ratio: 4.2,
            oxide_utilization: 0.24,
            sulfate_removal: 0.92,
            calcination: 0.985,
            purge_fraction: 0.04,
            nitrogen_carryover: 0.0025,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CalciumLoopingResult {
    pub carbonation_mol_s: f64,
    pub regeneration_mol_s: f64,
    pub sulfation_mol_s: f64,
    pub makeup_cao_mol_s: f64,
    /// Ordered CaO, CaCO₃, CaSO₄ formula-unit flows.
    pub recycle_mol_s: [f64; 3],
    pub purge_mol_s: [f64; 3],
    pub carbonator_duty_w: f64,
    pub calciner_duty_w: f64,
    pub gas_cooling_duty_w: f64,
}

impl CalciumLoopingSpec {
    pub(super) fn issues(self) -> Vec<SpecIssue> {
        [
            (
                "carbonator temperature (773.15–1023.15 K)",
                (773.15..=1023.15).contains(&self.carbonator_temperature_k),
            ),
            (
                "calciner temperature (1023.15–1273.15 K, above carbonator)",
                (1023.15..=1273.15).contains(&self.calciner_temperature_k)
                    && self.calciner_temperature_k > self.carbonator_temperature_k,
            ),
            (
                "calcium to CO₂ ratio",
                self.calcium_to_co2_ratio.is_finite() && self.calcium_to_co2_ratio > 0.0,
            ),
            (
                "oxide utilization",
                (0.0..=1.0).contains(&self.oxide_utilization),
            ),
            ("SO₂ removal", (0.0..=1.0).contains(&self.sulfate_removal)),
            ("calcination", (0.0..=1.0).contains(&self.calcination)),
            (
                "solids purge fraction",
                self.purge_fraction > 0.0 && self.purge_fraction < 1.0,
            ),
            (
                "N₂ carryover",
                (0.0..1.0).contains(&self.nitrogen_carryover),
            ),
        ]
        .into_iter()
        .filter_map(|(field, valid)| {
            (!valid).then_some(SpecIssue {
                field,
                problem: SpecProblem::OutOfRange,
            })
        })
        .collect()
    }

    pub(super) fn calculate(
        self,
        inlet: &MaterialStream,
        ctx: &CalcContext<'_>,
    ) -> Result<UnitOutput, String> {
        let components = ctx
            .package()
            .formation_components()
            .map_err(|e| e.to_string())?;
        let [co2, so2, o2, n2] = gas_indices(components)?;
        if inlet.molar_flow_mol_s == 0.0 {
            let mut output = UnitOutput::new(vec![crate::engine::empty(); 2], 0.0, vec![]);
            output.calcium_looping = Some(CalciumLoopingResult::default());
            output.energy = vec![Some(0.0); 3];
            return Ok(output);
        }
        let (feed, p) = flue_gas(inlet, components)?;
        let total_ca = feed[co2] * self.calcium_to_co2_ratio;
        let makeup = self.purge_fraction * total_ca;
        let retained = 1.0 - self.purge_fraction;
        let sulfur = sulfation(self.sulfate_removal, feed[so2], feed[o2], makeup);
        let sulfate = (sulfur / self.purge_fraction).min(total_ca);
        let nitrogen_leak = if total_ca > 0.0 {
            self.nitrogen_carryover * feed[n2]
        } else {
            0.0
        };

        // Solve the residual carbonate in the recycled solids analytically.
        // The returned carbonate equals a fixed fraction of carbonator outlet carbonate.
        let carbonate_retained = retained * (1.0 - self.calcination);
        let carbonate_removed = self.purge_fraction + retained * self.calcination;
        let active_oxide = self.oxide_utilization * (total_ca - sulfate);
        let oxide_limit = active_oxide
            * (carbonate_removed
                / (carbonate_removed + self.oxide_utilization * carbonate_retained));
        let gas_before_carbonation = inlet.molar_flow_mol_s - 1.5 * sulfur - nitrogen_leak;
        let carbon = oxide_limit.min(carbonation_limit(
            feed[co2],
            gas_before_carbonation,
            self.carbonator_temperature_k,
            p,
        ));
        let carbonate = carbon / carbonate_removed;
        let carbonator_solids = [
            (total_ca - sulfate - carbonate).max(0.0),
            carbonate,
            sulfate,
        ];
        let regenerated = self.calcination * carbonator_solids[1];
        let calciner_solids = [
            carbonator_solids[0] + regenerated,
            carbonator_solids[1] - regenerated,
            sulfate,
        ];
        let recycle = calciner_solids.map(|n| retained * n);
        let purge = calciner_solids.map(|n| self.purge_fraction * n);
        check_release(regenerated, nitrogen_leak, self.calciner_temperature_k, p)?;

        let mut stack = feed;
        stack[co2] -= carbon;
        stack[so2] -= sulfur;
        stack[o2] -= 0.5 * sulfur;
        stack[n2] -= nitrogen_leak;
        let mut released = vec![0.0; components.len()];
        released[co2] = regenerated;
        released[n2] = nitrogen_leak;
        // Reference gas enthalpies are sensible. Add standard heats only for
        // species that react (formation terms for the nitrogen transfer cancel).
        let [carbonate_heat, sulfation_heat] = reaction_heats(components, co2, so2, o2);
        let t_car = self.carbonator_temperature_k;
        let t_calc = self.calciner_temperature_k;
        let stack_hot_h = ideal_sensible(components, &stack, t_car)?;
        let released_hot_h = ideal_sensible(components, &released, t_calc)?;
        let transfer_h = nitrogen_leak * ideal_enthalpy(&components[n2], t_car)?;
        let carbonator_q = stack_hot_h + transfer_h - inlet.enthalpy_flow_w()
            + sensible(carbonator_solids, t_car)
            - sensible(recycle, t_calc)
            + carbon * carbonate_heat
            + sulfur * sulfation_heat;
        let calciner_q = released_hot_h - transfer_h + sensible(calciner_solids, t_calc)
            - sensible(carbonator_solids, t_car)
            - regenerated * carbonate_heat;
        let stack = gas_outlet(ctx, &stack, p)?;
        let released = gas_outlet(ctx, &released, p)?;
        let gas_cooling_q =
            stack.enthalpy_flow_w() + released.enthalpy_flow_w() - stack_hot_h - released_hot_h;

        // The engine audits the gas envelope. Give it the independent solid
        // boundary and stoichiometric transfer, on the gas caloric reference.
        let mut transfer = vec![0.0; components.len()];
        transfer[co2] = -purge[1];
        transfer[so2] = -purge[2];
        transfer[o2] = -0.5 * purge[2];
        let mut output = UnitOutput::new(
            vec![stack, released],
            carbonator_q + calciner_q + gas_cooling_q,
            vec![],
        );
        output.material_exchange = Some(MaterialExchange {
            molar_flow_mol_s: transfer.iter().sum(),
            component_flows_mol_s: transfer,
            enthalpy_flow_w: -(sensible(purge, t_calc)
                + purge[1] * carbonate_heat
                + purge[2] * sulfation_heat),
        });
        output.energy = vec![Some(-carbonator_q), Some(calciner_q), Some(-gas_cooling_q)];
        output.calcium_looping = Some(CalciumLoopingResult {
            carbonation_mol_s: carbon,
            regeneration_mol_s: regenerated,
            sulfation_mol_s: sulfur,
            makeup_cao_mol_s: makeup,
            recycle_mol_s: recycle,
            purge_mol_s: purge,
            carbonator_duty_w: carbonator_q,
            calciner_duty_w: calciner_q,
            gas_cooling_duty_w: gas_cooling_q,
        });
        Ok(output)
    }
}

pub(super) fn gas_indices(components: &[Component]) -> Result<[usize; 4], String> {
    let index = |id| {
        components
            .iter()
            .position(|c| c.id() == id)
            .ok_or_else(|| format!("Calcium looping needs {id} in the gas package"))
    };
    Ok([
        index("carbon-dioxide")?,
        index("sulfur-dioxide")?,
        index("oxygen")?,
        index("nitrogen")?,
    ])
}

pub(super) fn flue_gas(
    inlet: &MaterialStream,
    components: &[Component],
) -> Result<(Vec<f64>, f64), String> {
    let state = inlet.state.as_ref().ok_or("Flue gas has no state")?;
    if !state.vapor_fraction().is_some_and(|v| v >= 1.0 - 1e-8) {
        return Err("Calcium looping requires a vapor flue-gas feed".into());
    }
    let p = state.pressure_pa;
    if !(80_000.0..=200_000.0).contains(&p) {
        return Err("Calcium-loop gas pressure must be within 0.8–2 bar absolute".into());
    }
    let feed = inlet.component_flows_mol_s(components.len());
    if components.iter().zip(&feed).any(|(c, &n)| {
        n > 0.0
            && !matches!(
                c.id(),
                "carbon-dioxide" | "sulfur-dioxide" | "oxygen" | "nitrogen" | "water"
            )
    }) {
        return Err("Calcium looping supports CO₂, SO₂, O₂, N₂ and water in the flue gas".into());
    }
    Ok((feed, p))
}

pub(super) fn sulfation(removal: f64, so2: f64, o2: f64, oxide: f64) -> f64 {
    (removal * so2).min(2.0 * o2).min(oxide)
}

pub(super) fn carbonation_limit(co2: f64, gas: f64, temperature_k: f64, pressure_pa: f64) -> f64 {
    let y_eq = equilibrium_pressure_pa(temperature_k) / pressure_pa;
    if y_eq >= 1.0 {
        0.0
    } else {
        ((co2 - y_eq * gas) / (1.0 - y_eq)).max(0.0).min(co2)
    }
}

pub(super) fn check_release(
    co2: f64,
    nitrogen: f64,
    temperature_k: f64,
    pressure_pa: f64,
) -> Result<(), String> {
    if co2 > 0.0 && pressure_pa * (co2 / (co2 + nitrogen)) > equilibrium_pressure_pa(temperature_k)
    {
        return Err(
            "Calciner temperature is too low for the requested CO₂ release at this pressure".into(),
        );
    }
    Ok(())
}

pub(super) fn reaction_heats(
    components: &[Component],
    co2: usize,
    so2: usize,
    o2: usize,
) -> [f64; 2] {
    [
        FORMATION[1] - FORMATION[0] - components[co2].standard_formation_enthalpy(),
        FORMATION[2]
            - FORMATION[0]
            - components[so2].standard_formation_enthalpy()
            - 0.5 * components[o2].standard_formation_enthalpy(),
    ]
}

fn equilibrium_pressure_pa(temperature_k: f64) -> f64 {
    4.137e7 * 101_325.0 * (-20_474.0 / temperature_k).exp()
}

fn sensible(flows: [f64; 3], temperature_k: f64) -> f64 {
    let heat_capacity: f64 = flows
        .into_iter()
        .zip(HEAT_CAPACITY)
        .map(|(n, cp)| n * cp)
        .sum();
    heat_capacity * (temperature_k - REFERENCE_K)
}

fn ideal_enthalpy(component: &Component, t: f64) -> Result<f64, String> {
    let t = Temperature::new(t).map_err(|e| e.to_string())?;
    Ok(component.ideal_gas(t).map_err(|e| e.to_string())?.enthalpy)
}

pub(super) fn ideal_sensible(
    components: &[Component],
    flows: &[f64],
    t: f64,
) -> Result<f64, String> {
    components
        .iter()
        .zip(flows)
        .filter(|&(_, &n)| n > 0.0)
        .map(|(component, n)| Ok(n * ideal_enthalpy(component, t)?))
        .sum()
}

pub(super) fn gas_outlet(
    ctx: &CalcContext<'_>,
    flows: &[f64],
    p: f64,
) -> Result<MaterialStream, String> {
    let total: f64 = flows.iter().sum();
    if total == 0.0 {
        return Ok(crate::engine::empty());
    }
    let fractions: Vec<_> = flows.iter().map(|n| n / total).collect();
    let state = ctx.tp(&fractions, GAS_DELIVERY_K, p)?;
    Ok(MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: total,
        state: Some(state),
    })
}
