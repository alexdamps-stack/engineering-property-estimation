use eframe::egui::{self, Key, Modifiers, Response, Ui};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_project::revisions::IssueRecord;
use flowsheet_project::study_run::RunOutcome;

use super::compare::changes;
use super::frame::PrimaryAction;
use super::labels::{format_local, format_utc, run_by_id, run_label, run_number};
use super::runs::matching_runs;
use super::{Action, FlowsheetApp, RevisionDialog, Screen};
use crate::dialog_focus;

const INLINE_RESTORE_CHANGES: usize = 5;

pub(super) fn text_field(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    required: bool,
    width: f32,
) -> Response {
    let was_empty = value.trim().is_empty();
    let role = match (was_empty, required) {
        (true, true) => ValueRole::Required,
        (true, false) => ValueRole::Plain,
        (false, _) => ValueRole::Specified,
    };
    ui.horizontal(|ui| {
        ui.label(label);
        if let Some(cue) = role.cue() {
            ui.label(engineering_desktop_style::value_text(ui, cue, role));
        }
    });
    let response = fields::field(ui, role, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(width)
                .return_key(None),
        )
    })
    .accessible_name(label);
    if response.changed() && was_empty != value.trim().is_empty() {
        ui.request_repaint();
    }
    response
}

impl RevisionDialog {
    pub(super) fn existing_issue<'a>(&self, app: &'a FlowsheetApp) -> Option<&'a IssueRecord> {
        let Screen::Issue(number) = self.screen else {
            return None;
        };
        app.observed_history()
            .ok()?
            .issues
            .iter()
            .rfind(|issue| issue.revision == number)
    }

    pub(super) fn form(&mut self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
        match self.screen {
            Screen::SaveRun => {
                let (number, run) = self.selected_run()?;
                ui.label(run_label(ui.ctx(), number, run))
                    .on_hover_text(format_utc(run.started_at_unix_s));
            }
            Screen::Save => {
                ui.label(
                    "Record a snapshot of the current draft in the project’s revision history.",
                );
                if let Err(error) = app.observed_history() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return None;
                }
            }
            Screen::Restore(number) => {
                if app.editor.is_modified() {
                    ui.strong("A checkpoint revision will preserve your current draft before restoration.");
                }
                ui.label(format!(
                    "Changes from the current draft to revision {number}"
                ));
                if self.changes.len() > INLINE_RESTORE_CHANGES {
                    let compare = ui
                        .horizontal_wrapped(|ui| {
                            ui.label(format!("{} changes", self.changes.len()));
                            ui.link("View full comparison").clicked()
                        })
                        .inner;
                    if compare {
                        return Some(Action::Compare(number));
                    }
                } else {
                    changes(ui, &self.changes);
                }
                ui.label("Restoring appends a revision and opens it as the draft. Use Save to write the draft file.");
            }
            Screen::Issue(number) => {
                if let Some(issue) = self.existing_issue(app) {
                    ui.strong("Existing issue");
                    let local = format_local(ui.ctx(), issue.timestamp_unix_s);
                    ui.label(format!("Issued by {} · {local}", issue.author))
                        .on_hover_text(format_utc(issue.timestamp_unix_s));
                    ui.label(&issue.reason);
                } else {
                    ui.label(format!("Record that revision {number} was issued."));
                }
            }
            _ => unreachable!("form screen"),
        }
        if self.entering {
            self.actor = app.preferences.your_name();
        }
        let creator_label = if matches!(self.screen, Screen::Issue(_)) {
            "Issued by"
        } else {
            "Creator"
        };
        let name_missing = self.actor.trim().is_empty();
        let creator = text_field(ui, creator_label, &mut self.actor, true, f32::INFINITY);
        let field = match self.screen {
            Screen::Save | Screen::SaveRun => "Note",
            Screen::Issue(_) => "Reason",
            Screen::Restore(_) => "Restore reason",
            _ => unreachable!("form screen"),
        };
        let reason = text_field(
            ui,
            field,
            &mut self.reason,
            self.screen.requires_reason(),
            f32::INFINITY,
        );
        let initial = if name_missing { &creator } else { &reason };
        dialog_focus::initial(ui, initial, &mut self.entering);
        if initial.gained_focus() {
            initial.scroll_to_me(None);
        }
        if let Screen::Issue(number) = self.screen
            && let Ok(snapshot) = app.revision_snapshot(number)
        {
            self.issue_citation(ui, snapshot);
        }
        let hint = self.form_hint(app);
        if let Some(hint) = hint {
            ui.label(hint);
        }
        let enter = (creator.has_focus() || reason.has_focus())
            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        (enter && hint.is_none()).then_some(Action::Submit)
    }

    fn issue_citation(&mut self, ui: &mut Ui, snapshot: &str) {
        let choices = matching_runs(&self.runs, Some(snapshot))
            .filter(|(_, run)| matches!(run.outcome, Some(RunOutcome::Completed { .. })));
        let label = "Cite run (optional)";
        let selected = self
            .cited_run
            .as_deref()
            .and_then(|id| run_by_id(&self.runs, id));
        let selection = selected.map_or_else(
            || "No run cited".into(),
            |(number, run)| run_label(ui.ctx(), number, run),
        );
        ui.label(label);
        let combo = egui::ComboBox::from_id_salt("issue run citation")
            .selected_text(selection)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cited_run, None, "No run cited");
                for (i, run) in choices {
                    ui.selectable_value(
                        &mut self.cited_run,
                        Some(run.id.clone()),
                        run_label(ui.ctx(), run_number(&self.runs, i), run),
                    )
                    .on_hover_text(format_utc(run.started_at_unix_s));
                }
            })
            .response
            .accessible_name(label);
        if let Some((_, run)) = selected {
            combo.on_hover_text(format_utc(run.started_at_unix_s));
        }
    }

    pub(super) fn form_primary(&self, app: &FlowsheetApp) -> Option<PrimaryAction> {
        let label = match self.screen {
            Screen::Save if app.observed_history().is_err() => return None,
            Screen::SaveRun if self.selected_run().is_none() => return None,
            Screen::Save | Screen::SaveRun => "Save Revision",
            Screen::Issue(_) if self.existing_issue(app).is_some() => "Re-issue revision",
            Screen::Issue(_) => "Issue Revision",
            Screen::Restore(_) => "Restore as New Revision",
            _ => unreachable!("form screen"),
        };
        Some(PrimaryAction {
            label,
            action: Action::Submit,
            enabled: self.form_hint(app).is_none(),
        })
    }

    pub(super) fn form_hint<'a>(&self, app: &'a FlowsheetApp) -> Option<&'a str> {
        self.form_blocked(app).or_else(|| {
            match (
                self.actor.trim().is_empty(),
                self.screen.requires_reason() && self.reason.trim().is_empty(),
            ) {
                (true, true) => Some("Enter your name and a reason."),
                (true, false) => Some("Enter your name."),
                (false, true) => Some("Enter a reason."),
                (false, false) => None,
            }
        })
    }

    fn form_blocked<'a>(&self, app: &'a FlowsheetApp) -> Option<&'a str> {
        app.expected_revision_head().err().or_else(|| {
            if matches!(self.screen, Screen::Issue(_) | Screen::SaveRun) {
                None
            } else {
                app.revision_draft_reason()
            }
        })
    }
}
