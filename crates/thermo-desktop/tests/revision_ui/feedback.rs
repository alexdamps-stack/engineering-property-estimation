use chrono::{TimeZone, Utc};
use eframe::egui::{Event, Key, Modifiers, Theme, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use engineering_desktop_style::theme::ThemePreset;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;
use flowsheet_project::review::{
    REVIEW_FILE, ReviewAction, ReviewAnchor, ReviewObject, ReviewStore,
};
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::revisions::RevisionRecord;
use thermo_desktop::FlowsheetApp;

use super::super::{LayoutStorage, check_snapshot, harness, key, key_with_modifiers};

use super::{TestDraft, back, button, enter, fix_snapshot_clock, menu};

#[test]
fn revision_ui_feedback_uses_the_shared_history_navigation() {
    let draft = TestDraft::new();
    let project = Project::load(&draft.0).unwrap();
    draft
        .store()
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();

    let mut h = draft.window();
    menu(&mut h, "Revision history…");
    assert!(h.query_by_label("← Revision history").is_none());
    button(&mut h, "Review");
    h.get_by_role_and_label(Role::Dialog, "Revision review");
    h.get_by_role_and_label(Role::Button, "Refresh review comments");
    back(&mut h);
    h.get_by_label("Revision 1 details");
    assert!(h.query_by_label("← Revision history").is_none());
    button(&mut h, "Close");
    assert!(h.query_by_label("Revision 1 details").is_none());
}

#[test]
fn revision_ui_frame_supports_keyboard_navigation_in_each_theme() {
    let draft = TestDraft::new();
    let project = Project::load(&draft.0).unwrap();
    let store = draft.store();
    let revision = store
        .save_revision(None, &project, "Engineer", "Baseline", None)
        .unwrap();
    add_request(&ReviewStore::new(&store), &revision);
    for preset in ThemePreset::ALL {
        let mut storage = LayoutStorage::default();
        ThemePreset::save(Some(preset), &mut storage);
        let mut h = harness(
            FlowsheetApp::with_file(draft.0.clone()).with_saved_workspace_layout(Some(&storage)),
            preset.base(),
        );
        menu(&mut h, "Save revision…");
        h.get_by_role_and_label(Role::Link, "← Revision history")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::Dialog, "Revision history");
        h.get_by_role_and_label(Role::Button, "Review").focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_label("Review comments · 0 open");
        h.get_by_role_and_label(Role::Button, "Request review…")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::MultilineTextInput, "Review instructions");
        key(&mut h, Key::Escape);
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Revision review")
                .is_none()
        );
    }
}

#[test]
fn revision_ui_feedback_search_narrows_over_a_hundred_anchors() {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut baseline = Project::load(&draft.0).unwrap();
    let additions: Vec<_> = (0..124)
        .map(|_| baseline.flowsheet.add_unit(UnitKind::Product))
        .collect();
    let first = store
        .save_revision(None, &baseline, "Engineer", "Original design", None)
        .unwrap();
    let mut changed = baseline.clone();
    for (index, id) in additions.iter().enumerate() {
        assert!(
            changed
                .flowsheet
                .rename_unit(*id, format!("Outlet {index}"))
        );
    }
    let needle = *additions.last().unwrap();
    assert!(changed.flowsheet.rename_unit(needle, "Final condenser"));
    let revision = store
        .save_revision(
            Some(first.number),
            &changed,
            "Engineer",
            "Named outlets",
            None,
        )
        .unwrap();
    let changes = compare_projects(&baseline, &changed);
    assert!(changes.len() > 100);
    let target = changes
        .iter()
        .find(|change| change.identity == ReviewObject::Unit(needle.0))
        .unwrap();
    let target_label = format!("{} · {}", target.object, target.field);
    add_request(&ReviewStore::new(&store), &revision);

    let mut h = draft.window();
    menu(&mut h, "Revision history…");
    button(&mut h, "Review");
    button(&mut h, "Share");
    h.get_by_label("Export review package…");
    h.get_by_label("Export review comments…");
    h.get_by_label("Import review comments…");
    key(&mut h, Key::Escape);

    button(&mut h, "New comment");
    h.get_by_role_and_label(Role::ComboBox, "Comparison revision");
    h.get_by_role_and_label(Role::ComboBox, "Comment anchor")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label("Changes");
    enter(&mut h, "Search anchors", "missing anchor");
    h.get_by_label("No matching anchors.");
    h.get_by_role_and_label(Role::TextInput, "Search anchors")
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("CHANGES condenser final".into()));
    h.run();
    assert!(h.query_by_label("No matching anchors.").is_none());
    assert!(h.query_by_label("Whole revision").is_none());
    h.get_by_role_and_label(Role::Button, &target_label);
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Search anchors")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    let anchor = h
        .get_by_role_and_label(Role::ComboBox, "Comment anchor")
        .accesskit_node();
    assert_eq!(anchor.value(), Some(target_label));
    assert!(h.query_by_label("Search anchors").is_none());
}

fn add_request(review: &ReviewStore<'_>, revision: &RevisionRecord) -> String {
    review
        .append(
            "Morgan Lee",
            ReviewAction::Request {
                revision: revision.number,
                snapshot: revision.snapshot.clone(),
                message: "Check the cooling margin and the specified feed pressure.".into(),
            },
        )
        .unwrap()
        .id
}

#[test]
fn snapshot_revision_feedback_light() {
    snapshot_feedback(Theme::Light, "revision_feedback_light");
}

#[test]
fn snapshot_revision_feedback_dark() {
    snapshot_feedback(Theme::Dark, "revision_feedback_dark");
}

fn snapshot_feedback(theme: Theme, name: &str) {
    let draft = TestDraft::new();
    let store = draft.store();
    let project = Project::load(&draft.0).unwrap();
    let revision = store
        .save_revision(None, &project, "Morgan Lee", "Design freeze", None)
        .unwrap();
    let review = ReviewStore::new(&store);
    let request_id = add_request(&review, &revision);
    let open = "Confirm the cooling duty margin with the higher summer inlet temperature and verify the corresponding process design allowances.";
    for (actor, message, resolved) in [
        ("Alex Rivera", open, false),
        ("Sam Malik", "Verify the specified feed pressure.", true),
    ] {
        let comment = review
            .append(
                actor,
                ReviewAction::Comment {
                    request_id: request_id.clone(),
                    anchor: ReviewAnchor::Revision,
                    message: message.into(),
                },
            )
            .unwrap();
        if resolved {
            review
                .append(
                    "Morgan Lee",
                    ReviewAction::Resolve {
                        comment_id: comment.id,
                        resolved: true,
                        message: "Confirmed against the process basis.".into(),
                    },
                )
                .unwrap();
        }
    }
    // Keep the displayed request date stable across test runs and time zones.
    let path = store.directory().join(REVIEW_FILE);
    let mut artifact: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let timestamp = Utc
        .with_ymd_and_hms(2026, 6, 1, 9, 10, 0)
        .single()
        .unwrap()
        .timestamp();
    artifact["events"][0]["timestamp_unix_s"] = serde_json::json!(timestamp);
    std::fs::write(path, serde_json::to_vec(&artifact).unwrap()).unwrap();

    let mut storage = LayoutStorage::default();
    eframe::set_value(&mut storage, "desktop_your_name_v1", &"Morgan Lee");
    let mut app =
        FlowsheetApp::with_file(draft.0.clone()).with_saved_workspace_layout(Some(&storage));
    app.editor_mut().status = None;
    let mut h = harness(app, theme);
    fix_snapshot_clock(&h.ctx);
    menu(&mut h, "Revision history…");
    button(&mut h, "Review");
    h.get_by_label_contains("Open · Alex Rivera · Confirm the cooling duty margin")
        .click();
    h.run();
    h.get_by_label(open);
    h.get_by_label_contains("Resolved · Sam Malik · Verify the specified feed pressure.");
    button(&mut h, "New comment");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, name);
}
