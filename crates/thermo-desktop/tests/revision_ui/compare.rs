use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;

use super::{TestDraft, back, button, menu};

#[test]
fn revision_ui_compares_selected_revision_with_a_saved_target() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut project = Project::load(&draft.0).unwrap();
    store
        .save_revision(None, &project, "Engineer", "Original", None)
        .unwrap();
    project.flowsheet.add_unit(UnitKind::Product);
    store
        .save_revision(Some(1), &project, "Engineer", "One addition", None)
        .unwrap();
    project.flowsheet.add_unit(UnitKind::Product);
    store
        .save_revision(Some(2), &project, "Engineer", "Two additions", None)
        .unwrap();

    let mut h = draft.window();
    menu(&mut h, "Revision History…");
    button(&mut h, "Compare");
    button(&mut h, "With revision…");
    h.get_by_label("Changes from revision 3 to revision 2");
    h.get_by_label("1 change");
    h.get_by_role_and_label(Role::ComboBox, "Compare with revision")
        .click();
    h.run();
    h.get_by_label("Revision 1").click();
    h.run();
    h.get_by_label("Changes from revision 3 to revision 1");
    h.get_by_label("2 changes");
    back(&mut h);
    h.get_by_label("Revision 3 details");
    assert_eq!(h.get_all_by_label("Two additions").count(), 2);
}
