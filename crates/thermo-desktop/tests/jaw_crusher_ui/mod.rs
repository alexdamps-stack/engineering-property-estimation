use egui::accesskit::Role;
use flowsheet_core::units::solids::JawCrusherRatingSpec;

use super::{
    Event, FlowsheetApp, Key, Modifiers, Queryable, Selection, click_at, egui, finish_solve,
    harness, key, key_with_modifiers,
};

#[path = "../../../flowsheet-project/tests/support/jaw_crusher.rs"]
mod fixture;

#[test]
fn jaw_crusher_ui_selects_rates_and_reopens_a_native_project() {
    let (project, _, crusher, outlet) = fixture::project(
        None,
        JawCrusherRatingSpec::MATERIAL_ID,
        JawCrusherRatingSpec::FEED_MESH_M,
    );
    let path = std::env::temp_dir().join(format!(
        "thermo-ui-jaw-crusher-{}.flowsheet.json",
        std::process::id()
    ));
    project.save(&path).unwrap();
    let mut app = FlowsheetApp::with_file(path.clone());
    app.editor_mut().select(Some(Selection::Unit(crusher)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Specified pass matrix");
    h.get_by_label("Calibrated jaw gradation").click();
    h.run();
    h.get_by_label("Confirm reference jaw").click();
    h.run();
    h.get_by_label("Confirm impact-precrushed and screened feed")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Enter closed-side setting")
        .click();
    h.run();
    let position = h
        .get_by_role_and_label(Role::SpinButton, JawCrusherRatingSpec::CSS_FIELD)
        .rect()
        .center();
    click_at(&mut h, position);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("0.0065".into()));
    key(&mut h, Key::Enter);
    assert_eq!(h.state_mut().editor_mut().solve_blocker(), None);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let editor = h.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    let solved = editor.results.as_ref().unwrap();
    let expected_stream = solved.streams[&outlet].clone();
    assert!(
        solved.units[&crusher]
            .warnings
            .iter()
            .any(|text| text.contains(JawCrusherRatingSpec::CALIBRATION_ID))
    );
    h.state_mut().editor_mut().save_to(&path).unwrap();
    drop(h);

    let mut app = FlowsheetApp::with_file(path.clone());
    app.editor_mut().select(Some(Selection::Unit(crusher)));
    let mut reopened = harness(app, egui::Theme::Light);
    std::fs::remove_file(path).unwrap();
    reopened.get_by_role_and_label(Role::SpinButton, JawCrusherRatingSpec::CSS_FIELD);
    key(&mut reopened, Key::F5);
    finish_solve(&mut reopened);
    let editor = reopened.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    assert_eq!(
        editor.results.as_ref().unwrap().streams[&outlet],
        expected_stream
    );
}
