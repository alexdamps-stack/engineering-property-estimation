use std::path::{Path, PathBuf};

use eframe::egui::{self, Context, Id, Panel, RichText, ScrollArea, Ui, ViewportCommand};
use flowsheet_core::{StreamId, UnitId};
use flowsheet_project::review::ReviewObject;
use flowsheet_project::revision_diff::{RevisionChange, compare_projects};
use flowsheet_project::revision_export::issued_record_json;
use flowsheet_project::revisions::{RevisionHistory, RevisionRecord, RevisionStore};
use flowsheet_project::study_run::{
    RunKind, RunOutcome, RunRecord, RunResult, get_run, list_runs, run_baseline, run_result,
};
use flowsheet_project::{Project, format_utc};

use super::{FlowsheetApp, WorkspaceTab};
use crate::{canvas, dialog_focus, editor::Selection, panels, ui_style};

mod review_ui;

const REVIEW_COPY_WRITE_BLOCK: &str = "Revision history is read-only in a review copy.";

#[derive(Default)]
pub(super) struct RevisionWorkspace {
    observed: Option<ObservedHistory>,
    pub(super) dialog: Option<RevisionDialog>,
    pub(super) trial: Option<RevisionTrial>,
}

struct ProjectFeedback {
    message: String,
    is_error: bool,
}

struct ObservedHistory {
    path: PathBuf,
    history: Result<RevisionHistory, String>,
    expected_head: Option<u64>,
    reopen_required: bool,
}

pub(super) struct RevisionDialog {
    screen: Screen,
    opener: Option<Id>,
    entering: bool,
    selected: Option<u64>,
    changes: Vec<RevisionChange>,
    actor: String,
    reason: String,
    message: Option<ProjectFeedback>,
    runs: Vec<RunRecord>,
    selected_run: usize,
    cited_run: Option<String>,
    feedback: review_ui::FeedbackUi,
}

#[derive(Clone, Copy)]
enum Screen {
    Save,
    History,
    Compare(u64),
    CompareSaved(u64, u64),
    Issue(u64),
    Restore(u64),
    Review(u64),
    Runs(Option<u64>),
    SaveRun(Option<u64>),
}

impl Screen {
    fn title(self) -> &'static str {
        match self {
            Self::Save => "Save Revision",
            Self::History => "Revision History",
            Self::Compare(_) => "Compare with Current Draft",
            Self::CompareSaved(..) => "Compare Saved Revisions",
            Self::Issue(_) => "Issue Revision",
            Self::Restore(_) => "Restore as New Revision",
            Self::Review(_) => "Revision Feedback",
            Self::Runs(Some(_)) => "Matching Recorded Runs",
            Self::Runs(None) => "Recorded Runs",
            Self::SaveRun(_) => "Save Run Baseline as Revision",
        }
    }

    fn requires_reason(self) -> bool {
        matches!(self, Self::Issue(_) | Self::Restore(_))
    }
}

enum Action {
    Close,
    SaveDraft,
    Refresh,
    Compare(u64),
    CompareSaved(u64, u64),
    Issue(u64),
    Restore(u64),
    Review(u64),
    Trial(u64, TrialMode),
    History,
    Submit,
    Runs(Option<u64>),
    OpenRun,
    OpenOutcome,
    OpenMatchingRun { revision: u64, run_id: String },
    OpenReviewObject { revision: u64, object: ReviewObject },
    ReplayRun,
    SaveRun(Option<u64>),
    CopyIssue(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrialMode {
    ReadOnly,
    Editable,
}

#[derive(Clone, Copy)]
enum TrialReturn {
    Draft,
    Review,
}

pub(super) struct RevisionTrial {
    mode: TrialMode,
    source: String,
    app: Box<FlowsheetApp>,
    recorded_run: Option<RunRecord>,
    show_results: bool,
    origin: Option<RevisionDialog>,
    confirm_return: Option<TrialReturn>,
    entering: bool,
}

impl FlowsheetApp {
    /// Observe external changes when opening a project, assigning a new draft path,
    /// or explicitly reviewing history. Writes only advance to their own record.
    pub(super) fn observe_revision_history(&mut self) {
        let dirty =
            self.editor.is_modified() || self.has_source_draft() || self.has_reaction_drafts();
        let previous = self.revisions.observed.take();
        self.revisions.observed = self.editor.path.clone().map(|path| {
            let history = RevisionStore::for_project(&path)
                .and_then(|store| store.history())
                .map_err(|error| error.to_string());
            let head = history.as_ref().ok().and_then(RevisionHistory::head);
            let previous = previous.filter(|observed| observed.path == path);
            let reopen_required = previous.as_ref().is_some_and(|previous| {
                previous.reopen_required
                    || (dirty && history.is_ok() && head != previous.expected_head)
            });
            let expected_head = if reopen_required || history.is_err() {
                previous
                    .as_ref()
                    .and_then(|previous| previous.expected_head)
            } else {
                head
            };
            if !dirty
                && !reopen_required
                && let Ok(history) = &history
            {
                self.editor
                    .fs
                    .reserve_identifiers(history.allocation_floors);
                let baseline = self
                    .editor
                    .to_project()
                    .and_then(|project| project.to_json().ok());
                self.editor.set_saved(baseline);
            }
            ObservedHistory {
                path,
                history,
                expected_head,
                reopen_required,
            }
        });
    }

    pub(super) fn reset_revision_history(&mut self) {
        self.revisions.observed = None;
        self.observe_revision_history();
    }

    pub(super) fn observe_revision_save(&mut self, previous: Option<&Path>, saved: &Path) {
        if previous == Some(saved) {
            return;
        }
        let store = |path| RevisionStore::for_project(path).ok();
        if let (Some(previous), Some(saved_store)) = (previous.and_then(store), store(saved))
            && previous.directory() == saved_store.directory()
        {
            if let Some(observed) = &mut self.revisions.observed {
                observed.path = saved.to_owned();
            }
        } else {
            self.observe_revision_history();
        }
    }

    fn observed_history(&self) -> Result<&RevisionHistory, &str> {
        self.observed()?.history.as_ref().map_err(String::as_str)
    }

    fn observed(&self) -> Result<&ObservedHistory, &str> {
        self.revisions
            .observed
            .as_ref()
            .filter(|observed| Some(&observed.path) == self.editor.path.as_ref())
            .ok_or("Open Revision History and refresh before writing a revision.")
    }

    fn expected_revision_head(&self) -> Result<Option<u64>, &str> {
        if self.observed_history()?.review_scope.is_some() {
            return Err(REVIEW_COPY_WRITE_BLOCK);
        }
        let observed = self.observed()?;
        if observed.reopen_required {
            return Err(
                "The revision head advanced while this draft had changes. Reopen the draft before writing revision history.",
            );
        }
        Ok(observed.expected_head)
    }

    fn revision_store(&self) -> Result<RevisionStore, String> {
        let path = self.editor.path.as_deref().ok_or("Save the draft first.")?;
        RevisionStore::for_project(path).map_err(|error| error.to_string())
    }

    fn revision_history_mut(&mut self) -> &mut RevisionHistory {
        // A write can succeed only after consulting this window's observed history.
        self.revisions
            .observed
            .as_mut()
            .unwrap()
            .history
            .as_mut()
            .unwrap()
    }

    fn write_revision(
        &mut self,
        project: &Project,
        actor: &str,
        note: &str,
        restored_from: Option<u64>,
    ) -> Result<RevisionRecord, String> {
        let expected = self.expected_revision_head()?;
        let digest = self
            .editor
            .revision_draft_digest()
            .ok_or("Save or reopen the draft before writing a revision.")?;
        let store = self.revision_store()?;
        let record = store
            .save_revision_checked(expected, digest, project, actor, note, restored_from)
            .map_err(|error| error.to_string())?;
        let history = self.revision_history_mut();
        if history.lineage.is_none()
            && let Ok(published) = store.history()
        {
            history.lineage = published.lineage;
        }
        let floors = project.flowsheet.allocation_floors();
        history.allocation_floors =
            std::array::from_fn(|index| history.allocation_floors[index].max(floors[index]));
        history.revisions.push(record.clone());
        self.revisions.observed.as_mut().unwrap().expected_head = Some(record.number);
        Ok(record)
    }

    pub(super) fn revision_command_reason(&self, saving: bool) -> Option<&'static str> {
        if self.editor.package.is_none() {
            return Some("Choose a property package or open a project first.");
        }
        if saving {
            if self
                .observed_history()
                .is_ok_and(|history| history.review_scope.is_some())
            {
                return Some(REVIEW_COPY_WRITE_BLOCK);
            }
            return self.revision_draft_reason();
        }
        None
    }

    fn revision_draft_reason(&self) -> Option<&'static str> {
        if self.has_source_draft() {
            Some("Save the source draft to the module library first.")
        } else if self.has_reaction_drafts() {
            Some("Apply or discard the reaction equation drafts first.")
        } else if self.editor.is_solving() {
            Some("Wait for the current solve to finish before writing a project snapshot.")
        } else {
            None
        }
    }

    pub(super) fn open_revision_dialog(&mut self, saving: bool, opener: Option<Id>) {
        if self.revision_command_reason(saving).is_some() {
            return;
        }
        if !saving {
            self.observe_revision_history();
        }
        self.revisions.dialog = Some(RevisionDialog {
            screen: if saving {
                Screen::Save
            } else {
                Screen::History
            },
            opener,
            entering: true,
            selected: self.observed_history().ok().and_then(default_revision),
            changes: Vec::new(),
            actor: String::new(),
            reason: String::new(),
            message: None,
            runs: Vec::new(),
            selected_run: 0,
            cited_run: None,
            feedback: review_ui::FeedbackUi::default(),
        });
    }

    pub(super) fn show_revision_dialog(&mut self, ctx: &Context) {
        let Some(mut view) = self.revisions.dialog.take() else {
            return;
        };
        let title = view.screen.title();
        let modal = dialog_focus::modal(ctx, Id::unique("project revisions"), title, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(220.0, 720.0));
            ui.heading(title);
            ui.add_space(4.0);
            if let Some(message) = &view.message {
                if message.is_error {
                    ui.colored_label(ui.visuals().error_fg_color, &message.message);
                } else {
                    ui.label(&message.message);
                }
            }
            let mut action = if self.editor.path.is_none() {
                ui.label("Save the draft to choose where to keep its revision history.");
                ui.button("Save Draft First")
                    .clicked()
                    .then_some(Action::SaveDraft)
            } else {
                view.content(ui, self)
            };
            ui.separator();
            let close = ui.button("Close");
            dialog_focus::initial(ui, &close, &mut view.entering);
            if close.clicked() {
                action = Some(Action::Close);
            }
            action
        });
        if modal.should_close() || matches!(modal.inner, Some(Action::Close)) {
            dialog_focus::restore(ctx, view.opener);
            return;
        }
        if let Some(action) = modal.inner {
            view.message = None;
            match self.revision_action(ctx, action, &mut view) {
                Ok(true) => {
                    if let Some(trial) = &mut self.revisions.trial {
                        trial.origin = Some(view);
                    } else {
                        dialog_focus::restore(ctx, view.opener);
                    }
                    return;
                }
                Ok(false) => {}
                Err(message) => {
                    view.message = Some(ProjectFeedback {
                        message,
                        is_error: true,
                    });
                }
            }
            ctx.request_repaint();
        }
        self.revisions.dialog = Some(view);
    }

    /// Returns whether to close the revision dialog.
    fn revision_action(
        &mut self,
        ctx: &Context,
        action: Action,
        view: &mut RevisionDialog,
    ) -> Result<bool, String> {
        match action {
            Action::Close => return Ok(true),
            Action::SaveDraft => {
                if self.save(false) {
                    view.selected = self.observed_history().ok().and_then(RevisionHistory::head);
                }
            }
            Action::Refresh => {
                self.observe_revision_history();
                if let Ok(history) = self.observed_history() {
                    view.selected = view
                        .selected
                        .filter(|n| history.revisions.iter().any(|r| r.number == *n))
                        .or_else(|| default_revision(history));
                }
            }
            Action::History => view.switch_to(Screen::History),
            Action::Review(number) => view.switch_to(Screen::Review(number)),
            Action::Issue(number) => {
                view.switch_to(Screen::Issue(number));
                view.runs.clear();
                view.selected_run = 0;
                view.runs = self.runs_for_revision(Some(number))?;
                view.runs
                    .retain(|run| matches!(run.outcome, Some(RunOutcome::Completed { .. })));
            }
            Action::CompareSaved(before, after) => {
                let store = self.revision_store()?;
                let load = |number| store.load_revision(number).map_err(|e| e.to_string());
                let changes = compare_projects(&load(before)?, &load(after)?);
                view.switch_to(Screen::CompareSaved(before, after));
                view.changes = changes;
            }
            Action::Compare(number) | Action::Restore(number) => {
                let revision = self
                    .revision_store()?
                    .load_revision(number)
                    .map_err(|e| e.to_string())?;
                let draft = self
                    .editor
                    .to_project()
                    .ok_or("The current draft has no property package.")?;
                if matches!(action, Action::Restore(_)) {
                    view.switch_to(Screen::Restore(number));
                    view.changes = compare_projects(&draft, &revision);
                } else {
                    view.switch_to(Screen::Compare(number));
                    view.changes = compare_projects(&revision, &draft);
                }
            }
            Action::Trial(number, mode) => {
                let project = self
                    .revision_store()?
                    .load_revision(number)
                    .map_err(|e| e.to_string())?;
                self.open_revision_trial(project, format!("Revision {number}"), mode, None, false);
                return Ok(true);
            }
            Action::OpenReviewObject { revision, object } => {
                let project = self
                    .revision_store()?
                    .load_revision(revision)
                    .map_err(|e| e.to_string())?;
                let selection = match object {
                    ReviewObject::Unit(id) if project.flowsheet.unit(UnitId(id)).is_some() => {
                        Selection::Unit(UnitId(id))
                    }
                    ReviewObject::Stream(id)
                        if project.flowsheet.stream(StreamId(id)).is_some() =>
                    {
                        Selection::Stream(StreamId(id))
                    }
                    _ => return Err("The review object is unavailable in this revision.".into()),
                };
                self.open_revision_trial(
                    project,
                    format!("Revision {revision}"),
                    TrialMode::ReadOnly,
                    None,
                    false,
                )
                .app
                .editor
                .focus_selection(selection);
                return Ok(true);
            }
            Action::Runs(revision) => {
                let selected_id = view.runs.get(view.selected_run).map(|run| run.id.clone());
                let runs = self.runs_for_revision(revision)?;
                view.switch_to(Screen::Runs(revision));
                view.runs = runs;
                view.selected_run = selected_id
                    .and_then(|id| view.runs.iter().position(|run| run.id == id))
                    .unwrap_or(0);
            }
            Action::OpenMatchingRun { revision, run_id } => {
                self.open_recorded_trial(&run_id, Some(revision), false, true)?;
                return Ok(true);
            }
            Action::OpenRun | Action::OpenOutcome | Action::ReplayRun => {
                let run = view
                    .runs
                    .get(view.selected_run)
                    .ok_or("Select a recorded run.")?;
                self.open_recorded_trial(
                    &run.id,
                    match view.screen {
                        Screen::Runs(revision) => revision,
                        _ => None,
                    },
                    matches!(action, Action::ReplayRun),
                    matches!(action, Action::OpenOutcome),
                )?;
                return Ok(true);
            }
            Action::SaveRun(revision) => view.switch_to(Screen::SaveRun(revision)),
            Action::CopyIssue(number) => {
                let json = issued_record_json(&self.revision_store()?, number)
                    .map_err(|error| error.to_string())?;
                ctx.copy_text(json);
                view.message = Some(ProjectFeedback {
                    message: format!("Copied the issued record for revision {number}."),
                    is_error: false,
                });
            }
            Action::Submit => self.submit_revision(view)?,
        }
        Ok(false)
    }

    fn runs_for_revision(&self, revision: Option<u64>) -> Result<Vec<RunRecord>, String> {
        let mut runs = list_runs(&self.revision_store()?).map_err(|e| e.to_string())?;
        if let Some(number) = revision {
            let snapshot = self.revision_snapshot(number)?;
            runs.retain(|run| run.snapshot == snapshot);
        }
        Ok(runs)
    }

    fn revision_snapshot(&self, number: u64) -> Result<&str, String> {
        self.observed_history()?
            .revisions
            .iter()
            .find(|record| record.number == number)
            .map(|record| record.snapshot.as_str())
            .ok_or_else(|| format!("Revision {number} is unavailable."))
    }

    fn submit_revision(&mut self, view: &mut RevisionDialog) -> Result<(), String> {
        let actor = view.actor.trim();
        let reason = view.reason.trim();
        if actor.is_empty() || (view.screen.requires_reason() && reason.is_empty()) {
            return Err("Enter your name and any required reason.".into());
        }
        let message = match view.screen {
            Screen::Save => {
                let draft = self.revision_draft()?;
                let record = self.write_revision(&draft, actor, reason, None)?;
                view.selected = Some(record.number);
                format!("Saved revision {}.", record.number)
            }
            Screen::Issue(number) => {
                let expected = self.expected_revision_head()?;
                let issue = self
                    .revision_store()?
                    .issue_revision_with_run(
                        expected,
                        number,
                        actor,
                        reason,
                        view.cited_run.as_deref(),
                    )
                    .map_err(|e| e.to_string())?;
                self.revision_history_mut().issues.push(issue);
                format!("Issued revision {number}.")
            }
            Screen::Restore(number) => {
                let draft = self.revision_draft()?;
                let mut restored = self
                    .revision_store()?
                    .load_revision(number)
                    .map_err(|e| e.to_string())?;
                restored.preserve_allocations_from(&draft);
                let checkpoint = if self.editor.is_modified() {
                    let note = format!("Draft checkpoint before restoring revision {number}");
                    Some(self.write_revision(&draft, actor, &note, None)?.number)
                } else {
                    None
                };
                let record = self.write_revision(&restored, actor, reason, Some(number))
                    .map_err(|error| match checkpoint {
                        Some(checkpoint) => format!("{error} The current draft is still open. Checkpoint {checkpoint} was saved."),
                        None => error,
                    })?;
                self.editor.restore_revision_project(restored);
                self.project_setup = None;
                self.model_editor = None;
                self.model_builder = None;
                self.component_editor = None;
                self.reaction_editor = panels::ReactionEditor::default();
                self.select_workspace_tab(WorkspaceTab::Flowsheet);
                view.selected = Some(record.number);
                match checkpoint {
                    Some(checkpoint) => format!(
                        "Restored revision {number} as revision {}. The previous draft was saved as revision {checkpoint}.",
                        record.number
                    ),
                    None => format!("Restored revision {number} as revision {}.", record.number),
                }
            }
            Screen::SaveRun(_) => {
                let run = view
                    .runs
                    .get(view.selected_run)
                    .ok_or("Select a recorded run.")?;
                let baseline =
                    run_baseline(&self.revision_store()?, &run.id).map_err(|e| e.to_string())?;
                let record = self.write_revision(&baseline, actor, reason, None)?;
                view.selected = Some(record.number);
                format!(
                    "Saved the baseline for run {} as revision {}.",
                    run.id, record.number
                )
            }
            Screen::History
            | Screen::Compare(_)
            | Screen::CompareSaved(..)
            | Screen::Runs(_)
            | Screen::Review(_) => return Ok(()),
        };
        view.switch_to(Screen::History);
        view.message = Some(ProjectFeedback {
            message,
            is_error: false,
        });
        Ok(())
    }

    fn revision_draft(&self) -> Result<Project, String> {
        if let Some(reason) = self.revision_draft_reason() {
            return Err(reason.into());
        }
        self.editor
            .to_project()
            .ok_or_else(|| "Choose a property package first.".into())
    }
}

impl RevisionDialog {
    fn switch_to(&mut self, screen: Screen) {
        self.screen = screen;
        self.reason.clear();
        self.cited_run = None;
        self.changes.clear();
    }

    fn content(&mut self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
        let mut action = None;
        match self.screen {
            Screen::History => return self.history(ui, app),
            Screen::Runs(revision) => return self.runs(ui, app, revision),
            Screen::Review(number) => {
                let height = (ui.ctx().content_rect().height() - 112.0).max(96.0);
                let action = ScrollArea::vertical()
                    .id_salt("revision feedback contents")
                    .max_height(height)
                    .show(ui, |ui| self.feedback.show(ui, app, number))
                    .inner;
                return if ui.button("Back to History").clicked() {
                    Some(Action::History)
                } else {
                    action
                };
            }
            Screen::SaveRun(_) => {
                let run = self.runs.get(self.selected_run)?;
                ui.label(format!("Record the captured baseline for run {}.", run.id));
                ui.label(format!("Snapshot digest {}", run.snapshot));
            }
            Screen::Save => {
                ui.label(
                    "Record a snapshot of the current draft in the project’s revision history.",
                );
                if let Err(error) = app.observed_history() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    if ui.button("Review Revision History").clicked() {
                        self.switch_to(Screen::History);
                        return Some(Action::Refresh);
                    }
                    return None;
                }
            }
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
                egui::ComboBox::from_id_salt("issue run citation")
                    .selected_text(self.cited_run.as_deref().unwrap_or("No run cited"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cited_run, None, "No run cited");
                        for run in &self.runs {
                            ui.selectable_value(
                                &mut self.cited_run,
                                Some(run.id.clone()),
                                format!("{} · {}", run.id, run_summary(run)),
                            );
                        }
                    })
                    .response
                    .accessible_name("Cite recorded run (optional)");
            }
        }
        if !matches!(self.screen, Screen::Compare(_) | Screen::CompareSaved(..)) {
            let creator_label = if matches!(self.screen, Screen::Issue(_)) {
                "Issued by"
            } else {
                "Creator"
            };
            ui.label(creator_label);
            ui.add(egui::TextEdit::singleline(&mut self.actor).desired_width(f32::INFINITY))
                .accessible_name(creator_label);
            let (field, button) = match self.screen {
                Screen::Save | Screen::SaveRun(_) => ("Note", "Save Revision"),
                Screen::Issue(_) => ("Issue reason", "Issue Revision"),
                _ => ("Restore reason", "Restore as New Revision"),
            };
            ui.label(field);
            ui.add(egui::TextEdit::singleline(&mut self.reason).desired_width(f32::INFINITY))
                .accessible_name(field);
            let blocked = app.expected_revision_head().err().or_else(|| {
                if matches!(self.screen, Screen::Issue(_) | Screen::SaveRun(_)) {
                    None
                } else {
                    app.revision_draft_reason()
                }
            });
            if let Some(reason) = blocked {
                ui.label(reason);
            }
            if ui
                .add_enabled(
                    blocked.is_none()
                        && !self.actor.trim().is_empty()
                        && (!self.screen.requires_reason() || !self.reason.trim().is_empty()),
                    egui::Button::new(button),
                )
                .clicked()
            {
                action = Some(Action::Submit);
            }
        }
        let (label, back) = match self.screen {
            Screen::Save => ("Review Revision History", Action::Refresh),
            Screen::SaveRun(revision) => ("Back to Recorded Runs", Action::Runs(revision)),
            _ => ("Back to History", Action::History),
        };
        if ui.button(label).clicked() {
            if matches!(self.screen, Screen::Save) {
                self.switch_to(Screen::History);
            }
            action = Some(back);
        }
        action
    }

    fn history(&mut self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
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
                    let status = if history
                        .review_scope
                        .as_ref()
                        .is_some_and(|scope| scope.subject_revision != record.number)
                    {
                        "Comparison snapshot"
                    } else if current_issue == Some(record.number) {
                        "Issued · Current"
                    } else if history
                        .issues
                        .iter()
                        .any(|issue| issue.revision == record.number)
                    {
                        "Issued · Superseded"
                    } else {
                        "Unissued"
                    };
                    let head = if history.review_scope.is_none()
                        && Some(record.number) == history.head()
                    {
                        " · Head"
                    } else {
                        ""
                    };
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

    fn runs(&mut self, ui: &mut Ui, app: &FlowsheetApp, revision: Option<u64>) -> Option<Action> {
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
                if ui.button("Open Recorded Outcome").clicked() {
                    action = Some(Action::OpenOutcome);
                }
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
                    action = Some(Action::SaveRun(revision));
                }
            }
            if ui.button("Refresh Runs").clicked() {
                action = Some(Action::Runs(revision));
            }
            if ui.button("Back to History").clicked() {
                action = Some(Action::History);
            }
        });
        action
    }
}

fn default_revision(history: &RevisionHistory) -> Option<u64> {
    history
        .review_scope
        .as_ref()
        .map(|scope| scope.subject_revision)
        .or_else(|| history.head())
}

fn revision_numbers(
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

fn run_summary(run: &RunRecord) -> String {
    let kind = match run.kind {
        RunKind::Flowsheet => "Flowsheet solve",
        RunKind::InventoryStudy => "Inventory control study",
    };
    let outcome = match run.outcome {
        Some(RunOutcome::Completed { .. }) => "Completed",
        Some(RunOutcome::Failed { .. }) => "Failed",
        Some(RunOutcome::Cancelled { .. }) => "Cancelled",
        None => "No recorded outcome",
    };
    format!("{kind} · {outcome} · {}", format_utc(run.started_at_unix_s))
}

fn changes(ui: &mut Ui, changes: &[RevisionChange]) {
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

impl FlowsheetApp {
    fn open_recorded_trial(
        &mut self,
        run_id: &str,
        revision: Option<u64>,
        replay: bool,
        show_results: bool,
    ) -> Result<(), String> {
        let store = self.revision_store()?;
        let run = get_run(&store, run_id).map_err(|e| e.to_string())?;
        if let Some(number) = revision
            && run.snapshot != self.revision_snapshot(number)?
        {
            return Err("The recorded run does not match this revision.".into());
        }
        let mut baseline = run_baseline(&store, &run.id).map_err(|e| e.to_string())?;
        if replay {
            run.check_replay(&baseline).map_err(|e| e.to_string())?;
            self.open_revision_trial(
                baseline,
                format!("Run {} replay", run.id),
                TrialMode::Editable,
                None,
                false,
            );
        } else {
            if matches!(run.outcome, Some(RunOutcome::Completed { .. })) {
                match run_result(&store, &run.id).map_err(|e| e.to_string())? {
                    RunResult::Flowsheet(results) => baseline.results = Some(*results),
                    RunResult::InventoryStudy(study) => baseline.inventory_control = Some(study),
                }
            }
            let source = format!("Run {} baseline", run.id);
            self.open_revision_trial(
                baseline,
                source,
                TrialMode::ReadOnly,
                Some(run),
                show_results,
            );
        }
        Ok(())
    }

    fn open_revision_trial(
        &mut self,
        project: Project,
        source: String,
        mode: TrialMode,
        recorded_run: Option<RunRecord>,
        show_results: bool,
    ) -> &mut RevisionTrial {
        let mut app = Box::new(Self {
            detached_trial: true,
            ..Self::default()
        });
        app.preferences.theme = self.preferences.theme;
        app.preferences.appearance = self.preferences.appearance;
        app.preferences.minimap = self.preferences.minimap;
        app.editor.load_project(project);
        app.bottom_tab = panels::BottomTab::StreamTable;
        if mode == TrialMode::Editable {
            let baseline = app.editor.to_project().and_then(|p| p.to_json().ok());
            app.editor.set_saved(baseline);
        }
        self.title.clear();
        self.revisions.trial.insert(RevisionTrial {
            source,
            mode,
            app,
            recorded_run,
            show_results,
            origin: None,
            confirm_return: None,
            entering: true,
        })
    }

    fn return_from_trial(&mut self, ctx: &Context, trial: RevisionTrial, destination: TrialReturn) {
        if let Some(mut view) = trial.origin {
            match destination {
                TrialReturn::Draft => dialog_focus::restore(ctx, view.opener),
                TrialReturn::Review => {
                    view.entering = true;
                    self.revisions.dialog = Some(view);
                }
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn show_revision_trial(&mut self, ui: &mut Ui) {
        let Some(mut trial) = self.revisions.trial.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        ui_style::install(ui, self.preferences.theme, self.preferences.appearance);
        let label = match trial.mode {
            TrialMode::ReadOnly => format!("Read-only trial · {}", trial.source),
            TrialMode::Editable => format!("Editable detached trial · {}", trial.source),
        };
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        let back = Panel::top("revision trial banner")
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&label);
                    let enabled = trial.confirm_return.is_none() && !trial.app.dialog_open();
                    let review = trial
                        .origin
                        .is_some()
                        .then(|| ui.add_enabled(enabled, egui::Button::new("Return to Review")));
                    let draft = ui.add_enabled(enabled, egui::Button::new("Return to Draft"));
                    dialog_focus::initial(
                        ui,
                        review.as_ref().unwrap_or(&draft),
                        &mut trial.entering,
                    );
                    if review.is_some_and(|button| button.clicked()) {
                        Some(TrialReturn::Review)
                    } else if draft.clicked() || (close_requested && trial.confirm_return.is_none())
                    {
                        Some(TrialReturn::Draft)
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner;
        if let Some(destination) = back {
            if trial.mode == TrialMode::Editable
                && (trial.app.editor.is_modified()
                    || trial.app.has_source_draft()
                    || trial.app.has_reaction_drafts())
            {
                trial.confirm_return = Some(destination);
                trial.entering = true;
            } else {
                self.return_from_trial(&ctx, trial, destination);
                return;
            }
        }
        ui.push_id("detached revision workspace", |ui| {
            if trial.mode == TrialMode::Editable {
                if trial.confirm_return.is_none() {
                    trial.app.show_workspace(ui);
                }
            } else {
                if trial.app.title != label {
                    ctx.send_viewport_cmd(ViewportCommand::Title(label.clone()));
                    trial.app.title = label;
                }
                Panel::top("read only trial tabs").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for tab in [WorkspaceTab::Flowsheet, WorkspaceTab::Properties] {
                            if ui
                                .selectable_label(
                                    !trial.show_results && trial.app.workspace_tab == tab,
                                    tab.label(),
                                )
                                .clicked()
                            {
                                trial.app.workspace_tab = tab;
                                trial.show_results = false;
                            }
                        }
                        if trial.recorded_run.is_some()
                            && ui
                                .selectable_label(trial.show_results, "Recorded Outcome")
                                .clicked()
                        {
                            trial.show_results = true;
                        }
                    });
                });
                if trial.show_results
                    && let Some(run) = &trial.recorded_run
                {
                    egui::CentralPanel::default().show(ui, |ui| {
                        trial.app.show_recorded_outcome(ui, run);
                    });
                } else if trial.app.workspace_tab == WorkspaceTab::Properties {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.disable();
                        trial.app.show_project_properties(ui);
                    });
                } else {
                    trial.app.show_read_only_flowsheet(ui);
                }
            }
        });
        if let Some(destination) = trial.confirm_return {
            let title = "Discard Trial Changes?";
            let modal =
                dialog_focus::modal(&ctx, Id::unique("discard detached trial"), title, |ui| {
                    ui.heading(title);
                    ui.label(match destination {
                        TrialReturn::Draft => {
                            "Return to the original draft and discard the detached trial changes."
                        }
                        TrialReturn::Review => {
                            "Return to revision review and discard the detached trial changes."
                        }
                    });
                    ui.horizontal(|ui| {
                        let keep = ui.button("Keep Editing Trial");
                        dialog_focus::initial(ui, &keep, &mut trial.entering);
                        (
                            keep.clicked(),
                            ui.button("Discard Trial and Return").clicked(),
                        )
                    })
                    .inner
                });
            if modal.inner.1 {
                self.return_from_trial(&ctx, trial, destination);
                return;
            }
            if modal.inner.0 || modal.should_close() {
                trial.confirm_return = None;
                trial.entering = true;
                ctx.request_repaint();
            }
        }
        self.revisions.trial = Some(trial);
    }

    fn show_recorded_outcome(&mut self, ui: &mut Ui, run: &RunRecord) {
        match &run.outcome {
            Some(RunOutcome::Failed { diagnostic }) => {
                ui.strong("Calculation failed");
                ui.label(diagnostic);
            }
            Some(RunOutcome::Cancelled { diagnostic }) => {
                ui.strong("Calculation cancelled");
                ui.label(diagnostic);
            }
            None => {
                ui.label("This run has no recorded outcome.");
            }
            Some(RunOutcome::Completed { .. }) if run.kind == RunKind::InventoryStudy => {
                if let Some(study) = self.editor.inventory_control {
                    let spec = study.spec();
                    ui.label(format!(
                        "Completed {} of {} steps",
                        study.completed_steps(),
                        spec.steps
                    ));
                    ui.label(format!(
                        "Elapsed time {} s",
                        f64::from(study.completed_steps()) * spec.step_s
                    ));
                    ui.label(format!(
                        "Initial inventory {} mol",
                        spec.initial_inventory_mol.mol()
                    ));
                    ui.label(format!("Setpoint {} mol", spec.setpoint_mol.mol()));
                }
            }
            Some(RunOutcome::Completed { .. }) => {
                let items = panels::messages_of(&mut self.editor);
                let action = panels::bottom_panel(
                    ui,
                    &mut self.editor,
                    &mut self.bottom_tab,
                    &items,
                    &mut self.message_filter,
                    None,
                );
                if let Some(panels::BottomPanelAction::Command(command)) = action {
                    command.command().execute(self, ui.ctx(), None);
                }
            }
        }
    }

    fn show_read_only_flowsheet(&mut self, ui: &mut Ui) {
        Panel::top("trial inspection").show(ui, |ui| {
            let editor = &mut self.editor;
            let selected = match editor.selection {
                Some(Selection::Unit(id)) => editor.fs.unit(id).map(|unit| unit.name.as_str()),
                Some(Selection::Stream(id)) => {
                    editor.fs.stream(id).map(|stream| stream.name.as_str())
                }
                None => None,
            }
            .unwrap_or("Select an item");
            let mut selection = editor.selection;
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("trial item")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selection, None, "Select an item");
                        for unit in editor.fs.units() {
                            ui.selectable_value(
                                &mut selection,
                                Some(Selection::Unit(unit.id)),
                                &unit.name,
                            );
                        }
                        for stream in editor.fs.streams() {
                            ui.selectable_value(
                                &mut selection,
                                Some(Selection::Stream(stream.id)),
                                &stream.name,
                            );
                        }
                    })
                    .response
                    .accessible_name("Inspect trial item");
                if ui.button("Fit").clicked() {
                    editor.fit_requested = true;
                }
            });
            editor.select(selection);
        });
        if self.editor.selection.is_some() {
            self.workspace_layout.panels.inspector.visible = true;
            let editor = &mut self.editor;
            self.workspace_layout
                .show_inspector(ui, |ui, width_limited| {
                    ui.disable();
                    panels::properties(
                        ui,
                        editor,
                        width_limited,
                        None,
                        &mut self.diagnostic_notice,
                        &[],
                        false,
                    );
                });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| canvas::show(ui, &mut self.editor, true));
    }
}
