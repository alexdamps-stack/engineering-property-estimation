#[path = "../examples/support/mod.rs"]
mod support;

use flowsheet_core::units::simple_logical::{
    CalculatorSpec, CutterDestination, SetSource, SetSpec, SetStreamProperty, SetTarget,
    SetTargetField, SimpleLogicalSpec, SpreadsheetCell, SpreadsheetSpec, StreamCutterSpec,
    UserUnitSpec,
};
use flowsheet_core::*;
use property_packages::{
    CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage, TransportProperties,
};
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use thermo_models::CubicVariant;
use thermo_types::{CalculationError, CaloricReference};

fn network(
    variant: CubicVariant,
    fraction: f64,
    scale: f64,
) -> (Flowsheet, CubicPackage, FeedCompositions, StreamId) {
    let (_, pkg, feeds) = support::demonstration(variant, scale);
    let mut fs = Flowsheet::new();
    let feed = fs.add_unit(UnitKind::Feed);
    let mix = fs.add_unit(UnitKind::Mixer);
    let heat = fs.add_unit(UnitKind::Heater);
    let split = fs.add_unit(UnitKind::Splitter);
    let product = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(5e6),
            molar_flow_mol_s: Some(100.0 * scale),
        },
    );
    fs.set_spec(
        heat,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(350.0)),
            pressure_drop_pa: 0.0,
        },
    );
    fs.set_spec(
        split,
        UnitSpec::Splitter {
            fraction_to_first: Some(fraction),
        },
    );
    for (from, fp, to, tp) in [
        (feed, 0, mix, 0),
        (mix, 2, heat, 0),
        (heat, 1, split, 0),
        (split, 2, product, 0),
    ] {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    let tear = fs
        .connect(PortRef::new(split, 1), PortRef::new(mix, 1))
        .unwrap();
    (
        fs,
        pkg,
        [(feed, feeds.values().next().unwrap().clone())].into(),
        tear,
    )
}

fn start(pkg: &CubicPackage, flow: f64, temperature: f64) -> MaterialStream {
    MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: flow,
        state: Some(
            pkg.tp(&[0.88, 0.06, 0.03, 0.02, 0.01], temperature, 5e6)
                .unwrap(),
        ),
    }
}

#[derive(Debug)]
struct CountingPackage {
    inner: CubicPackage,
    tp_calls: AtomicUsize,
    transport_calls: AtomicUsize,
    reject_ph: AtomicBool,
    reject_next_ph: AtomicBool,
    cool_next_ph: AtomicBool,
    rejected_ph_calls: AtomicUsize,
    exploratory_heater: Option<ExploratoryHeater>,
    exploratory_tp_calls: AtomicUsize,
}

#[derive(Debug, Clone, Copy)]
enum ExploratoryHeater {
    AppearClosed,
    KeepTemperature,
    Fail,
}

impl CountingPackage {
    fn new(inner: CubicPackage) -> Self {
        Self {
            inner,
            tp_calls: 0.into(),
            transport_calls: 0.into(),
            reject_ph: false.into(),
            reject_next_ph: false.into(),
            cool_next_ph: false.into(),
            rejected_ph_calls: 0.into(),
            exploratory_heater: None,
            exploratory_tp_calls: 0.into(),
        }
    }

    fn assert_transport_calls(&self, count: usize) {
        assert_eq!(self.transport_calls.load(Ordering::Relaxed), count);
    }
}

impl FlowsheetPackage for CountingPackage {
    fn supports_relaxed_flash(&self) -> bool {
        self.exploratory_heater.is_some()
    }

    fn tp_with_tolerance(
        &self,
        fractions: &[f64],
        temperature: f64,
        pressure: f64,
        tolerance_floor: f64,
    ) -> Result<EquilibriumState, CalculationError> {
        assert_eq!(temperature, 350.0, "the fresh feed is tear invariant");
        assert!(tolerance_floor > 1e-10);
        self.exploratory_tp_calls.fetch_add(1, Ordering::Relaxed);
        match self.exploratory_heater.unwrap() {
            mode @ (ExploratoryHeater::AppearClosed | ExploratoryHeater::KeepTemperature) => {
                let t = if matches!(mode, ExploratoryHeater::AppearClosed) {
                    349.0
                } else {
                    temperature
                };
                let mut state = self.tp(fractions, t, pressure)?;
                state.convergence.max_ln_fugacity_residual = 1e-7;
                Ok(state)
            }
            ExploratoryHeater::Fail => Err(CalculationError::NonConvergence(
                "injected exploratory TP failure".into(),
            )),
        }
    }

    fn identity(&self) -> &Arc<()> {
        self.inner.identity()
    }

    fn component_ids(&self) -> Vec<&str> {
        FlowsheetPackage::component_ids(&self.inner)
    }

    fn temperature_interval(&self) -> [f64; 2] {
        FlowsheetPackage::temperature_interval(&self.inner)
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), CalculationError> {
        self.inner.validate_composition(fractions)
    }

    fn tp(&self, fractions: &[f64], t: f64, p: f64) -> Result<EquilibriumState, CalculationError> {
        self.tp_calls.fetch_add(1, Ordering::Relaxed);
        self.inner.tp(fractions, t, p)
    }

    fn ph(&self, fractions: &[f64], p: f64, h: f64) -> Result<EquilibriumState, CalculationError> {
        if self.reject_next_ph.swap(false, Ordering::Relaxed)
            || self.reject_ph.load(Ordering::Relaxed)
        {
            self.rejected_ph_calls.fetch_add(1, Ordering::Relaxed);
            return Err(CalculationError::NonConvergence(
                "injected PH failure".into(),
            ));
        }
        if self.cool_next_ph.swap(false, Ordering::Relaxed) {
            return self.inner.tp(fractions, 250.0, p);
        }
        self.inner.ph(fractions, p, h)
    }

    fn cubic(&self) -> Result<&CubicPackage, CalculationError> {
        Ok(&self.inner)
    }

    fn stream_cutter_basis(&self) -> Option<(CubicVariant, CaloricReference)> {
        self.inner.stream_cutter_basis()
    }

    fn transport(&self, phase: &EquilibriumPhase) -> Result<TransportProperties, CalculationError> {
        self.transport_calls.fetch_add(1, Ordering::Relaxed);
        self.inner.transport(phase)
    }
}

#[test]
fn apparent_exploratory_closure_requires_a_new_full_tolerance_pass() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let tears = [(tear, start(&pkg, 100.0, 349.0))].into();
    let mut exploratory = CountingPackage::new(pkg.clone());
    exploratory.exploratory_heater = Some(ExploratoryHeater::AppearClosed);
    let full = CountingPackage::new(pkg);

    for solver in RecycleSolver::ALL {
        let options = RecycleOptions {
            method: solver.method(),
            ..Default::default()
        };
        let solve = |package: &CountingPackage| {
            fs.solve_recycles(package, &feeds, &tears, options, |_| {
                ControlFlow::Continue(())
            })
            .unwrap()
        };
        let baseline = solve(&full);
        let report = solve(&exploratory);
        assert_eq!(
            exploratory.exploratory_tp_calls.swap(0, Ordering::Relaxed),
            1
        );
        assert_eq!(report.performance.work.recycle_passes, 3);
        assert_eq!(baseline.performance.work.recycle_passes, 2);
        let convergence = report.recycle.as_ref().unwrap();
        assert_eq!(convergence.iterations, 3);
        assert!(convergence.max_scaled_residual <= options.tolerance);
        assert_eq!(
            report.streams[&tear].state.as_ref().unwrap().temperature_k,
            350.0
        );
        assert!(
            report
                .streams
                .values()
                .filter_map(|s| s.state.as_ref())
                .all(|state| { state.convergence.max_ln_fugacity_residual <= 1e-10 })
        );
        let feed = *feeds.keys().next().unwrap();
        assert_eq!(report.performance.units[&feed].executions, 1);
        check_recycle_solution(&report, &baseline);
    }
}

#[test]
fn full_pass_refreshes_a_relaxed_tear_before_a_splitter_forwards_it() {
    let (mut fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let original_tear = fs.disconnect(tear).unwrap();
    let splitter = fs.add_unit(UnitKind::Splitter);
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.5),
        },
    );
    let tear = fs
        .connect(original_tear.from, PortRef::new(splitter, 0))
        .unwrap();
    fs.connect(PortRef::new(splitter, 1), original_tear.to)
        .unwrap();
    let product = fs.add_unit(UnitKind::Product);
    let product = fs
        .connect(PortRef::new(splitter, 2), PortRef::new(product, 0))
        .unwrap();

    let mut package = CountingPackage::new(pkg.clone());
    package.exploratory_heater = Some(ExploratoryHeater::KeepTemperature);
    let report = fs
        .solve_recycles(
            &package,
            &feeds,
            &[(tear, start(&pkg, 200.0 / 3.0, 349.0))].into(),
            RecycleOptions {
                method: RecycleMethod::DirectSubstitution,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    assert_eq!(package.exploratory_tp_calls.load(Ordering::Relaxed), 2);
    assert_eq!(report.recycle.as_ref().unwrap().iterations, 3);
    let state = report.streams[&product].state.as_ref().unwrap();
    assert!((state.temperature_k - 350.0).abs() <= 2e-6);
    assert!(state.convergence.max_ln_fugacity_residual <= 1e-10);
}

#[test]
fn failed_exploratory_pass_retries_with_the_full_tolerance_map() {
    let (fs, pkg, feeds, _) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let mut exploratory = CountingPackage::new(pkg.clone());
    exploratory.exploratory_heater = Some(ExploratoryHeater::Fail);
    let baseline = fs
        .solve_network(&CountingPackage::new(pkg), &feeds)
        .unwrap();
    let report = fs.solve_network(&exploratory, &feeds).unwrap();
    assert_eq!(exploratory.exploratory_tp_calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        report.performance.work.recycle_passes,
        baseline.performance.work.recycle_passes + 1
    );
    check_recycle_solution(&report, &baseline);
}

#[test]
fn reuse_preserves_energy_writers_and_tear_driven_logical_branches() {
    let (mut fs, inner, mut feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let mixer = fs.stream(tear).unwrap().to.unit;
    let fresh = fs
        .disconnect(fs.stream_at(PortRef::new(mixer, 0)).unwrap().id)
        .unwrap();
    let loop_heater = fs.units().find(|u| u.kind == UnitKind::Heater).unwrap().id;
    let loop_product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let loop_outlet = fs
        .disconnect(fs.stream_at(PortRef::new(loop_product, 0)).unwrap().id)
        .unwrap();
    let cooler = fs.add_unit(UnitKind::Cooler);
    let sink = fs.add_unit(UnitKind::EnergySink);
    let first = fs.add_unit(UnitKind::Heater);
    let second = fs.add_unit(UnitKind::Heater);
    let side_feed = fs.add_unit(UnitKind::Feed);
    let virtual_stream = fs.add_unit(UnitKind::VirtualStream);
    let side_heater = fs.add_unit(UnitKind::Heater);
    let side_product = fs.add_unit(UnitKind::Product);
    let set = fs.add_unit(UnitKind::Set);
    let calculator = fs.add_unit(UnitKind::UserUnit);
    let connect = |fs: &mut Flowsheet, from, out, to, inlet| {
        fs.connect(PortRef::new(from, out), PortRef::new(to, inlet))
            .unwrap()
    };
    let source = |fs: &mut Flowsheet, heater, duty| {
        let id = fs.add_unit(UnitKind::EnergySource);
        fs.set_spec(id, UnitSpec::EnergySource { duty });
        connect(fs, id, 0, heater, 2)
    };
    for (heater, thermal) in [
        (first, ThermalSpec::EnergyStream),
        (second, ThermalSpec::OutletTemperature(Some(338.0))),
        (side_heater, ThermalSpec::Duty(None)),
    ] {
        fs.set_spec(
            heater,
            UnitSpec::HeatExchange {
                thermal,
                pressure_drop_pa: 0.0,
            },
        );
    }
    let q1 = source(&mut fs, first, EnergySourceDuty::Specified(Some(500.0)));
    let q2 = source(&mut fs, second, EnergySourceDuty::Calculated);
    let q_loop = source(&mut fs, loop_heater, EnergySourceDuty::Calculated);
    let q_side = source(&mut fs, side_heater, EnergySourceDuty::Calculated);
    fs.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(344.0)),
            pressure_drop_pa: 0.0,
        },
    );
    fs.connect(loop_outlet.from, PortRef::new(cooler, 0))
        .unwrap();
    fs.connect(PortRef::new(cooler, 1), loop_outlet.to).unwrap();
    let q_removed = connect(&mut fs, cooler, 2, sink, 0);
    connect(&mut fs, fresh.from.unit, 0, first, 0);
    connect(&mut fs, first, 1, second, 0);
    connect(&mut fs, second, 1, mixer, 0);
    fs.set_spec(
        side_feed,
        UnitSpec::Feed {
            temperature_k: Some(305.0),
            pressure_pa: Some(5e6),
            molar_flow_mol_s: None,
        },
    );
    feeds.insert(side_feed, feeds[&fresh.from.unit].clone());
    connect(&mut fs, side_feed, 0, virtual_stream, 0);
    let side_inlet = connect(&mut fs, virtual_stream, 1, side_heater, 0);
    connect(&mut fs, side_heater, 1, side_product, 0);
    fs.set_spec(
        set,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
            source: Some(SetSource::MaterialStream {
                stream: tear,
                property: SetStreamProperty::MolarFlow,
            }),
            target: Some(SetTarget {
                unit: side_feed,
                field: SetTargetField::MolarFlow,
            }),
        })),
    );
    let a1 = "A1".parse().unwrap();
    let a2 = "A2".parse().unwrap();
    fs.set_spec(
        calculator,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Calculator(
            CalculatorSpec {
                sheet: SpreadsheetSpec {
                    cells: [
                        (
                            a1,
                            SpreadsheetCell::Energy {
                                stream: Some(q_loop),
                            },
                        ),
                        (a2, SpreadsheetCell::Formula("A1/2".into())),
                    ]
                    .into(),
                },
                outputs: [(
                    a2,
                    SetTarget {
                        unit: side_heater,
                        field: SetTargetField::Duty,
                    },
                )]
                .into(),
            },
        ))),
    );
    let package = CountingPackage::new(inner);
    let mut visits = Vec::new();
    let report = fs
        .solve_network_with_progress(&package, &feeds, |step| {
            visits.push(step);
            ControlFlow::Continue(())
        })
        .unwrap();
    let passes = report.recycle.as_ref().unwrap().iterations;
    assert!(passes > 2);
    assert_eq!(report.order.len(), fs.units().count());
    assert_eq!(
        visits[0],
        SolveProgress {
            iteration: 0,
            completed: 0,
            total: report.order.len(),
            unit: mixer,
        },
    );
    let visits = &visits[1..];
    for (i, step) in visits.iter().enumerate() {
        let completed = i % report.order.len();
        assert_eq!(
            (step.iteration, step.completed, step.total, step.unit),
            (
                i / report.order.len() + 1,
                completed,
                report.order.len(),
                report.order[completed]
            )
        );
    }
    assert_eq!(visits.len(), passes * report.order.len());
    assert_eq!(package.tp_calls.load(Ordering::Relaxed), 3 * passes + 2);
    let performance = &report.performance;
    assert_eq!(performance.work.tp_requests, (3 * passes + 2) as u64);
    assert!(performance.work.tp_samples > performance.work.tp_requests);
    assert_eq!(performance.work.recycle_passes, passes as u64);
    assert_eq!(performance.units[&mixer].executions, passes as u64);
    assert_eq!(performance.units[&side_feed].executions, passes as u64);
    assert_eq!(performance.units[&fresh.from.unit].executions, 1);
    assert!(
        performance
            .recycle_passes
            .iter()
            .map(|pass| pass.iteration)
            .eq(1..=passes)
    );
    assert!(
        performance
            .recycle_passes
            .iter()
            .map(|pass| pass.elapsed)
            .sum::<std::time::Duration>()
            <= performance.elapsed
    );
    assert_eq!(report.energy_streams[&q1].duty_w, 500.0);
    assert_eq!(
        report.energy_streams[&q2].duty_w.to_bits(),
        report.units[&second].duty_w.to_bits()
    );
    assert_eq!(
        report.energy_streams[&q_removed].duty_w.to_bits(),
        (-report.units[&cooler].duty_w).to_bits()
    );
    assert_eq!(
        report.streams[&tear].molar_flow_mol_s.to_bits(),
        report.streams[&side_inlet].molar_flow_mol_s.to_bits()
    );
    let expected = (report.energy_streams[&q_loop].duty_w / 2.0).to_bits();
    assert_eq!(report.energy_streams[&q_side].duty_w.to_bits(), expected);
    assert_eq!(report.units[&side_heater].duty_w.to_bits(), expected);
    assert_eq!(
        report.units[&calculator].spreadsheet.as_ref().unwrap()[&a2]
            .as_ref()
            .unwrap()
            .to_bits(),
        expected
    );
    assert!(
        report.units[&side_heater]
            .balance
            .as_ref()
            .unwrap()
            .scaled_energy_residual
            .abs()
            <= 2e-9
    );
    let mut phases = report
        .streams
        .values()
        .filter_map(|s| s.state.as_ref())
        .flat_map(|s| &s.phases);
    package.assert_transport_calls(phases.clone().count());
    assert!(phases.all(|p| p.state.transport.is_some()));

    package.transport_calls.store(0, Ordering::Relaxed);
    let failure = fs
        .solve_network_with_progress(&package, &feeds, |step| {
            if step.iteration == 2 && step.unit == first {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_err();
    assert!(failure.cancelled);
    package.assert_transport_calls(0);
}

#[test]
fn deferred_transport_uses_the_package_on_each_side_of_a_cutter() {
    let (mut fs, pr, feeds) = support::demonstration(CubicVariant::PengRobinson, 1.0);
    let (_, alternate, _) = support::demonstration(CubicVariant::PengRobinsonBostonMathias, 1.0);
    let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let before = fs
        .disconnect(fs.stream_at(PortRef::new(product, 0)).unwrap().id)
        .unwrap();
    let cutter = fs.add_unit(UnitKind::StreamCutter);
    fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Alternate),
        })),
    );
    fs.connect(before.from, PortRef::new(cutter, 0)).unwrap();
    fs.connect(PortRef::new(cutter, 1), before.to).unwrap();
    let pr = CountingPackage::new(pr);
    let alternate = CountingPackage::new(alternate);
    let report = fs
        .solve_with_stream_cutters(&pr, &alternate, &feeds, |_| ControlFlow::Continue(()))
        .unwrap();
    let mut count = [0; 2];
    for (id, stream) in &report.streams {
        let Some(state) = &stream.state else { continue };
        let source = fs.stream(*id).unwrap().from.unit;
        count[usize::from(report.unit_uses_alternate_package(source))] += state.phases.len();
        assert!(state.phases.iter().all(|p| p.state.transport.is_some()));
    }
    assert!(count[0] > 1 && count[1] == 1);
    pr.assert_transport_calls(count[0]);
    alternate.assert_transport_calls(count[1]);
}

#[test]
fn cancellation_between_initial_tear_flashes_stops_the_second_tp() {
    let (mut fs, inner, feeds, recycle) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let mixer = fs.stream(recycle).unwrap().to.unit;
    let circulation = fs
        .disconnect(fs.stream_at(PortRef::new(mixer, 2)).unwrap().id)
        .unwrap();
    let blocks = [
        fs.add_unit(UnitKind::RecycleBlock),
        fs.add_unit(UnitKind::RecycleBlock),
    ];
    fs.connect(circulation.from, PortRef::new(blocks[0], 0))
        .unwrap();
    let first = fs
        .connect(PortRef::new(blocks[0], 1), PortRef::new(blocks[1], 0))
        .unwrap();
    let second = fs
        .connect(PortRef::new(blocks[1], 1), circulation.to)
        .unwrap();
    assert_eq!(fs.automatic_tears(), [first, second].into());

    let package = CountingPackage::new(inner);
    let error = fs
        .solve_network_with_progress(&package, &feeds, |step| {
            if package.tp_calls.load(Ordering::Relaxed) == 0 {
                ControlFlow::Continue(())
            } else {
                assert_eq!(step.unit, circulation.to.unit);
                assert_eq!(step.iteration, 0);
                ControlFlow::Break(())
            }
        })
        .unwrap_err();
    assert!(error.cancelled);
    assert_eq!(package.tp_calls.load(Ordering::Relaxed), 1);
}

#[test]
fn recycle_block_selects_its_outlet_before_automatic_tears() {
    let (mut fs, pkg, feeds, automatic_tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let mix = fs.stream(automatic_tear).unwrap().to.unit;
    let circulation = fs
        .disconnect(fs.stream_at(PortRef::new(mix, 2)).unwrap().id)
        .unwrap();
    let block = fs.add_unit(UnitKind::RecycleBlock);
    let inlet = fs
        .connect(circulation.from, PortRef::new(block, 0))
        .unwrap();
    let outlet = fs.connect(PortRef::new(block, 1), circulation.to).unwrap();

    assert_eq!(fs.automatic_tears(), [outlet].into());
    assert!(fs.solve(&pkg, &feeds).is_err());
    let report = fs.solve_network(&pkg, &feeds).unwrap();
    let closure = report.recycle.unwrap();
    assert_eq!(
        closure.tear_residuals.keys().copied().collect::<Vec<_>>(),
        [outlet]
    );
    assert!(closure.max_scaled_residual <= 1e-10);
    assert!((report.streams[&outlet].molar_flow_mol_s - 200.0).abs() < 1e-7);
    let heater_duty = report.units[&circulation.to.unit].duty_w;
    let expected_duty =
        start(&pkg, 100.0, 350.0).enthalpy_flow_w() - start(&pkg, 100.0, 330.0).enthalpy_flow_w();
    assert!((heater_duty / expected_duty - 1.0).abs() < 2e-8);
    assert_eq!(
        report.streams[&inlet].molar_flow_mol_s,
        report.streams[&outlet].molar_flow_mol_s
    );
    assert_eq!(
        report.streams[&inlet].state.as_ref().unwrap().temperature_k,
        report.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
    );
    assert_eq!(report.units[&block].duty_w, 0.0);
    let balance = report.units[&block].balance.as_ref().unwrap();
    assert_eq!(balance.max_scaled_component_residual, 0.0);
    assert_eq!(balance.scaled_energy_residual, 0.0);
}

#[test]
fn recycle_blocks_preserve_automatic_tears_and_pass_through_outside_loops() {
    let (mut fs, pkg, feeds, automatic_tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let product = fs
        .units()
        .find(|unit| unit.kind == UnitKind::Product)
        .unwrap()
        .id;
    let product_stream = fs
        .disconnect(fs.stream_at(PortRef::new(product, 0)).unwrap().id)
        .unwrap();
    let downstream = fs.add_unit(UnitKind::RecycleBlock);
    let inlet = fs
        .connect(product_stream.from, PortRef::new(downstream, 0))
        .unwrap();
    let outlet = fs
        .connect(PortRef::new(downstream, 1), product_stream.to)
        .unwrap();

    assert_eq!(fs.automatic_tears(), [automatic_tear].into());
    let report = fs.solve_network(&pkg, &feeds).unwrap();
    assert_eq!(
        report.streams[&inlet].molar_flow_mol_s,
        report.streams[&outlet].molar_flow_mol_s
    );

    // Supply a second loop from the first loop's product path.
    let second_mix = fs.add_unit(UnitKind::Mixer);
    let second_split = fs.add_unit(UnitKind::Splitter);
    let block = fs.add_unit(UnitKind::RecycleBlock);
    fs.set_spec(
        second_split,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.5),
        },
    );
    fs.disconnect(outlet);
    fs.connect(PortRef::new(downstream, 1), PortRef::new(second_mix, 0))
        .unwrap();
    fs.connect(PortRef::new(second_mix, 2), PortRef::new(second_split, 0))
        .unwrap();
    fs.connect(PortRef::new(second_split, 1), PortRef::new(block, 0))
        .unwrap();
    let explicit = fs
        .connect(PortRef::new(block, 1), PortRef::new(second_mix, 1))
        .unwrap();
    let product_stream = fs
        .connect(PortRef::new(second_split, 2), PortRef::new(product, 0))
        .unwrap();
    assert_eq!(fs.automatic_tears(), [automatic_tear, explicit].into());
    let report = fs.solve_network(&pkg, &feeds).unwrap();
    assert!((report.streams[&product_stream].molar_flow_mol_s - 100.0).abs() < 1e-7);
}

/// Feed → exchanger cold side → heater → exchanger hot side → product. The
/// only cycle (exchanger ↔ heater) has no mixer.
fn feed_effluent_exchanger(
    variant: CubicVariant,
    hot_tear_first: bool,
) -> (Flowsheet, CubicPackage, FeedCompositions, [UnitId; 4]) {
    let (_, pkg, feeds) = support::demonstration(variant, 1.0);
    let mut fs = Flowsheet::new();
    let feed = fs.add_unit(UnitKind::Feed);
    let ex = fs.add_unit(UnitKind::HeatExchanger);
    let heat = fs.add_unit(UnitKind::Heater);
    let product = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(5e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    fs.set_spec(
        ex,
        UnitSpec::HeatExchanger {
            thermal: ExchangerSpec::HotOutletTemperature(Some(345.0)),
            hot_pressure_drop_pa: 0.0,
            cold_pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    fs.set_spec(
        heat,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(380.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let mut edges = [
        (feed, 0, ex, 1),
        (ex, 3, heat, 0),
        (heat, 1, ex, 0),
        (ex, 2, product, 0),
    ];
    if hot_tear_first {
        edges.swap(1, 2);
    }
    for (from, fp, to, tp) in edges {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    (
        fs,
        pkg,
        [(feed, feeds.values().next().unwrap().clone())].into(),
        [feed, ex, heat, product],
    )
}

#[test]
fn feed_effluent_exchanger_loop_without_a_mixer_converges() {
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        for hot_tear_first in [false, true] {
            let (fs, pkg, feeds, [_, ex, heat, product]) =
                feed_effluent_exchanger(variant, hot_tear_first);
            let tears = fs.automatic_tears();
            assert_eq!(tears.len(), 1);
            let tear = *tears.first().unwrap();
            assert_eq!(
                fs.stream(tear).unwrap().to.unit,
                if hot_tear_first { ex } else { heat }
            );
            assert_ne!(
                fs.unit(fs.stream(tear).unwrap().to.unit).unwrap().kind,
                UnitKind::Mixer
            );
            let automatic = fs.solve_network(&pkg, &feeds).unwrap();
            // Starting the tear empty relies on zero-flow pass-through instead.
            let empty = fs
                .solve_recycles(
                    &pkg,
                    &feeds,
                    &[(tear, start(&pkg, 0.0, 330.0))].into(),
                    RecycleOptions::default(),
                    |_| ControlFlow::Continue(()),
                )
                .unwrap();
            let inlet = start(&pkg, 100.0, 330.0);
            let hot_out = start(&pkg, 100.0, 345.0);
            let heater_out = start(&pkg, 100.0, 380.0);
            for report in [&automatic, &empty] {
                let closure = report.recycle.as_ref().unwrap();
                assert!(closure.max_scaled_residual <= 1e-10);
                let out = &report.streams[&fs.stream_at(PortRef::new(product, 0)).unwrap().id];
                assert!((out.molar_flow_mol_s / 100.0 - 1.0).abs() < 1e-12);
                assert!((out.state.as_ref().unwrap().temperature_k - 345.0).abs() < 2e-6);
                // Overall energy: the heater supplies what the product carries out.
                let expected = hot_out.enthalpy_flow_w() - inlet.enthalpy_flow_w();
                assert!((report.units[&heat].duty_w / expected - 1.0).abs() < 2e-8);
                let transferred = report.units[&ex].transferred_duty_w.unwrap();
                let released = heater_out.enthalpy_flow_w() - hot_out.enthalpy_flow_w();
                assert!((transferred / released - 1.0).abs() < 2e-8);
                for u in report.units.values() {
                    assert!(u.warnings.is_empty(), "{:?}", u.warnings);
                    if let Some(b) = &u.balance {
                        assert!(b.max_scaled_component_residual <= 1e-8);
                        assert!(b.scaled_energy_residual.abs() <= 2e-9);
                    }
                }
            }
            assert!(
                automatic.recycle.as_ref().unwrap().iterations
                    <= empty.recycle.as_ref().unwrap().iterations
            );
        }
    }
}

#[test]
fn broyden_closes_a_heat_integration_loop() {
    let (mut fs, pkg, feeds, [feed, ex, heat, _]) =
        feed_effluent_exchanger(CubicVariant::PengRobinsonBostonMathias, true);
    let tear = *fs.automatic_tears().first().unwrap();
    let splitter = fs.add_unit(UnitKind::Splitter);
    let mixer = fs.add_unit(UnitKind::Mixer);
    for port in [PortRef::new(feed, 0), PortRef::new(ex, 3)] {
        fs.disconnect(fs.stream_at(port).unwrap().id);
    }
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.5),
        },
    );
    for (from, fp, to, tp) in [
        (feed, 0, splitter, 0),
        (splitter, 1, ex, 1),
        (splitter, 2, mixer, 0),
        (ex, 3, mixer, 1),
        (mixer, 2, heat, 0),
    ] {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    fs.set_spec(
        ex,
        UnitSpec::HeatExchanger {
            thermal: ExchangerSpec::HotEndApproach(Some(20.0)),
            hot_pressure_drop_pa: 0.0,
            cold_pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    // Half of the feed is preheated. A fixed heater duty gives a 380 K hot
    // inlet when the preheated branch leaves the exchanger at 360 K.
    let duty = start(&pkg, 100.0, 380.0).enthalpy_flow_w()
        - start(&pkg, 50.0, 360.0).enthalpy_flow_w()
        - start(&pkg, 50.0, 330.0).enthalpy_flow_w();
    fs.set_spec(
        heat,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(duty)),
            pressure_drop_pa: 0.0,
        },
    );
    let guesses = [(tear, start(&pkg, 100.0, 370.0))].into();
    let solve = |method| {
        fs.solve_recycles(
            &pkg,
            &feeds,
            &guesses,
            RecycleOptions {
                method,
                tolerance: 2.5e-11,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap()
    };
    let baseline = solve(RecycleMethod::BOUNDED_WEGSTEIN);
    let candidate = solve(RecycleMethod::Broyden);
    check_recycle_solution(&candidate, &baseline);
    eprintln!(
        "Heat integration pass counts, Wegstein {} / Broyden {}",
        baseline.performance.work.recycle_passes, candidate.performance.work.recycle_passes
    );
}

#[test]
fn exchanger_sides_do_not_create_a_material_feed_for_a_closed_loop() {
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        for reverse_connections in [false, true] {
            for loop_side in [0, 1] {
                let (_, pkg, initial_feeds) = support::demonstration(variant, 1.0);
                let mut fs = Flowsheet::new();
                let feed = fs.add_unit(UnitKind::Feed);
                let hx = fs.add_unit(UnitKind::HeatExchanger);
                let heater = fs.add_unit(UnitKind::Heater);
                let product = fs.add_unit(UnitKind::Product);
                fs.set_spec(
                    feed,
                    UnitSpec::Feed {
                        temperature_k: Some(if loop_side == 0 { 330.0 } else { 360.0 }),
                        pressure_pa: Some(5e6),
                        molar_flow_mol_s: Some(10.0),
                    },
                );
                fs.set_spec(
                    hx,
                    UnitSpec::HeatExchanger {
                        thermal: ExchangerSpec::Duty(Some(0.0)),
                        hot_pressure_drop_pa: 0.0,
                        cold_pressure_drop_pa: 0.0,
                        sizing: None,
                    },
                );
                fs.set_spec(
                    heater,
                    UnitSpec::HeatExchange {
                        thermal: ThermalSpec::OutletTemperature(Some(350.0)),
                        pressure_drop_pa: 0.0,
                    },
                );
                let flowing_side = 1 - loop_side;
                let mut edges = vec![
                    (feed, 0, hx, flowing_side),
                    (hx, flowing_side + 2, product, 0),
                    (hx, loop_side + 2, heater, 0),
                    (heater, 1, hx, loop_side),
                ];
                if reverse_connections {
                    edges.reverse();
                }
                for (from, fp, to, tp) in edges {
                    fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
                        .unwrap();
                }
                let feeds = [(feed, initial_feeds.values().next().unwrap().clone())].into();
                let error = fs.solve_network(&pkg, &feeds).unwrap_err();
                assert!(
                    error.message.contains("materially reachable feed"),
                    "{}",
                    error.message
                );
                assert!(error.message.contains("explicit tear states"));
                // A closed material loop can be solved only when the caller
                // supplies its independent circulation flow and starting state.
                let tear = *fs.automatic_tears().first().unwrap();
                let explicit = [(tear, start(&pkg, 7.0, 350.0))].into();
                let report = fs
                    .solve_recycles(&pkg, &feeds, &explicit, RecycleOptions::default(), |_| {
                        ControlFlow::Continue(())
                    })
                    .unwrap();
                let loop_stream = fs.stream_at(PortRef::new(hx, loop_side + 2)).unwrap().id;
                assert!((report.streams[&loop_stream].molar_flow_mol_s - 7.0).abs() < 1e-10);

                fs.set_spec(
                    hx,
                    UnitSpec::HeatExchanger {
                        thermal: ExchangerSpec::Duty(Some(1000.0)),
                        hot_pressure_drop_pa: 0.0,
                        cold_pressure_drop_pa: 0.0,
                        sizing: None,
                    },
                );
                let empty = [(tear, start(&pkg, 0.0, 350.0))].into();
                let error = fs
                    .solve_recycles(&pkg, &feeds, &empty, RecycleOptions::default(), |_| {
                        ControlFlow::Continue(())
                    })
                    .unwrap_err();
                assert_eq!(error.unit, Some(hx));
                assert!(
                    error
                        .message
                        .contains("positive inlet flow on both exchanger sides")
                );
            }
        }
    }
}

#[test]
fn recycle_matches_analytic_flow_component_and_energy_solution_reproducibly() {
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        for scale in [0.01, 1.0, 100.0] {
            let (fs, pkg, feeds, tear) = network(variant, 0.5, scale);
            let run = || {
                fs.solve_network_with_progress(&pkg, &feeds, |_| ControlFlow::Continue(()))
                    .unwrap()
            };
            let report = run();
            let repeat = run();
            let closure = report.recycle.as_ref().unwrap();
            assert_eq!(closure.iterations, repeat.recycle.unwrap().iterations);
            assert!(closure.max_scaled_residual <= 1e-10);
            assert_eq!(fs.automatic_tears(), [tear].into());
            assert_eq!(
                report.streams[&tear].molar_flow_mol_s,
                repeat.streams[&tear].molar_flow_mol_s
            );
            assert!(report.is_current(&fs, &feeds, &pkg));
            let n = 100.0 * scale;
            assert!((report.streams[&tear].molar_flow_mol_s / n - 1.0).abs() < 2e-10);
            let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap();
            let stream = &report.streams[&fs.stream_at(PortRef::new(product.id, 0)).unwrap().id];
            assert!((stream.molar_flow_mol_s / n - 1.0).abs() < 2e-10);
            let inlet = start(&pkg, n, 330.0);
            let outlet = start(&pkg, n, 350.0);
            let expected_duty = outlet.enthalpy_flow_w() - inlet.enthalpy_flow_w();
            let duty: f64 = report.units.values().map(|u| u.duty_w).sum();
            assert!((duty / expected_duty - 1.0).abs() < 2e-8);
            for (actual, expected) in stream
                .component_flows_mol_s(5)
                .iter()
                .zip(inlet.component_flows_mol_s(5))
            {
                assert!((actual - expected).abs() <= n * 2e-10);
            }
            for u in report.units.values() {
                if let Some(b) = &u.balance {
                    assert!(b.max_scaled_component_residual <= 1e-8);
                    assert!(b.scaled_energy_residual.abs() <= 2e-9);
                }
            }
        }
    }
}

#[test]
fn wegstein_closes_high_recycle_with_fewer_passes() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinsonBostonMathias, 0.9, 1.0);
    let solve = |method| {
        fs.solve_network_with_recycle_options(
            &pkg,
            &feeds,
            RecycleOptions {
                method,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap()
    };
    let direct = solve(RecycleMethod::DirectSubstitution);
    let accelerated = solve(RecycleMethod::BOUNDED_WEGSTEIN);
    let broyden = solve(RecycleMethod::Broyden);
    eprintln!(
        "High recycle pass counts, Wegstein {} / Broyden {}",
        accelerated.performance.work.recycle_passes, broyden.performance.work.recycle_passes
    );
    assert!(broyden.performance.work.recycle_passes < accelerated.performance.work.recycle_passes);
    // At 90% recycle the fixed-point error can be up to ten times its
    // residual. Solve the comparison reference more tightly.
    let reference = fs
        .solve_network_with_recycle_options(
            &pkg,
            &feeds,
            RecycleOptions {
                tolerance: 1e-11,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    check_recycle_solution(&broyden, &reference);
    let baseline = direct.recycle.as_ref().unwrap();
    let closure = accelerated.recycle.as_ref().unwrap();
    assert_eq!(
        direct.performance.work.recycle_passes,
        baseline.iterations as u64
    );
    assert_eq!(
        accelerated.performance.work.recycle_passes,
        closure.iterations as u64
    );
    assert!(closure.iterations * 5 < baseline.iterations);
    assert!(closure.max_scaled_residual <= 1e-10);
    assert!((accelerated.streams[&tear].molar_flow_mol_s - 900.0).abs() < 2e-6);
    for (id, stream) in &accelerated.streams {
        let expected = &direct.streams[id];
        for (n, reference) in stream
            .component_flows_mol_s(5)
            .into_iter()
            .zip(expected.component_flows_mol_s(5))
        {
            assert!((n - reference).abs() <= 2e-9 * reference.abs().max(1.0));
        }
        assert!(
            (stream.enthalpy_flow_w() - expected.enthalpy_flow_w()).abs()
                <= 2e-9 * expected.thermal_scale_w().max(1.0)
        );
    }
    for unit in accelerated.units.values() {
        if let Some(balance) = &unit.balance {
            assert!(balance.max_scaled_component_residual <= 1e-8);
            assert!(balance.scaled_energy_residual.abs() <= 2e-9);
        }
    }
}

#[test]
fn rejected_wegstein_flash_keeps_the_direct_pass_sequence() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let package = CountingPackage::new(pkg);
    let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let solve = |method| {
        fs.solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method,
                ..Default::default()
            },
            |step| {
                // Product is the final unit and makes no flash request.
                package
                    .reject_ph
                    .store(step.unit == product, Ordering::Relaxed);
                ControlFlow::Continue(())
            },
        )
        .unwrap()
    };
    let direct = solve(RecycleMethod::DirectSubstitution);
    assert_eq!(package.rejected_ph_calls.load(Ordering::Relaxed), 0);
    let attempted = solve(RecycleMethod::BOUNDED_WEGSTEIN);
    assert!(package.rejected_ph_calls.load(Ordering::Relaxed) > 0);
    assert_eq!(
        attempted.recycle.unwrap().iterations,
        direct.recycle.unwrap().iterations
    );
    assert_eq!(
        attempted.streams[&tear].molar_flow_mol_s,
        direct.streams[&tear].molar_flow_mol_s
    );
    assert_eq!(
        attempted.streams[&tear].enthalpy_flow_w(),
        direct.streams[&tear].enthalpy_flow_w()
    );
}

#[test]
fn failed_accelerated_pass_retries_the_direct_iterate() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let package = CountingPackage::new(pkg);
    let mixer = fs.stream(tear).unwrap().to.unit;
    let run = |method| {
        fs.solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method,
                ..Default::default()
            },
            |step| {
                // Reject the mixer's PH request on the first accelerated pass.
                package
                    .reject_ph
                    .store(step.iteration == 4 && step.unit == mixer, Ordering::Relaxed);
                ControlFlow::Continue(())
            },
        )
    };
    assert!(run(RecycleMethod::DirectSubstitution).is_err());
    let fallback = run(RecycleMethod::BOUNDED_WEGSTEIN).unwrap();
    assert_eq!(package.rejected_ph_calls.load(Ordering::Relaxed), 2);
    let direct = fs
        .solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method: RecycleMethod::DirectSubstitution,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    let passes = fallback.recycle.unwrap().iterations;
    assert_eq!(passes, direct.recycle.unwrap().iterations + 1);
    assert_eq!(fallback.performance.work.recycle_passes, passes as u64);
    assert_eq!(
        fallback.streams[&tear].molar_flow_mol_s,
        direct.streams[&tear].molar_flow_mol_s
    );
}

#[test]
fn rejected_broyden_flash_retries_with_wegstein() {
    let (fs, pkg, feeds, _) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let package = CountingPackage::new(pkg);
    let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let baseline = fs.solve_network(&package, &feeds).unwrap();
    let attempted = fs
        .solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method: RecycleMethod::Broyden,
                ..Default::default()
            },
            |step| {
                if step.iteration == 3 && step.unit == product {
                    package.reject_next_ph.store(true, Ordering::Relaxed);
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap();
    assert_eq!(package.rejected_ph_calls.load(Ordering::Relaxed), 1);
    let closure = attempted.recycle.as_ref().unwrap();
    assert_eq!(closure.fallbacks, [RecycleSolver::Wegstein]);
    assert_eq!(closure.solver, RecycleSolver::Wegstein);
    assert_eq!(
        closure.iterations,
        baseline.recycle.as_ref().unwrap().iterations
    );
    check_recycle_solution(&attempted, &baseline);
}

#[test]
fn non_improving_broyden_pass_retries_the_original_wegstein_proposal() {
    let (fs, pkg, feeds, _) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let package = CountingPackage::new(pkg);
    let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let baseline = fs.solve_network(&package, &feeds).unwrap();
    let attempted = fs
        .solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method: RecycleMethod::Broyden,
                ..Default::default()
            },
            |step| {
                if step.iteration == 3 && step.unit == product {
                    // Supply a valid cold state on the first speculative step.
                    // The heater resets the recycle outlet to its specified temperature.
                    package.cool_next_ph.store(true, Ordering::Relaxed);
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap();
    let closure = attempted.recycle.as_ref().unwrap();
    assert_eq!(closure.fallbacks, [RecycleSolver::Wegstein]);
    assert_eq!(closure.solver, RecycleSolver::Wegstein);
    assert_eq!(
        closure.iterations,
        baseline.recycle.as_ref().unwrap().iterations + 1
    );
    check_recycle_solution(&attempted, &baseline);
}

#[test]
fn failed_broyden_and_wegstein_passes_retry_with_direct_substitution() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let package = CountingPackage::new(pkg);
    let mixer = fs.stream(tear).unwrap().to.unit;
    let solve = |method, reject| {
        fs.solve_network_with_recycle_options(
            &package,
            &feeds,
            RecycleOptions {
                method,
                ..Default::default()
            },
            |step| {
                if reject && (4..=5).contains(&step.iteration) && step.unit == mixer {
                    package.reject_next_ph.store(true, Ordering::Relaxed);
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap()
    };
    let direct = solve(RecycleMethod::DirectSubstitution, false);
    let fallback = solve(RecycleMethod::Broyden, true);
    let closure = fallback.recycle.as_ref().unwrap();
    assert_eq!(package.rejected_ph_calls.load(Ordering::Relaxed), 2);
    assert_eq!(
        closure.fallbacks,
        [RecycleSolver::Wegstein, RecycleSolver::DirectSubstitution]
    );
    assert_eq!(closure.solver, RecycleSolver::DirectSubstitution);
    assert_eq!(
        closure.iterations,
        direct.recycle.as_ref().unwrap().iterations + 2
    );
    check_recycle_solution(&fallback, &direct);
}

fn check_recycle_solution(candidate: &Calculation, baseline: &Calculation) {
    let tolerance = RecycleOptions::default().tolerance;
    assert!(candidate.recycle.as_ref().unwrap().max_scaled_residual <= tolerance);
    for (id, actual) in &candidate.streams {
        let expected = &baseline.streams[id];
        let check = |a: f64, b: f64, floor: f64| {
            let scaled = (a - b).abs() / a.abs().max(b.abs()).max(floor);
            assert!(scaled <= tolerance, "{id}: {a} versus {b} ({scaled:e})");
        };
        check(actual.molar_flow_mol_s, expected.molar_flow_mol_s, 1.0);
        check(
            actual.enthalpy_flow_w(),
            expected.enthalpy_flow_w(),
            actual
                .thermal_scale_w()
                .max(expected.thermal_scale_w())
                .max(1.0),
        );
        if actual.molar_flow_mol_s > 0.0 {
            let a = actual.state.as_ref().unwrap();
            let b = expected.state.as_ref().unwrap();
            check(a.temperature_k, b.temperature_k, 1.0);
            check(a.pressure_pa, b.pressure_pa, 1.0);
            for (&x, &y) in a.mole_fractions.iter().zip(&b.mole_fractions) {
                check(x, y, 1.0);
                check(
                    x * actual.molar_flow_mol_s,
                    y * expected.molar_flow_mol_s,
                    1.0,
                );
            }
        }
    }
    for unit in candidate.units.values() {
        if let Some(balance) = &unit.balance {
            assert!(balance.max_scaled_component_residual <= 1e-8);
            assert!(balance.scaled_energy_residual.abs() <= 2e-9);
        }
    }
}

#[test]
fn alternate_initial_flow_temperature_and_composition_reach_the_same_fixed_point() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinsonBostonMathias, 0.5, 1.0);
    for flow in [0.0, 5.0, 500.0] {
        let mut guess = start(&pkg, flow, 300.0);
        guess.state = Some(pkg.tp(&[0.70, 0.15, 0.13, 0.01, 0.01], 300.0, 5e6).unwrap());
        let report = fs
            .solve_recycles(
                &pkg,
                &feeds,
                &[(tear, guess)].into(),
                RecycleOptions::default(),
                |_| ControlFlow::Continue(()),
            )
            .unwrap();
        assert!((report.streams[&tear].molar_flow_mol_s - 100.0).abs() < 2e-8);
        for (x, y) in report.streams[&tear]
            .state
            .as_ref()
            .unwrap()
            .mole_fractions
            .iter()
            .zip([0.88, 0.06, 0.03, 0.02, 0.01])
        {
            assert!((x - y).abs() < 2e-10);
        }
    }
}

#[test]
fn cancellation_on_a_later_pass_and_iteration_exhaustion_return_no_report() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let guesses = [(tear, start(&pkg, 0.0, 330.0))].into();
    let failure = fs
        .solve_recycles(&pkg, &feeds, &guesses, RecycleOptions::default(), |p| {
            if p.iteration == 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_err();
    assert!(failure.cancelled);
    let failure = fs
        .solve_recycles(
            &pkg,
            &feeds,
            &guesses,
            RecycleOptions {
                maximum_iterations: 1,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert!(!failure.cancelled);
    assert!(failure.message.contains("did not converge after 1"));
    assert!(failure.message.contains("residual"));
    // There is no finite solution with positive fresh feed and 100% recycle.
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 1.0, 1.0);
    let failure = fs
        .solve_recycles(
            &pkg,
            &feeds,
            &[(tear, start(&pkg, 0.0, 330.0))].into(),
            RecycleOptions {
                maximum_iterations: 8,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert!(failure.message.contains("did not converge after 8"));
}

#[test]
fn incomplete_tears_bad_guesses_invalid_options_and_missing_inputs_fail() {
    let (mut fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let run = |guesses: &BTreeMap<_, _>, options| {
        fs.solve_recycles(
            &pkg,
            &feeds,
            guesses,
            options,
            |_| ControlFlow::Continue(()),
        )
    };
    assert!(
        run(&BTreeMap::new(), RecycleOptions::default())
            .unwrap_err()
            .message
            .contains("break every")
    );
    assert!(
        run(
            &[(StreamId(999), start(&pkg, 0.0, 330.0))].into(),
            RecycleOptions::default()
        )
        .unwrap_err()
        .message
        .contains("Unknown tear")
    );
    for flow in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            run(
                &[(tear, start(&pkg, flow, 330.0))].into(),
                RecycleOptions::default()
            )
            .is_err()
        );
    }
    for tolerance in [0.0, -1.0, f64::NAN, 1.0] {
        assert!(
            run(
                &[(tear, start(&pkg, 0.0, 330.0))].into(),
                RecycleOptions {
                    tolerance,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    for (q_min, q_max) in [(0.0, -1.0), (-5.0, 1.0), (f64::NEG_INFINITY, 0.0)] {
        let err = run(
            &[(tear, start(&pkg, 0.0, 330.0))].into(),
            RecycleOptions {
                method: RecycleMethod::Wegstein { q_min, q_max },
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.message.contains("Wegstein bounds"));
    }
    assert!(
        run(
            &[(
                tear,
                MaterialStream {
                    particles: Vec::new(),
                    molar_flow_mol_s: 1.0,
                    state: None
                }
            )]
            .into(),
            RecycleOptions::default()
        )
        .is_err()
    );
    fs.disconnect(tear);
    let mut called = false;
    assert!(
        fs.solve_network_with_progress(&pkg, &feeds, |_| {
            called = true;
            ControlFlow::Continue(())
        })
        .is_err()
    );
    assert!(!called);
}

#[test]
fn two_recycles_and_a_large_downstream_chain_converge() {
    let (mut fs, pkg, mut feeds, _) = network(CubicVariant::PengRobinson, 0.5, 1.0);
    let a = fs.add_unit(UnitKind::Feed);
    let m = fs.add_unit(UnitKind::Mixer);
    let s = fs.add_unit(UnitKind::Splitter);
    let p = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        a,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(5e6),
            molar_flow_mol_s: Some(20.0),
        },
    );
    fs.set_spec(
        s,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    feeds.insert(a, feeds.values().next().unwrap().clone());
    for (from, fp, to, tp) in [(a, 0, m, 0), (m, 2, s, 0), (s, 1, m, 1)] {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    let mut from = s;
    let mut port = 2;
    for _ in 0..100 {
        let next = fs.add_unit(UnitKind::Heater);
        fs.set_spec(
            next,
            UnitSpec::HeatExchange {
                thermal: ThermalSpec::OutletTemperature(Some(330.0)),
                pressure_drop_pa: 0.0,
            },
        );
        fs.connect(PortRef::new(from, port), PortRef::new(next, 0))
            .unwrap();
        from = next;
        port = 1;
    }
    fs.connect(PortRef::new(from, port), PortRef::new(p, 0))
        .unwrap();
    assert_eq!(fs.automatic_tears().len(), 2);
    let report = fs
        .solve_network_with_progress(&pkg, &feeds, |_| ControlFlow::Continue(()))
        .unwrap();
    assert_eq!(report.units.len(), 109);
    assert_eq!(report.recycle.unwrap().tear_residuals.len(), 2);
    let product = &report.streams[&fs.stream_at(PortRef::new(p, 0)).unwrap().id];
    assert!((product.molar_flow_mol_s - 20.0).abs() < 1e-8);
}

#[test]
fn interacting_loops_share_units_and_match_the_analytic_solution() {
    let (mut fs, pkg, feeds, _) = network(CubicVariant::PengRobinsonBostonMathias, 0.5, 1.0);
    let mixer = fs.units().find(|u| u.kind == UnitKind::Mixer).unwrap().id;
    let heater = fs.units().find(|u| u.kind == UnitKind::Heater).unwrap().id;
    let splitter = fs
        .units()
        .find(|u| u.kind == UnitKind::Splitter)
        .unwrap()
        .id;
    let product = fs.units().find(|u| u.kind == UnitKind::Product).unwrap().id;
    let a = fs.stream_at(PortRef::new(mixer, 2)).unwrap().id;
    let b = fs.stream_at(PortRef::new(product, 0)).unwrap().id;
    fs.disconnect(a);
    fs.disconnect(b);
    let second_mixer = fs.add_unit(UnitKind::Mixer);
    let second_splitter = fs.add_unit(UnitKind::Splitter);
    fs.set_spec(
        second_splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    for (from, fp, to, tp) in [
        (mixer, 2, second_mixer, 0),
        (second_mixer, 2, heater, 0),
        (splitter, 2, second_splitter, 0),
        (second_splitter, 1, second_mixer, 1),
        (second_splitter, 2, product, 0),
    ] {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    assert_eq!(fs.automatic_tears().len(), 2);
    let report = fs.solve_network(&pkg, &feeds).unwrap();
    let candidate = fs
        .solve_network_with_recycle_options(
            &pkg,
            &feeds,
            RecycleOptions {
                method: RecycleMethod::Broyden,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    check_recycle_solution(&candidate, &report);
    eprintln!(
        "Interacting loops pass counts, Wegstein {} / Broyden {}",
        report.performance.work.recycle_passes, candidate.performance.work.recycle_passes
    );
    let n = report.streams[&fs.stream_at(PortRef::new(heater, 1)).unwrap().id].molar_flow_mol_s;
    assert!((n / (100.0 / 0.375) - 1.0).abs() < 1e-9);
    assert!(
        (report.streams[&fs.stream_at(PortRef::new(product, 0)).unwrap().id].molar_flow_mol_s
            - 100.0)
            .abs()
            < 1e-7
    );
}

#[test]
fn broyden_resolves_two_coupled_recycle_modes_in_fewer_passes() {
    let (_, pkg, feeds) = support::demonstration(CubicVariant::PengRobinsonBostonMathias, 1.0);
    let composition = feeds.values().next().unwrap();
    let mut flowsheet = Flowsheet::new();
    let mut feeds = FeedCompositions::new();
    let mut crossovers = Vec::new();
    for (fresh_flow, recycle_fraction, own_fraction) in [(100.0, 0.92, 0.75), (25.0, 0.85, 0.65)] {
        let feed = flowsheet.add_unit(UnitKind::Feed);
        flowsheet.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(350.0),
                pressure_pa: Some(5e6),
                molar_flow_mol_s: Some(fresh_flow),
            },
        );
        feeds.insert(feed, composition.clone());
        let junction = flowsheet.add_unit(UnitKind::Mixer);
        let mixer = flowsheet.add_unit(UnitKind::Mixer);
        let outlet = flowsheet.add_unit(UnitKind::Splitter);
        let recycle = flowsheet.add_unit(UnitKind::RecycleBlock);
        let branch = flowsheet.add_unit(UnitKind::Splitter);
        let product = flowsheet.add_unit(UnitKind::Product);
        flowsheet.set_spec(
            outlet,
            UnitSpec::Splitter {
                fraction_to_first: Some(recycle_fraction),
            },
        );
        flowsheet.set_spec(
            branch,
            UnitSpec::Splitter {
                fraction_to_first: Some(own_fraction),
            },
        );
        for (from, fp, to, tp) in [
            (feed, 0, mixer, 0),
            (junction, 2, mixer, 1),
            (mixer, 2, outlet, 0),
            (outlet, 1, recycle, 0),
            (outlet, 2, product, 0),
            (recycle, 1, branch, 0),
            (branch, 1, junction, 0),
        ] {
            flowsheet
                .connect(PortRef::new(from, fp), PortRef::new(to, tp))
                .unwrap();
        }
        crossovers.push((branch, junction));
    }
    let [(a_branch, a_junction), (b_branch, b_junction)] = crossovers[..] else {
        unreachable!()
    };
    for (branch, junction) in [(a_branch, b_junction), (b_branch, a_junction)] {
        flowsheet
            .connect(PortRef::new(branch, 2), PortRef::new(junction, 1))
            .unwrap();
    }
    let tears = flowsheet.automatic_tears();
    assert_eq!(tears.len(), 2);
    let guesses = tears
        .into_iter()
        .map(|id| (id, start(&pkg, 100.0, 350.0)))
        .collect();
    let solve = |method| {
        flowsheet
            .solve_recycles(
                &pkg,
                &feeds,
                &guesses,
                RecycleOptions {
                    method,
                    tolerance: 5e-12,
                    ..Default::default()
                },
                |_| ControlFlow::Continue(()),
            )
            .unwrap()
    };
    let wegstein = solve(RecycleMethod::BOUNDED_WEGSTEIN);
    let broyden = solve(RecycleMethod::Broyden);
    eprintln!(
        "Cross-connected recycles, Wegstein {:?} / Broyden {:?}",
        wegstein.performance.work, broyden.performance.work
    );
    assert!(broyden.performance.work.recycle_passes < wegstein.performance.work.recycle_passes);
    assert_eq!(
        broyden.recycle.as_ref().unwrap().solver,
        RecycleSolver::Broyden
    );
    for feed in feeds.keys() {
        assert_eq!(broyden.performance.units[feed].executions, 1);
    }
    check_recycle_solution(&broyden, &wegstein);
}

#[test]
fn automatic_tears_start_with_reordered_units_and_zero_recycle() {
    let (fs, pkg, feeds, _) = network(CubicVariant::PengRobinson, 0.0, 1.0);
    let reorder = |id: UnitId| UnitId(20 - id.0);
    let units = fs.units().cloned().map(|mut u| {
        u.id = reorder(u.id);
        u
    });
    let streams = fs.streams().cloned().map(|mut s| {
        s.from.unit = reorder(s.from.unit);
        s.to.unit = reorder(s.to.unit);
        s
    });
    let mut fs = Flowsheet::restore(units, streams).unwrap();
    let feeds = feeds.into_iter().map(|(id, c)| (reorder(id), c)).collect();
    for fraction in [0.0, 0.5, 0.9] {
        let splitter = fs
            .units()
            .find(|u| u.kind == UnitKind::Splitter)
            .unwrap()
            .id;
        fs.set_spec(
            splitter,
            UnitSpec::Splitter {
                fraction_to_first: Some(fraction),
            },
        );
        let report = fs.solve_network(&pkg, &feeds).unwrap();
        let tear = *fs.automatic_tears().first().unwrap();
        assert_eq!(
            fs.unit(fs.stream(tear).unwrap().to.unit).unwrap().kind,
            UnitKind::Mixer
        );
        assert!(
            (report.streams[&tear].molar_flow_mol_s - 100.0 * fraction / (1.0 - fraction)).abs()
                < 2e-6
        );
    }
}

#[test]
fn small_absolute_tear_changes_cannot_bypass_connected_component_balances() {
    let (fs, pkg, feeds, tear) = network(CubicVariant::PengRobinson, 0.5, 1e-16);
    let guesses = [(tear, start(&pkg, 0.0, 350.0))].into();
    // At this scale the tear differences are below the absolute SI floors
    // almost immediately, while the relative component imbalance is large.
    for method in [
        RecycleMethod::DirectSubstitution,
        RecycleMethod::BOUNDED_WEGSTEIN,
    ] {
        let run = |maximum_iterations| {
            fs.solve_recycles(
                &pkg,
                &feeds,
                &guesses,
                RecycleOptions {
                    method,
                    maximum_iterations,
                    ..Default::default()
                },
                |_| ControlFlow::Continue(()),
            )
        };
        let error = run(2).unwrap_err();
        assert!(error.message.contains("Final connected-stream balance"));
        let report = run(RecycleOptions::default().maximum_iterations).unwrap();
        if matches!(method, RecycleMethod::DirectSubstitution) {
            assert!(report.recycle.as_ref().unwrap().iterations >= 20);
        }
        assert!((report.streams[&tear].molar_flow_mol_s / 1e-14 - 1.0).abs() < 3e-8);
    }
}
