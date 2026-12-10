use std::path::{Path, PathBuf};

use eframe::egui::{Context, Id};
use flowsheet_core::{StreamId, UnitId};
use flowsheet_project::Project;
use flowsheet_project::review::ReviewObject;
use flowsheet_project::revision_diff::{RevisionChange, compare_projects};
use flowsheet_project::revision_export::issued_record_json;
use flowsheet_project::revisions::{RevisionHistory, RevisionRecord, RevisionStore};
use flowsheet_project::study_run::{RunRecord, run_baseline};

use super::{FlowsheetApp, WorkspaceTab};
use crate::{editor::Selection, panels};

mod compare;
mod forms;
mod frame;
mod history;
mod labels;
mod review_ui;
mod runs;
mod trial;

use compare::Comparison;
use history::default_revision;
use trial::TrialMode;

const REVIEW_COPY_WRITE_BLOCK: &str = "Revision history is read-only in a review copy.";

#[derive(Default)]
pub(super) struct RevisionWorkspace {
    observed: Option<ObservedHistory>,
    pub(super) dialog: Option<RevisionDialog>,
    pub(super) trial: Option<trial::RevisionTrial>,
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
    change_filter: String,
    actor: String,
    reason: String,
    message: Option<ProjectFeedback>,
    runs: Vec<RunRecord>,
    selected_run: Option<usize>,
    cited_run: Option<String>,
    feedback: review_ui::FeedbackUi,
}

#[derive(Clone, Copy)]
enum Screen {
    Save,
    History,
    Compare(Comparison),
    Issue(u64),
    Restore(u64),
    Review(u64),
    Runs(Option<u64>),
    SaveRun,
}

impl Screen {
    fn title(self) -> &'static str {
        match self {
            Self::Save => "Save Revision",
            Self::History => "Revision History",
            Self::Compare(pair) => pair.title(),
            Self::Issue(_) => "Issue Revision",
            Self::Restore(_) => "Restore as New Revision",
            Self::Review(_) => "Revision Feedback",
            Self::Runs(Some(_)) => "Matching Recorded Runs",
            Self::Runs(None) => "Recorded Runs",
            Self::SaveRun => "Save inputs as revision",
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
    SetComparison(Comparison),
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
    SaveRun,
    CopyIssue(u64),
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

    pub(super) fn revision_indicator(&self) -> Option<String> {
        if self.editor.path.is_none() || self.revisions.trial.is_some() {
            return None;
        }
        let revision = self.observed().ok().and_then(|observed| {
            let history = observed.history.as_ref().ok()?;
            let number = history
                .review_scope
                .as_ref()
                .map(|scope| scope.subject_revision)
                .or(observed.expected_head)?;
            history
                .revisions
                .iter()
                .find(|record| record.number == number)
        });
        Some(revision.map_or_else(
            || "No revisions".to_owned(),
            |record| {
                let modified = self.has_source_draft()
                    || self.has_reaction_drafts()
                    || !self.editor.matches_revision_snapshot(&record.snapshot);
                let suffix = if modified { " · modified" } else { "" };
                format!("Rev {}{suffix}", record.number)
            },
        ))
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
                "A newer revision was saved while this draft had changes. Reopen the draft before writing revision history.",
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
            change_filter: String::new(),
            actor: String::new(),
            reason: String::new(),
            message: None,
            runs: self.recorded_runs().unwrap_or_default(),
            selected_run: None,
            cited_run: None,
            feedback: review_ui::FeedbackUi::default(),
        });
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
                    if matches!(view.screen, Screen::Save) {
                        view.entering = true;
                    }
                }
            }
            Action::Refresh => {
                self.observe_revision_history();
                view.runs = self.recorded_runs().unwrap_or_default();
                view.selected_run = None;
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
                view.selected_run = None;
                view.runs.clear();
                view.runs = self.recorded_runs()?;
            }
            Action::CompareSaved(first, second) => {
                self.set_comparison(view, Comparison::saved(first, second))?;
            }
            Action::Compare(number) => {
                self.set_comparison(view, Comparison::draft(number))?;
            }
            Action::SetComparison(pair) => self.set_comparison(view, pair)?,
            Action::Restore(number) => {
                let revision = self
                    .revision_store()?
                    .load_revision(number)
                    .map_err(|e| e.to_string())?;
                let draft = self
                    .editor
                    .to_project()
                    .ok_or("The current draft has no property package.")?;
                view.switch_to(Screen::Restore(number));
                view.changes = compare_projects(&draft, &revision);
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
                let selected_id = view.selected_run().map(|(_, run)| &run.id);
                let runs = self.recorded_runs()?;
                let snapshot = revision
                    .map(|number| self.revision_snapshot(number))
                    .transpose()?;
                view.selected_run = runs::matching_runs(&runs, snapshot)
                    .min_by_key(|(_, run)| Some(&run.id) != selected_id)
                    .map(|(index, _)| index);
                view.switch_to(Screen::Runs(revision));
                view.runs = runs;
            }
            Action::OpenMatchingRun { revision, run_id } => {
                self.open_recorded_trial(ctx, &run_id, Some(revision), false, true)?;
                return Ok(true);
            }
            Action::OpenRun | Action::OpenOutcome | Action::ReplayRun => {
                let (_, run) = view.selected_run().ok_or("Select a recorded run.")?;
                self.open_recorded_trial(
                    ctx,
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
            Action::SaveRun => view.switch_to(Screen::SaveRun),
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
                let reissuing = view.existing_issue(self).is_some();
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
                if reissuing {
                    format!("Re-issued revision {number}.")
                } else {
                    format!("Issued revision {number}.")
                }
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
            Screen::SaveRun => {
                let (_, run) = view.selected_run().ok_or("Select a recorded run.")?;
                let baseline =
                    run_baseline(&self.revision_store()?, &run.id).map_err(|e| e.to_string())?;
                let record = self.write_revision(&baseline, actor, reason, None)?;
                view.selected = Some(record.number);
                format!("Saved inputs as revision {}.", record.number)
            }
            Screen::History | Screen::Compare(_) | Screen::Runs(_) | Screen::Review(_) => {
                return Ok(());
            }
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
        if !matches!(
            (self.screen, screen),
            (Screen::Compare(_), Screen::Compare(_))
        ) {
            self.change_filter.clear();
        }
        self.screen = screen;
        if matches!(
            screen,
            Screen::Save | Screen::SaveRun | Screen::Issue(_) | Screen::Restore(_)
        ) {
            self.entering = true;
        }
        self.reason.clear();
        self.cited_run = None;
        self.changes.clear();
    }
}
