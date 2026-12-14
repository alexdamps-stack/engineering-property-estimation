use chrono::{TimeZone, Utc};
use eframe::egui::accesskit::{Action, ActionData, ActionRequest, Role};
use eframe::egui::{self, Event, Key, Modifiers, Pos2, ViewportCommand, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use engineering_desktop_style::theme::ThemePreset;
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{SpreadsheetCell, SpreadsheetSpec};
use flowsheet_core::{UnitKind, UnitSpec};
use flowsheet_project::Project;
use flowsheet_project::study_run::{RunCapture, list_runs};

use super::super::{
    LayoutStorage, check_snapshot, click_at, diamond, drag, harness, key, key_with_modifiers,
    open_menu_path, right_click_at,
};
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
                h.get_by_label("Not solved");
                h.get_by_role_and_label(Role::Tab, "Stream table");
                h.get_by_label_contains("Messages, 0 errors");
                let canvas = h
                    .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                    .rect();
                click_at(&mut h, canvas.center());
                let selected = format!("{name} (Product)");
                h.get_by_role_and_label(Role::Status, &selected);
                assert!(
                    h.get_by_role_and_label(Role::TextInput, "Tag")
                        .accesskit_node()
                        .is_disabled()
                );
                let canvas = h
                    .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                    .rect();
                let center = canvas.center();
                right_click_at(&mut h, center);
                assert!(h.query_by_label("Unit context menu").is_none());
                key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
                assert!(h.query_by_label("Unit context menu").is_none());
                for shortcut in [Key::F2, Key::F5, Key::ArrowRight, Key::Delete] {
                    key(&mut h, shortcut);
                }
                key_with_modifiers(&mut h, Key::X, Modifiers::COMMAND);
                key_with_modifiers(&mut h, Key::K, Modifiers::COMMAND);
                assert!(h.query_by_label("Command search").is_none());
                let offset = vec2(100.0, 0.0);
                drag(&mut h, center, center + offset);
                // The original unit is still at the original position.
                click_at(&mut h, center + offset);
                h.get_by_role_and_label(Role::Status, "No canvas selection");
                let canvas = h
                    .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                    .rect();
                click_at(&mut h, canvas.center());
                h.get_by_role_and_label(Role::Status, &selected);
                key(&mut h, Key::Escape);
                h.get_by_role_and_label(Role::Status, "No canvas selection");
                h.get_by_role_and_label(Role::ComboBox, "Inspect item")
                    .click();
                h.run();
                h.get_by_label(name).click();
                h.run();
                h.get_by_role_and_label(Role::Status, &selected);
                h.get_by_label("Not solved");
                h.get_by_label_contains("Messages, 0 errors").click();
                h.run();
                let canvas = h
                    .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                    .rect();
                click_at(&mut h, canvas.min + vec2(20.0, 20.0));
                h.get_by_role_and_label(Role::Status, "No canvas selection");
                h.get_by_label_contains("port 'in' is not connected")
                    .focus();
                h.run();
                key(&mut h, Key::Space);
                h.get_by_role_and_label(Role::Status, &selected);
                assert!(
                    h.get_by_role_and_label(Role::TextInput, "Tag")
                        .accesskit_node()
                        .is_disabled()
                );
            }
            button(&mut h, "Return to review");
        }
        assert!((icon_heights[0] - icon_heights[1]).abs() < 0.5);
    }
}

#[test]
fn revision_ui_shows_recorded_stream_values_only_in_the_run_copy() {
    let draft = TestDraft::new();
    let store = draft.store();
    store
        .save_revision(
            None,
            &Project::load(&draft.0).unwrap(),
            "Engineer",
            "",
            None,
        )
        .unwrap();
    let mut h = draft.window();
    let editor = h.state_mut().editor_mut();
    editor.start_solve(None);
    editor.wait_for_solve();
    assert!(editor.results.is_some());
    let feed = editor
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap()
        .name
        .clone();
    assert_eq!(list_runs(&store).unwrap().len(), 1);
    h.run();

    menu(&mut h, "Revision history…");
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    h.get_by_label("Not solved");
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Temperature, No value (°C). No result",
    );
    button(&mut h, "Return to review");
    button(&mut h, "Runs");
    button(&mut h, "Open inputs (read-only)");
    assert!(h.query_by_label("Not solved").is_none());
    let cell = h.get_by_label_contains("Stream A, Temperature, ");
    assert!(
        cell.accesskit_node()
            .label()
            .unwrap()
            .ends_with("°C. Current result")
    );

    let stream = diamond(&h, "A").center();
    click_at(&mut h, stream);
    h.get_by_role_and_label(Role::Status, "A (Material stream)");
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Stream")
            .accesskit_node()
            .is_disabled()
    );
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    h.get_by_role_and_label(Role::TextInput, "Tag");
    h.get_by_role_and_label(Role::Tab, "Stream table");

    h.get_by_role_and_label(Role::ComboBox, "Inspect item")
        .click();
    h.run();
    h.get_by_label(&feed).click();
    h.run();
    let pressure = h.get_by_role_and_label(Role::SpinButton, "Pressure");
    let node = pressure.accesskit_node();
    assert!(node.is_disabled());
    let value = node.data().numeric_value().unwrap();
    let (target_node, target_tree) = node.locate();
    h.event(Event::AccessKitActionRequest(ActionRequest {
        action: Action::SetValue,
        target_node,
        target_tree,
        data: Some(ActionData::NumericValue(value + 1.0)),
    }));
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::SpinButton, "Pressure")
            .accesskit_node()
            .data()
            .numeric_value(),
        Some(value)
    );

    let messages = h.get_by_label_contains("Messages, 0 errors");
    messages.click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Warnings");
    button(&mut h, "Return to draft");
    assert!(h.state().editor().results.is_some());
    assert_eq!(list_runs(&store).unwrap().len(), 1);
}

#[test]
fn revision_ui_keeps_an_open_draft_worksheet_out_of_the_copy() {
    let draft = TestDraft::new();
    let mut h = draft.window();
    let editor = h.state_mut().editor_mut();
    editor.fs = Default::default();
    editor.feeds.clear();
    editor.layout.clear();
    let sheet = editor.add_unit_at(UnitKind::Spreadsheet, Pos2::ZERO);
    editor.fs.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(SpreadsheetSpec {
            cells: [(
                "A1".parse().unwrap(),
                SpreadsheetCell::Text("Review note".into()),
            )]
            .into(),
        })),
    );
    let tag = editor.fs.unit(sheet).unwrap().name.clone();
    draft
        .store()
        .save_revision(None, &editor.to_project().unwrap(), "Engineer", "", None)
        .unwrap();
    h.run();
    h.get_by_label("Open worksheet").click_accesskit();
    h.run();
    let title = format!("Worksheet {tag}");
    h.get_by_role_and_label(Role::Dialog, &title);

    menu(&mut h, "Revision history…");
    button(&mut h, "Open copy");
    button(&mut h, "Open read-only copy");
    let canvas = h
        .get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .rect();
    click_at(&mut h, canvas.center());
    h.get_by_role_and_label(Role::Status, &format!("{tag} (Spreadsheet)"));
    h.get_by_label("Review note");
    assert!(h.query_by_role_and_label(Role::Dialog, &title).is_none());
    assert!(h.query_by_label("Open worksheet").is_none());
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
