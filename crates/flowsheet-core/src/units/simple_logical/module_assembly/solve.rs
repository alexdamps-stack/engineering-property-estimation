use std::collections::BTreeMap;

use property_packages::EquilibriumState;

use crate::engine;
use crate::numerics::brent;
use crate::units::{CalcContext, UnitOutput};
use crate::{MaterialStream, PortDirection};

use super::program::{CompiledLaw, HeatLawInputs, HeatLawOutput};
use super::{
    ModuleAssemblySpec, ModuleDiagnostic as D, ModuleEndpoint, ModuleInstance, ModuleKind,
    ModulePort,
};

/// One independent thermal unknown after eliminating linked values, enforcing
/// the component balances and selecting the pressure from the property block.
pub(super) struct Assembly<'a> {
    inlet: &'a ModuleInstance,
    balance: &'a ModuleInstance,
    properties: &'a ModuleInstance,
    law: &'a ModuleInstance,
    heat_law: CompiledLaw<'a>,
    t_in_source: ModulePort,
    t_out_source: ModulePort,
}

impl<'a> Assembly<'a> {
    pub(super) fn compile(graph: &'a ModuleAssemblySpec) -> Result<Self, D> {
        graph.storage_diagnostic()?;
        let find = |role: ModuleKind| {
            let mut matching = graph
                .modules
                .iter()
                .filter(|module| module.kind.role() == role);
            let first = matching
                .next()
                .ok_or_else(|| D::graph(format!("add a {} module", role.label())))?;
            if let Some(duplicate) = matching.next() {
                return Err(D::instance(
                    duplicate,
                    format!(
                        "only one {} can own this role (already owned by module {})",
                        role.label(),
                        first.id
                    ),
                ));
            }
            Ok(first)
        };
        let inlet = find(ModuleKind::ProcessInlet)?;
        find(ModuleKind::ProcessOutlet)?;
        let balance = find(ModuleKind::MaterialEnergyBalance)?;
        let properties = find(ModuleKind::OutletProperties)?;
        let law = find(ModuleKind::HeatTransferLaw)?;

        let mut sources = BTreeMap::new();
        for &link in &graph.links {
            graph.check_connection(link)?;
            if let Some(previous) = sources.insert(link.to, link.from) {
                return Err(D::endpoint(
                    link.to,
                    format!(
                        "input has multiple sources (modules {} and {})",
                        previous.module, link.from.module
                    ),
                ));
            }
        }
        for module in &graph.modules {
            for input in module
                .kind
                .ports()
                .iter()
                .filter(|port| port.direction == PortDirection::Inlet)
            {
                let endpoint = ModuleEndpoint {
                    module: module.id,
                    port: input.port,
                };
                if !sources.contains_key(&endpoint) {
                    return Err(D::endpoint(
                        endpoint,
                        format!("connect an input for {}", module.name),
                    ));
                }
            }
            for (name, value) in &module.parameter_overrides {
                let parameter = module
                    .kind
                    .parameters()
                    .iter()
                    .find(|spec| spec.name == name)
                    .ok_or_else(|| D::instance(module, format!("unknown parameter {name}")))?;
                if !(parameter.min..=parameter.max).contains(value) {
                    return Err(D::instance(
                        module,
                        format!(
                            "{name} must be between {} and {} {} (got {value})",
                            parameter.min,
                            parameter.max,
                            parameter.quantity.unit(),
                        ),
                    ));
                }
            }
        }
        let definition = match law.kind {
            ModuleKind::Authored { definition } => graph
                .definitions
                .iter()
                .find(|record| record.id == definition),
            _ => None,
        };
        let heat_law = CompiledLaw::compile(definition).map_err(|error| D::instance(law, error))?;
        let source = |port| {
            sources[&ModuleEndpoint {
                module: law.id,
                port,
            }]
                .port
        };
        Ok(Self {
            inlet,
            balance,
            properties,
            law,
            heat_law,
            t_in_source: source(ModulePort::TIn),
            t_out_source: source(ModulePort::TOut),
        })
    }

    fn solve(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext<'_>,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<UnitOutput, String> {
        let flow = inlet.molar_flow_mol_s;
        if flow == 0.0 {
            return Ok(UnitOutput::new(
                vec![crate::engine::empty()],
                0.0,
                vec![
                    "Zero material flow. No outlet state or heat-transfer law was evaluated."
                        .into(),
                ],
            ));
        }
        let feed = inlet.state.as_ref().ok_or_else(|| {
            D::instance(
                self.inlet,
                "the external material inlet has no thermodynamic state",
            )
            .to_string()
        })?;
        let p_out = feed.pressure_pa - parameter(self.properties, "dp");
        if !p_out.is_finite() || p_out <= 0.0 {
            return Err(D::instance(
                self.properties,
                "dp leaves a nonpositive absolute outlet pressure",
            )
            .to_string());
        }
        let [lo, hi] = ctx.package().temperature_interval();
        if !(lo.is_finite() && hi.is_finite() && 0.0 < lo && lo < hi) {
            return Err(D::instance(
                self.properties,
                "package returned an invalid temperature interval",
            )
            .to_string());
        }
        let ua = parameter(self.law, "UA");
        let t_utility = parameter(self.law, "T_utility");
        let h_in = feed.enthalpy();

        let mut trial = |temperature| {
            if cancelled() {
                return Err("module assembly calculation cancelled".into());
            }
            let outlet = ctx
                .tp(&feed.mole_fractions, temperature, p_out)
                .map_err(|error| {
                    D::instance(
                        self.properties,
                        format!("TP trial at {temperature:.6} K, {p_out:.6} Pa: {error}"),
                    )
                    .to_string()
                })?;
            let linked_temperature = |source| match source {
                ModulePort::TIn => feed.temperature_k,
                ModulePort::TOut => outlet.temperature_k,
                _ => unreachable!("checked temperature source"),
            };
            let law = self
                .heat_law
                .evaluate(HeatLawInputs {
                    inlet_temperature_k: linked_temperature(self.t_in_source),
                    outlet_temperature_k: linked_temperature(self.t_out_source),
                    outlet_pressure_pa: outlet.pressure_pa,
                    ua_w_k: ua,
                    utility_temperature_k: t_utility,
                })
                .map_err(|error| D::instance(self.law, error).to_string())?;
            let enthalpy_rate = flow * (outlet.enthalpy() - h_in);
            let trial = Trial {
                outlet,
                law,
                enthalpy_rate,
            };
            if !trial.residual().is_finite() {
                return Err(
                    D::instance(self.balance, "nonfinite trial energy residual").to_string()
                );
            }
            Ok(trial)
        };
        // Q is supplied by the law at each trial T, with both process
        // temperatures and outlet pressure on the connected ports. Solve
        // n[h(T, p) - h_in] - Q(T, p) = 0, and publish the resulting TP state.
        let temperature = solve_temperature(
            |temperature| trial(temperature).map(|trial| trial.residual()),
            feed.temperature_k,
            [lo, hi],
        )
        .map_err(|error| D::instance(self.balance, error).to_string())?;
        let solution = trial(temperature)?;
        let duty = solution.law.duty_w;
        let t_out = solution.outlet.temperature_k;
        let p_out = solution.outlet.pressure_pa;
        let h_out = solution.outlet.enthalpy();
        let residual = solution.residual();
        let outlet = MaterialStream {
            molar_flow_mol_s: flow,
            state: Some(solution.outlet),
        };
        let component_ids = ctx.component_ids();
        // A temperature bracket can close at a branch or phase discontinuity.
        // Require the flowsheet's component and energy tolerances as well.
        let balance = engine::balance(
            std::slice::from_ref(inlet),
            std::slice::from_ref(&outlet),
            duty,
            0.0,
            None,
            component_ids.len(),
            None,
        )
        .map_err(|error| {
            D::instance(
                self.balance,
                format!("at {t_out:.6} K (trial energy residual {residual:.6e} W): {error}"),
            )
            .to_string()
        })?;
        let mut values: BTreeMap<String, f64> = [
            ("T_in", feed.temperature_k),
            ("T_out", t_out),
            ("p_in", feed.pressure_pa),
            ("p_out", p_out),
            ("h_in", h_in),
            ("h_out", h_out),
            ("n_in", flow),
            ("n_out", flow),
            ("Q", duty),
            ("energy_residual_w", balance.energy_residual_w),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
        for (name, value) in solution.law.intermediates {
            values.insert(format!("module_{}.{}", self.law.id, name), value);
        }
        for (id, residual) in component_ids
            .into_iter()
            .zip(balance.component_residuals_mol_s)
        {
            values.insert(format!("component_residual_mol_s.{id}"), residual);
        }
        let mut output = UnitOutput::new(vec![outlet], duty, Vec::new());
        output.equation_values = Some(values);
        Ok(output)
    }
}

/// Locate a sign change in valid trials before invoking the shared solver.
/// A doubling step may jump from a valid trial past a root and outside a
/// property or correlation's domain. Approach that edge from the valid side.
fn solve_temperature(
    mut residual: impl FnMut(f64) -> Result<f64, String>,
    start: f64,
    [lo, hi]: [f64; 2],
) -> Result<f64, String> {
    let start = start.clamp(lo, hi);
    let initial = residual(start)?;
    if initial == 0.0 {
        return Ok(start);
    }
    let mut last_error = None;
    let direction = -initial.signum();
    for direction in [direction, -direction] {
        let mut valid = start;
        let mut invalid = None;
        let mut step = 10.0;
        for _ in 0..64 {
            let trial = invalid.map_or_else(
                || (start + direction * step).clamp(lo, hi),
                |edge| f64::midpoint(valid, edge),
            );
            if (trial - valid).abs() <= 1e-10 {
                break;
            }
            match residual(trial) {
                Ok(0.0) => return Ok(trial),
                Ok(value) if value.signum() != initial.signum() => {
                    return brent(&mut residual, valid.min(trial), valid.max(trial), 1e-10);
                }
                Ok(_) => valid = trial,
                Err(error) => {
                    last_error = Some(error);
                    invalid = Some(trial);
                }
            }
            step *= 2.0;
        }
    }
    Err(format!(
        "could not bracket the energy balance between {lo:.2} K and {hi:.2} K; residual at {start:.2} K is {initial:.6e} W{}",
        last_error.map_or_else(String::new, |error| format!("; last trial error: {error}")),
    ))
}

struct Trial<'a> {
    outlet: EquilibriumState,
    law: HeatLawOutput<'a>,
    enthalpy_rate: f64,
}

impl Trial<'_> {
    fn residual(&self) -> f64 {
        self.enthalpy_rate - self.law.duty_w
    }
}

fn parameter(instance: &ModuleInstance, name: &str) -> f64 {
    instance.parameter(name).expect("native module parameter")
}

impl ModuleAssemblySpec {
    pub(in crate::units::simple_logical) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext<'_>,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<UnitOutput, String> {
        let assembly = Assembly::compile(self).map_err(|error| error.to_string())?;
        assembly.solve(inlet, ctx, cancelled)
    }
}
