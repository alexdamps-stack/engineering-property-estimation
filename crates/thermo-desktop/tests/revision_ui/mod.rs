use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{TimeZone, Utc};
use eframe::egui::{self, Event, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};
use flowsheet_project::revisions::RevisionStore;
use thermo_desktop::FlowsheetApp;

use super::{harness, open_menu_path};

mod compare;
mod feedback;
mod forms;
mod history;
mod runs;

fn fix_snapshot_clock(ctx: &egui::Context) {
    let now = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
    FlowsheetApp::set_revision_display_time(ctx, now.fixed_offset());
}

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
        self.window_with_theme(egui::Theme::Light)
    }

    fn window_with_theme(&self, theme: egui::Theme) -> Harness<'static, FlowsheetApp> {
        let mut app = FlowsheetApp::with_file(self.0.clone());
        app.editor_mut().status = None;
        harness(app, theme)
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

fn back(h: &mut Harness<FlowsheetApp>) {
    h.get_by_role_and_label(Role::Link, "← Revision history")
        .click();
    h.run();
}

fn enter(h: &mut Harness<FlowsheetApp>, field: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, field).click();
    h.run();
    h.event(Event::Text(text.into()));
    h.run();
}
