use eframe::egui::{Key, accesskit::Role};
use egui_kittest::kittest::Queryable;
use engineering_desktop_style::theme::ThemePreset;
use flowsheet_project::Project;
use thermo_desktop::FlowsheetApp;

use super::super::{LayoutStorage, harness, key};

use super::{TestDraft, back, button, menu};

#[test]
fn revision_ui_feedback_uses_the_shared_history_navigation() {
    let draft = TestDraft::new();
    let project = Project::load(&draft.0).unwrap();
    draft
        .store()
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();

    let mut h = draft.window();
    menu(&mut h, "Revision History…");
    assert!(h.query_by_label("← Revision history").is_none());
    button(&mut h, "Feedback");
    h.get_by_role_and_label(Role::Dialog, "Revision Feedback");
    back(&mut h);
    h.get_by_label("Revision 1 details");
    assert!(h.query_by_label("← Revision history").is_none());
    button(&mut h, "Close");
    assert!(h.query_by_label("Revision 1 details").is_none());
}

#[test]
fn revision_ui_frame_supports_keyboard_navigation_in_each_theme() {
    let draft = TestDraft::new();
    for preset in ThemePreset::ALL {
        let mut storage = LayoutStorage::default();
        ThemePreset::save(Some(preset), &mut storage);
        let mut h = harness(
            FlowsheetApp::with_file(draft.0.clone()).with_saved_workspace_layout(Some(&storage)),
            preset.base(),
        );
        menu(&mut h, "Save Revision…");
        h.get_by_role_and_label(Role::Link, "← Revision history")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::Dialog, "Revision History");
        key(&mut h, Key::Escape);
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Revision History")
                .is_none()
        );
    }
}
