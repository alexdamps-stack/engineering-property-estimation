use eframe::egui::{self, Ui};

use super::compare::changes;
use super::frame::PrimaryAction;
use super::labels::{format_utc, run_by_id, run_label, run_number};
use super::runs::matching_runs;
use super::{Action, FlowsheetApp, RevisionDialog, Screen};
use flowsheet_project::study_run::RunOutcome;

impl RevisionDialog {
    pub(super) fn form(&mut self, ui: &mut Ui, app: &FlowsheetApp) {
        match self.screen {
            Screen::SaveRun => {
                let Some((number, run)) = self.selected_run() else {
                    return;
                };
                ui.label(run_label(ui.ctx(), number, run))
                    .on_hover_text(format_utc(run.started_at_unix_s));
            }
            Screen::Save => {
                ui.label(
                    "Record a snapshot of the current draft in the project’s revision history.",
                );
                if let Err(error) = app.observed_history() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return;
                }
            }
            Screen::Restore(number) => {
                ui.label(format!(
                    "Changes from the current draft to revision {number}"
                ));
                changes(ui, &self.changes);
                ui.label("Restoring appends a revision and opens it as the draft. Use Save to write the draft file.");
                if app.editor.is_modified() {
                    ui.label("A checkpoint revision will preserve your current draft before restoration.");
                }
            }
            Screen::Issue(number) => {
                ui.label(format!("Record that revision {number} was issued."));
                ui.label("Cite recorded run (optional)");
                let cited = self
                    .cited_run
                    .as_deref()
                    .and_then(|id| run_by_id(&self.runs, id));
                let picker = egui::ComboBox::from_id_salt("issue run citation")
                    .selected_text(cited.map_or_else(
                        || "No run cited".into(),
                        |(number, run)| run_label(ui.ctx(), number, run),
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cited_run, None, "No run cited");
                        let Ok(snapshot) = app.revision_snapshot(number) else {
                            return;
                        };
                        for (index, run) in
                            matching_runs(&self.runs, Some(snapshot)).filter(|(_, run)| {
                                matches!(run.outcome, Some(RunOutcome::Completed { .. }))
                            })
                        {
                            ui.selectable_value(
                                &mut self.cited_run,
                                Some(run.id.clone()),
                                run_label(ui.ctx(), run_number(&self.runs, index), run),
                            )
                            .on_hover_text(format_utc(run.started_at_unix_s));
                        }
                    })
                    .response
                    .accessible_name("Cite recorded run (optional)");
                if let Some((_, run)) = cited {
                    picker.on_hover_text(format_utc(run.started_at_unix_s));
                }
            }
            _ => unreachable!("form screen"),
        }
        let creator_label = if matches!(self.screen, Screen::Issue(_)) {
            "Issued by"
        } else {
            "Creator"
        };
        ui.label(creator_label);
        ui.add(egui::TextEdit::singleline(&mut self.actor).desired_width(f32::INFINITY))
            .accessible_name(creator_label);
        let field = match self.screen {
            Screen::Save | Screen::SaveRun => "Note",
            Screen::Issue(_) => "Issue reason",
            _ => "Restore reason",
        };
        ui.label(field);
        ui.add(egui::TextEdit::singleline(&mut self.reason).desired_width(f32::INFINITY))
            .accessible_name(field);
        if let Some(reason) = self.form_blocked(app) {
            ui.label(reason);
        }
    }

    pub(super) fn form_primary(&self, app: &FlowsheetApp) -> Option<PrimaryAction> {
        let label = match self.screen {
            Screen::Save if app.observed_history().is_err() => return None,
            Screen::SaveRun if self.selected_run.is_none() => return None,
            Screen::Save | Screen::SaveRun => "Save Revision",
            Screen::Issue(_) => "Issue Revision",
            Screen::Restore(_) => "Restore as New Revision",
            _ => unreachable!("form screen"),
        };
        Some(PrimaryAction {
            label,
            action: Action::Submit,
            enabled: self.form_blocked(app).is_none()
                && !self.actor.trim().is_empty()
                && (!self.screen.requires_reason() || !self.reason.trim().is_empty()),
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
