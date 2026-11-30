use std::ops::ControlFlow;

use flowsheet_core::dynamics::{AdvanceError, PiError, RunProgress};
use flowsheet_project::{
    CubicVariantChoice, InventoryControlStudy, InventoryMol, Project, demonstration, solve_project,
};

fn proceed(_: RunProgress) -> ControlFlow<()> {
    ControlFlow::Continue(())
}

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 2e-13, "{actual} != {expected}");
}

#[test]
fn example_matches_hand_calculated_material_inventory_and_commands() {
    let mut run = InventoryControlStudy::example().resume().unwrap();
    assert_eq!(run.history()[0].inventory.mol(), 0.0);
    assert_eq!(run.history()[0].inlet_command, None);
    run.advance(3, proceed).unwrap();
    // In one second the inventory moves halfway toward 100 * command.
    // Substituting each preceding inventory into the PI equations gives:
    let expected = [
        (1.0, 25.0, 0.5, 0.125),
        (2.0, 34.375, 0.4375, 0.1875),
        (3.0, 38.671875, 0.4296875, 0.2265625),
    ];
    for (sample, (time, inventory, inlet, integral)) in run.history()[1..].iter().zip(expected) {
        assert_eq!(sample.time_s, time);
        near(sample.inventory.mol(), inventory);
        near(sample.inlet_command.unwrap().fraction(), inlet);
        near(sample.integral, integral);
    }
}

#[test]
fn saturated_shutoff_matches_the_unforced_drain() {
    let mut spec = InventoryControlStudy::example().spec();
    spec.initial_inventory_mol = InventoryMol::new(80.0).unwrap();
    spec.setpoint_mol = InventoryMol::new(0.0).unwrap();
    spec.bias = 0.0;
    let mut run = InventoryControlStudy::new(spec).unwrap().resume().unwrap();
    run.advance(3, proceed).unwrap();
    for (sample, inventory) in run.history()[1..].iter().zip([40.0, 20.0, 10.0]) {
        near(sample.inventory.mol(), inventory);
        assert_eq!(sample.inlet_command.unwrap().fraction(), 0.0);
        assert_eq!(sample.integral, 0.0);
    }
}

#[test]
fn cancellation_and_step_failure_leave_only_the_committed_prefix() {
    let mut spec = InventoryControlStudy::example().spec();
    spec.initial_inventory_mol = spec.setpoint_mol;
    spec.bias = 1.0;
    spec.step_s = 8.0;
    spec.residence_time_s = 8.0 / std::f64::consts::LN_2;
    spec.integral_gain_per_s = f64::MAX;
    let mut run = InventoryControlStudy::new(spec).unwrap().resume().unwrap();
    let outcome = run.advance(2, |progress| {
        if progress.completed_steps == 0 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    });
    assert_eq!(outcome, Err(AdvanceError::Cancelled));
    assert_eq!(run.progress().time_s, 8.0);
    let checkpoint = run.checkpoint();
    near(run.history()[1].inventory.mol(), 75.0);
    assert_eq!(
        run.advance(1, proceed),
        Err(AdvanceError::Step(PiError::NonFiniteResult))
    );
    assert_eq!(run.checkpoint(), checkpoint);
    assert_eq!(run.history().len(), 2);
    assert_eq!(checkpoint.resume().unwrap().history(), run.history());
}

#[test]
fn project_round_trip_reconstructs_a_resumable_trace_and_preserves_steady_solve() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let package = project.package.prepare().unwrap();
    let steady = solve_project(&project, &package, |_| ControlFlow::Continue(()), 123).unwrap();
    project.results = Some(steady.clone());
    let mut run = InventoryControlStudy::example().resume().unwrap();
    run.advance(3, proceed).unwrap();
    project.inventory_control = Some(run.checkpoint());

    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.inventory_control, project.inventory_control);
    assert_eq!(loaded.inventory_control.unwrap().completed_steps(), 3);
    assert_eq!(
        loaded.fingerprints().combined(),
        project.fingerprints().combined()
    );
    assert_eq!(loaded.results.as_ref(), Some(&steady));
    assert_eq!(
        solve_project(&loaded, &package, |_| ControlFlow::Continue(()), 123).unwrap(),
        steady
    );

    let mut resumed = loaded.inventory_control.unwrap().resume().unwrap();
    assert_eq!(resumed.history(), run.history());
    resumed.advance(5, proceed).unwrap();
    let mut one_pass = InventoryControlStudy::example().resume().unwrap();
    one_pass.advance(8, proceed).unwrap();
    assert_eq!(resumed.history(), one_pass.history());
}

#[test]
fn project_checks_the_model_version_commit_cursor_and_signal_limits() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let legacy = project.to_json().unwrap();
    assert!(!legacy.contains("inventory_control"));
    assert_eq!(Project::from_json(&legacy).unwrap().inventory_control, None);

    project.inventory_control = Some(InventoryControlStudy::example());
    let text = project.to_json().unwrap();
    let original: serde_json::Value = serde_json::from_str(&text).unwrap();
    for (field, invalid) in [
        ("model", serde_json::json!("inventory_pi_v2")),
        ("completed_steps", serde_json::json!(21)),
    ] {
        let mut record = original.clone();
        record["inventory_control"][field] = invalid;
        assert!(Project::from_json(&record.to_string()).is_err());
    }
    let mut record = original;
    record["inventory_control"]["spec"]["setpoint_mol"] = serde_json::json!(101.0);
    assert!(Project::from_json(&record.to_string()).is_err());
    record["inventory_control"]["spec"]["setpoint_mol"] = serde_json::json!(50.0);
    record["format_version"] = serde_json::json!(3);
    assert!(Project::from_json(&record.to_string()).is_err());
}
