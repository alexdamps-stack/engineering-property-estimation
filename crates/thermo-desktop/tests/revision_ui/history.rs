use eframe::egui::Pos2;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use flowsheet_core::UnitKind;
use flowsheet_project::Project;

use super::{TestDraft, back, button, enter, menu};

#[test]
fn revision_ui_rejects_an_unreviewed_external_head() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut h = draft.window();
    let mut project = Project::load(&draft.0).unwrap();
    project.flowsheet.reserve_identifiers([100, 0, 0, 0]);
    store
        .save_revision(None, &project, "Other window", "External revision", None)
        .unwrap();

    menu(&mut h, "Save Revision…");
    enter(&mut h, "Creator", "Original window");
    button(&mut h, "Save Revision");
    h.get_by_label_contains("revision head changed");
    assert_eq!(store.history().unwrap().head(), Some(1));
    back(&mut h);
    h.get_by_label_contains("Other window");
    button(&mut h, "Close");
    let allocated = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    assert!(allocated.0 > 100);

    menu(&mut h, "Save Revision…");
    enter(&mut h, "Creator", "Original window");
    button(&mut h, "Save Revision");
    assert_eq!(store.history().unwrap().head(), Some(2));
}

#[test]
fn revision_ui_refresh_does_not_authorize_a_dirty_stale_draft() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut h = draft.window();
    h.state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    let mut project = Project::load(&draft.0).unwrap();
    project.flowsheet.reserve_identifiers([100, 0, 0, 0]);
    store
        .save_revision(None, &project, "Other window", "", None)
        .unwrap();

    menu(&mut h, "Revision History…");
    h.get_by_label_contains("Other window");
    h.get_by_label_contains("The revision head advanced while this draft had changes.");
    button(&mut h, "Close");
    menu(&mut h, "Save Revision…");
    enter(&mut h, "Creator", "First window");
    assert!(
        h.get_by_role_and_label(Role::Button, "Save Revision")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(store.history().unwrap().head(), Some(1));
}
