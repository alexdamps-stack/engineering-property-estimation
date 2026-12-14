use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use engineering_desktop_style::theme::ThemePreset;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::study_run::{RunCapture, list_runs};
use thermo_desktop::FlowsheetApp;

use super::super::{LayoutStorage, harness, key, key_with_modifiers, open_menu_path};
use super::{TestDraft, back, button, enter, menu};

#[test]
fn revision_ui_compares_issues_and_restores_with_a_dirty_draft_checkpoint() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut h = window_with_name(&draft, egui::Theme::Light, "Process engineer");
    let canonical = std::fs::read(&draft.0).unwrap();
    let initial_count = h.state().editor().fs.units().count();
    assert!(!store.directory().exists());
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    assert!(!store.directory().exists());

    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    menu(&mut h, "Save revision…");
    button(&mut h, "Save revision");
    let first = store.history().unwrap().revisions.remove(0);
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label(&format!("Snapshot digest {}", first.snapshot));
    assert!(h.query_by_label("Unissued").is_none());
    button(&mut h, "Issue…");
    enter(&mut h, "Reason", "Approved for review");
    button(&mut h, "Issue revision");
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
    menu(&mut h, "Revision history…");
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

    menu(&mut h, "Revision history…");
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

    menu(&mut h, "Revision history…");
    button(&mut h, "Restore…");
    h.get_by_label_contains("A checkpoint revision will preserve your current draft");
    let reason = h.get_by_role_and_label(Role::TextInput, "Restore reason");
    assert_eq!(
        reason.accesskit_node().data().placeholder(),
        Some("Required")
    );
    enter(&mut h, "Restore reason", "Return to approved basis");
    button(&mut h, "Restore as new revision");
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
    let mut other = baseline.clone();
    other.flowsheet.add_unit(UnitKind::Product);
    RunCapture::inventory(&store, &other)
        .unwrap()
        .complete_inventory(study)
        .unwrap();

    let mut h = window_with_name(&draft, egui::Theme::Light, "Process engineer");
    menu(&mut h, "Revision history…");
    button(&mut h, "Issue…");
    enter(&mut h, "Reason", "Approved for review");
    h.get_by_role_and_label(Role::ComboBox, "Cite run (optional)")
        .click();
    h.run();
    assert!(h.query_by_label_contains(" · Cancelled").is_none());
    assert!(h.query_by_label_contains(&cancelled.id).is_none());
    assert!(h.query_by_label_contains(&completed.id).is_none());
    assert!(h.query_by_label_contains("Run 1 ·").is_none());
    assert!(h.query_by_label_contains("Run 3 ·").is_none());
    h.get_by_label_contains("Run 2 ·").click();
    h.run();
    button(&mut h, "Issue revision");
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
fn revision_ui_remembers_the_preferences_name_in_every_form_and_the_composer() {
    let draft = TestDraft::new();
    let store = draft.store();
    let project = Project::load(&draft.0).unwrap();
    store
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();
    RunCapture::inventory(&store, &project)
        .unwrap()
        .cancel("Cancelled in UI test")
        .unwrap();

    let mut h = draft.window();
    menu(&mut h, "Preferences…");
    h.get_by_role_and_label(Role::Tab, "Behaviour").click();
    h.run();
    replace_text(&mut h, "Your name", "Taylor Example");
    assert_name(&h, "Your name");
    button(&mut h, "Close");
    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    assert_eq!(
        eframe::get_value::<String>(&storage, "desktop_your_name_v1").as_deref(),
        Some("Taylor Example")
    );
    let mut h = reopen(&draft, &storage, egui::Theme::Light);

    menu(&mut h, "Save revision…");
    assert_name(&h, "Creator");
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Note")
            .is_focused()
    );
    replace_text(&mut h, "Creator", "Guest engineer");
    key(&mut h, Key::Enter);
    assert_eq!(
        store.history().unwrap().revisions[1].author,
        "Guest engineer"
    );

    button(&mut h, "Issue…");
    assert_name(&h, "Issued by");
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Reason")
            .is_focused()
    );
    back(&mut h);
    button(&mut h, "Restore…");
    assert_name(&h, "Creator");
    back(&mut h);
    button(&mut h, "Review");
    button(&mut h, "Request review…");
    assert_name(&h, "Creator");
    back(&mut h);
    button(&mut h, "Recorded runs");
    button(&mut h, "Save inputs as revision");
    assert_name(&h, "Creator");
}

#[test]
fn revision_ui_focuses_the_missing_name_and_saves_on_enter_when_valid() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut h = window_with_name(&draft, egui::Theme::Light, "");
    menu(&mut h, "Save revision…");
    let creator = h.get_by_role_and_label(Role::TextInput, "Creator");
    assert!(creator.is_focused());
    assert_eq!(
        creator.accesskit_node().data().description(),
        Some("Required")
    );
    let note = h.get_by_role_and_label(Role::TextInput, "Note");
    assert_eq!(note.accesskit_node().data().description(), Some("Optional"));
    assert_eq!(
        creator.accesskit_node().data().placeholder(),
        Some("Required")
    );
    h.get_by_label("Enter your name.");
    let save = h.get_by_role_and_label(Role::Button, "Save revision");
    assert!(save.accesskit_node().is_disabled());
    assert_eq!(
        save.accesskit_node().data().description(),
        Some("Enter your name.")
    );
    key(&mut h, Key::Enter);
    assert!(!store.directory().exists());
    h.event(egui::Event::Text("Taylor Example".into()));
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(
        store.history().unwrap().revisions[0].author,
        "Taylor Example"
    );
}

#[test]
fn revision_ui_labels_a_reissue_and_shows_the_previous_issue() {
    let draft = TestDraft::new();
    let store = draft.store();
    let project = Project::load(&draft.0).unwrap();
    store
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();
    store
        .issue_revision(Some(1), 1, "Previous engineer", "First approval")
        .unwrap();
    let mut h = window_with_name(&draft, egui::Theme::Light, "Taylor Example");
    menu(&mut h, "Revision history…");
    button(&mut h, "Issue…");
    h.get_by_role_and_label(Role::Dialog, "Re-issue revision 1");
    h.get_by_label_contains("Issued by Previous engineer · ");
    h.get_by_label("First approval");
    let issued_by = h.get_by_role_and_label(Role::TextInput, "Issued by");
    let reason = h.get_by_role_and_label(Role::TextInput, "Reason");
    let cite = h.get_by_role_and_label(Role::ComboBox, "Cite run (optional)");
    assert!(issued_by.rect().max.y < reason.rect().min.y);
    assert!(reason.rect().max.y < cite.rect().min.y);
    assert_eq!(
        reason.accesskit_node().data().description(),
        Some("Required")
    );
    assert_eq!(
        reason.accesskit_node().data().placeholder(),
        Some("Required")
    );
    let submit = h.get_by_role_and_label(Role::Button, "Re-issue revision");
    assert!(submit.accesskit_node().is_disabled());
    h.get_by_label("Enter a reason.");
    enter(&mut h, "Reason", "Updated approval");
    key(&mut h, Key::Enter);
    h.get_by_label("Re-issued revision 1.");
    let issues = store.history().unwrap().issues;
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[1].author, "Taylor Example");
    assert_eq!(issues[1].reason, "Updated approval");
}

#[test]
fn revision_ui_exposes_the_required_cue_in_every_theme() {
    let draft = TestDraft::new();
    for theme in ThemePreset::ALL {
        let mut storage = LayoutStorage::default();
        ThemePreset::save(Some(theme), &mut storage);
        eframe::set_value(&mut storage, "desktop_your_name_v1", &"");
        let mut h = reopen(&draft, &storage, theme.base());
        menu(&mut h, "Save revision…");
        let name = h.get_by_role_and_label(Role::TextInput, "Creator");
        assert_eq!(name.accesskit_node().data().placeholder(), Some("Required"));
        assert_eq!(name.accesskit_node().data().description(), Some("Required"));
        assert!(name.is_focused(), "{theme:?}");
    }
}

#[test]
fn revision_ui_links_to_the_full_comparison_for_a_large_restore() {
    let draft = TestDraft::new();
    let project = Project::load(&draft.0).unwrap();
    draft
        .store()
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();
    let mut h = draft.window();
    for _ in 0..6 {
        h.state_mut()
            .editor_mut()
            .add_unit_at(UnitKind::Product, Pos2::ZERO);
    }
    menu(&mut h, "Revision history…");
    button(&mut h, "Restore…");
    h.get_by_label("6 changes");
    h.get_by_label_contains("A checkpoint revision will preserve your current draft");
    h.get_by_role_and_label(Role::Link, "View full comparison")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Compare with current draft");
    h.get_by_label("6 changes");
}

fn replace_text(h: &mut Harness<FlowsheetApp>, field: &str, value: &str) {
    let node = h.get_by_role_and_label(Role::TextInput, field);
    let rect = node.rect();
    node.click();
    h.run();
    let node = h.get_by_role_and_label(Role::TextInput, field);
    assert!(
        node.is_focused(),
        "{field} moved from {rect:?} to {:?}",
        node.rect()
    );
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(egui::Event::Text(value.into()));
    h.run();
}

#[track_caller]
fn assert_name(h: &Harness<FlowsheetApp>, label: &str) {
    let value = h.get_by_role_and_label(Role::TextInput, label);
    assert_eq!(
        value.accesskit_node().data().value(),
        Some("Taylor Example")
    );
}

fn reopen(
    draft: &TestDraft,
    storage: &LayoutStorage,
    theme: egui::Theme,
) -> Harness<'static, FlowsheetApp> {
    let mut app =
        FlowsheetApp::with_file(draft.0.clone()).with_saved_workspace_layout(Some(storage));
    app.editor_mut().status = None;
    harness(app, theme)
}

fn window_with_name(
    draft: &TestDraft,
    theme: egui::Theme,
    name: &str,
) -> Harness<'static, FlowsheetApp> {
    let mut storage = LayoutStorage::default();
    eframe::set_value(&mut storage, "desktop_your_name_v1", &name);
    reopen(draft, &storage, theme)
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
    let mut h = window_with_name(&draft, theme, "Engineer");
    menu(&mut h, "Save revision…");
    enter(&mut h, "Note", "Initial design");
    let back = h.get_by_role_and_label(Role::Link, "← Revision history");
    let close = h.get_by_role_and_label(Role::Button, "Close");
    let save = h.get_by_role_and_label(Role::Button, "Save revision");
    assert!(close.rect().min.x < save.rect().min.x);
    assert!((close.rect().center().y - save.rect().center().y).abs() < 1.0);
    assert!(back.rect().max.y < close.rect().min.y);
    close.focus();
    h.event(eframe::egui::Event::PointerGone);
    h.run();
    super::super::check_snapshot(&mut h, name);
}

#[test]
fn revision_ui_issue_light() {
    snapshot_issue(egui::Theme::Light, "revision_issue_light");
}

#[test]
fn revision_ui_issue_dark() {
    snapshot_issue(egui::Theme::Dark, "revision_issue_dark");
}

fn snapshot_issue(theme: egui::Theme, name: &str) {
    let draft = TestDraft::new();
    let project = Project::load(&draft.0).unwrap();
    draft
        .store()
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();
    let mut h = window_with_name(&draft, theme, "Engineer");
    menu(&mut h, "Revision history…");
    button(&mut h, "Issue…");
    h.event(egui::Event::PointerGone);
    h.run();
    super::super::check_snapshot(&mut h, name);
}
