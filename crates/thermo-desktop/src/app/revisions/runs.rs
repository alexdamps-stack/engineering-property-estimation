use eframe::egui::{self, Grid, ScrollArea, Ui};
use flowsheet_project::revisions::RevisionHistory;
use flowsheet_project::study_run::{RunOutcome, RunRecord, list_runs};

use super::labels::{format_local, format_utc, run_label, run_number, run_status};
use super::{Action, FlowsheetApp, RevisionDialog};

impl RevisionDialog {
    pub(super) fn selected_run(&self) -> Option<(usize, &RunRecord)> {
        let index = self.selected_run?;
        Some((run_number(&self.runs, index), &self.runs[index]))
    }

    pub(super) fn runs(
        &mut self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        revision: Option<u64>,
    ) -> Option<Action> {
        let mut action = None;
        let history = app.observed_history().ok();
        let snapshot = revision.and_then(|number| app.revision_snapshot(number).ok());
        if let Some(number) = revision {
            ui.label(format!(
                "Recorded runs matching the snapshot of revision {number}"
            ));
        }
        let height = ui.ctx().content_rect().height();
        if self.selected_run.is_none() {
            ui.label(if revision.is_some() {
                "No recorded runs match this revision’s snapshot."
            } else {
                "This project has no recorded runs."
            });
        } else {
            ScrollArea::both()
                .id_salt(("recorded run list", revision))
                .max_height((height * 0.28).min(210.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let spacing = ui.spacing().item_spacing;
                    Grid::new("recorded runs table")
                        .spacing(egui::vec2(spacing.x * 2.0, spacing.y))
                        .striped(true)
                        .show(ui, |ui| {
                            for label in ["Run", "Started", "Kind", "Outcome", "Matches"] {
                                ui.strong(label);
                            }
                            ui.end_row();
                            for (index, run) in matching_runs(&self.runs, snapshot) {
                                let number = run_number(&self.runs, index);
                                ui.push_id(&run.id, |ui| {
                                    ui.selectable_value(
                                        &mut self.selected_run,
                                        Some(index),
                                        format!("Run {number}"),
                                    )
                                    .accessible_name(run_label(ui.ctx(), number, run))
                                    .on_hover_text(format_utc(run.started_at_unix_s));
                                });
                                let (kind, outcome) = run_status(run);
                                ui.label(format_local(ui.ctx(), run.started_at_unix_s))
                                    .on_hover_text(format_utc(run.started_at_unix_s));
                                ui.label(kind);
                                ui.label(outcome);
                                ui.label(
                                    history
                                        .and_then(|history| {
                                            revision_numbers(history, &run.snapshot, None)
                                        })
                                        .unwrap_or_else(|| "—".into()),
                                );
                                ui.end_row();
                            }
                        });
                });
        }
        if let Some((_, run)) = self.selected_run() {
            ui.separator();
            ScrollArea::vertical()
                .id_salt(("recorded run details", &run.id))
                .max_height((height * 0.24).min(150.0))
                .show(ui, |ui| {
                    ui.strong("Run details");
                    if let Some(time) = run.completed_at_unix_s {
                        ui.label(format!("Finished {}", format_local(ui.ctx(), time)))
                            .on_hover_text(format_utc(time));
                    }
                    if let Some(
                        RunOutcome::Failed { diagnostic } | RunOutcome::Cancelled { diagnostic },
                    ) = &run.outcome
                    {
                        ui.label(diagnostic);
                    }
                    egui::CollapsingHeader::new("Verification")
                        .id_salt(&run.id)
                        .show(ui, |ui| {
                            ui.monospace(format!("Run ID {}", run.id));
                            ui.monospace(format!("Snapshot digest {}", run.snapshot));
                            ui.label(format!("Engine {}", run.engine));
                        });
                });
        }
        ui.horizontal_wrapped(|ui| {
            if self.selected_run.is_some() {
                if ui
                    .button("Open inputs (read-only)")
                    .on_hover_text("Inspect the inputs captured for this run.")
                    .clicked()
                {
                    action = Some(Action::OpenRun);
                }
                if ui
                    .button("Re-run in editable copy")
                    .on_hover_text("Open the captured inputs in a copy you can edit and run.")
                    .clicked()
                {
                    action = Some(Action::ReplayRun);
                }
                let blocked = app.expected_revision_head().err();
                if ui
                    .add_enabled(
                        blocked.is_none(),
                        egui::Button::new("Save inputs as revision"),
                    )
                    .on_hover_text("Save the captured inputs as a new revision.")
                    .on_disabled_hover_text(blocked.unwrap_or(""))
                    .clicked()
                {
                    action = Some(Action::SaveRun);
                }
            }
            if ui.button("Refresh runs").clicked() {
                action = Some(Action::Runs(revision));
            }
        });
        action
    }
}

impl FlowsheetApp {
    pub(super) fn recorded_runs(&self) -> Result<Vec<RunRecord>, String> {
        list_runs(&self.revision_store()?).map_err(|e| e.to_string())
    }
}

pub(super) fn matching_runs<'a>(
    runs: &'a [RunRecord],
    snapshot: Option<&'a str>,
) -> impl Iterator<Item = (usize, &'a RunRecord)> {
    runs.iter()
        .enumerate()
        .filter(move |(_, run)| snapshot.is_none_or(|snapshot| run.snapshot == snapshot))
}

pub(super) fn revision_numbers(
    history: &RevisionHistory,
    snapshot: &str,
    exclude: Option<u64>,
) -> Option<String> {
    let numbers = history
        .revisions
        .iter()
        .filter(|r| r.snapshot == snapshot && Some(r.number) != exclude)
        .map(|r| r.number.to_string())
        .collect::<Vec<_>>();
    match numbers.len() {
        0 => None,
        1 => Some(format!("revision {}", numbers[0])),
        _ => Some(format!("revisions {}", numbers.join(", "))),
    }
}
