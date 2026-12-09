use std::fs;
use std::process::{Command, Stdio};

use flowsheet_project::{PackageChoice, PackageSelection};
use serde_json::{Value, json};

#[test]
fn desktop_worker_solves_without_opening_a_window() {
    let dir = std::env::temp_dir().join(format!("thermo-study-worker-{}", std::process::id()));
    let scratch = dir.join("attempt-1-1");
    fs::create_dir_all(&scratch).unwrap();
    let package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "study process test",
    );
    let manifest = json!({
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
        "rows": [[310.0]],
        "timeout_seconds": 30
    });
    fs::write(dir.join("run.study.json"), manifest.to_string()).unwrap();
    fs::write(scratch.join("attempt.json"), r#"{"index":0}"#).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_thermo-desktop"))
        .arg("--study-worker")
        .current_dir(&scratch)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let parent_lifetime = child.stdin.take().unwrap();
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed().as_secs() >= 30 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("The desktop study worker did not exit.");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    drop(parent_lifetime);
    let reply = fs::read_to_string(scratch.join("reply.json"));
    fs::remove_dir_all(&dir).unwrap();
    assert!(status.success(), "{status} {reply:?}");
    let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
    assert_eq!(reply["applied"], json!([310.0]));
    assert_eq!(reply["outputs"], json!([1.0]));
    assert_eq!(reply["attempts"][0]["status"], "Solved");
}
