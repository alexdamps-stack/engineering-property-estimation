use std::ops::ControlFlow;
use std::sync::Arc;

use flowsheet_core::units::simple_logical::module_assembly::*;
use flowsheet_core::units::simple_logical::{SimpleLogicalSpec, UserUnitSpec};
use flowsheet_core::*;
use property_packages::{CubicPackage, EquilibriumState, FlowsheetPackage};
use thermo_data::ComponentDatabase;
use thermo_models::{CubicModel, CubicVariant};
use thermo_solvers::PhFlashOptions;
use thermo_types::{
    CalculationError, ComponentId, Composition, CompositionBasis, NormalizationPolicy,
};

const FLOW: f64 = 2.0;
const PRESSURE: f64 = 500_000.0;
const FRACTIONS: [f64; 2] = [0.6, 0.4];
const LAW: &str = "Q = UA * (T_utility - (T_in + T_out) / 2)";

fn composition() -> Composition {
    Composition::new(
        CompositionBasis::Mole,
        ["methane", "ethane"]
            .into_iter()
            .zip(FRACTIONS)
            .map(|(id, fraction)| (ComponentId::new(id).unwrap(), fraction))
            .collect(),
        NormalizationPolicy::RequireUnitSum,
    )
    .unwrap()
}

fn package() -> CubicPackage {
    let data = ComponentDatabase::embedded().unwrap();
    let model = CubicModel::new(
        &data,
        &composition(),
        CubicVariant::PengRobinson,
        vec![vec![0.0; 2]; 2],
        "synthetic zero binary interactions for module test",
    )
    .unwrap();
    CubicPackage::new(model, PhFlashOptions::default())
}

fn flowsheet(
    graph: ModuleAssemblySpec,
    t_in: f64,
) -> (Flowsheet, FeedCompositions, UnitId, StreamId, StreamId) {
    let mut flowsheet = Flowsheet::new();
    let feed = flowsheet.add_unit(UnitKind::Feed);
    let unit = flowsheet.add_unit(UnitKind::UserUnit);
    let product = flowsheet.add_unit(UnitKind::Product);
    let source = flowsheet.add_unit(UnitKind::EnergySource);
    assert!(flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(t_in),
            pressure_pa: Some(PRESSURE),
            molar_flow_mol_s: Some(FLOW),
        }
    ));
    assert!(flowsheet.set_spec(
        unit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            graph
        )))
    ));
    flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
        .unwrap();
    let outlet = flowsheet
        .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
        .unwrap();
    let energy = flowsheet
        .connect(PortRef::new(source, 0), PortRef::new(unit, 2))
        .unwrap();
    (
        flowsheet,
        [(feed, composition())].into(),
        unit,
        outlet,
        energy,
    )
}

fn authored(implementation: ModuleImplementation) -> ModuleAssemblySpec {
    let mut graph = ModuleAssemblySpec::heater_starter();
    graph.definitions.push(ModuleDefinition {
        id: 21,
        interface_version: MODULE_INTERFACE_VERSION,
        name: "Test law".into(),
        implementation,
    });
    graph.modules[1].kind = ModuleKind::Authored { definition: 21 };
    graph
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} versus {expected}"
    );
}

/// Keep the test package's stream data while replacing caloric evaluation
/// with an independently specified exact TP relation. A PH call is an error.
#[derive(Debug)]
struct ConstantCp(CubicPackage);

impl FlowsheetPackage for ConstantCp {
    fn identity(&self) -> &Arc<()> {
        self.0.identity()
    }

    fn component_ids(&self) -> Vec<&str> {
        FlowsheetPackage::component_ids(&self.0)
    }

    fn temperature_interval(&self) -> [f64; 2] {
        [260.0, 900.0]
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.0.validate_composition(fractions)
    }

    fn tp(&self, fractions: &[f64], t: f64, p: f64) -> Result<EquilibriumState, CalculationError> {
        let mut state = self.0.tp(fractions, t, p)?;
        for phase in &mut state.phases {
            phase.state.enthalpy = 40.0 * (t - 300.0) + 0.01 * (p - PRESSURE);
        }
        Ok(state)
    }

    fn ph(&self, _: &[f64], _: f64, _: f64) -> Result<EquilibriumState, CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            "PH test sentinel".into(),
        ))
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Err(CalculationError::UnsupportedCapability(
            "cubic test sentinel".into(),
        ))
    }
}

#[test]
fn analytic_heat_balance_and_pressure_drop() {
    let mut graph = ModuleAssemblySpec::heater_starter();
    graph.modules[3]
        .parameter_overrides
        .insert("dp".into(), 20_000.0);
    let (fs, feeds, unit, outlet, energy) = flowsheet(graph, 300.0);
    let solved = fs.solve(&ConstantCp(package()), &feeds).unwrap();
    let state = solved.streams[&outlet].state.as_ref().unwrap();
    // Let dT = T_out - 300 K. The balance is
    // 2(40 dT - 200) = 100(450 - 300 - dT/2).
    let delta = 15_400.0 / 130.0;
    close(state.temperature_k, 300.0 + delta, 1e-8);
    close(state.pressure_pa, 480_000.0, 1e-8);
    close(
        solved.energy_streams[&energy].duty_w,
        2.0 * (40.0 * delta - 200.0),
        1e-6,
    );
    let unit = &solved.units[&unit];
    let balance = unit.balance.as_ref().unwrap();
    close(balance.energy_residual_w, 0.0, 1e-6);
    assert_eq!(balance.component_residuals_mol_s, vec![0.0; 2]);
    assert_eq!(state.mole_fractions, FRACTIONS);
}

#[test]
fn scalar_links_supply_values_and_duty_has_one_owner() {
    let mut graph = ModuleAssemblySpec::heater_starter();
    let t_out = graph
        .links
        .iter_mut()
        .find(|link| link.to.port == ModulePort::TOut)
        .unwrap();
    t_out.from = ModuleEndpoint {
        module: 1,
        port: ModulePort::TIn,
    };
    let (mut fs, feeds, unit, outlet, energy) = flowsheet(graph, 300.0);
    let pkg = ConstantCp(package());
    let solved = fs.solve(&pkg, &feeds).unwrap();
    // Both heat-law temperature inputs now read the process inlet.
    close(solved.units[&unit].duty_w, 15_000.0, 1e-6);
    close(
        solved.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        487.5,
        1e-8,
    );

    let source = fs.stream(energy).unwrap().from.unit;
    assert!(fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Specified(Some(15_000.0)),
        }
    ));
    let error = fs.solve(&pkg, &feeds).unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.kind == DiagnosticKind::EnergyOverspecified(energy) }),
        "{error:?}"
    );
}

#[test]
fn cubic_equation_replacement_preserves_the_links_and_reference_state() {
    let pkg = package();
    let run = |graph| {
        let (fs, feeds, unit, outlet, _) = flowsheet(graph, 300.0);
        let solved = fs.solve(&pkg, &feeds).unwrap();
        let state = solved.streams[&outlet].state.as_ref().unwrap();
        let result = &solved.units[&unit];
        let values = result.equation_values.as_ref().unwrap();
        let fresh = pkg.tp(&FRACTIONS, state.temperature_k, PRESSURE).unwrap();
        close(state.enthalpy(), fresh.enthalpy(), 1e-8);
        close(values["energy_residual_w"], 0.0, 1e-6);
        assert_eq!(
            result.balance.as_ref().unwrap().component_residuals_mol_s,
            vec![0.0; 2]
        );
        (state.temperature_k, result.duty_w)
    };
    let builtin = ModuleAssemblySpec::heater_starter();
    let equation = authored(ModuleImplementation::Equation { source: LAW.into() });
    assert_eq!(builtin.links, equation.links);
    let (t, q) = run(builtin);
    close(t, 404.0359430525, 1e-7);
    close(q, 9_798.2028473769, 1e-5);
    let (equation_t, equation_q) = run(equation);
    close(equation_t, t, 1e-9);
    close(equation_q, q, 1e-8);
}

#[test]
fn routine_uses_both_regimes_and_reusable_definition_with_local_overrides() {
    let first = authored(ModuleImplementation::Routine {
        source: "let mean = (T_in + T_out) / 2\nlet base = UA * (T_utility - mean)\n\
                 if T_in < 325 => 0.5 * base\nelse => base"
            .into(),
    });
    let mut second = first.clone();
    second.modules[1]
        .parameter_overrides
        .insert("UA".into(), 80.0);
    assert_eq!(first.definitions, second.definitions);
    let pkg = ConstantCp(package());
    for (graph, inlet_t, effective_ua) in [(first, 300.0, 50.0), (second, 350.0, 80.0)] {
        let (fs, feeds, unit, outlet, _) = flowsheet(graph, inlet_t);
        let solved = fs.solve(&pkg, &feeds).unwrap();
        let state = solved.streams[&outlet].state.as_ref().unwrap();
        let delta_t = effective_ua * (450.0 - inlet_t) / (80.0 + effective_ua / 2.0);
        close(state.temperature_k, inlet_t + delta_t, 1e-8);
        close(solved.units[&unit].duty_w, 80.0 * delta_t, 1e-6);
        let values = solved.units[&unit].equation_values.as_ref().unwrap();
        close(values["module_2.mean"], inlet_t + delta_t / 2.0, 1e-8);
    }
}

#[test]
fn domain_failures_and_discontinuities_report_the_responsible_module() {
    let pkg = ConstantCp(package());
    for (source, expected, target) in [
        (
            "if p_out < 600000 => error see module 4, line 7\nelse => 15",
            "Module 2",
            ModuleTarget {
                module: 2,
                field: ModuleField::SourceLine(1),
            },
        ),
        (
            "else => sqrt(-1)",
            "Non-finite value",
            ModuleTarget {
                module: 2,
                field: ModuleField::SourceLine(1),
            },
        ),
        (
            "if T_out < 330 => 5000\nelse => 0",
            "Module 3",
            ModuleTarget {
                module: 3,
                field: ModuleField::Module,
            },
        ),
    ] {
        let graph = authored(ModuleImplementation::Routine {
            source: source.into(),
        });
        let (fs, feeds, unit, _, _) = flowsheet(graph, 300.0);
        let error = fs.solve(&pkg, &feeds).unwrap_err();
        assert!(error.message.contains(expected), "{error:?}");
        assert!(
            error
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.kind == DiagnosticKind::ModuleAssembly(unit, target))
        );
    }
}

#[test]
fn cancellation_stops_inside_the_thermal_solve() {
    let (fs, feeds, unit, _, _) = flowsheet(ModuleAssemblySpec::heater_starter(), 300.0);
    let mut assembly_callbacks = 0;
    let error = fs
        .solve_with_progress(&package(), &feeds, |step| {
            if step.unit == unit {
                assembly_callbacks += 1;
                if assembly_callbacks == 3 {
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        })
        .unwrap_err();
    assert!(error.cancelled);
    assert_eq!(assembly_callbacks, 3);
}

#[test]
fn storage_accepts_drafts_and_topology_rejects_bad_links_and_ownership() {
    let mut graph = ModuleAssemblySpec::heater_starter();
    assert!(graph.validate().is_ok());
    let json = serde_json::to_string(&graph).unwrap();
    assert_eq!(
        serde_json::from_str::<ModuleAssemblySpec>(&json).unwrap(),
        graph
    );
    let duty = graph.links.pop().unwrap();
    graph.check_storage().unwrap();
    let missing = graph.diagnostic().unwrap();
    let target = Some(ModuleTarget {
        module: 3,
        field: ModuleField::Port(ModulePort::Duty),
    });
    assert_eq!(missing.target, target);
    let wrong = ModuleLink {
        from: ModuleEndpoint {
            module: 4,
            port: ModulePort::POut,
        },
        ..duty
    };
    let incompatible = graph.check_link(wrong).unwrap_err();
    assert_eq!(incompatible.target, target);
    assert!(incompatible.message.contains("expected Power"));
    graph.check_link(duty).unwrap();
    graph.links.push(duty);
    assert!(
        graph
            .check_link(duty)
            .unwrap_err()
            .message
            .contains("already has a source")
    );
    graph.modules[0].id = 0;
    assert!(graph.check_storage().is_err());
}
