use std::cell::RefCell;

use flowsheet_core::{PortRef, UnitKind};

use super::*;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn captured(mode: &str, on_failure: OnFailure) -> (Scratch, PathBuf, Manifest) {
    let root = Scratch(std::env::temp_dir().join(format!(
        "desktop-study-ordered-{mode}-{on_failure:?}-{}",
        std::process::id()
    )));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/stress-tests/hydrogen-{mode}.flowsheet.json"
    ));
    let mut project = Project::load(&source).unwrap();
    project.results = None;
    let package = prepare(&project.package, false).unwrap();
    let feed = project
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap()
        .id;
    let product = project
        .flowsheet
        .material_streams()
        .find(|stream| stream.name == "Hydrogen product")
        .unwrap()
        .id;
    let recycle = project
        .flowsheet
        .material_streams()
        .find(|stream| stream.name == "Recycle")
        .unwrap()
        .id;
    let (reactor, reaction) = project
        .flowsheet
        .units()
        .find_map(|unit| {
            let (_, set) = unit.spec.reaction_set()?;
            let reaction = project.flowsheet.reactions().sets().get(&set?)?.reactions[0];
            Some((unit.id, reaction))
        })
        .unwrap();
    let input = Input::Unit(feed.0, Field::MolarFlow);
    let manifest = Manifest {
        version: 2,
        captured_at: now(),
        source_project: None,
        baseline: Baseline::Flowsheet {
            fingerprint: fingerprint(&project, &package),
            revision: project.flowsheet.revision(),
            input_values: vec![input_value(&project.flowsheet, input).unwrap()],
        },
        provenance: package.provenance().clone(),
        inputs: vec![Binding {
            key: input,
            label: "Feed flow".into(),
        }],
        outputs: vec![
            Binding {
                key: Output::StreamFraction(product.0, "hydrogen".into()),
                label: "Product purity".into(),
            },
            Binding {
                key: Output::RecycleResidual,
                label: "Recycle closure".into(),
            },
            Binding {
                key: Output::StreamFlow(recycle.0),
                label: "Recycle molar flow".into(),
            },
            Binding {
                key: Output::ReactionExtent(reactor.0, reaction.0),
                label: "Reaction extent".into(),
            },
        ],
        rows: [13.0, -1.0, 26.0, 52.0]
            .map(|value| vec![Some(value)])
            .to_vec(),
        grid: None,
        timeout_seconds: 30,
        workers: 1,
        mode: StudyMode::OrderedContinuation { on_failure },
    };
    let dir = create_run(&root.0, &manifest, Some(&project)).unwrap();
    (root, dir, manifest)
}

fn evaluate_case(
    dir: &Path,
    manifest: &Manifest,
    identity: PlanIdentity,
    index: usize,
    seed: Option<&RecycleStudySeed>,
) -> Evaluation {
    evaluate_attempt(
        manifest,
        &manifest.rows[index],
        dir,
        Some(RequestContext {
            identity,
            seed: seed.cloned(),
        }),
        &|| false,
    )
    .unwrap()
}

#[test]
fn ordered_checkpoint_resumes_with_last_accepted_seed_and_baseline_fallback() {
    let (_root, dir, manifest) = captured("standard", OnFailure::Continue);
    let identity = read(&dir.join(PIN)).unwrap();
    let cancel = AtomicBool::new(false);
    let dispatched = RefCell::new(Vec::new());
    let summary = coordinate_with_worker(
        &dir,
        &manifest,
        &cancel,
        &|event| {
            if let Event::Dispatched(index) = event {
                dispatched.borrow_mut().push(index);
            }
        },
        false,
        |request, _| {
            let context = request.ordered.unwrap();
            let result = evaluate_case(
                &dir,
                &manifest,
                context.identity,
                request.index,
                context.seed.as_ref(),
            );
            if request.index == 2 {
                cancel.store(true, Ordering::Release);
            }
            Ok(result)
        },
    )
    .unwrap();
    assert_eq!(summary.status, RunStatus::Cancelled);
    check_resume(&dir, &manifest).unwrap();
    assert_eq!(*dispatched.borrow(), [0, 1, 2]);
    assert!(!point_path(&dir, 2).exists());
    assert!(!point_path(&dir, 3).exists());

    let progress = Progress::read(&dir, &manifest, identity).unwrap();
    assert_eq!(progress.points.len(), 2);
    assert_eq!(progress.start(), AttemptStart::Point(0));
    assert_eq!(progress.points[0].status(), Status::Solved);
    assert_eq!(progress.points[1].status(), Status::InvalidInput);
    assert_eq!(progress.points[1].attempts.len(), 1);
    let starts = RefCell::new(Vec::new());
    let restored = RefCell::new(Vec::new());
    let summary = coordinate_with_worker(
        &dir,
        &manifest,
        &AtomicBool::new(false),
        &|event| {
            if let Event::Point(index, _) = event {
                restored.borrow_mut().push(index);
            }
        },
        true,
        |request, _| {
            let context = request.ordered.unwrap();
            let index = request.index;
            let mut seed = context.seed;
            starts.borrow_mut().push((index, seed.is_some()));
            if index == 2
                && let Some(warm_seed) = &seed
            {
                let mut rejected = serde_json::to_value(warm_seed).unwrap();
                rejected["package"] = serde_json::json!("ffffffffffffffff");
                seed = Some(serde_json::from_value(rejected).unwrap());
            }
            Ok(evaluate_case(
                &dir,
                &manifest,
                context.identity,
                index,
                seed.as_ref(),
            ))
        },
    )
    .unwrap();
    assert_eq!(summary.status, RunStatus::CompletedWithFailures);
    assert!(
        check_resume(&dir, &manifest)
            .unwrap_err()
            .contains("completed with failures")
    );
    assert_eq!(*starts.borrow(), [(2, true), (2, false), (3, true)]);
    assert_eq!(*restored.borrow(), [0, 1, 2, 3]);
    let progress = Progress::read(&dir, &manifest, identity).unwrap();
    let attempts = &progress.points[2].attempts;
    assert_eq!(attempts[0].status, Status::SolveFailed);
    assert_eq!(attempts[0].start, Some(AttemptStart::Point(0)));
    assert_eq!(attempts[1].status, Status::Solved);
    assert_eq!(attempts[1].start, Some(AttemptStart::Baseline));
    assert_eq!(
        progress.points[3].attempts[0].start,
        Some(AttemptStart::Point(2))
    );
    for point in [
        &progress.points[0],
        &progress.points[2],
        &progress.points[3],
    ] {
        assert!(point.outputs[0].unwrap() >= 0.985);
        assert!(point.outputs[1].unwrap() <= 1e-10);
        assert!(point.outputs[2].unwrap() > 0.0);
        assert!(point.outputs[3].unwrap() > 0.0);
    }
}

#[test]
fn ordered_stop_policy_is_preserved_if_interrupted_after_committing_failure() {
    let (_root, dir, manifest) = captured("tight", OnFailure::Stop);
    let identity = read(&dir.join(PIN)).unwrap();
    let mut run = OrderedRun {
        dir: &dir,
        manifest: &manifest,
        identity,
        progress: Progress::default(),
    };
    let summary = run
        .schedule(0, &AtomicBool::new(false), &|_| {}, &|index, _, seed| {
            Ok(evaluate_case(&dir, &manifest, identity, index, seed))
        })
        .unwrap();
    assert_eq!(summary.status, RunStatus::StoppedOnFailure);
    let points = load_points(&dir, &manifest, identity.manifest).unwrap();
    assert_eq!(points.len(), 2);
    assert!(points[0].outputs[0].unwrap() >= 0.998);
    assert!(points[0].outputs[1].unwrap() <= 1e-10);
    assert!(points[0].outputs[2].unwrap() > 0.0);
    assert!(points[0].outputs[3].unwrap() > 0.0);
    assert_eq!(points[1].status(), Status::InvalidInput);

    // Simulate exit before the terminal status is published.
    fs::remove_file(terminal_path(&dir)).unwrap();
    let summary = coordinate(
        &dir.join("missing-worker"),
        &dir,
        &manifest,
        &AtomicBool::new(false),
        &|event| assert!(!matches!(event, Event::Dispatched(_))),
        true,
    )
    .unwrap();
    assert_eq!(summary.status, RunStatus::StoppedOnFailure);
}

#[test]
fn resume_rejects_changed_plan_or_baseline_before_dispatch() {
    let (_root, dir, mut manifest) = captured("tight", OnFailure::Continue);
    let resume = |manifest: &Manifest| {
        coordinate(
            &dir.join("missing-worker"),
            &dir,
            manifest,
            &AtomicBool::new(false),
            &|_| panic!("Resumption must fail before dispatch."),
            true,
        )
        .unwrap_err()
    };
    manifest.rows.swap(0, 1);
    assert!(
        check_resume(&dir, &manifest)
            .unwrap_err()
            .contains("study plan changed")
    );
    assert!(resume(&manifest).contains("study plan changed"));
    manifest.rows.swap(0, 1);
    let mut project = fs::read(dir.join(BASELINE)).unwrap();
    project.push(b'\n');
    fs::write(dir.join(BASELINE), project).unwrap();
    assert!(
        check_resume(&dir, &manifest)
            .unwrap_err()
            .contains("snapshot changed")
    );
    let error = resume(&manifest);
    assert!(error.contains("snapshot changed"), "{error}");
    assert!(!point_path(&dir, 0).exists());
    assert!(!terminal_path(&dir).exists());
}

#[test]
fn absent_phase_does_not_change_continuation_or_the_checkpoint_seed() {
    let (root, original, mut manifest) = captured("standard", OnFailure::Stop);
    let mut project = Project::load(&original.join(BASELINE)).unwrap();
    let product = project
        .flowsheet
        .material_streams()
        .find(|stream| stream.name == "Hydrogen product")
        .unwrap()
        .id;
    let product = project.flowsheet.disconnect(product).unwrap();
    let separator = project.flowsheet.add_unit(UnitKind::Separator);
    let liquid_sink = project.flowsheet.add_unit(UnitKind::Product);
    assert!(project.flowsheet.set_spec(
        separator,
        UnitSpec::Separator {
            thermal: SeparatorThermal::OutletTemperature(Some(450.0)),
            pressure_drop_pa: 0.0,
            sizing: None,
        }
    ));
    let inlet = project
        .flowsheet
        .connect(product.from, PortRef::new(separator, 0))
        .unwrap();
    project
        .flowsheet
        .connect(PortRef::new(separator, 1), product.to)
        .unwrap();
    let liquid = project
        .flowsheet
        .connect(PortRef::new(separator, 2), PortRef::new(liquid_sink, 0))
        .unwrap();
    let package = prepare(&project.package, false).unwrap();
    let Baseline::Flowsheet {
        fingerprint: captured,
        revision,
        ..
    } = &mut manifest.baseline
    else {
        unreachable!();
    };
    *captured = fingerprint(&project, &package);
    *revision = project.flowsheet.revision();
    manifest.outputs[0].key = Output::StreamFraction(inlet.0, "hydrogen".into());
    manifest.outputs.push(Binding {
        key: Output::StreamFlow(liquid.0),
        label: "Liquid flow".into(),
    });
    manifest.rows = [13.0, 26.0, 52.0].map(|value| vec![Some(value)]).to_vec();
    let dir = create_run(&root.0, &manifest, Some(&project)).unwrap();
    let identity: PlanIdentity = read(&dir.join(PIN)).unwrap();
    let cancel = AtomicBool::new(false);
    let solve = |request: Request, _| {
        let context = request.ordered.unwrap();
        Ok(evaluate_case(
            &dir,
            &manifest,
            context.identity,
            request.index,
            context.seed.as_ref(),
        ))
    };
    let summary = coordinate_with_worker(&dir, &manifest, &cancel, &|_| {}, false, solve).unwrap();
    assert_eq!(summary.status, RunStatus::Completed);
    let reference = Progress::read(&dir, &manifest, identity).unwrap();

    manifest.outputs.push(Binding {
        key: Output::StreamTemperature(liquid.0),
        label: "Liquid temperature".into(),
    });
    let measured = create_run(&root.0, &manifest, Some(&project)).unwrap();
    let measured_identity: PlanIdentity = read(&measured.join(PIN)).unwrap();
    let solve_measured = |request: Request, _| {
        let context = request.ordered.unwrap();
        Ok(evaluate_case(
            &measured,
            &manifest,
            context.identity,
            request.index,
            context.seed.as_ref(),
        ))
    };
    let summary = coordinate_with_worker(
        &measured,
        &manifest,
        &cancel,
        &|event| {
            if matches!(event, Event::Point(0, _)) {
                cancel.store(true, Ordering::Release);
            }
        },
        false,
        solve_measured,
    )
    .unwrap();
    assert_eq!(summary.status, RunStatus::Cancelled);
    let path = measured.join(MANIFEST);
    let opened = inspect(&path, &measured).unwrap();
    let first = opened.points[0].as_ref().unwrap();
    assert!(first.converged());
    assert_eq!(first.status(), Status::IncompleteOutput);
    assert_eq!(&first.outputs[first.outputs.len() - 2..], [Some(0.0), None]);
    let checkpoint = Progress::read(&measured, &manifest, measured_identity).unwrap();
    assert_eq!(checkpoint.start(), AttemptStart::Point(0));
    let first_reference: CommittedPoint = read(&point_path(&dir, 0)).unwrap();
    assert_eq!(
        serde_json::to_value(&checkpoint.accepted.as_ref().unwrap().1).unwrap(),
        serde_json::to_value(first_reference.evaluation.seed.unwrap()).unwrap()
    );
    let first_path = point_path(&measured, 0);
    let first_contents = fs::read(&first_path).unwrap();
    fs::remove_file(&first_path).unwrap();
    assert!(
        inspect(&path, &measured)
            .err()
            .unwrap()
            .contains("Only 0 checkpoint files were found")
    );
    fs::write(&first_path, first_contents).unwrap();

    cancel.store(false, Ordering::Release);
    let summary =
        coordinate_with_worker(&measured, &manifest, &cancel, &|_| {}, true, solve_measured)
            .unwrap();
    assert_eq!(summary.status, RunStatus::Completed);
    let restored = inspect(&path, &measured).unwrap();
    for (point, reference) in restored.points.iter().zip(reference.points) {
        let point = point.as_ref().unwrap();
        assert!(point.converged());
        assert_eq!(point.attempts[0].start, reference.attempts[0].start);
        assert_eq!(&point.outputs[..reference.outputs.len()], reference.outputs);
        assert!(point.outputs[0].unwrap() >= 0.985);
        assert!(point.outputs[1].unwrap() <= 1e-10);
        assert!(point.outputs[2].unwrap() > 0.0);
        assert!(point.outputs[3].unwrap() > 0.0);
    }

    manifest.outputs.last_mut().unwrap().label = "Changed temperature label".into();
    let mislabeled = measured.join("copy.json");
    write(&mislabeled, &manifest).unwrap();
    assert!(
        inspect(&mislabeled, &measured)
            .err()
            .unwrap()
            .contains("does not match")
    );
    fs::remove_file(point_path(&measured, 1)).unwrap();
    assert!(
        inspect(&path, &measured)
            .err()
            .unwrap()
            .contains("Missing ordered checkpoint for point 2")
    );
    fs::remove_file(point_path(&measured, 2)).unwrap();
    assert!(
        inspect(&path, &measured)
            .err()
            .unwrap()
            .contains("completed run is missing the checkpoint for point 2")
    );
}
