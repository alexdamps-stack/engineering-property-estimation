use eframe::egui::{self, ScrollArea, Ui};
use flowsheet_project::revisions::RevisionHistory;
use flowsheet_project::study_run::{RunOutcome, RunRecord, list_runs};

use super::labels::{format_utc, run_summary};
use super::{Action, FlowsheetApp, RevisionDialog};

impl RevisionDialog {
    pub(super) fn runs(
        &mut self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        revision: Option<u64>,
    ) -> Option<Action> {
        let mut action = None;
        if let Some(number) = revision {
            ui.label(format!(
                "Recorded runs matching the snapshot of revision {number}"
            ));
        }
        if self.runs.is_empty() {
            ui.label(if revision.is_some() {
                "No recorded runs match this revision’s snapshot."
            } else {
                "This project has no recorded runs."
            });
        }
        let height = ui.ctx().content_rect().height();
        ScrollArea::vertical()
            .id_salt(("recorded run list", revision))
            .max_height((height * 0.19).min(135.0))
            .show(ui, |ui| {
                for (index, run) in self.runs.iter().enumerate() {
                    ui.selectable_value(
                        &mut self.selected_run,
                        index,
                        format!("{} · {}", run_summary(run), run.id),
                    );
                }
            });
        if let Some(run) = self.runs.get(self.selected_run) {
            ui.separator();
            ScrollArea::vertical()
                .id_salt(("recorded run details", &run.id))
                .max_height((height * 0.24).min(150.0))
                .show(ui, |ui| {
                    ui.strong("Run details");
                    if let Ok(history) = app.observed_history()
                        && let Some(numbers) = revision_numbers(history, &run.snapshot, revision)
                    {
                        let label = if revision.is_some() {
                            format!("Snapshot digest shared with {numbers}")
                        } else {
                            format!("Matching saved snapshots for {numbers}")
                        };
                        ui.label(label);
                    }
                    if let Some(time) = run.completed_at_unix_s {
                        ui.label(format!("Finished {}", format_utc(time)));
                    }
                    if let Some(
                        RunOutcome::Failed { diagnostic } | RunOutcome::Cancelled { diagnostic },
                    ) = &run.outcome
                    {
                        ui.label(diagnostic);
                    }
                    egui::CollapsingHeader::new("Run verification")
                        .id_salt(&run.id)
                        .show(ui, |ui| {
                            ui.monospace(format!("Run ID {}", run.id));
                            ui.monospace(format!("Snapshot digest {}", run.snapshot));
                            ui.label(format!("Engine {}", run.engine));
                        });
                });
        }
        ui.horizontal_wrapped(|ui| {
            if !self.runs.is_empty() {
                if ui.button("Open Baseline Trial").clicked() {
                    action = Some(Action::OpenRun);
                }
                if ui.button("Open Replay Trial").clicked() {
                    action = Some(Action::ReplayRun);
                }
                let blocked = app.expected_revision_head().err();
                if ui
                    .add_enabled(
                        blocked.is_none(),
                        egui::Button::new("Save Baseline as Revision"),
                    )
                    .on_disabled_hover_text(blocked.unwrap_or(""))
                    .clicked()
                {
                    action = Some(Action::SaveRun);
                }
            }
            if ui.button("Refresh Runs").clicked() {
                action = Some(Action::Runs(revision));
            }
        });
        action
    }
}

impl FlowsheetApp {
    pub(super) fn runs_for_revision(
        &self,
        revision: Option<u64>,
    ) -> Result<Vec<RunRecord>, String> {
        let mut runs = list_runs(&self.revision_store()?).map_err(|e| e.to_string())?;
        if let Some(number) = revision {
            let snapshot = self.revision_snapshot(number)?;
            runs.retain(|run| run.snapshot == snapshot);
        }
        Ok(runs)
    }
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
