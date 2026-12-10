use eframe::egui::{self, RichText, ScrollArea, Ui};
use flowsheet_project::revision_diff::RevisionChange;

use super::{Action, FlowsheetApp, RevisionDialog, Screen};

impl RevisionDialog {
    pub(super) fn compare(&self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
        match self.screen {
            Screen::Compare(number) => {
                ui.label(format!(
                    "Changes from revision {number} to the current draft"
                ));
                changes(ui, &self.changes);
            }
            Screen::CompareSaved(before, after) => {
                let history = app.observed_history().ok()?;
                let mut target = after;
                egui::ComboBox::from_id_salt("saved comparison target")
                    .selected_text(format!("Revision {after}"))
                    .show_ui(ui, |ui| {
                        for record in history
                            .revisions
                            .iter()
                            .rev()
                            .filter(|r| r.number != before)
                        {
                            ui.selectable_value(
                                &mut target,
                                record.number,
                                format!("Revision {}", record.number),
                            );
                        }
                    })
                    .response
                    .accessible_name("Compare with revision");
                if target != after {
                    return Some(Action::CompareSaved(before, target));
                }
                ui.label(format!(
                    "Changes from revision {before} to revision {after}"
                ));
                changes(ui, &self.changes);
            }
            _ => unreachable!("comparison screen"),
        }
        None
    }
}

pub(super) fn changes(ui: &mut Ui, changes: &[RevisionChange]) {
    if changes.is_empty() {
        ui.label("No differences.");
        return;
    }
    ui.label(if changes.len() == 1 {
        "1 change".to_owned()
    } else {
        format!("{} changes", changes.len())
    });
    let height = (ui.ctx().content_rect().height() * 0.33).min(290.0);
    ScrollArea::vertical()
        .id_salt("revision changes")
        .max_height(height)
        .show(ui, |ui| {
            for change in changes {
                ui.label(RichText::new(format!("{} · {}", change.object, change.field)).strong());
                let value = |ui: &mut Ui, label, value: &str| {
                    ui.small(label);
                    ui.label(value);
                };
                if ui.available_width() >= 480.0 {
                    ui.columns(2, |columns| {
                        value(&mut columns[0], "Before", &change.before);
                        value(&mut columns[1], "After", &change.after);
                    });
                } else {
                    value(ui, "Before", &change.before);
                    value(ui, "After", &change.after);
                }
                ui.separator();
            }
        });
}
