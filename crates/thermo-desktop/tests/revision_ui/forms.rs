use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::Queryable;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::study_run::{RunCapture, list_runs};

use super::super::{key_with_modifiers, open_menu_path};
use super::{TestDraft, back, button, enter, menu};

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
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label(&format!("Snapshot digest {}", first.snapshot));
    h.get_by_label("Unissued");
    button(&mut h, "Issue…");
    enter(&mut h, "Issue reason", "Approved for review");
    button(&mut h, "Issue Revision");
    h.get_by_label("Issued · current");
    h.get_by_role_and_label(Role::Link, "Copy issued record")
        .click();
    h.run();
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
    button(&mut h, "Compare");
    button(&mut h, "With current draft");
    h.get_by_label_contains("Changes from revision 1 to the current draft");
    h.get_by_label("1 change");
    back(&mut h);
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    h.get_by_label("Read-only copy · Revision 1");
    assert!(h.query_by_role_and_label(Role::MenuItem, "File").is_none());
    button(&mut h, "Return to draft");
    assert!(h.state().editor().fs.unit(added).is_some());

    menu(&mut h, "Revision History…");
    button(&mut h, "Open copy");
    button(&mut h, "Open editable copy");
    h.get_by_label("Editable copy · Revision 1 · changes are not saved to the draft");
    open_menu_path(&mut h, &["Insert"]);
    h.get_by_role_and_label(Role::MenuItem, "Product").click();
    h.run();
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    button(&mut h, "Return to draft");
    button(&mut h, "Discard changes and return");
    assert!(h.state().editor().fs.unit(added).is_some());
    assert_eq!(h.state().editor().fs.units().count(), initial_count + 1);
    assert_eq!(store.history().unwrap().head(), Some(1));

    menu(&mut h, "Revision History…");
    button(&mut h, "Restore…");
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
    button(&mut h, "Issue…");
    enter(&mut h, "Issued by", "Process engineer");
    enter(&mut h, "Issue reason", "Approved for review");
    h.get_by_role_and_label(Role::ComboBox, "Cite recorded run (optional)")
        .click();
    h.run();
    assert!(h.query_by_label_contains(&cancelled.id).is_none());
    assert!(h.query_by_label_contains(&completed.id).is_none());
    assert!(h.query_by_label_contains("Run 1 ·").is_none());
    h.get_by_label_contains("Run 2 ·").click();
    h.run();
    button(&mut h, "Issue Revision");
    assert_eq!(
        store.history().unwrap().issues[0].cited_run.as_deref(),
        Some(completed.id.as_str())
    );
    h.get_by_label_contains("Cited run · Run 2 ·");
    assert!(h.query_by_label_contains(&completed.id).is_none());
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label(&format!("Cited run {}", completed.id));
}

#[test]
fn revision_ui_frame_light() {
    snapshot_frame(eframe::egui::Theme::Light, "revision_frame_light");
}

#[test]
fn revision_ui_frame_dark() {
    snapshot_frame(eframe::egui::Theme::Dark, "revision_frame_dark");
}

fn snapshot_frame(theme: eframe::egui::Theme, name: &str) {
    let draft = TestDraft::new();
    let mut h = draft.window_with_theme(theme);
    menu(&mut h, "Save Revision…");
    enter(&mut h, "Creator", "Engineer");
    enter(&mut h, "Note", "Initial design");
    let back = h.get_by_role_and_label(Role::Link, "← Revision history");
    let close = h.get_by_role_and_label(Role::Button, "Close");
    let save = h.get_by_role_and_label(Role::Button, "Save Revision");
    assert!(close.rect().min.x < save.rect().min.x);
    assert!((close.rect().center().y - save.rect().center().y).abs() < 1.0);
    assert!(back.rect().max.y < close.rect().min.y);
    close.focus();
    h.event(eframe::egui::Event::PointerGone);
    h.run();
    super::super::check_snapshot(&mut h, name);
}
