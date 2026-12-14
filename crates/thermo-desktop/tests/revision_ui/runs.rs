use chrono::{TimeZone, Utc};
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Event, Key, Pos2, ViewportCommand};
use egui_kittest::kittest::{NodeT, Queryable};
use engineering_desktop_style::theme::ThemePreset;
use flowsheet_core::UnitKind;
use flowsheet_project::Project;
use flowsheet_project::study_run::{RunCapture, list_runs};

use super::super::{LayoutStorage, check_snapshot, click_at, harness, key, open_menu_path};
use super::{TestDraft, back, button, enter, fix_snapshot_clock, menu};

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
    menu(&mut h, "Revision history…");
    button(&mut h, "Recorded runs");
    h.get_by_label_contains("Inventory control study · Cancelled");
    assert!(h.query_by_label_contains(&run.id).is_none());
    button(&mut h, "Open inputs (read-only)");
    h.get_by_label_contains("Read-only copy · Run 1 ·");
    assert!(h.query_by_label_contains(&run.id).is_none());
    h.get_by_role_and_label(Role::Tab, "Recorded results")
        .click();
    h.run();
    h.get_by_role_and_label(Role::TabPanel, "Recorded results");
    h.get_by_label("Cancelled in UI test");
    button(&mut h, "Return to draft");
    menu(&mut h, "Revision history…");
    button(&mut h, "Recorded runs");
    button(&mut h, "Re-run in editable copy");
    h.get_by_label_contains("Editable copy · Run 1 ·");
    assert!(h.query_by_label_contains(&run.id).is_none());
    button(&mut h, "Return to draft");
    menu(&mut h, "Revision history…");
    button(&mut h, "Recorded runs");
    button(&mut h, "Save inputs as revision");
    enter(&mut h, "Creator", "Process engineer");
    button(&mut h, "Save revision");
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
    menu(&mut h, "Revision history…");
    h.get_by_label("Revision 1").click();
    h.run();
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label("Snapshot digest shared with revision 2");
    button(&mut h, "Runs");
    h.get_by_label("Recorded runs matching the snapshot of revision 1");
    assert!(h.query_by_label_contains(&unrelated.id).is_none());
    assert!(h.query_by_label_contains("Run 3 ·").is_none());
    h.get_by_label_contains("Run 1 ·").click();
    h.run();
    h.get_by_label("Verification").click();
    h.run();
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    button(&mut h, "View results");
    h.get_by_label("First matching run");
    button(&mut h, "Return to review");
    h.get_by_label("Recorded runs matching the snapshot of revision 1");
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    button(&mut h, "Re-run in editable copy");
    open_menu_path(&mut h, &["Insert"]);
    h.get_by_role_and_label(Role::MenuItem, "Product").click();
    h.run();
    button(&mut h, "Return to review");
    button(&mut h, "Discard changes and return");
    h.get_by_label(&format!("Run ID {}", selected_run.id));
    back(&mut h);
    h.get_by_label("Revision 1 details");
    assert_eq!(h.get_all_by_label("Selected baseline").count(), 2);
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    h.get_by_label("Read-only copy · Revision 1");
    button(&mut h, "Return to review");
    h.get_by_label("Revision 1 details");
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    button(&mut h, "Return to draft");
    h.get_by_role_and_label(Role::MenuItem, "File");
    assert!(h.query_by_label("Revision history").is_none());
}

#[test]
fn revision_ui_titles_and_inspects_copies_in_every_theme() {
    let draft = TestDraft::new();
    let mut project = Project::load(&draft.0).unwrap();
    project.flowsheet = Default::default();
    project.feeds.clear();
    project.layout.clear();
    let unit = project.flowsheet.add_unit(UnitKind::Product);
    project.layout.insert(unit, [0.0, 0.0]);
    let name = &project.flowsheet.unit(unit).unwrap().name;
    draft
        .store()
        .save_revision(None, &project, "Engineer", "", None)
        .unwrap();

    for theme in ThemePreset::ALL {
        let mut storage = LayoutStorage::default();
        ThemePreset::save(Some(theme), &mut storage);
        let mut h = harness(
            thermo_desktop::FlowsheetApp::with_file(draft.0.clone())
                .with_saved_workspace_layout(Some(&storage)),
            theme.base(),
        );
        menu(&mut h, "Revision history…");
        let mut icon_heights = Vec::new();
        for (action, state) in [
            ("Open read-only copy", "Read-only copy"),
            ("Open editable copy", "Editable copy"),
        ] {
            button(&mut h, "Open copy");
            h.get_by_role_and_label(Role::Button, action).click();
            let expected = format!("{state} · Revision 1");
            let issued = (0..4).any(|_| {
                h.step();
                h.output().viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .iter()
                    .rev()
                    .find_map(|cmd| match cmd {
                        ViewportCommand::Title(title) => Some(title),
                        _ => None,
                    })
                    == Some(&expected)
            });
            assert!(issued, "{theme:?}: expected window title {expected}");
            h.run();
            let banner = h.get_by_label_contains(&expected).rect();
            let tabs = h.get_by_role_and_label(Role::TabList, "Workspace");
            let flowsheet = tabs.get_by_role_and_label(Role::Tab, "Flowsheet");
            let properties = tabs.get_by_role_and_label(Role::Tab, "Properties");
            assert!(flowsheet.rect().top() >= banner.bottom());
            assert!(flowsheet.rect().height() >= 28.0);
            assert_eq!(properties.rect().top(), flowsheet.rect().top());
            flowsheet.focus();
            h.run();
            key(&mut h, Key::ArrowRight);
            let properties = h.get_by_role_and_label(Role::Tab, "Properties");
            assert!(properties.is_focused());
            assert_eq!(properties.accesskit_node().is_selected(), Some(true));
            h.get_by_role_and_label(Role::TabPanel, "Properties");
            key(&mut h, Key::ArrowLeft);
            assert!(h.get_by_role_and_label(Role::Tab, "Flowsheet").is_focused());
            let mut icon = egui::Rect::NOTHING;
            let mut text_height = 0.0;
            for clipped in &h.output().shapes {
                if let egui::Shape::Text(text) = &clipped.shape
                    && text.galley.text().starts_with(&expected)
                {
                    text_height = text.galley.mesh_bounds.height();
                }
                let bounds = clipped.shape.visual_bounding_rect();
                if bounds.is_positive()
                    && bounds.max.x <= banner.min.x
                    && bounds.min.y >= banner.min.y
                    && bounds.max.y <= banner.max.y
                {
                    icon = icon.union(bounds);
                }
            }
            assert!(
                (0.8 * text_height..=1.2 * text_height).contains(&icon.height()),
                "{theme:?}: {state} icon is {} pt, text is {text_height} pt",
                icon.height()
            );
            icon_heights.push(icon.height());
            if state == "Read-only copy" {
                let canvas = h
                    .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                    .rect();
                click_at(&mut h, canvas.center());
                let selected = format!("{name} (Product)");
                h.get_by_role_and_label(Role::Status, &selected);
                h.get_by_role_and_label(Role::ComboBox, "Inspect item");
                key(&mut h, Key::Delete);
                h.get_by_role_and_label(Role::Status, &selected);
            }
            button(&mut h, "Return to review");
        }
        assert!((icon_heights[0] - icon_heights[1]).abs() < 0.5);
    }
}

#[test]
fn revision_ui_runs_and_copy_banners_light() {
    snapshot_runs_and_copies(egui::Theme::Light, "light");
}

#[test]
fn revision_ui_runs_and_copy_banners_dark() {
    snapshot_runs_and_copies(egui::Theme::Dark, "dark");
}

fn snapshot_runs_and_copies(theme: egui::Theme, suffix: &str) {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut project = Project::load(&draft.0).unwrap();
    let study = flowsheet_project::InventoryControlStudy::example();
    project.inventory_control = Some(study);
    store
        .save_revision(None, &project, "Engineer", "", None)
        .unwrap();
    store
        .save_revision(Some(1), &project, "Engineer", "", None)
        .unwrap();
    RunCapture::inventory(&store, &project)
        .unwrap()
        .complete_inventory(study)
        .unwrap();
    project.flowsheet.add_unit(UnitKind::Product);
    RunCapture::inventory(&store, &project)
        .unwrap()
        .cancel("Calculation cancelled before completion.")
        .unwrap();

    for (minute, run) in [40, 42]
        .into_iter()
        .zip(list_runs(&store).unwrap().iter().rev())
    {
        let path = store
            .directory()
            .join("runs")
            .join(&run.id)
            .join("run.json");
        let mut record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let started = Utc
            .with_ymd_and_hms(2026, 12, 11, 14, minute, 0)
            .unwrap()
            .timestamp();
        record["started_at_unix_s"] = started.into();
        record["completed_at_unix_s"] = (started + 60).into();
        std::fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
    }
    let mut h = draft.window_with_theme(theme);
    fix_snapshot_clock(&h.ctx);
    menu(&mut h, "Revision history…");
    button(&mut h, "Recorded runs");
    for column in ["Run", "Started", "Kind", "Outcome", "Matches"] {
        h.get_by_label(column);
    }
    h.get_by_label("revisions 1, 2");
    h.get_by_label("11 Dec 2026 14:42");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, &format!("recorded_runs_{suffix}"));
    back(&mut h);
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    h.get_by_label("Read-only copy · Revision 2");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, &format!("read_only_copy_{suffix}"));
    button(&mut h, "Return to review");
    button(&mut h, "Open copy");
    button(&mut h, "Open editable copy");
    h.get_by_label("Editable copy · Revision 2 · changes are not saved to the draft");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, &format!("editable_copy_{suffix}"));
}
