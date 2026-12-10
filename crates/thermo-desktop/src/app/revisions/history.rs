use eframe::egui::{self, ScrollArea, Ui};
use flowsheet_project::revisions::RevisionHistory;

use super::labels::{format_utc, revision_status};
use super::runs::revision_numbers;
use super::{Action, FlowsheetApp, RevisionDialog, TrialMode};

impl RevisionDialog {
    pub(super) fn history(&mut self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
        let action = ui
            .horizontal_wrapped(|ui| {
                if ui.button("Refresh History").clicked() {
                    Some(Action::Refresh)
                } else if ui.button("Recorded Runs").clicked() {
                    Some(Action::Runs(None))
                } else {
                    None
                }
            })
            .inner;
        if action.is_some() {
            return action;
        }
        let history = match app.observed_history() {
            Ok(history) => history,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return None;
            }
        };
        let write_blocked = app.expected_revision_head().err();
        if let Some(message) = write_blocked {
            if history.review_scope.is_some() {
                ui.label(message);
            } else {
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
        }
        if history.revisions.is_empty() {
            ui.label("This project has no revisions.");
            return None;
        }
        let current_issue = history.current_issue_revision();
        let height = ui.ctx().content_rect().height();
        ui.add_space(6.0);
        ScrollArea::vertical()
            .id_salt("revision list")
            .max_height((height * 0.19).min(135.0))
            .show(ui, |ui| {
                for record in history.revisions.iter().rev() {
                    let (status, head) = revision_status(history, record.number, current_issue);
                    let label = format!(
                        "Revision {} · {status}{head} · {} · {}",
                        record.number,
                        format_utc(record.timestamp_unix_s),
                        record.author,
                    );
                    ui.selectable_value(&mut self.selected, Some(record.number), label);
                }
            });
        let record = history
            .revisions
            .iter()
            .find(|r| Some(r.number) == self.selected)?;
        let number = record.number;
        ui.separator();
        ui.strong(format!("Revision {number} details"));
        if history
            .review_scope
            .as_ref()
            .is_some_and(|scope| scope.subject_revision == number)
        {
            ui.strong("Review requested");
        }
        ScrollArea::vertical()
            .id_salt(("revision detail", number))
            .max_height((height * 0.30).min(220.0))
            .show(ui, |ui| {
                if !record.note.is_empty() {
                    ui.label(&record.note);
                }
                if let Some(shared) = revision_numbers(history, &record.snapshot, Some(number)) {
                    ui.label(format!("Snapshot digest shared with {shared}"));
                }
                if let Some(parent) = record.parent {
                    ui.label(format!("Parent revision {parent}"));
                }
                if let Some(source) = record.restored_from {
                    ui.label(format!("Restored from revision {source}"));
                }
                for (index, issue) in history
                    .issues
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, issue)| issue.revision == number)
                {
                    let status = if current_issue == Some(number)
                        && history.issues[index + 1..]
                            .iter()
                            .all(|later| later.revision != number)
                    {
                        "Current issue"
                    } else {
                        "Superseded issue"
                    };
                    ui.strong(format!(
                        "{status} · Issued by {} · {}",
                        issue.author,
                        format_utc(issue.timestamp_unix_s)
                    ));
                    ui.label(&issue.reason);
                    if let Some(run) = &issue.cited_run {
                        ui.label(format!("Cited run {run}"));
                    }
                }
                egui::CollapsingHeader::new("Snapshot verification")
                    .id_salt(number)
                    .show(ui, |ui| {
                        ui.monospace(format!("Snapshot digest {}", record.snapshot));
                        if let Some(lineage) = &history.lineage {
                            ui.monospace(format!("Lineage ID {}", lineage.id));
                            if let Some(digest) = &lineage.source_sha256 {
                                ui.monospace(format!("Original draft digest {digest}"));
                            }
                        }
                    });
            });
        ui.separator();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let compare_target = history.revisions.iter().rev().find(|r| r.number != number);
            for (label, candidate, block) in [
                ("Compare to Draft", Action::Compare(number), None),
                (
                    "Compare to Saved Revision",
                    Action::CompareSaved(number, compare_target.map_or(number, |r| r.number)),
                    compare_target
                        .is_none()
                        .then_some("Save another revision to compare."),
                ),
                ("Matching Recorded Runs", Action::Runs(Some(number)), None),
                ("Feedback", Action::Review(number), None),
            ] {
                if ui
                    .add_enabled(block.is_none(), egui::Button::new(label))
                    .on_disabled_hover_text(block.unwrap_or(""))
                    .clicked()
                {
                    action = Some(candidate);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, candidate, block) in [
                (
                    "Open Read-Only Trial",
                    Action::Trial(number, TrialMode::ReadOnly),
                    None,
                ),
                (
                    "Open Editable Trial",
                    Action::Trial(number, TrialMode::Editable),
                    None,
                ),
                (
                    "Restore as New",
                    Action::Restore(number),
                    write_blocked.or_else(|| app.revision_draft_reason()),
                ),
                ("Issue Revision", Action::Issue(number), write_blocked),
                (
                    "Copy Issued Record",
                    Action::CopyIssue(number),
                    (!history.issues.iter().any(|issue| issue.revision == number))
                        .then_some("Issue this revision before copying its issued record."),
                ),
            ] {
                if ui
                    .add_enabled(block.is_none(), egui::Button::new(label))
                    .on_disabled_hover_text(block.unwrap_or(""))
                    .clicked()
                {
                    action = Some(candidate);
                }
            }
        });
        action
    }
}

pub(super) fn default_revision(history: &RevisionHistory) -> Option<u64> {
    history
        .review_scope
        .as_ref()
        .map(|scope| scope.subject_revision)
        .or_else(|| history.head())
}
