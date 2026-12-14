use chrono::{TimeZone, Utc};
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use flowsheet_core::UnitKind;
use flowsheet_project::Project;

use super::super::{check_snapshot, harness_at_size, key, key_with_modifiers};
use super::{TestDraft, back, button, enter, fix_snapshot_clock, menu};

#[test]
fn revision_indicator_tracks_changes_since_the_revision() {
    let draft = TestDraft::new();
    let mut h = draft.window();
    h.get_by_role_and_label(Role::Link, "No revisions").focus();
    key(&mut h, Key::Enter);
    h.get_by_label("This project has no revisions.");
    button(&mut h, "Close");

    save_revision(&mut h);
    h.get_by_role_and_label(Role::Link, "Rev 1");
    h.state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    h.run();
    h.get_by_role_and_label(Role::Link, "Rev 1 · modified");
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::Link, "Rev 1 · modified");

    save_revision(&mut h);
    h.get_by_role_and_label(Role::Link, "Rev 2");
    assert!(h.query_by_label("Rev 2 · modified").is_none());
}

fn save_revision(h: &mut egui_kittest::Harness<thermo_desktop::FlowsheetApp>) {
    menu(h, "Save revision…");
    enter(h, "Creator", "Process engineer");
    button(h, "Save revision");
    button(h, "Close");
}

#[test]
fn revision_dialog_keeps_its_bounds_when_changing_screens() {
    let draft = seeded_history();
    for size in [vec2(1280.0, 800.0), vec2(850.0, 640.0)] {
        let mut h = harness_at_size(
            thermo_desktop::FlowsheetApp::with_file(draft.0.clone()),
            egui::Theme::Light,
            size,
        );
        menu(&mut h, "Revision history…");
        let bounds = |h: &egui_kittest::Harness<thermo_desktop::FlowsheetApp>| {
            h.ctx.memory(|memory| {
                memory
                    .area_rect(egui::Id::unique("project revisions"))
                    .unwrap()
            })
        };
        let initial = bounds(&h);
        let footer = h.get_by_role_and_label(Role::Button, "Close").rect();
        assert!(h.ctx.content_rect().contains_rect(initial));
        h.get_by_role_and_label(Role::Button, "Issue…")
            .scroll_to_me();
        h.run();
        button(&mut h, "Issue…");
        h.get_by_role_and_label(Role::Dialog, "Re-issue revision 30");
        assert_eq!(bounds(&h), initial);
        assert_eq!(
            h.get_by_role_and_label(Role::Button, "Close").rect(),
            footer
        );
        back(&mut h);
        button(&mut h, "Recorded runs");
        h.get_by_role_and_label(Role::Dialog, "Recorded runs");
        assert_eq!(bounds(&h), initial);
        back(&mut h);
        assert_eq!(bounds(&h), initial);
    }
}

#[test]
fn revision_table_shows_at_least_ten_recent_notes() {
    let draft = seeded_history();
    let mut h = draft.window();
    menu(&mut h, "Revision history…");
    let bottom = h.get_by_role_and_label(Role::Button, "Close").rect().min.y;
    let mut previous_y = h.get_by_label("Note").rect().max.y;
    for number in (21..=30).rev() {
        let revision = h.get_by_label(&format!("Revision {number}")).rect();
        let note_text = revision_note(number);
        let note = h
            .get_all_by_label(&note_text)
            .find(|node| (node.rect().center().y - revision.center().y).abs() < 2.0)
            .expect("note in the revision row");
        assert!(note.rect().min.y > previous_y);
        assert!(note.rect().max.y < bottom);
        previous_y = note.rect().min.y;
    }
    for label in [
        "Latest",
        "Issued · current",
        "Superseded",
        "Refresh history",
    ] {
        h.get_by_label(label);
    }
    assert!(h.query_by_label("Unissued").is_none());
    button(&mut h, "Refresh history");
    h.get_by_label("Revision 30 details");
    let compare = h.get_by_role_and_label(Role::Button, "Compare");
    let issue = h.get_by_role_and_label(Role::Button, "Issue…");
    let restore = h.get_by_role_and_label(Role::Button, "Restore…");
    assert!(compare.rect().max.y < issue.rect().min.y);
    assert_eq!(issue.rect().min.y, restore.rect().min.y);
    compare.focus();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Button, "With current draft");
    key(&mut h, Key::Escape);
    h.get_by_label("Revision 29").click();
    h.run();
    h.get_by_label("Revision 29 details");
    h.get_by_role_and_label(Role::Link, "Copy issued record");
}

#[test]
fn revision_details_stack_below_the_table_on_narrow_viewports() {
    let draft = seeded_history();
    let mut h = harness_at_size(
        thermo_desktop::FlowsheetApp::with_file(draft.0.clone()),
        egui::Theme::Light,
        vec2(850.0, 640.0),
    );
    menu(&mut h, "Revision history…");
    let table = h.get_by_label("Note").rect();
    let details = h.get_by_label("Revision 30 details").rect();
    assert!(table.max.y < details.min.y);
    assert!(details.min.x < table.min.x);
}

#[test]
fn revision_table_gives_notes_room_without_horizontal_scrolling() {
    let draft = seeded_history();
    for (width, height) in [(1280.0, 800.0), (1024.0, 640.0)] {
        let mut h = harness_at_size(
            thermo_desktop::FlowsheetApp::with_file(draft.0.clone()),
            egui::Theme::Light,
            vec2(width, height),
        );
        menu(&mut h, "Revision history…");
        let note = revision_note(30);
        let row = h.get_by_label("Revision 30").rect();
        let note_cell = h
            .get_all_by_label(&note)
            .map(|node| node.rect())
            .find(|rect| (rect.center().y - row.center().y).abs() < 2.0)
            .expect("note in the revision row");
        let details = h.get_by_label("Revision 30 details").rect();
        assert!(note_cell.max.x < details.min.x);
        assert!(details.max.x < width);
        if width == 1280.0 {
            let prefix: String = note.chars().take(40).collect();
            let displayed = h
                .output()
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == note
                            && note_cell.expand(2.0).contains(text.pos) =>
                    {
                        Some(text.galley.rows[0].text())
                    }
                    _ => None,
                })
                .expect("painted text in the Note column");
            assert!(displayed.starts_with(&prefix), "{displayed}");
            assert!(displayed.ends_with('…'), "{displayed}");
        }

        h.event(egui::Event::PointerMoved(note_cell.center()));
        h.step();
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(-400.0, 0.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(12);
        assert_eq!(h.get_by_label("Revision 30").rect().min.x, row.min.x);
    }
}

#[test]
fn revision_history_light() {
    snapshot_history(
        egui::Theme::Light,
        vec2(1280.0, 800.0),
        "revision_history_light",
    );
}

#[test]
fn revision_history_dark() {
    snapshot_history(
        egui::Theme::Dark,
        vec2(1280.0, 800.0),
        "revision_history_dark",
    );
}

#[test]
fn revision_history_1024() {
    snapshot_history(
        egui::Theme::Light,
        vec2(1024.0, 640.0),
        "revision_history_1024",
    );
}

fn snapshot_history(theme: egui::Theme, size: egui::Vec2, name: &str) {
    let draft = seeded_history();
    let mut app = thermo_desktop::FlowsheetApp::with_file(draft.0.clone());
    app.editor_mut().status = None;
    let mut h = harness_at_size(app, theme, size);
    fix_snapshot_clock(&h.ctx);
    menu(&mut h, "Revision history…");
    h.get_by_role_and_label(Role::Button, "Close").focus();
    h.event(egui::Event::PointerGone);
    h.run();
    check_snapshot(&mut h, name);
}

fn revision_note(number: u64) -> String {
    if number == 30 {
        "Check the feed pressure against the operating envelope before releasing the design".into()
    } else {
        format!("Design update {number}")
    }
}

fn seeded_history() -> TestDraft {
    let draft = TestDraft::new();
    let store = draft.store();
    let project = Project::load(&draft.0).unwrap();
    let mut head = None;
    for number in 1..=30 {
        head = Some(
            store
                .save_revision(head, &project, "A. Engineer", &revision_note(number), None)
                .unwrap()
                .number,
        );
    }
    store
        .issue_revision(head, 29, "B. Reviewer", "Earlier design basis")
        .unwrap();
    store
        .issue_revision(head, 30, "B. Reviewer", "Approved for review")
        .unwrap();

    // Store an absolute UTC timestamp and render it with the fixed snapshot clock.
    let fixed = Utc
        .with_ymd_and_hms(2026, 1, 15, 12, 30, 0)
        .single()
        .unwrap()
        .timestamp();
    let path = store.directory().join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for records in ["revisions", "issues"] {
        for record in manifest[records].as_array_mut().unwrap() {
            record["timestamp_unix_s"] = fixed.into();
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    draft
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

    menu(&mut h, "Save revision…");
    enter(&mut h, "Creator", "Original window");
    button(&mut h, "Save revision");
    h.get_by_label_contains("revision head changed");
    assert_eq!(store.history().unwrap().head(), Some(1));
    back(&mut h);
    h.get_by_label("Other window");
    button(&mut h, "Close");
    let allocated = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    assert!(allocated.0 > 100);

    menu(&mut h, "Save revision…");
    enter(&mut h, "Creator", "Original window");
    button(&mut h, "Save revision");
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

    menu(&mut h, "Revision history…");
    h.get_by_label("Other window");
    h.get_by_label_contains("A newer revision was saved while this draft had changes.");
    button(&mut h, "Close");
    menu(&mut h, "Save revision…");
    enter(&mut h, "Creator", "First window");
    assert!(
        h.get_by_role_and_label(Role::Button, "Save revision")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(store.history().unwrap().head(), Some(1));
}
