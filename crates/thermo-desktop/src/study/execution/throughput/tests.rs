use super::*;
use flowsheet_core::UnitKind;
use std::sync::atomic::AtomicUsize;

fn binding<T>(key: T) -> Binding<T> {
    Binding {
        key,
        label: "Throughput test".into(),
    }
}

fn case(train: &str, recipe: &str) -> (Project, Manifest) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/stress-tests/{train}-{recipe}.flowsheet.json"
    ));
    let project = Project::load(&path).unwrap();
    let package = prepare(&project.package, false).unwrap();
    let fs = &project.flowsheet;
    let inputs: Vec<_> = fs
        .units()
        .filter(|u| u.kind == UnitKind::Feed)
        .map(|u| binding(Input::Unit(u.id.0, Field::MolarFlow)))
        .collect();
    let values: Vec<_> = inputs
        .iter()
        .map(|b| input_value(fs, b.key).unwrap())
        .collect();
    let rows = [1.0, 0.25, 2.0]
        .into_iter()
        .map(|k| values.iter().map(|v| Some(v * k)).collect())
        .collect();
    let reactor = fs
        .units()
        .find(|u| u.kind == UnitKind::ConversionReactor)
        .unwrap();
    let set = reactor.spec.reaction_set().unwrap().1.unwrap();
    let reaction = fs.reactions().sets()[&set].reactions[0];
    let (product, component, cooler, recycle) = match train {
        "hydrogen" => (5, "hydrogen", 12, 10),
        "condensate" => (13, "methane", 4, 19),
        "methanol" => (3, "methanol", 11, 10),
        _ => unreachable!(),
    };
    let outputs = vec![
        binding(Output::StreamFraction(product, component.into())),
        binding(Output::StreamFlow(recycle)),
        binding(Output::ReactionExtent(reactor.id.0, reaction.0)),
        binding(Output::Duty(cooler)),
        binding(Output::StreamTemperature(product)),
        binding(Output::StreamPressure(product)),
        binding(Output::StreamFlow(product)),
    ];
    let m = Manifest {
        version: 1,
        captured_at: now(),
        source_project: None,
        provenance: package.provenance().clone(),
        baseline: Baseline::Flowsheet {
            fingerprint: fingerprint(&project, &package),
            revision: fs.revision(),
            input_values: values,
        },
        inputs,
        outputs,
        rows,
        grid: None,
        timeout_seconds: 30,
        workers: 2,
        mode: StudyMode::Independent,
    };
    (project, m)
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn scratch(name: &str) -> Scratch {
    Scratch(std::env::temp_dir().join(format!("throughput-{name}-{}", std::process::id())))
}

#[test]
fn proportional_rows_match_cold_solves_and_rerate_loads() {
    let root = scratch("proportional");
    for train in ["hydrogen", "condensate", "methanol"] {
        for recipe in ["standard", "tight"] {
            let (project, mut m) = case(train, recipe);
            m.rows[0].fill(None);
            if train == "methanol" {
                m.outputs.push(binding(Output::StreamPressure(15)));
            }
            let dir = create_run(&root.0, &m, Some(&project)).unwrap();
            let calls = AtomicUsize::new(0);
            let worker = |i: usize, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                let solved = evaluate_attempt(&m, &m.rows[i], &dir, None, &|| false)?;
                // Exercise the actual JSON reply shape, including flattened Point fields.
                decode(&dir, &serialize_record(&solved)?)
            };
            let summary = run(&dir, &m, &AtomicBool::new(false), &|_| {}, &worker).unwrap();
            assert_eq!(summary.status, RunStatus::Completed);
            let actual = inspect(&dir.join(MANIFEST), &dir).unwrap();
            let expected = if train == "methanol" { 3 } else { 1 };
            assert_eq!(calls.load(Ordering::Relaxed), expected, "{train} {recipe}");
            for (i, row) in m.rows.iter().enumerate() {
                let cold = evaluate(&m, row, &dir, &|| false).unwrap();
                let result = actual.points[i].as_ref().unwrap();
                assert_eq!(result.applied, cold.applied);
                assert_eq!(
                    result.attempts[0].detail.contains("Analytical throughput"),
                    i != 0 && expected == 1
                );
                for (x, y) in result.outputs.iter().zip(&cold.outputs) {
                    let (x, y) = (x.unwrap(), y.unwrap());
                    assert!(
                        (x - y).abs() <= 1e-7 * y.abs().max(1.0),
                        "{train} {recipe} {i}: {x} vs {y}"
                    );
                }
                assert!(result.outputs[1].unwrap() > 0.0 && result.outputs[2].unwrap() > 0.0);
                if train == "condensate" {
                    assert_eq!(-result.outputs[3].unwrap() > 700e3, i == 2);
                }
                if train == "methanol" && i == 2 {
                    assert_ne!(
                        result.outputs[7],
                        actual.points[0].as_ref().unwrap().outputs[7]
                    );
                }
                // Check the cold physical reference including chemical generation.
                let mut reference = project.clone();
                apply_row(&mut reference.flowsheet, &m.inputs, row).unwrap();
                let solved = solve_project(
                    &reference,
                    &prepare(&reference.package, false).unwrap(),
                    |_| ControlFlow::Continue(()),
                    0,
                )
                .unwrap();
                assert!(solved.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
                let reaction = solved
                    .units
                    .values()
                    .find_map(|u| u.reaction.as_ref())
                    .unwrap();
                for (j, generation) in reaction.generation_mol_s.iter().enumerate() {
                    let mut net = *generation;
                    let mut total = 0.0;
                    for edge in reference.flowsheet.material_streams() {
                        let s = &solved.streams[&edge.id];
                        let n = s.molar_flow_mol_s
                            * s.state.as_ref().map_or(0.0, |x| x.mole_fractions[j]);
                        if reference.flowsheet.unit(edge.from.unit).unwrap().kind == UnitKind::Feed
                        {
                            net += n;
                            total += n;
                        }
                        if reference.flowsheet.unit(edge.to.unit).unwrap().kind == UnitKind::Product
                        {
                            net -= n;
                        }
                    }
                    assert!(net.abs() <= 1e-7 * total.max(1.0));
                }
            }
        }
    }
}

#[test]
fn changed_feed_ratios_residuals_and_fixed_specs_require_solves() {
    let root = scratch("controls");
    let (project, mut m) = case("condensate", "standard");
    let dir = create_run(&root.0, &m, Some(&project)).unwrap();
    let e = evaluate_attempt(&m, &m.rows[0], &dir, None, &|| false).unwrap();
    let a = Anchor {
        point: e.point,
        range: e.throughput.unwrap(),
    };
    assert!(a.scaled(&m, 1, Instant::now()).is_some());
    m.rows[1][1] = None;
    assert!(a.scaled(&m, 1, Instant::now()).is_none());
    m.rows[1].fill(Some(0.0));
    assert!(a.scaled(&m, 1, Instant::now()).is_none());
    m.inputs.pop();
    assert!(baseline(&m, &project).is_none());
    m.outputs.push(binding(Output::RecycleResidual));
    assert!(!candidate(&m));
    let mut fixed = project.flowsheet.unit(UnitId(17)).unwrap().spec.clone();
    let UnitSpec::ConversionReactor { extents, .. } = &mut fixed else {
        unreachable!()
    };
    *extents.values_mut().next().unwrap() = ReactionExtent::MolarExtent(Some(1.0));
    assert!(!homogeneous(&fixed));
    assert!(!homogeneous(&UnitSpec::HeatExchange {
        thermal: ThermalSpec::Duty(Some(10.0)),
        pressure_drop_pa: 0.0
    }));
}

#[test]
fn proportional_rows_obey_cancellation_and_the_pinned_baseline() {
    let root = scratch("pin");
    let (project, mut m) = case("hydrogen", "standard");
    m.workers = 1;
    for stop in [true, false] {
        let dir = create_run(&root.0, &m, Some(&project)).unwrap();
        let cancel = AtomicBool::new(false);
        let result = run(
            &dir,
            &m,
            &cancel,
            &|event| {
                if let Event::Point(0, _) = event {
                    if stop {
                        cancel.store(true, Ordering::Release);
                    } else {
                        fs::write(dir.join(BASELINE), b"changed").unwrap();
                    }
                }
            },
            &|i, _| {
                assert_eq!(i, 0);
                evaluate_attempt(&m, &m.rows[i], &dir, None, &|| false)
            },
        );
        if stop {
            assert_eq!(result.unwrap().status, RunStatus::Cancelled);
        } else {
            assert!(result.err().unwrap().contains("snapshot changed"));
        }
        assert!(!point_path(&dir, 1).exists());
    }
}

#[test]
#[ignore = "paired desktop worker benchmark, set STUDY_WORKER_EXE to the release binary"]
fn benchmark_proportional_studies() {
    let exe = PathBuf::from(std::env::var_os("STUDY_WORKER_EXE").unwrap());
    let root = scratch("benchmark");
    for train in ["hydrogen", "condensate"] {
        for recipe in ["standard", "tight"] {
            let (project, mut m) = case(train, recipe);
            let base = m.rows[0].clone();
            m.rows = grid(0.25, 2.0, 100)
                .unwrap()
                .into_iter()
                .map(|r| {
                    base.iter()
                        .map(|x| Some(x.unwrap() * r[0].unwrap()))
                        .collect()
                })
                .collect();
            m.workers = 1;
            let cancel = AtomicBool::new(false);
            let measure = |accelerate| {
                let dir = create_run(&root.0, &m, Some(&project)).unwrap();
                let plan = IndependentPlan::read(&dir).unwrap().unwrap();
                let t = Instant::now();
                let summary = if accelerate {
                    coordinate(&exe, &dir, &m, &cancel, &|_| {}).unwrap()
                } else {
                    schedule(&dir, &m, &cancel, &|_| {}, &|i, n| {
                        Ok(run_attempt(&exe, &dir, plan, i, n, m.timeout_seconds, &cancel)?.point)
                    })
                    .unwrap()
                };
                let elapsed = t.elapsed().as_micros();
                assert_eq!(summary.status, RunStatus::Completed);
                let results = inspect(&dir.join(MANIFEST), &dir).unwrap().points;
                let count = results
                    .iter()
                    .flatten()
                    .filter(|p| p.attempts[0].detail.contains("Analytical throughput"))
                    .count();
                assert_eq!(count, if accelerate { 99 } else { 0 });
                (elapsed, results)
            };
            for first in [false, true] {
                let (a, b) = (measure(first), measure(!first));
                let (cold, scaled) = if first { (b, a) } else { (a, b) };
                let mut worst = 0.0_f64;
                for (x, y) in cold.1.iter().zip(&scaled.1) {
                    let (x, y) = (x.as_ref().unwrap(), y.as_ref().unwrap());
                    assert_eq!(x.applied, y.applied);
                    for (left, right) in x.outputs.iter().zip(&y.outputs) {
                        let (l, r) = (left.unwrap(), right.unwrap());
                        worst = worst.max((l - r).abs() / l.abs().max(1.0));
                    }
                }
                assert!(worst < 1e-7, "{worst}");
                println!(
                    "THROUGHPUT,{train},{recipe},{first},{},{},{worst:e}",
                    cold.0, scaled.0
                );
            }
        }
    }
}
