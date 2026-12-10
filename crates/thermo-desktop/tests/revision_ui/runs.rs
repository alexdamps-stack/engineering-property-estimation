use eframe::egui::Pos2;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;
use flowsheet_project::study_run::{RunCapture, list_runs};

use super::super::open_menu_path;
use super::{TestDraft, back, button, enter, menu};

#[test]
fn revision_ui_promotes_the_recorded_baseline_instead_of_the_live_draft() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut baseline = Project::load(&draft.0).unwrap();
    baseline.inventory_control = Some(flowsheet_project::InventoryControlStudy::example());
    store
        .save_revision(None, &baseline, "Process engineer", "", None)
        .unwrap();
    RunCapture::inventory(&store, &baseline)
        .unwrap()
        .cancel("Cancelled in UI test")
        .unwrap();
    let run = list_runs(&store).unwrap().remove(0);
    let mut h = draft.window();
    let extra = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    menu(&mut h, "Revision History…");
    button(&mut h, "Recorded Runs");
    h.get_by_label_contains("Inventory control study · Cancelled");
    button(&mut h, "Open Baseline Trial");
    h.get_by_label_contains("Read-only trial · Run");
    h.get_by_label("Recorded Outcome").click();
    h.run();
    h.get_by_label("Cancelled in UI test");
    button(&mut h, "Return to Draft");
    menu(&mut h, "Revision History…");
    button(&mut h, "Recorded Runs");
    button(&mut h, "Open Replay Trial");
    h.get_by_label_contains("Editable detached trial · Run");
    button(&mut h, "Return to Draft");
    menu(&mut h, "Revision History…");
    button(&mut h, "Recorded Runs");
    button(&mut h, "Save Baseline as Revision");
    enter(&mut h, "Creator", "Process engineer");
    button(&mut h, "Save Revision");
    assert_eq!(store.history().unwrap().revisions[1].snapshot, run.snapshot);
    assert!(
        store
            .load_revision(2)
            .unwrap()
            .flowsheet
            .unit(extra)
            .is_none()
    );
    assert!(h.state().editor().fs.unit(extra).is_some());
}

#[test]
fn revision_ui_returns_to_the_matching_run_and_selected_revision() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut baseline = Project::load(&draft.0).unwrap();
    baseline.inventory_control = Some(flowsheet_project::InventoryControlStudy::example());
    store
        .save_revision(None, &baseline, "Engineer", "Selected baseline", None)
        .unwrap();
    store
        .save_revision(Some(1), &baseline, "Engineer", "Shared baseline", None)
        .unwrap();
    RunCapture::inventory(&store, &baseline)
        .unwrap()
        .cancel("First matching run")
        .unwrap();
    RunCapture::inventory(&store, &baseline)
        .unwrap()
        .cancel("Second matching run")
        .unwrap();
    let selected_run = list_runs(&store).unwrap().pop().unwrap();
    let mut other = baseline.clone();
    other.flowsheet.add_unit(UnitKind::Product);
    store
        .save_revision(Some(2), &other, "Engineer", "Different baseline", None)
        .unwrap();
    RunCapture::inventory(&store, &other)
        .unwrap()
        .cancel("Different run")
        .unwrap();
    let unrelated = list_runs(&store).unwrap().remove(0);

    let mut h = draft.window();
    menu(&mut h, "Revision History…");
    h.get_by_label("Revision 1").click();
    h.run();
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label("Snapshot digest shared with revision 2");
    button(&mut h, "Runs");
    h.get_by_label("Recorded runs matching the snapshot of revision 1");
    assert!(h.query_by_label_contains(&unrelated.id).is_none());
    h.get_by_label_contains(&format!(" · {}", selected_run.id))
        .click();
    h.run();
    h.get_by_label("Run verification").click();
    h.run();
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    button(&mut h, "Open Recorded Outcome");
    h.get_by_label("First matching run");
    button(&mut h, "Return to Review");
    h.get_by_label("Recorded runs matching the snapshot of revision 1");
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    button(&mut h, "Open Replay Trial");
    open_menu_path(&mut h, &["Insert"]);
    h.get_by_role_and_label(Role::MenuItem, "Product").click();
    h.run();
    button(&mut h, "Return to Review");
    button(&mut h, "Discard Trial and Return");
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    back(&mut h);
    h.get_by_label("Revision 1 details");
    assert_eq!(h.get_all_by_label("Selected baseline").count(), 2);
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    h.get_by_label("Read-only trial · Revision 1");
    button(&mut h, "Return to Review");
    h.get_by_label("Revision 1 details");
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    button(&mut h, "Return to Draft");
    h.get_by_role_and_label(Role::MenuItem, "File");
    assert!(h.query_by_label("Revision History").is_none());
}
