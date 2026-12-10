use std::path::Path;

use eframe::egui::{self, Context, ScrollArea, Ui};
use flowsheet_project::Project;
use flowsheet_project::review::{
    ReviewAction, ReviewAnchor, ReviewEvent, ReviewObject, ReviewStore,
};
use flowsheet_project::review_package::write_review_package;
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::revisions::{RevisionHistory, RevisionStore};
use flowsheet_project::study_run::{RunOutcome, RunRecord, RunResult, list_runs, run_result};

use super::labels::{format_utc, run_by_id, run_label, run_number};
use super::{Action, FlowsheetApp};

#[derive(Default)]
pub(super) struct FeedbackUi {
    data: Option<ReviewData>,
    request: Option<String>,
    comment: Option<String>,
    comparison: Option<u64>,
    anchor: usize,
    actor: String,
    message: String,
    addressed_revision: Option<u64>,
    addressed_run: Option<String>,
    notice: Option<(bool, String)>,
}

struct ReviewData {
    store: RevisionStore,
    revision: u64,
    history: RevisionHistory,
    snapshot: String,
    project: Project,
    events: Vec<ReviewEvent>,
    runs: Vec<RunRecord>,
    anchors: Vec<(String, ReviewAnchor)>,
}

impl ReviewData {
    fn load(store: RevisionStore, revision: u64) -> Result<Self, String> {
        let history = store.history().map_err(stringify)?;
        let record = history
            .revisions
            .iter()
            .find(|record| record.number == revision)
            .ok_or("The selected revision is unavailable.")?;
        let snapshot = record.snapshot.clone();
        let project = store.load_revision(revision).map_err(stringify)?;
        let events = ReviewStore::new(&store).events().map_err(stringify)?;
        let runs = list_runs(&store).map_err(stringify)?;
        Ok(Self {
            store,
            revision,
            history,
            snapshot,
            project,
            events,
            runs,
            anchors: Vec::new(),
        })
    }

    fn refresh_anchors(&mut self, ctx: &Context, comparison: Option<u64>) -> Result<(), String> {
        let mut anchors = vec![("Whole revision".into(), ReviewAnchor::Revision)];
        if let Some(number) = comparison {
            let baseline = self.store.load_revision(number).map_err(stringify)?;
            anchors.extend(
                compare_projects(&baseline, &self.project)
                    .into_iter()
                    .map(|change| {
                        (
                            format!("{} · {}", change.object, change.field),
                            ReviewAnchor::Change {
                                object: change.identity,
                                field: change.field_path,
                            },
                        )
                    }),
            );
        }
        for (index, run) in self
            .runs
            .iter()
            .enumerate()
            .filter(|(_, run)| run.snapshot == self.snapshot)
        {
            let name = run_label(ctx, run_number(&self.runs, index), run);
            let anchor = |label, output| {
                (
                    label,
                    ReviewAnchor::Run {
                        run_id: run.id.clone(),
                        output,
                    },
                )
            };
            anchors.push(anchor(name.clone(), "outcome".into()));
            if matches!(run.outcome, Some(RunOutcome::Completed { .. }))
                && let RunResult::Flowsheet(result) =
                    run_result(&self.store, &run.id).map_err(stringify)?
            {
                for (id, value) in result.units.iter().filter(|(_, value)| value.duty_w != 0.0) {
                    if let Some(unit) = self.project.flowsheet.unit(*id) {
                        anchors.push(anchor(
                            format!(
                                "{name} · {} · Duty ({:.3} kW)",
                                unit.name,
                                value.duty_w / 1000.0
                            ),
                            format!("/units/{}/duty_w", id.0),
                        ));
                    }
                }
                for (id, value) in &result.streams {
                    if let Some(stream) = self.project.flowsheet.stream(*id) {
                        anchors.push(anchor(
                            format!(
                                "{name} · {} · Flow ({:.4} mol/s)",
                                stream.name, value.molar_flow_mol_s
                            ),
                            format!("/streams/{}/molar_flow_mol_s", id.0),
                        ));
                    }
                }
            }
        }
        self.anchors = anchors;
        Ok(())
    }

    fn is_review_copy(&self) -> bool {
        self.history.review_scope.is_some()
    }

    fn reload_events(&mut self) -> Result<(), String> {
        self.events = ReviewStore::new(&self.store).events().map_err(stringify)?;
        Ok(())
    }
}

impl FeedbackUi {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        revision: u64,
    ) -> Option<Action> {
        let loaded = self.data.take().filter(|data| data.revision == revision);
        let mut data = match loaded {
            Some(data) => data,
            None => match app
                .revision_store()
                .and_then(|store| ReviewData::load(store, revision))
            {
                Ok(mut data) => {
                    self.request = None;
                    self.comment = None;
                    self.comparison = data
                        .history
                        .revisions
                        .iter()
                        .rev()
                        .find(|other| other.number < revision)
                        .map(|other| other.number)
                        .or_else(|| {
                            data.history
                                .revisions
                                .iter()
                                .find(|other| other.number != revision)
                                .map(|other| other.number)
                        });
                    self.anchor = 0;
                    if let Err(error) = data.refresh_anchors(ui.ctx(), self.comparison) {
                        self.notice = Some((true, error));
                    }
                    data
                }
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return None;
                }
            },
        };
        let action = self.contents(ui, &mut data);
        self.data = Some(data);
        action
    }

    fn contents(&mut self, ui: &mut Ui, data: &mut ReviewData) -> Option<Action> {
        ui.strong(format!("Review revision {}", data.revision));
        if let Some((error, notice)) = &self.notice {
            if *error {
                ui.colored_label(ui.visuals().error_fg_color, notice);
            } else {
                ui.label(notice);
            }
        }
        let previous = self.comparison;
        choose_revision(
            ui,
            "Comparison revision",
            &mut self.comparison,
            &data.history,
            Some(data.revision),
        );
        if previous != self.comparison {
            self.anchor = 0;
            if let Err(error) = data.refresh_anchors(ui.ctx(), self.comparison) {
                self.notice = Some((true, error));
            }
        }
        self.files(ui, data);

        let requests: Vec<_> = data.events.iter().rev().filter(|event| matches!(
            event.action, ReviewAction::Request { revision, .. } if revision == data.revision
        )).collect();
        if self
            .request
            .as_ref()
            .is_none_or(|id| !requests.iter().any(|e| &e.id == id))
        {
            self.request = requests.first().map(|event| event.id.clone());
        }
        if !requests.is_empty() {
            ui.separator();
            let request_label = |event: &ReviewEvent| {
                format!("{} · {}", event.actor, format_utc(event.timestamp_unix_s))
            };
            egui::ComboBox::from_label("Review request")
                .selected_text(
                    requests
                        .iter()
                        .find(|event| Some(&event.id) == self.request.as_ref())
                        .map_or_else(
                            || "Choose a review request".into(),
                            |event| request_label(event),
                        ),
                )
                .show_ui(ui, |ui| {
                    for event in &requests {
                        ui.selectable_value(
                            &mut self.request,
                            Some(event.id.clone()),
                            request_label(event),
                        );
                    }
                });
        }
        if let Some(request) = requests
            .iter()
            .find(|event| Some(&event.id) == self.request.as_ref())
            && let ReviewAction::Request { message, .. } = &request.action
        {
            ui.label(message);
        }
        if let Some(action) = self.discussion(ui, data) {
            return Some(action);
        }
        self.compose(ui, data);
        None
    }

    fn files(&mut self, ui: &mut Ui, data: &mut ReviewData) {
        let requested = data.events.iter().any(|event| {
            matches!(
                event.action, ReviewAction::Request { revision, .. } if revision == data.revision
            )
        });
        ui.horizontal_wrapped(|ui| {
            if !data.is_review_copy()
                && ui
                    .add_enabled(requested, egui::Button::new("Export Review Package…"))
                    .on_disabled_hover_text(
                        "Request review first so the reviewer can return comments.",
                    )
                    .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Flowsheet project package", &["flowpack"])
                    .set_file_name(format!("revision-{}-review.flowpack", data.revision))
                    .save_file()
            {
                self.set_notice(
                    write_review_package(&data.store, data.revision, self.comparison, &path)
                        .map(|()| format!("Exported review package to {}.", path.display()))
                        .map_err(stringify),
                );
            }
            if ui
                .add_enabled(requested, egui::Button::new("Export Feedback…"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Review feedback", &["flowfeedback"])
                    .set_file_name(format!("revision-{}-feedback.flowfeedback", data.revision))
                    .save_file()
            {
                self.set_notice(
                    ReviewStore::new(&data.store)
                        .export_revision_feedback(data.revision, &path)
                        .map(|()| format!("Exported feedback to {}.", path.display()))
                        .map_err(stringify),
                );
            }
            if ui.button("Import Feedback…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Review feedback", &["flowfeedback"])
                    .pick_file()
            {
                self.set_notice(import_feedback(data, &path));
            }
            if ui.button("Refresh Feedback").clicked() {
                let refreshed = ReviewData::load(data.store.clone(), data.revision).and_then(
                    |mut refreshed| {
                        refreshed.refresh_anchors(ui.ctx(), self.comparison)?;
                        *data = refreshed;
                        Ok("Feedback refreshed.".into())
                    },
                );
                self.anchor = 0;
                self.set_notice(refreshed);
            }
        });
    }

    fn discussion(&mut self, ui: &mut Ui, data: &ReviewData) -> Option<Action> {
        let comments: Vec<_> = data.events.iter().filter(|event| matches!(
            &event.action, ReviewAction::Comment { request_id, .. } if self.request.as_ref() == Some(request_id)
        )).collect();
        let resolved = |id: &str| {
            data.events
                .iter()
                .rev()
                .find_map(|event| match &event.action {
                    ReviewAction::Resolve {
                        comment_id,
                        resolved,
                        ..
                    } if comment_id == id => Some(*resolved),
                    _ => None,
                })
                .unwrap_or(false)
        };
        let open = comments.iter().filter(|event| !resolved(&event.id)).count();
        ui.add_space(6.0);
        ui.strong(format!("Open feedback ({open})"));
        if self
            .comment
            .as_ref()
            .is_some_and(|id| !comments.iter().any(|event| &event.id == id))
        {
            self.comment = None;
        }
        if comments.is_empty() {
            return None;
        }
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("review comments")
            .max_height((ui.ctx().content_rect().height() * 0.26).min(210.0))
            .show(ui, |ui| {
                for event in comments {
                    let ReviewAction::Comment {
                        message, anchor, ..
                    } = &event.action
                    else {
                        continue;
                    };
                    ui.selectable_value(
                        &mut self.comment,
                        Some(event.id.clone()),
                        format!(
                            "{} · {} · {}",
                            if resolved(&event.id) {
                                "Resolved"
                            } else {
                                "Open"
                            },
                            event.actor,
                            message.chars().take(78).collect::<String>()
                        ),
                    );
                    if self.comment.as_ref() != Some(&event.id) {
                        continue;
                    }
                    ui.label(message);
                    let label = data
                        .anchors
                        .iter()
                        .find(|(_, value)| value == anchor)
                        .map_or_else(|| anchor_label(anchor), |(label, _)| label.clone());
                    ui.small(label);
                    match anchor {
                        ReviewAnchor::Run { run_id, .. }
                            if ui.button("Open Referenced Run").clicked() =>
                        {
                            action = Some(Action::OpenMatchingRun {
                                revision: data.revision,
                                run_id: run_id.clone(),
                            });
                        }
                        ReviewAnchor::Change {
                            object: object @ (ReviewObject::Unit(_) | ReviewObject::Stream(_)),
                            ..
                        } if ui.button("Open Referenced Object").clicked() => {
                            action = Some(Action::OpenReviewObject {
                                revision: data.revision,
                                object: *object,
                            });
                        }
                        _ => {}
                    }
                    for update in &data.events {
                        match &update.action {
                            ReviewAction::Reply {
                                comment_id,
                                message,
                                addressed_revision,
                                addressed_run,
                            } if comment_id == &event.id => {
                                ui.add_space(4.0);
                                ui.strong(&update.actor);
                                ui.label(message);
                                if let Some(revision) = addressed_revision {
                                    ui.small(format!("Addressed in revision {revision}"));
                                }
                                if let Some(run_id) = addressed_run {
                                    if let Some((number, run)) = run_by_id(&data.runs, run_id) {
                                        ui.small(format!(
                                            "Response run · {}",
                                            run_label(ui.ctx(), number, run)
                                        ))
                                        .on_hover_text(format_utc(run.started_at_unix_s));
                                        let revision = data
                                            .history
                                            .revisions
                                            .iter()
                                            .rev()
                                            .find(|revision| revision.snapshot == run.snapshot);
                                        if let Some(revision) = revision
                                            && ui.button("Open Response Run").clicked()
                                        {
                                            action = Some(Action::OpenMatchingRun {
                                                revision: revision.number,
                                                run_id: run_id.clone(),
                                            });
                                        }
                                    } else {
                                        ui.small("Response run · Recorded run unavailable");
                                    }
                                }
                            }
                            ReviewAction::Resolve {
                                comment_id,
                                resolved,
                                message,
                            } if comment_id == &event.id => {
                                ui.add_space(4.0);
                                ui.strong(format!(
                                    "{} · {}",
                                    update.actor,
                                    if *resolved { "Resolved" } else { "Reopened" }
                                ));
                                ui.label(message);
                            }
                            _ => {}
                        }
                    }
                    ui.separator();
                }
            });
        action
    }

    fn compose(&mut self, ui: &mut Ui, data: &mut ReviewData) {
        ui.separator();
        let label = if self.comment.is_some() {
            "Reply or resolution note"
        } else if self.request.is_some() {
            "Review comment"
        } else {
            "Review instructions"
        };
        ui.strong(label);
        ui.horizontal(|ui| {
            ui.label("Creator");
            ui.add(egui::TextEdit::singleline(&mut self.actor).desired_width(200.0))
                .accessible_name("Creator");
        });
        if self.comment.is_some() && ui.button("Write New Comment").clicked() {
            self.comment = None;
        }
        if self.comment.is_some() {
            choose_revision(
                ui,
                "Addressed in revision",
                &mut self.addressed_revision,
                &data.history,
                None,
            );
            self.choose_response_run(ui, data);
        } else if self.request.is_some() {
            egui::ComboBox::from_label("Feedback anchor")
                .selected_text(
                    data.anchors
                        .get(self.anchor)
                        .map_or("Whole revision", |(label, _)| label),
                )
                .show_ui(ui, |ui| {
                    for (index, (label, _)) in data.anchors.iter().enumerate() {
                        ui.selectable_value(&mut self.anchor, index, label);
                    }
                });
        }
        ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        )
        .accessible_name(label);
        let enabled = !self.actor.trim().is_empty() && !self.message.trim().is_empty();
        let mut action = None;
        let message = || self.message.trim().to_owned();
        if let Some(comment) = &self.comment {
            let resolved = data
                .events
                .iter()
                .rev()
                .find_map(|event| match &event.action {
                    ReviewAction::Resolve {
                        comment_id,
                        resolved,
                        ..
                    } if comment_id == comment => Some(*resolved),
                    _ => None,
                })
                .unwrap_or(false);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(enabled, egui::Button::new("Post Reply"))
                    .clicked()
                {
                    action = Some(ReviewAction::Reply {
                        comment_id: comment.clone(),
                        message: message(),
                        addressed_revision: self.addressed_revision,
                        addressed_run: self.addressed_run.clone(),
                    });
                }
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(if resolved {
                            "Reopen Comment"
                        } else {
                            "Resolve Comment"
                        }),
                    )
                    .clicked()
                {
                    action = Some(ReviewAction::Resolve {
                        comment_id: comment.clone(),
                        resolved: !resolved,
                        message: message(),
                    });
                }
            });
        } else if let Some(request) = &self.request {
            if ui
                .add_enabled(enabled, egui::Button::new("Add Comment"))
                .clicked()
            {
                let anchor = data
                    .anchors
                    .get(self.anchor)
                    .map_or(ReviewAnchor::Revision, |(_, anchor)| anchor.clone());
                action = Some(ReviewAction::Comment {
                    request_id: request.clone(),
                    anchor,
                    message: message(),
                });
            }
        } else if !data.is_review_copy()
            && ui
                .add_enabled(enabled, egui::Button::new("Request Review"))
                .clicked()
        {
            action = Some(ReviewAction::Request {
                revision: data.revision,
                snapshot: data.snapshot.clone(),
                message: message(),
            });
        }
        if let Some(action) = action {
            let created = ReviewStore::new(&data.store).append(self.actor.trim(), action);
            let notice = match created {
                Ok(event) => {
                    if matches!(event.action, ReviewAction::Request { .. }) {
                        self.request = Some(event.id.clone());
                    }
                    if matches!(event.action, ReviewAction::Comment { .. }) {
                        self.comment = Some(event.id.clone());
                    }
                    data.events.push(event);
                    self.message.clear();
                    self.addressed_revision = None;
                    self.addressed_run = None;
                    Ok("Feedback saved.".into())
                }
                Err(error) => Err(error.to_string()),
            };
            self.set_notice(notice);
        }
    }

    fn choose_response_run(&mut self, ui: &mut Ui, data: &ReviewData) {
        let runs: Vec<_> = data
            .runs
            .iter()
            .enumerate()
            .filter(|(_, run)| {
                matches!(run.outcome, Some(RunOutcome::Completed { .. }))
                    && self.addressed_revision.is_none_or(|number| {
                        data.history.revisions.iter().any(|revision| {
                            revision.number == number && revision.snapshot == run.snapshot
                        })
                    })
            })
            .collect();
        if self
            .addressed_run
            .as_ref()
            .is_some_and(|id| !runs.iter().any(|(_, run)| &run.id == id))
        {
            self.addressed_run = None;
        }
        egui::ComboBox::from_label("Response run")
            .selected_text(
                runs.iter()
                    .find(|(_, run)| Some(&run.id) == self.addressed_run.as_ref())
                    .map_or_else(
                        || "None".into(),
                        |(index, run)| run_label(ui.ctx(), run_number(&data.runs, *index), run),
                    ),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.addressed_run, None, "None");
                for (index, run) in runs {
                    ui.selectable_value(
                        &mut self.addressed_run,
                        Some(run.id.clone()),
                        run_label(ui.ctx(), run_number(&data.runs, index), run),
                    )
                    .on_hover_text(format_utc(run.started_at_unix_s));
                }
            });
    }

    fn set_notice(&mut self, result: Result<String, String>) {
        self.notice = Some(match result {
            Ok(message) => (false, message),
            Err(message) => (true, message),
        });
    }
}

fn import_feedback(data: &mut ReviewData, path: &Path) -> Result<String, String> {
    let added = ReviewStore::new(&data.store)
        .import_feedback(path)
        .map_err(stringify)?;
    data.reload_events()?;
    Ok(if added == 0 {
        "This feedback is already recorded.".into()
    } else {
        format!("Imported {added} review event(s).")
    })
}

fn choose_revision(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<u64>,
    history: &RevisionHistory,
    exclude: Option<u64>,
) {
    egui::ComboBox::from_label(label)
        .selected_text(value.map_or_else(|| "None".into(), |number| format!("Revision {number}")))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "None");
            for revision in &history.revisions {
                if Some(revision.number) != exclude {
                    ui.selectable_value(
                        value,
                        Some(revision.number),
                        format!("Revision {}", revision.number),
                    );
                }
            }
        });
}

fn anchor_label(anchor: &ReviewAnchor) -> String {
    match anchor {
        ReviewAnchor::Revision => "Whole revision".into(),
        ReviewAnchor::Change { object, field } => {
            let name = match object {
                ReviewObject::Project => "Project".into(),
                ReviewObject::Unit(id) => format!("Unit {id}"),
                ReviewObject::Stream(id) => format!("Stream {id}"),
                ReviewObject::Reaction(id) => format!("Reaction {id}"),
                ReviewObject::ReactionSet(id) => format!("Reaction set {id}"),
            };
            format!("{name} · {field}")
        }
        ReviewAnchor::Run { output, .. } => format!("Run output · {output}"),
    }
}

fn stringify(error: impl std::fmt::Display) -> String {
    error.to_string()
}
