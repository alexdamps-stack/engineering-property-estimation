use std::collections::BTreeMap;

use property_packages::{EquilibriumState, FlowsheetPackage};
use thermo_types::{Phase, ValidityStatus};

use super::{CalcContext, UnitOutput, separation::separate};
use crate::{MaterialStream, Sign, SpecIssue, check_optional, engine::empty};

/// Prescribed bulk split of dry particles and liquid, each to underflow.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HydrocycloneSpec {
    pub solids_recovery: Option<f64>,
    pub liquor_recovery: Option<f64>,
}

/// Prescribed capture and wet-basis cake liquor fraction for a filter or centrifuge.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CakeSeparationSpec {
    pub solids_recovery: Option<f64>,
    pub cake_liquor_fraction: Option<f64>,
}

/// One perfectly mixed washing stage with prescribed outlet cake liquor.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SolidsWasherSpec {
    pub cake_liquor_fraction: Option<f64>,
}

/// Prescribed evaporation of retained water and common gas/solids outlet temperature.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DryerSpec {
    pub water_evaporation_fraction: Option<f64>,
    pub outlet_temperature_k: Option<f64>,
}

fn issues(fields: &[(&'static str, Option<f64>, Sign)]) -> Vec<SpecIssue> {
    let mut result = Vec::new();
    for &(name, value, sign) in fields {
        check_optional(&mut result, name, value, sign);
    }
    result
}

impl HydrocycloneSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        issues(&[
            ("solids recovery", self.solids_recovery, Sign::Fraction),
            ("liquor recovery", self.liquor_recovery, Sign::Fraction),
        ])
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        let dry = self.solids_recovery.ok_or("missing solids recovery")?;
        let liquid = self.liquor_recovery.ok_or("missing liquor recovery")?;
        let mut output = separate(inlet, |_, _, _| dry, false);
        equilibrate_liquor(
            &[inlet],
            &mut output,
            ctx.package(),
            LiquorSplit::Free(liquid),
        )?;
        Ok(output)
    }
}

impl CakeSeparationSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        issues(&[
            ("solids recovery", self.solids_recovery, Sign::Fraction),
            (
                "cake liquor fraction",
                self.cake_liquor_fraction,
                Sign::Fraction,
            ),
        ])
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        let dry = self.solids_recovery.ok_or("missing solids recovery")?;
        let moisture = self
            .cake_liquor_fraction
            .ok_or("missing cake liquor fraction")?;
        let mut output = separate(inlet, |_, _, _| dry, false);
        equilibrate_liquor(
            &[inlet],
            &mut output,
            ctx.package(),
            LiquorSplit::Cake {
                outlet: 1,
                moisture,
            },
        )?;
        Ok(output)
    }
}

impl SolidsWasherSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        issues(&[(
            "cake liquor fraction",
            self.cake_liquor_fraction,
            Sign::Fraction,
        )])
    }

    pub(super) fn calculate(
        &self,
        solids: &MaterialStream,
        wash: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        if wash.has_flowing_particles() {
            return Err("washer wash inlet requires particle-free liquid".into());
        }
        let moisture = self
            .cake_liquor_fraction
            .ok_or("missing cake liquor fraction")?;
        let mut output = UnitOutput::new(vec![solids.clone(), empty()], 0.0, vec![]);
        equilibrate_liquor(
            &[solids, wash],
            &mut output,
            ctx.package(),
            LiquorSplit::Cake {
                outlet: 0,
                moisture,
            },
        )?;
        Ok(output)
    }
}

enum LiquorSplit {
    Free(f64),
    Cake { outlet: usize, moisture: f64 },
}

fn equilibrate_liquor(
    inlets: &[&MaterialStream],
    result: &mut UnitOutput,
    package: &dyn FlowsheetPackage,
    split: LiquorSplit,
) -> Result<(), String> {
    let mut liquor = BTreeMap::<String, f64>::new();
    let mut pressure = None::<f64>;
    let mut initial_temperature = None;
    let components = package.formation_components().map_err(|e| e.to_string())?;
    for stream in inlets {
        if let Some(state) = flowing_state(stream, Phase::Liquid)? {
            pressure = Some(pressure.map_or(state.pressure_pa, |p| p.min(state.pressure_pa)));
            initial_temperature = Some(state.temperature_k);
            for (component, moles) in components
                .iter()
                .zip(stream.component_flows_mol_s(components.len()))
            {
                if moles > 0.0 {
                    *liquor.entry(component.id().to_owned()).or_default() +=
                        moles * component.molar_mass().value();
                }
            }
        }
        for population in &stream.particles {
            if let Some(state) = &population.retained_state {
                require_phase(state, Phase::Liquid)?;
                pressure = Some(pressure.map_or(state.pressure_pa, |p| p.min(state.pressure_pa)));
                initial_temperature.get_or_insert(state.temperature_k);
            }
            for (id, &mass) in &population.specification.retained_liquid_kg_s {
                if mass > 0.0 {
                    *liquor.entry(id.clone()).or_default() += mass;
                }
            }
        }
    }
    let total: f64 = liquor.values().sum();
    let (free, cake) = match split {
        LiquorSplit::Free(fraction) => ([1.0 - fraction, fraction], None),
        LiquorSplit::Cake { outlet, moisture } => {
            let dry: f64 = result.outlets[outlet]
                .particles
                .iter()
                .map(|p| p.dry_mass_flow_kg_s())
                .sum();
            if moisture == 1.0 {
                return Err("cake liquor fraction must be below 100%".into());
            }
            let required = dry * moisture / (1.0 - moisture);
            if required > total + 1e-10 * required {
                return Err(format!(
                    "specified cake needs {required:.6} kg/s of liquor but only {total:.6} kg/s is available"
                ));
            }
            let retained = if total > 0.0 {
                (required / total).min(1.0)
            } else {
                0.0
            };
            let mut free = [0.0, 0.0];
            free[1 - outlet] = 1.0 - retained;
            (free, Some((outlet, retained, dry)))
        }
    };
    result.warnings.push(
        "Specified slurry separation. Equipment geometry and performance rating are unavailable."
            .into(),
    );
    if total == 0.0 {
        return Ok(());
    }
    let pressure = pressure.ok_or("slurry liquor has no pressure")?;
    let initial_temperature = initial_temperature.ok_or("slurry liquor has no temperature")?;
    let liquid_moles: Vec<_> = components
        .iter()
        .map(|c| liquor.get(c.id()).copied().unwrap_or(0.0) / c.molar_mass().value())
        .collect();
    let in_h: f64 = inlets.iter().map(|s| s.enthalpy_flow_w()).sum();
    let build = |temperature| {
        let liquid = carrier(package, &liquid_moles, temperature, pressure, Phase::Liquid)?;
        let mut outlets = Vec::new();
        for (index, template) in result.outlets.iter().enumerate() {
            let mut stream = if free[index] > 0.0 {
                MaterialStream {
                    molar_flow_mol_s: liquid.molar_flow_mol_s * free[index],
                    state: liquid.state.clone(),
                    particles: Vec::new(),
                }
            } else {
                empty()
            };
            for population in &template.particles {
                let mut spec = population.specification.clone();
                spec.temperature_k = temperature;
                spec.retained_liquid_kg_s.clear();
                if let Some((outlet, retained, dry)) = cake
                    && outlet == index
                    && retained > 0.0
                    && population.dry_mass_flow_kg_s() > 0.0
                {
                    let fraction = retained * population.dry_mass_flow_kg_s() / dry;
                    spec.retained_liquid_kg_s = liquor
                        .iter()
                        .map(|(id, mass)| (id.clone(), mass * fraction))
                        .collect();
                }
                stream.particles.push(
                    spec.solve(package, Some(pressure))
                        .map_err(|e| e.to_string())?,
                );
            }
            outlets.push(stream);
        }
        Ok::<_, String>(outlets)
    };
    let residual = |t| {
        Ok(build(t)?
            .iter()
            .map(MaterialStream::enthalpy_flow_w)
            .sum::<f64>()
            - in_h)
    };
    let temperature = slurry_temperature(residual, initial_temperature)
        .map_err(|e| format!("adiabatic slurry outlet temperature: {e}"))?;
    result.outlets = build(temperature)?;
    Ok(())
}

fn slurry_temperature(
    mut residual: impl FnMut(f64) -> Result<f64, String>,
    start: f64,
) -> Result<f64, String> {
    let initial_residual = residual(start)?;
    if initial_residual == 0.0 {
        return Ok(start);
    }

    // Enthalpy rises with temperature in the liquid domain. Backtrack after
    // reaching a phase or property limit so a root just inside it stays reachable.
    let direction = -initial_residual.signum();
    let limit = if direction > 0.0 { 2_000.0 } else { 1.0 };
    let mut valid = start;
    let mut step = 10.0;
    loop {
        let trial = (valid + direction * step).clamp(1.0, 2_000.0);
        match residual(trial) {
            Ok(value) if value == 0.0 || value.signum() != initial_residual.signum() => {
                return crate::numerics::brent(residual, valid.min(trial), valid.max(trial), 1e-9);
            }
            Ok(_) if trial == limit => {
                return Err("no energy-balance root in the liquid temperature range".into());
            }
            Ok(_) => {
                valid = trial;
                step *= 2.0;
            }
            Err(error) if step <= 1e-6 => return Err(error),
            Err(_) => step *= 0.5,
        }
    }
}

impl DryerSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        issues(&[
            (
                "water evaporation fraction",
                self.water_evaporation_fraction,
                Sign::Fraction,
            ),
            (
                "outlet temperature",
                self.outlet_temperature_k,
                Sign::Positive,
            ),
        ])
    }

    pub(super) fn calculate(
        &self,
        wet: &MaterialStream,
        gas: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        if wet.molar_flow_mol_s > 0.0 || gas.has_flowing_particles() {
            return Err(
                "dryer needs cake without free carrier and particle-free drying gas".into(),
            );
        }
        let fraction = self
            .water_evaporation_fraction
            .ok_or("missing water evaporation fraction")?;
        let temperature = self
            .outlet_temperature_k
            .ok_or("missing outlet temperature")?;
        let package = ctx.package();
        let gas_in = flowing_state(gas, Phase::Vapor)?;
        let pressure = wet
            .particles
            .iter()
            .filter_map(|p| p.retained_state.as_ref())
            .chain(gas_in)
            .map(|s| s.pressure_pa)
            .reduce(f64::min);
        let mut evaporated = 0.0;
        let mut solids_out = empty();
        for population in &wet.particles {
            if let Some(state) = &population.retained_state {
                require_phase(state, Phase::Liquid)?;
            }
            let mut spec = population.specification.clone();
            spec.temperature_k = temperature;
            if let Some(mass) = spec.retained_liquid_kg_s.get_mut("water") {
                let lost = *mass * fraction;
                evaporated += lost;
                *mass -= lost;
            }
            let dried = spec.solve(package, pressure).map_err(|e| e.to_string())?;
            if let Some(state) = &dried.retained_state {
                require_phase(state, Phase::Liquid)?;
            }
            solids_out.particles.push(dried);
        }
        let mut gas_out = empty();
        if let Some(p) = pressure {
            let components = package.formation_components().map_err(|e| e.to_string())?;
            let mut flows = gas.component_flows_mol_s(components.len());
            if evaporated > 0.0 {
                let water = components
                    .iter()
                    .position(|c| c.id() == "water")
                    .ok_or("dryer needs water in the package")?;
                flows[water] += evaporated / components[water].molar_mass().value();
            }
            gas_out = carrier(package, &flows, temperature, p, Phase::Vapor).map_err(|e| {
                format!("dryer gas outlet at specified evaporation and temperature: {e}")
            })?;
        }
        let duty = gas_out.enthalpy_flow_w() + solids_out.enthalpy_flow_w()
            - gas.enthalpy_flow_w()
            - wet.enthalpy_flow_w();
        Ok(UnitOutput::new(vec![solids_out, gas_out], duty, vec![
            "Specified water evaporation and outlet temperature. Duty includes evaporation and sensible heating. Drying-rate and equipment rating are unavailable.".into(),
        ]))
    }
}

pub(super) fn flowing_state(
    stream: &MaterialStream,
    phase: Phase,
) -> Result<Option<&EquilibriumState>, String> {
    if stream.molar_flow_mol_s == 0.0 {
        return Ok(None);
    }
    let state = stream.state.as_ref().ok_or("flowing fluid has no state")?;
    require_phase(state, phase)?;
    Ok(Some(state))
}

fn require_phase(state: &EquilibriumState, phase: Phase) -> Result<(), String> {
    let mut present = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    if present
        .next()
        .is_none_or(|p| p.phase != phase || p.state.validity == ValidityStatus::Extrapolated)
        || present.next().is_some()
    {
        return Err(format!(
            "fluid must be single-phase {phase:?} within the package's evaluable domain"
        ));
    }
    crate::particles::require_particle_carrier_reference(state).map_err(|e| e.to_string())
}

pub(super) fn carrier(
    package: &dyn FlowsheetPackage,
    flows: &[f64],
    t: f64,
    p: f64,
    phase: Phase,
) -> Result<MaterialStream, String> {
    let n: f64 = flows.iter().sum();
    if n == 0.0 {
        return Ok(empty());
    }
    let z: Vec<_> = flows.iter().map(|f| f / n).collect();
    let state = package.tp(&z, t, p).map_err(|e| e.to_string())?;
    require_phase(&state, phase)?;
    Ok(MaterialStream {
        molar_flow_mol_s: n,
        state: Some(state),
        particles: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::slurry_temperature;

    #[test]
    fn outlet_temperature_closes_near_the_liquid_domain_boundary() {
        let temperature = slurry_temperature(
            |t| {
                if t >= 377.0 {
                    return Err("liquor boils".into());
                }
                Ok(t - 375.0)
            },
            300.0,
        )
        .unwrap();
        assert!((temperature - 375.0).abs() < 1e-9);
    }
}
