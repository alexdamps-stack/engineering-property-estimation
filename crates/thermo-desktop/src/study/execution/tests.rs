use crate::editor::Editor;
use flowsheet_core::UnitKind;
use flowsheet_project::PackageChoice;

use super::*;

#[test]
fn scoped_mixture_study_output() {
    let (ed, stream, _) = crate::editor::scoped_mixture(&["methane", "ethane"]);
    let project = ed.to_project().unwrap();
    let value = |name: &str| {
        flow_output(
            &Output::StreamFraction(stream.0, name.into()),
            &project,
            project.results.as_ref().unwrap(),
        )
    };
    assert_eq!(value("methane"), Some(0.2));
    assert_eq!(value("propane"), None);
}

fn binding<T>(key: T) -> Binding<T> {
    Binding {
        key,
        label: "Test variable".into(),
    }
}

#[test]
fn inspection_checks_independent_manifest_and_point_identity() {
    let root = Scratch(
        std::env::temp_dir().join(format!("desktop-study-inspection-{}", std::process::id())),
    );
    let package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study test",
    );
    let mut manifest = Manifest {
        version: 1,
        captured_at: now(),
        source_project: None,
        provenance: package.provenance().unwrap(),
        baseline: Baseline::Property {
            package,
            fractions: vec![1.0],
            temperature_k: 300.0,
            pressure_pa: 100000.0,
        },
        inputs: vec![binding(Input::Property(Field::Temperature))],
        outputs: vec![binding(Output::Enthalpy)],
        rows: grid(300.0, 320.0, 2).unwrap(),
        grid: None,
        timeout_seconds: 30,
        workers: 1,
        mode: StudyMode::Independent,
    };
    let solve = |manifest: &Manifest| {
        let dir = create_run(&root.0, manifest, None).unwrap();
        schedule(
            &dir,
            manifest,
            &AtomicBool::new(false),
            &|_| {},
            &|index, _| evaluate(manifest, &manifest.rows[index], &dir, &|| false),
        )
        .unwrap();
        dir
    };
    let dir = solve(&manifest);
    let path = dir.join(MANIFEST);
    let opened = inspect(&path, &dir).unwrap();
    assert!(!opened.legacy);
    assert_eq!(opened.summary.status, RunStatus::Completed);
    assert!(
        opened
            .points
            .iter()
            .flatten()
            .all(|point| point.outputs[0].is_some())
    );

    manifest.outputs[0].label = "Changed units".into();
    let copy = dir.join("copy.json");
    write(&copy, &manifest).unwrap();
    assert!(
        inspect(&copy, &dir)
            .err()
            .unwrap()
            .contains("does not match")
    );

    let other = solve(&manifest);
    fs::copy(point_path(&other, 0), point_path(&dir, 0)).unwrap();
    assert!(
        inspect(&path, &dir)
            .err()
            .unwrap()
            .contains("different study plan")
    );

    fs::remove_file(dir.join(INDEPENDENT_PIN)).unwrap();
    assert!(
        inspect(&path, &dir)
            .err()
            .unwrap()
            .contains("pin is missing")
    );
    // Older independent files had no plan or point identity.
    for (index, point) in opened.points.iter().enumerate() {
        write(&point_path(&dir, index), point.as_ref().unwrap()).unwrap();
    }
    assert!(inspect(&path, &dir).unwrap().legacy);
    fs::remove_file(point_path(&dir, 1)).unwrap();
    assert!(
        inspect(&path, &dir)
            .err()
            .unwrap()
            .contains("missing the checkpoint for point 2")
    );
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reacting_recycle_study_keeps_captured_and_editable_inputs_separate() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("desktop-study-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).unwrap();
    for (mode, purity_limit) in [("standard", 0.985), ("tight", 0.998)] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../examples/stress-tests/hydrogen-{mode}.flowsheet.json"
        ));
        let project_path = scratch.0.join(format!("{mode}.flowsheet.json"));
        fs::copy(source, &project_path).unwrap();
        let file_before = fs::read(&project_path).unwrap();
        let mut editor = Editor::default();
        editor.open_path(&project_path).unwrap();
        let feed = editor
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Feed)
            .unwrap()
            .id;
        let input = binding(Input::Unit(feed.0, Field::MolarFlow));
        let edit_feed = |editor: &mut Editor, value| {
            let mut spec = editor.fs.unit(feed).unwrap().spec.clone();
            *Field::MolarFlow.slot(&mut spec).unwrap() = Some(value);
            editor.set_spec(feed, spec, None).unwrap();
        };
        edit_feed(&mut editor, 13.0);
        let snapshot = editor.study_project().unwrap();
        let package = prepare(&snapshot.package, false).unwrap();
        let named_stream = |name| {
            snapshot
                .flowsheet
                .streams()
                .find(|s| s.name == name)
                .unwrap()
                .id
                .0
        };
        let reactor = snapshot
            .flowsheet
            .units()
            .find_map(|unit| {
                let (_, set) = unit.spec.reaction_set()?;
                Some((unit.id, set?))
            })
            .unwrap();
        let reaction = snapshot.flowsheet.reactions().sets()[&reactor.1].reactions[0];
        let mut manifest = Manifest {
            version: 1,
            captured_at: now(),
            source_project: None,
            baseline: Baseline::Flowsheet {
                fingerprint: fingerprint(&snapshot, &package),
                revision: snapshot.flowsheet.revision(),
                input_values: vec![13.0],
            },
            provenance: package.provenance().clone(),
            inputs: vec![input.clone()],
            outputs: vec![
                binding(Output::StreamFraction(
                    named_stream("Hydrogen product"),
                    "hydrogen".into(),
                )),
                binding(Output::StreamFlow(named_stream("Recycle"))),
                binding(Output::ReactionExtent(reactor.0.0, reaction.0)),
                binding(Output::RecycleResidual),
            ],
            rows: vec![vec![None], vec![Some(-1.0)], vec![Some(52.0)]],
            grid: None,
            timeout_seconds: 30,
            workers: 1,
            mode: StudyMode::Independent,
        };
        let dir = create_run(&scratch.0, &manifest, Some(&snapshot)).unwrap();
        edit_feed(&mut editor, 104.0);
        let undo_before = editor.undo_label();
        let run = |dir: &Path, manifest: &Manifest| {
            schedule(
                dir,
                manifest,
                &AtomicBool::new(false),
                &|_| {},
                &|index, _| evaluate(manifest, &manifest.rows[index], dir, &|| false),
            )
            .unwrap()
        };
        assert_eq!(
            run(&dir, &manifest).status,
            RunStatus::CompletedWithFailures
        );
        manifest.workers = 2;
        let parallel = create_run(&scratch.0, &manifest, Some(&snapshot)).unwrap();
        assert_eq!(
            run(&parallel, &manifest).status,
            RunStatus::CompletedWithFailures
        );
        for (index, row) in manifest.rows.iter().enumerate() {
            let point: Point = read(&point_path(&dir, index)).unwrap();
            let concurrent: Point = read(&point_path(&parallel, index)).unwrap();
            assert_eq!(concurrent.status(), point.status());
            assert_eq!(concurrent.applied, point.applied);
            assert_eq!(concurrent.outputs, point.outputs);
            if index == 1 {
                assert_eq!(point.status(), Status::InvalidInput);
                assert!(point.outputs.is_empty());
                continue;
            }
            assert_eq!(point.status(), Status::Solved);
            let rate = if index == 0 { 13.0 } else { 52.0 };
            assert_eq!(point.applied, [rate]);
            assert!(point.outputs[0].unwrap() >= purity_limit);
            assert!(point.outputs[1].unwrap() > 0.0);
            assert!(point.outputs[2].unwrap() > 0.0);
            assert!(point.outputs[3].unwrap() <= 1e-10);
            let mut direct = snapshot.clone();
            apply_row(&mut direct.flowsheet, &manifest.inputs, row).unwrap();
            let result =
                solve_project(&direct, &package, |_| ControlFlow::Continue(()), 0).unwrap();
            for (output, value) in manifest.outputs.iter().zip(point.outputs) {
                assert_eq!(value, flow_output(&output.key, &direct, &result));
            }
            let generated = &result.units[&reactor.0]
                .reaction
                .as_ref()
                .unwrap()
                .generation_mol_s;
            for (i, generation) in generated.iter().enumerate() {
                let available = rate * direct.feeds[&feed][i] + generation;
                let products: f64 = direct
                    .flowsheet
                    .material_streams()
                    .filter(|s| direct.flowsheet.unit(s.to.unit).unwrap().kind == UnitKind::Product)
                    .map(|s| {
                        let solved = &result.streams[&s.id];
                        solved.molar_flow_mol_s * solved.state.as_ref().unwrap().mole_fractions[i]
                    })
                    .sum();
                assert!((products - available).abs() <= 1e-7 * available.abs().max(1.0));
            }
        }
        assert_eq!(input_value(&editor.fs, input.key), Some(104.0));
        assert_eq!(editor.undo_label(), undo_before);
        assert!(editor.undo());
        assert_eq!(input_value(&editor.fs, input.key), Some(13.0));
        assert_eq!(fs::read(&project_path).unwrap(), file_before);
    }
}

#[test]
fn property_points_keep_order_and_distinguish_missing_outputs_from_invalid_inputs() {
    let selection = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study test",
    );
    let package = prepare(&selection, true).unwrap();
    let manifest = Manifest {
        version: 1,
        captured_at: now(),
        source_project: None,
        baseline: Baseline::Property {
            package: selection,
            fractions: vec![1.0],
            temperature_k: 300.0,
            pressure_pa: 1e7,
        },
        provenance: package.provenance().clone(),
        inputs: vec![binding(Input::Property(Field::Temperature))],
        outputs: vec![binding(Output::Enthalpy), binding(Output::VaporFraction)],
        rows: vec![vec![Some(300.0)], vec![Some(-1.0)], vec![Some(280.0)]],
        grid: None,
        timeout_seconds: 30,
        workers: 1,
        mode: StudyMode::Independent,
    };
    for (row, expected) in manifest.rows.iter().zip([
        Status::IncompleteOutput,
        Status::InvalidInput,
        Status::IncompleteOutput,
    ]) {
        let result = evaluate(&manifest, row, Path::new(""), &|| false).unwrap();
        assert_eq!(result.status(), expected);
        if expected == Status::IncompleteOutput {
            assert!(result.outputs[0].is_some());
            assert_eq!(result.outputs[1], None);
        }
    }
    assert_eq!(
        grid(300.0, 280.0, 3).unwrap(),
        vec![vec![Some(300.0)], vec![Some(290.0)], vec![Some(280.0)]]
    );
}

#[test]
fn worker_errors_are_committed_and_cancellation_stops_dispatch() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("desktop-study-cancel-{}", std::process::id())));
    let package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study test",
    );
    let manifest = Manifest {
        version: 1,
        captured_at: now(),
        source_project: None,
        provenance: package.provenance().unwrap(),
        baseline: Baseline::Property {
            package,
            fractions: vec![1.0],
            temperature_k: 300.0,
            pressure_pa: 100000.0,
        },
        inputs: vec![binding(Input::Property(Field::Temperature))],
        outputs: vec![binding(Output::Enthalpy)],
        rows: grid(300.0, 320.0, 3).unwrap(),
        grid: None,
        timeout_seconds: 30,
        workers: 1,
        mode: StudyMode::Independent,
    };
    let dir = create_run(&scratch.0, &manifest, None).unwrap();
    let cancel = AtomicBool::new(false);
    let status = coordinate(
        &dir.join("missing-worker"),
        &dir,
        &manifest,
        &cancel,
        &|event| {
            if let Event::Point(index, point) = event {
                assert_eq!(index, 0);
                assert_eq!(point.status(), Status::WorkerError);
                assert_eq!(point.attempts.len(), 2);
                assert!(point_path(&dir, 0).is_file());
                cancel.store(true, Ordering::Release);
            }
        },
    )
    .unwrap();
    assert_eq!(status.status, RunStatus::Cancelled);
    assert_eq!(load_summary(&dir).unwrap(), Some(status));
    assert!(!point_path(&dir, 1).exists());
}

#[test]
fn parallel_slots_commit_ready_points_and_cancel_in_flight_work() {
    use std::{
        cell::RefCell,
        sync::{Condvar, Mutex},
    };
    let scratch = Scratch(
        std::env::temp_dir().join(format!("desktop-study-parallel-{}", std::process::id())),
    );
    let package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study test",
    );
    let manifest = Manifest {
        version: 1,
        captured_at: now(),
        source_project: None,
        provenance: package.provenance().unwrap(),
        baseline: Baseline::Property {
            package,
            fractions: vec![1.0],
            temperature_k: 300.0,
            pressure_pa: 100000.0,
        },
        inputs: vec![binding(Input::Property(Field::Temperature))],
        outputs: vec![binding(Output::Enthalpy)],
        rows: grid(300.0, 340.0, 5).unwrap(),
        grid: None,
        timeout_seconds: 30,
        workers: 2,
        mode: StudyMode::Independent,
    };
    let dir = create_run(&scratch.0, &manifest, None).unwrap();
    let cancel = AtomicBool::new(false);
    let (release, wake) = (Mutex::new(false), Condvar::new());
    let started_rows = RefCell::new(Vec::new());
    let committed_rows = RefCell::new(Vec::new());
    let summary = schedule(
        &dir,
        &manifest,
        &cancel,
        &|event| match event {
            Event::Dispatched(index) => started_rows.borrow_mut().push(index),
            Event::Point(index, result) => {
                committed_rows.borrow_mut().push(index);
                assert!(point_path(&dir, index).is_file());
                if index == 1 {
                    assert_eq!(result.status(), Status::Solved);
                    cancel.store(true, Ordering::Release);
                    *release.lock().unwrap() = true;
                    wake.notify_all();
                } else {
                    assert_eq!(result.status(), Status::Cancelled);
                    assert!(result.outputs.is_empty());
                }
            }
            _ => {}
        },
        &|index, _| {
            if index == 0 {
                let _guard = wake
                    .wait_timeout_while(
                        release.lock().unwrap(),
                        Duration::from_secs(5),
                        |released| !*released,
                    )
                    .unwrap();
            }
            Ok(point(
                Status::Solved,
                String::new(),
                vec![],
                vec![Some(index as f64)],
                Instant::now(),
            ))
        },
    )
    .unwrap();
    assert_eq!(summary.status, RunStatus::Cancelled);
    assert_eq!(*started_rows.borrow(), [0, 1]);
    assert_eq!(*committed_rows.borrow(), [1, 0]);
    assert!(!point_path(&dir, 2).exists());
    assert_eq!(load_summary(&dir).unwrap(), Some(summary));
}
