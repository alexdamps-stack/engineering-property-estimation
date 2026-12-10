use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Event, Key, Modifiers, Pos2, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use flowsheet_core::UnitKind;
use flowsheet_project::{
    Project,
    revision_diff::compare_projects,
    revisions::RevisionStore,
    study_run::{RunCapture, list_runs},
};
use thermo_desktop::FlowsheetApp;

use super::{harness, key_with_modifiers, open_menu_path};

struct TestDraft(PathBuf);

impl TestDraft {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("thermo-revision-ui-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("test.flowsheet.json");
        FlowsheetApp::with_demonstration()
            .editor_mut()
            .save_to(&path)
            .unwrap();
        Self(path)
    }

    fn store(&self) -> RevisionStore {
        RevisionStore::for_project(&self.0).unwrap()
    }

    fn window(&self) -> Harness<'static, FlowsheetApp> {
        harness(FlowsheetApp::with_file(self.0.clone()), egui::Theme::Light)
    }
}

impl Drop for TestDraft {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

fn menu(h: &mut Harness<FlowsheetApp>, label: &str) {
    open_menu_path(h, &["File"]);
    h.get_by_role_and_label(Role::MenuItem, label).click();
    h.run();
}

fn button(h: &mut Harness<FlowsheetApp>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run();
}

fn enter(h: &mut Harness<FlowsheetApp>, field: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, field).click();
    h.run();
    h.event(Event::Text(text.into()));
    h.run();
}

#[test]
fn revision_ui_compares_issues_and_restores_with_a_dirty_draft_checkpoint() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut h = draft.window();
    let canonical = std::fs::read(&draft.0).unwrap();
    let initial_count = h.state().editor().fs.units().count();
    assert!(!store.directory().exists());
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    assert!(!store.directory().exists());

    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    menu(&mut h, "Save Revision…");
    enter(&mut h, "Creator", "Process engineer");
    button(&mut h, "Save Revision");
    let first = store.history().unwrap().revisions.remove(0);
    h.get_by_label("Snapshot verification").click();
    h.run();
    h.get_by_label(&format!("Snapshot digest {}", first.snapshot));
    h.get_by_label_contains("Revision 1 · Unissued");
    button(&mut h, "Issue Revision");
    enter(&mut h, "Issue reason", "Approved for review");
    button(&mut h, "Issue Revision");
    h.get_by_label_contains("Revision 1 · Issued · Current");
    button(&mut h, "Copy Issued Record");
    h.get_by_label("Copied the issued record for revision 1.");
    assert_eq!(
        store.history().unwrap().issues[0].reason,
        "Approved for review"
    );
    button(&mut h, "Close");

    let added = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    menu(&mut h, "Revision History…");
    button(&mut h, "Compare to Draft");
    h.get_by_label_contains("Changes from revision 1 to the current draft");
    h.get_by_label("1 change");
    button(&mut h, "Back to History");
    button(&mut h, "Open Read-Only Trial");
    h.get_by_label("Read-only trial · Revision 1");
    assert!(h.query_by_role_and_label(Role::MenuItem, "File").is_none());
    button(&mut h, "Return to Draft");
    assert!(h.state().editor().fs.unit(added).is_some());

    menu(&mut h, "Revision History…");
    button(&mut h, "Open Editable Trial");
    h.get_by_label("Editable detached trial · Revision 1");
    open_menu_path(&mut h, &["Insert"]);
    h.get_by_role_and_label(Role::MenuItem, "Product").click();
    h.run();
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    button(&mut h, "Return to Draft");
    button(&mut h, "Discard Trial and Return");
    assert!(h.state().editor().fs.unit(added).is_some());
    assert_eq!(h.state().editor().fs.units().count(), initial_count + 1);
    assert_eq!(store.history().unwrap().head(), Some(1));

    menu(&mut h, "Revision History…");
    button(&mut h, "Restore as New");
    h.get_by_label_contains("A checkpoint revision will preserve your current draft");
    enter(&mut h, "Creator", "Process engineer");
    enter(&mut h, "Restore reason", "Return to approved basis");
    button(&mut h, "Restore as New Revision");
    h.get_by_label_contains("The previous draft was saved as revision 2");
    let history = store.history().unwrap();
    assert_eq!(history.head(), Some(3));
    assert_eq!(history.revisions[2].restored_from, Some(1));
    let restored = store.load_revision(3).unwrap();
    assert!(compare_projects(&store.load_revision(1).unwrap(), &restored).is_empty());
    assert!(restored.flowsheet.allocation_floors()[0] >= added.0);
    assert!(
        store
            .load_revision(2)
            .unwrap()
            .flowsheet
            .unit(added)
            .is_some()
    );
    assert_eq!(h.state().editor().fs.units().count(), initial_count);
    let next = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    assert_ne!(next, added);
    assert_eq!(std::fs::read(&draft.0).unwrap(), canonical);
}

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
    button(&mut h, "Review Revision History");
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
    h.get_by_label_contains("Revision 1 · Unissued").click();
    h.run();
    h.get_by_label("Snapshot digest shared with revision 2");
    button(&mut h, "Matching Recorded Runs");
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
    button(&mut h, "Back to History");
    h.get_by_label_contains("Selected baseline");
    button(&mut h, "Open Read-Only Trial");
    h.get_by_label("Read-only trial · Revision 1");
    button(&mut h, "Return to Review");
    h.get_by_label_contains("Selected baseline");
    button(&mut h, "Open Read-Only Trial");
    button(&mut h, "Return to Draft");
    h.get_by_role_and_label(Role::MenuItem, "File");
    assert!(h.query_by_label("Revision History").is_none());
}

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
    button(&mut h, "Compare to Saved Revision");
    h.get_by_label("Changes from revision 3 to revision 2");
    h.get_by_label("1 change");
    h.get_by_role_and_label(Role::ComboBox, "Compare with revision")
        .click();
    h.run();
    h.get_by_label("Revision 1").click();
    h.run();
    h.get_by_label("Changes from revision 3 to revision 1");
    h.get_by_label("2 changes");
    button(&mut h, "Back to History");
    h.get_by_label_contains("Two additions");
}

#[test]
fn revision_ui_cites_a_completed_matching_run_when_issuing() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut baseline = Project::load(&draft.0).unwrap();
    let study = flowsheet_project::InventoryControlStudy::example();
    baseline.inventory_control = Some(study);
    store
        .save_revision(None, &baseline, "Engineer", "Selected baseline", None)
        .unwrap();
    RunCapture::inventory(&store, &baseline)
        .unwrap()
        .cancel("Cancelled")
        .unwrap();
    let cancelled = list_runs(&store).unwrap().remove(0);
    RunCapture::inventory(&store, &baseline)
        .unwrap()
        .complete_inventory(study)
        .unwrap();
    let completed = list_runs(&store).unwrap().remove(0);

    let mut h = draft.window();
    menu(&mut h, "Revision History…");
    button(&mut h, "Issue Revision");
    enter(&mut h, "Issued by", "Process engineer");
    enter(&mut h, "Issue reason", "Approved for review");
    h.get_by_role_and_label(Role::ComboBox, "Cite recorded run (optional)")
        .click();
    h.run();
    assert!(h.query_by_label_contains(&cancelled.id).is_none());
    h.get_by_label_contains(&format!("{} ·", completed.id))
        .click();
    h.run();
    button(&mut h, "Issue Revision");
    assert_eq!(
        store.history().unwrap().issues[0].cited_run.as_deref(),
        Some(completed.id.as_str())
    );
    h.get_by_label(&format!("Cited run {}", completed.id));
}
