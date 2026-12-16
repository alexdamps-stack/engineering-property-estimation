//! Measure flowsheet reference cases and property sweeps.
mod solver_cases;

use flowsheet_core::units::columns::MAX_DISTILLATION_INTERNAL_STAGES;
use flowsheet_core::{PortRef, RecycleOptions, RecycleSolver, ThermalSpec, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, PackageSelection, Project, recycle_demonstration, solve_project,
};
use property_packages::{
    CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage, TransportProperties,
};
use std::hint::black_box;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use thermo_solvers::{CubicSaturationKind, EnvelopeStop, SaturationOptions};
use thermo_types::CalculationError;

fn case(cyclic: bool) -> Project {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let fs = &mut project.flowsheet;
    let fresh = fs.streams().find(|s| s.name == "fresh").unwrap().id;
    let tear = fs.streams().find(|s| s.name == "recycle").unwrap().id;
    let fresh = fs.disconnect(fresh).unwrap();
    let side_feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(side_feed, fs.unit(fresh.from.unit).unwrap().spec.clone());
    project
        .feeds
        .insert(side_feed, project.feeds[&fresh.from.unit].clone());
    let side_product = fs.add_unit(UnitKind::Product);
    for (start, end, temperatures) in [
        (fresh.from, fresh.to, &[333.0, 336.0, 339.0, 342.0][..]),
        (
            PortRef::new(side_feed, 0),
            PortRef::new(side_product, 0),
            &[340.0, 350.0, 360.0],
        ),
    ] {
        let mut outlet = start;
        for &t in temperatures {
            let heater = fs.add_unit(UnitKind::Heater);
            fs.set_spec(
                heater,
                UnitSpec::HeatExchange {
                    thermal: ThermalSpec::OutletTemperature(Some(t)),
                    pressure_drop_pa: 0.0,
                },
            );
            fs.connect(outlet, PortRef::new(heater, 0)).unwrap();
            outlet = PortRef::new(heater, 1);
        }
        fs.connect(outlet, end).unwrap();
    }
    if !cyclic {
        let tear = fs.disconnect(tear).unwrap();
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(tear.from, PortRef::new(product, 0)).unwrap();
        let zero_feed = fs.add_unit(UnitKind::Feed);
        fs.set_spec(
            zero_feed,
            UnitSpec::Feed {
                temperature_k: Some(330.0),
                pressure_pa: Some(5e6),
                molar_flow_mol_s: Some(0.0),
            },
        );
        project
            .feeds
            .insert(zero_feed, project.feeds[&fresh.from.unit].clone());
        fs.connect(PortRef::new(zero_feed, 0), tear.to).unwrap();
    }
    project
}

#[derive(Debug)]
struct Counted<'a> {
    inner: &'a dyn FlowsheetPackage,
    tp: AtomicUsize,
    ph: AtomicUsize,
    transport: AtomicUsize,
}

impl FlowsheetPackage for Counted<'_> {
    fn identity(&self) -> &Arc<()> {
        self.inner.identity()
    }
    fn component_ids(&self) -> Vec<&str> {
        self.inner.component_ids()
    }
    fn temperature_interval(&self) -> [f64; 2] {
        self.inner.temperature_interval()
    }
    fn validate_composition(&self, x: &[f64]) -> Result<(), CalculationError> {
        self.inner.validate_composition(x)
    }
    fn tp(&self, x: &[f64], t: f64, p: f64) -> Result<EquilibriumState, CalculationError> {
        self.tp.fetch_add(1, Ordering::Relaxed);
        self.inner.tp(x, t, p)
    }
    fn ph(&self, x: &[f64], p: f64, h: f64) -> Result<EquilibriumState, CalculationError> {
        self.ph.fetch_add(1, Ordering::Relaxed);
        self.inner.ph(x, p, h)
    }
    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        self.inner.cubic()
    }
    fn transport(&self, phase: &EquilibriumPhase) -> Result<TransportProperties, CalculationError> {
        self.transport.fetch_add(1, Ordering::Relaxed);
        self.inner.transport(phase)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let case_name = args.next();
    if let Some("property-grid" | "phase-envelope") = case_name.as_deref() {
        return property_sweep(case_name.as_deref() == Some("phase-envelope"), args);
    }
    let mut project = match case_name.as_deref() {
        Some("recycle") => case(true),
        Some("acyclic") => case(false),
        Some("a8") => {
            flowsheet_project::demonstration(CubicVariantChoice::PengRobinsonBostonMathias)
        }
        Some("distillation") => solver_cases::distillation(6),
        Some("distillation-long") => solver_cases::distillation(MAX_DISTILLATION_INTERNAL_STAGES),
        Some("distillation-recycle") => solver_cases::distillation_recycle(),
        Some("rate-based") => solver_cases::rate_based(),
        _ => {
            return Err(
                "expected recycle, acyclic, a8, distillation, distillation-long, distillation-recycle, rate-based, property-grid, or phase-envelope"
                    .into(),
            );
        }
    };
    project.recycle_solver = match std::env::var("RECYCLE_BENCHMARK_METHOD").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("wegstein") => RecycleSolver::Wegstein,
        Ok("broyden") => RecycleSolver::Broyden,
        Ok("direct_substitution") => RecycleSolver::DirectSubstitution,
        _ => {
            return Err(
                "RECYCLE_BENCHMARK_METHOD expects wegstein, broyden or direct_substitution".into(),
            );
        }
    };
    let options = RecycleOptions {
        method: project.recycle_solver.method(),
        ..RecycleOptions::default()
    };
    let package = project.package.prepare()?;
    let solve = || {
        solve_project(&project, &package, |_| ControlFlow::Continue(()), 0)
            .map_err(|error| error.message)
    };
    match args.next().as_deref() {
        Some("report") => println!("{}", serde_json::to_string_pretty(&solve()?)?),
        Some("work") => {
            if !matches!(case_name.as_deref(), Some("recycle" | "acyclic")) {
                return Err("use performance for the A8 and column cases".into());
            }
            let counted = Counted {
                inner: package.package(),
                tp: 0.into(),
                ph: 0.into(),
                transport: 0.into(),
            };
            let mut visits = 0;
            let report = project.flowsheet.solve_network_with_recycle_options(
                &counted,
                &project.feed_compositions().map_err(|e| format!("{e:?}"))?,
                options,
                |_| {
                    visits += 1;
                    ControlFlow::Continue(())
                },
            )?;
            println!(
                "passes={} visits={visits} tp={} ph={} transport={}",
                report.recycle.map_or(1, |r| r.iterations),
                counted.tp.into_inner(),
                counted.ph.into_inner(),
                counted.transport.into_inner(),
            );
        }
        Some("performance") => {
            let report = project.flowsheet.solve_network_with_recycle_options(
                package.package(),
                &project.feed_compositions().map_err(|e| format!("{e:?}"))?,
                options,
                |_| ControlFlow::Continue(()),
            )?;
            println!("{:?}", report.recycle);
            println!("{:#?}", report.performance.work);
            println!("total={:.6} s", report.performance.elapsed.as_secs_f64());
            for (id, timing) in &report.performance.units {
                let name = &project.flowsheet.unit(*id).unwrap().name;
                println!(
                    "{name}: {} executions, {:.6} s",
                    timing.executions,
                    timing.elapsed.as_secs_f64()
                );
            }
            for pass in &report.performance.recycle_passes {
                println!(
                    "pass {}: {:.6} s",
                    pass.iteration,
                    pass.elapsed.as_secs_f64()
                );
            }
        }
        Some("time") => {
            let runs: usize = args.next().ok_or("expected number of solves")?.parse()?;
            time(runs, solve)?;
        }
        _ => return Err("expected report, work, performance, or time".into()),
    }
    Ok(())
}

fn time<T, E: Into<Box<dyn std::error::Error>>>(
    runs: usize,
    solve: impl Fn() -> Result<T, E>,
) -> Result<(), Box<dyn std::error::Error>> {
    if runs == 0 {
        return Err("expected at least one solve".into());
    }
    black_box(solve().map_err(Into::into)?);
    let start = Instant::now();
    for _ in 0..runs {
        black_box(solve().map_err(Into::into)?);
    }
    println!("{:.6}", start.elapsed().as_secs_f64() / runs as f64);
    Ok(())
}

fn property_sweep(
    envelope: bool,
    args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let package = PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "Binary property sweep reference",
    )
    .prepare()?;
    if envelope {
        return sweep_command(args, || {
            let trace = package.package().a13_trace(
                &[0.5, 0.5],
                CubicSaturationKind::Bubble,
                2.0,
                21,
                SaturationOptions {
                    minimum_temperature_k: 250.0,
                    maximum_temperature_k: 290.0,
                    ..SaturationOptions::default()
                },
            )?;
            if trace.points.len() != 21
                || !matches!(trace.stop, EnvelopeStop::RequestedRangeComplete)
            {
                return Err(CalculationError::NonConvergence(format!(
                    "incomplete benchmark envelope: {:?}",
                    trace.stop
                )));
            }
            Ok(trace)
        });
    }
    // The desktop's maximum grid size and the conditions in its binary
    // Property analysis reference test. Time the TP kernel of that grid.
    sweep_command(args, || {
        thermo_types::parallel::try_collect(41, |i| {
            let temperature = 0.5_f64.mul_add(i as f64, 250.0);
            package.package().tp(&[0.5, 0.5], temperature, 3e6)
        })
    })
}

fn sweep_command<T: std::fmt::Debug>(
    mut args: impl Iterator<Item = String>,
    solve: impl Fn() -> Result<T, CalculationError>,
) -> Result<(), Box<dyn std::error::Error>> {
    match args.next().as_deref() {
        Some("report") => println!("{:#?}", solve()?),
        Some("performance") => {
            let (result, work) = thermo_types::performance::measure_work(solve);
            result?;
            println!("{work:#?}");
        }
        Some("time") => time(
            args.next().ok_or("expected number of sweeps")?.parse()?,
            solve,
        )?,
        _ => return Err("expected report, performance, or time".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowsheet_project::{BlockSolveSettings, Subflowsheet};

    #[test]
    fn recycle_benchmarks_match_the_flat_solution_when_wrapped_in_blocks() {
        for mut project in [case(true), solver_cases::distillation_recycle()] {
            let package = project.package.prepare().unwrap();
            let flat = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
            let members = project
                .flowsheet
                .units()
                .filter(|u| {
                    matches!(
                        u.kind,
                        UnitKind::Mixer
                            | UnitKind::Splitter
                            | UnitKind::DistillationColumn
                            | UnitKind::RecycleBlock
                    ) || (u.kind == UnitKind::Heater
                        && project.flowsheet.streams().any(|s| {
                            s.to.unit == u.id
                                && project.flowsheet.unit(s.from.unit).unwrap().kind
                                    == UnitKind::Mixer
                        }))
                })
                .map(|u| u.id)
                .collect();
            project.subflowsheets.push(Subflowsheet {
                units: members,
                minimized: false,
                tag: 1,
                name: Some("Benchmark loop".into()),
                parent: None,
                package: None,
                solve_as_block: Some(BlockSolveSettings::default()),
            });
            let block =
                solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
            assert!(block.recycle.is_none());
            assert_eq!(
                block.block_recycles[&1].tears[0].0,
                flat.recycle.unwrap().tears[0].0
            );
            let tolerance = RecycleOptions::default().tolerance;
            let close = |a: f64, b: f64| (a - b).abs() <= tolerance * a.abs().max(b.abs()).max(1.0);
            for (id, a) in flat.streams {
                let b = &block.streams[&id];
                assert!(
                    close(a.molar_flow_mol_s, b.molar_flow_mol_s),
                    "{id} molar flow"
                );
                let (a, b) = (a.state.unwrap(), b.state.as_ref().unwrap());
                assert!(close(a.temperature_k, b.temperature_k), "{id} temperature");
                assert!(close(a.pressure_pa, b.pressure_pa), "{id} pressure");
                assert!(
                    a.mole_fractions
                        .iter()
                        .zip(&b.mole_fractions)
                        .all(|(&x, &y)| (x - y).abs() <= tolerance),
                    "{id} composition"
                );
            }
        }
    }
}
