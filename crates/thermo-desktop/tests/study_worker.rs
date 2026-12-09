use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flowsheet_project::{PackageChoice, PackageSelection};
use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "thermo-study-worker-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn manifest(temperatures: &[f64]) -> Value {
    let package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study process test",
    );
    json!({
        "version": 1,
        "captured_at": 0,
        "baseline": { "Property": {
            "package": package,
            "fractions": [1.0],
            "temperature_k": 300.0,
            "pressure_pa": 100000.0
        } },
        "provenance": package.provenance().unwrap(),
        "inputs": [{ "key": { "Property": "Temperature" }, "label": "Temperature (K)" }],
        "outputs": [{ "key": "VaporFraction", "label": "Vapor fraction (mol/mol)" }],
        "rows": temperatures.iter().map(|temperature| [temperature]).collect::<Vec<_>>(),
        "timeout_seconds": 30
    })
}

#[test]
fn desktop_worker_solves_without_opening_a_window() {
    let dir = Scratch::new();
    let scratch = dir.0.join("attempt-1-1");
    fs::create_dir(&scratch).unwrap();
    fs::write(dir.0.join("run.study.json"), manifest(&[310.0]).to_string()).unwrap();
    fs::write(scratch.join("attempt.json"), r#"{"index":0}"#).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_thermo-desktop"))
        .arg("--study-worker")
        .current_dir(&scratch)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let parent_lifetime = child.stdin.take().unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed().as_secs() >= 30 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("The desktop study worker did not exit.");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(parent_lifetime);
    let reply = fs::read_to_string(scratch.join("reply.json"));
    assert!(status.success(), "{status} {reply:?}");
    let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
    assert_eq!(reply["applied"], json!([310.0]));
    assert_eq!(reply["outputs"], json!([1.0]));
    assert_eq!(reply["attempts"][0]["status"], "Solved");
}

#[cfg(target_os = "linux")]
mod parallel {
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    use std::thread;

    use thermo_desktop::study::coordinate_test_run;

    use super::{Duration, Instant, Scratch, Value, fs, json, manifest};

    const WAIT: Duration = Duration::from_secs(10);

    struct CancelOnDrop(Arc<AtomicBool>);

    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    struct HeldWorker {
        pid: u32,
        request: Vec<u8>,
        fifo: File,
    }

    impl HeldWorker {
        fn start(dir: &Path, index: usize, binary: &Path) -> Self {
            let scratch = dir.join(format!("attempt-{}-1", index + 1));
            let fifo_path = scratch.join("attempt.json");
            let pid = wait_for("desktop worker process", || {
                let pid: u32 = fs::read_to_string(scratch.join("worker.pid"))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()?;
                (fs::read_link(executable_path(pid)).ok()?.as_path() == binary).then_some(pid)
            });
            assert!(fs::metadata(&fifo_path).unwrap().file_type().is_fifo());
            // Linux opens a FIFO for read+write immediately, even before there is a peer.
            let fifo = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&fifo_path)
                .unwrap();
            wait_for("worker waiting inside the request read", || {
                let fds = fs::read_dir(format!("/proc/{pid}/fd")).ok()?;
                fds.filter_map(Result::ok)
                    .any(|fd| fs::read_link(fd.path()).is_ok_and(|path| path == fifo_path))
                    .then_some(())
            });
            let request = fs::read(scratch.join("held-request.json")).unwrap();
            Self { pid, request, fifo }
        }

        fn release(mut self) {
            self.fifo.write_all(&self.request).unwrap();
            // Dropping the last writer supplies EOF to the desktop worker's read_to_end.
        }
    }

    fn executable_path(pid: u32) -> PathBuf {
        PathBuf::from(format!("/proc/{pid}/exe"))
    }

    fn wait_for<T>(description: &str, mut observe: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(value) = observe() {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for {description}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_solved(path: &Path, temperature: f64) -> Vec<u8> {
        let bytes = fs::read(path).unwrap();
        let point: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(point["applied"], json!([temperature]));
        assert_eq!(point["outputs"], json!([1.0]));
        assert_eq!(point["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(point["attempts"][0]["status"], "Solved");
        bytes
    }

    #[test]
    fn desktop_coordinator_overlaps_workers_and_preserves_committed_ordinals_on_cancel() {
        let dir = Arc::new(Scratch::new());
        let binary = Path::new(env!("CARGO_BIN_EXE_thermo-desktop"))
            .canonicalize()
            .unwrap();
        let launcher = dir.0.join("launch-worker");
        symlink(&binary, dir.0.join("desktop-worker")).unwrap();
        // exec preserves the PID. The marker then identifies the shipped binary, and the FIFO
        // holds that binary in its normal protocol read until the test releases the request.
        fs::write(
            &launcher,
            r#"#!/bin/sh
set -eu
mv attempt.json held-request.json
mkfifo attempt.json
printf '%s\n' "$$" > worker.pid
exec "${0%/*}/desktop-worker" "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();

        let mut plan = manifest(&[300.0, 310.0, 320.0, 330.0, 340.0, 350.0]);
        plan["workers"] = json!(2);
        fs::write(dir.0.join("run.study.json"), plan.to_string()).unwrap();

        let (dispatched, dispatches) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
        let worker_cancel = Arc::clone(&cancel.0);
        let coordinator_dir = Arc::clone(&dir);
        let coordinator = thread::spawn(move || {
            let result =
                coordinate_test_run(&launcher, &coordinator_dir.0, &worker_cancel, |index| {
                    let _ = dispatched.send(index);
                });
            let _ = done.send(result);
        });

        let first = HeldWorker::start(&dir.0, 0, &binary);
        let second = HeldWorker::start(&dir.0, 1, &binary);
        assert_ne!(first.pid, second.pid);
        assert_eq!(fs::read_link(executable_path(first.pid)).unwrap(), binary);
        second.release();

        let third = HeldWorker::start(&dir.0, 2, &binary);
        let second_path = dir.0.join("point-002.json");
        let second_before_cancel = assert_solved(&second_path, 310.0);
        third.release();

        let fourth = HeldWorker::start(&dir.0, 3, &binary);
        let third_path = dir.0.join("point-003.json");
        let third_before_cancel = assert_solved(&third_path, 320.0);
        assert!(!dir.0.join("point-001.json").exists());
        assert!(!dir.0.join("point-004.json").exists());
        assert_eq!(fs::read_link(executable_path(first.pid)).unwrap(), binary);
        assert_eq!(fs::read_link(executable_path(fourth.pid)).unwrap(), binary);
        cancel.0.store(true, Ordering::Release);

        finished.recv_timeout(WAIT).unwrap().unwrap();
        coordinator.join().unwrap();
        assert_eq!(dispatches.try_iter().collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(fs::read(&second_path).unwrap(), second_before_cancel);
        assert_eq!(fs::read(&third_path).unwrap(), third_before_cancel);
        for (ordinal, pid) in [(1, first.pid), (4, fourth.pid)] {
            assert!(
                !executable_path(pid).exists(),
                "Worker {pid} is still running"
            );
            let point: Value = serde_json::from_slice(
                &fs::read(dir.0.join(format!("point-{ordinal:03}.json"))).unwrap(),
            )
            .unwrap();
            assert_eq!(point["attempts"].as_array().unwrap().len(), 1);
            assert_eq!(point["attempts"][0]["status"], "Cancelled");
            assert_eq!(point["outputs"], json!([]));
        }
        for ordinal in [5, 6] {
            assert!(!dir.0.join(format!("point-{ordinal:03}.json")).exists());
        }
        let summary: Value =
            serde_json::from_slice(&fs::read(dir.0.join("status.json")).unwrap()).unwrap();
        assert_eq!(summary["status"], "Cancelled");
    }
}
