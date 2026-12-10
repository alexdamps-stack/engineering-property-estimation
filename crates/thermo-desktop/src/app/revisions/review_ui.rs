use std::path::Path;

use eframe::egui::{self, ScrollArea, Ui};
use engineering_desktop_style::{fields, theme::ValueRole, value_text};
use flowsheet_project::Project;
use flowsheet_project::review::{
    ReviewAction, ReviewAnchor, ReviewEvent, ReviewObject, ReviewStore,
};
use flowsheet_project::review_package::write_review_package;
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::revisions::{RevisionHistory, RevisionStore};
use flowsheet_project::study_run::{RunOutcome, RunRecord, RunResult, list_runs, run_result};

use super::labels::{format_local, format_utc, run_by_id, run_label, run_number};
use super::{Action, FlowsheetApp};

#[derive(Default)]
pub(super) struct FeedbackUi {
    data: Option<ReviewData>,
    request: Option<String>,
    comment: Option<String>,
    comparison: Option<u64>,
    anchor: usize,
    anchor_search: String,
    mode: Option<ComposerMode>,
    actor: String,
    drafts: [String; 3],
    addressed_revision: Option<u64>,
    addressed_run: Option<String>,
    notice: Option<(bool, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComposerMode {
    Request,
    Comment,
    Reply,
}

impl ComposerMode {
    fn label(self) -> &'static str {
        match self {
            Self::Request => "Request review…",
            Self::Comment => "New comment",
            Self::Reply => "Reply",
        }
    }

    fn message_label(self) -> &'static str {
        match self {
            Self::Request => "Review instructions",
            Self::Comment => "Review comment",
            Self::Reply => "Reply or resolution note",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnchorGroup {
    WholeRevision,
    Changes,
    RunOutcomes,
    RunValues,
}

impl AnchorGroup {
    const ALL: [Self; 4] = [
        Self::WholeRevision,
        Self::Changes,
        Self::RunOutcomes,
        Self::RunValues,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::WholeRevision => "Whole revision",
            Self::Changes => "Changes",
            Self::RunOutcomes => "Run outcomes",
            Self::RunValues => "Run values",
        }
    }
}

struct AnchorChoice {
    group: AnchorGroup,
    label: String,
    search: String,
    anchor: ReviewAnchor,
    started_at: Option<u64>,
}

impl AnchorChoice {
    fn new(group: AnchorGroup, label: impl Into<String>, anchor: ReviewAnchor) -> Self {
        let label = label.into();
        let search = format!("{} {label}", group.label()).to_lowercase();
        Self {
            group,
            label,
            search,
            anchor,
            started_at: None,
        }
    }

    fn show_utc(&self, response: egui::Response) -> egui::Response {
        if let Some(time) = self.started_at {
            response.on_hover_text(format_utc(time))
        } else {
            response
        }
    }
}

struct ReviewData {
    store: RevisionStore,
    revision: u64,
    history: RevisionHistory,
    snapshot: String,
    project: Project,
    events: Vec<ReviewEvent>,
    runs: Vec<RunRecord>,
    anchors: Vec<AnchorChoice>,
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
            anchors: vec![AnchorChoice::new(
                AnchorGroup::WholeRevision,
                "Whole revision",
                ReviewAnchor::Revision,
            )],
        })
    }

    fn refresh_anchors(
        &mut self,
        ctx: &egui::Context,
        comparison: Option<u64>,
    ) -> Result<(), String> {
        let mut anchors = vec![AnchorChoice::new(
            AnchorGroup::WholeRevision,
            "Whole revision",
            ReviewAnchor::Revision,
        )];
        if let Some(number) = comparison {
            let baseline = self.store.load_revision(number).map_err(stringify)?;
            anchors.extend(
                compare_projects(&baseline, &self.project)
                    .into_iter()
                    .map(|change| {
                        AnchorChoice::new(
                            AnchorGroup::Changes,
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
            let anchor = |group, label, output| {
                let mut choice = AnchorChoice::new(
                    group,
                    label,
                    ReviewAnchor::Run {
                        run_id: run.id.clone(),
                        output,
                    },
                );
                choice.started_at = Some(run.started_at_unix_s);
                choice
            };
            anchors.push(anchor(
                AnchorGroup::RunOutcomes,
                name.clone(),
                "outcome".into(),
            ));
            if matches!(run.outcome, Some(RunOutcome::Completed { .. }))
                && let RunResult::Flowsheet(result) =
                    run_result(&self.store, &run.id).map_err(stringify)?
            {
                for (id, value) in result.units.iter().filter(|(_, value)| value.duty_w != 0.0) {
                    if let Some(unit) = self.project.flowsheet.unit(*id) {
                        anchors.push(anchor(
                            AnchorGroup::RunValues,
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
                            AnchorGroup::RunValues,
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

    fn is_resolved(&self, id: &str) -> bool {
        self.events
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
                    self.actor = app.preferences.your_name();
                    self.request = None;
                    self.comment = None;
                    self.mode = None;
                    self.drafts = Default::default();
                    self.addressed_revision = None;
                    self.addressed_run = None;
                    self.notice = None;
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
                    self.anchor_search.clear();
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
        let action = self.contents(ui, &mut data, app);
        self.data = Some(data);
        action
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        data: &mut ReviewData,
        app: &FlowsheetApp,
    ) -> Option<Action> {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("Revision {}", data.revision));
            self.files(ui, data);
        });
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
            match data.refresh_anchors(ui.ctx(), self.comparison) {
                Ok(()) => self.anchor = 0,
                Err(error) => {
                    self.comparison = previous;
                    self.notice = Some((true, error));
                }
            }
        }

        let requests: Vec<_> = data.events.iter().rev().filter(|event| matches!(
            event.action, ReviewAction::Request { revision, .. } if revision == data.revision
        )).collect();
        let previous_request = self.request.clone();
        if self
            .request
            .as_ref()
            .is_none_or(|id| !requests.iter().any(|e| &e.id == id))
        {
            self.request = requests.first().map(|event| event.id.clone());
        }
        ui.separator();
        let ctx = ui.ctx().clone();
        let request_label = |event: &ReviewEvent| {
            format!(
                "{} · {}",
                event.actor,
                format_local(&ctx, event.timestamp_unix_s)
            )
        };
        if requests.len() > 1 {
            let current = requests
                .iter()
                .find(|event| Some(&event.id) == self.request.as_ref());
            let selected = current.map_or_else(
                || "Choose a review request".into(),
                |event| request_label(event),
            );
            let response = picker(ui, "Review request", selected, |ui| {
                for event in &requests {
                    ui.selectable_value(
                        &mut self.request,
                        Some(event.id.clone()),
                        request_label(event),
                    )
                    .on_hover_text(format_utc(event.timestamp_unix_s));
                }
            });
            if let Some(event) = current {
                response.on_hover_text(format_utc(event.timestamp_unix_s));
            }
        }
        if self.request != previous_request {
            self.clear_thread();
            self.drafts[ComposerMode::Comment as usize].clear();
        }
        if let Some(request) = requests
            .iter()
            .find(|event| Some(&event.id) == self.request.as_ref())
            && let ReviewAction::Request { message, .. } = &request.action
        {
            if requests.len() == 1 {
                ui.strong(request_label(request))
                    .on_hover_text(format_utc(request.timestamp_unix_s));
            }
            ui.label(message);
            if let Some(action) = self.discussion(ui, data) {
                return Some(action);
            }
        } else {
            ui.label("No review requests yet.");
        }
        self.compose(ui, data, app);
        None
    }

    fn files(&mut self, ui: &mut Ui, data: &mut ReviewData) {
        let requested = data.events.iter().any(|event| {
            matches!(
                event.action, ReviewAction::Request { revision, .. } if revision == data.revision
            )
        });
        enum Share {
            Package,
            Export,
            Import,
        }
        let share = ui.menu_button(("Share", egui::RichText::new("▼").small()), |ui| {
            if !data.is_review_copy()
                && ui
                    .add_enabled(requested, egui::Button::new("Export review package…"))
                    .on_disabled_hover_text("Request review first.")
                    .clicked()
            {
                ui.close();
                return Some(Share::Package);
            }
            if ui
                .add_enabled(requested, egui::Button::new("Export feedback…"))
                .clicked()
            {
                ui.close();
                return Some(Share::Export);
            }
            if ui.button("Import feedback…").clicked() {
                ui.close();
                return Some(Share::Import);
            }
            None
        });
        share.response.accessible_name("Share");
        match share.inner.flatten() {
            Some(Share::Package) => {
                if let Some(path) = rfd::FileDialog::new()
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
            }
            Some(Share::Export) => {
                if let Some(path) = rfd::FileDialog::new()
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
            }
            Some(Share::Import) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Review feedback", &["flowfeedback"])
                    .pick_file()
                {
                    self.set_notice(import_feedback(data, &path));
                }
            }
            None => (),
        }
        if ui
            .button("↻")
            .accessible_name("Refresh feedback")
            .on_hover_text("Refresh feedback")
            .clicked()
        {
            let refreshed =
                ReviewData::load(data.store.clone(), data.revision).and_then(|mut refreshed| {
                    refreshed.refresh_anchors(ui.ctx(), self.comparison)?;
                    self.anchor = data
                        .anchors
                        .get(self.anchor)
                        .and_then(|selection| {
                            refreshed
                                .anchors
                                .iter()
                                .position(|choice| choice.anchor == selection.anchor)
                        })
                        .unwrap_or_default();
                    *data = refreshed;
                    Ok("Feedback refreshed.".into())
                });
            self.set_notice(refreshed);
        }
    }

    fn discussion(&mut self, ui: &mut Ui, data: &ReviewData) -> Option<Action> {
        let comments: Vec<_> = data
            .events
            .iter()
            .filter_map(|event| match &event.action {
                ReviewAction::Comment {
                    request_id,
                    message,
                    anchor,
                } if self.request.as_ref() == Some(request_id) => {
                    Some((event, message, anchor, data.is_resolved(&event.id)))
                }
                _ => None,
            })
            .collect();
        let open = comments
            .iter()
            .filter(|(_, _, _, resolved)| !resolved)
            .count();
        ui.add_space(6.0);
        ui.strong(format!("Review comments · {open} open"));
        if self
            .comment
            .as_ref()
            .is_some_and(|id| !comments.iter().any(|(event, ..)| &event.id == id))
        {
            self.clear_thread();
        }
        let height = ui.ctx().content_rect().height();
        ScrollArea::vertical()
            .id_salt("review comments")
            .max_height((height * 0.16).min(128.0))
            .show(ui, |ui| {
                for (event, message, _, resolved) in &comments {
                    ui.push_id(&event.id, |ui| {
                        if thread_row(ui, event, message, *resolved, self.comment.as_deref()) {
                            self.clear_thread();
                            self.comment = Some(event.id.clone());
                        }
                    });
                }
            });
        let (event, message, anchor, _) = comments
            .into_iter()
            .find(|(event, ..)| self.comment.as_ref() == Some(&event.id))?;
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("review thread", &event.id))
            .max_height((height * 0.25).min(200.0))
            .show(ui, |ui| thread_detail(ui, data, event, message, anchor))
            .inner
    }

    fn clear_thread(&mut self) {
        self.comment = None;
        self.drafts[ComposerMode::Reply as usize].clear();
        self.addressed_revision = None;
        self.addressed_run = None;
        if self.mode == Some(ComposerMode::Reply) {
            self.mode = None;
        }
    }
}

fn thread_detail(
    ui: &mut Ui,
    data: &ReviewData,
    event: &ReviewEvent,
    message: &str,
    anchor: &ReviewAnchor,
) -> Option<Action> {
    let mut action = None;
    ui.strong(&event.actor);
    ui.label(message);
    if let Some(choice) = data.anchors.iter().find(|choice| &choice.anchor == anchor) {
        choice.show_utc(ui.small(&choice.label));
    } else {
        ui.small(anchor_label(anchor));
    }
    match anchor {
        ReviewAnchor::Run { run_id, .. } if ui.button("Open referenced run").clicked() => {
            action = Some(Action::OpenMatchingRun {
                revision: data.revision,
                run_id: run_id.clone(),
            });
        }
        ReviewAnchor::Change {
            object: object @ (ReviewObject::Unit(_) | ReviewObject::Stream(_)),
            ..
        } if ui.button("Open referenced object").clicked() => {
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
                    ui.push_id(&update.id, |ui| {
                        action = response_run(ui, data, run_id).or(action.take());
                    });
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
    action
}

fn response_run(ui: &mut Ui, data: &ReviewData, run_id: &str) -> Option<Action> {
    if let Some((number, run)) = run_by_id(&data.runs, run_id) {
        ui.small(format!(
            "Response run · {}",
            run_label(ui.ctx(), number, run)
        ))
        .on_hover_text(format_utc(run.started_at_unix_s));
        if let Some(revision) = data
            .history
            .revisions
            .iter()
            .rev()
            .find(|revision| revision.snapshot == run.snapshot)
            && ui.button("Open response run").clicked()
        {
            return Some(Action::OpenMatchingRun {
                revision: revision.number,
                run_id: run.id.clone(),
            });
        }
    } else {
        ui.small("Response run unavailable");
    }
    None
}

fn thread_row(
    ui: &mut Ui,
    event: &ReviewEvent,
    message: &str,
    resolved: bool,
    selected: Option<&str>,
) -> bool {
    ui.horizontal(|ui| {
        let status = if resolved { "Resolved" } else { "Open" };
        let badge_width = ui
            .painter()
            .layout_no_wrap(
                "Resolved".into(),
                egui::TextStyle::Small.resolve(ui.style()),
                egui::Color32::PLACEHOLDER,
            )
            .size()
            .x;
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(6, 2))
            .corner_radius(4)
            .fill(ui.visuals().widgets.inactive.weak_bg_fill)
            .show(ui, |ui| {
                ui.set_min_width(badge_width);
                ui.small(status);
            });
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
        let label = |preview: &str| format!("{} · {preview}", event.actor);
        let preview = thread_preview(message, |line| {
            ui.painter()
                .layout_no_wrap(label(line), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
                <= width
        });
        let selected = selected == Some(event.id.as_str());
        let row = ui
            .add(egui::Button::selectable(selected, label(&preview)).truncate())
            .accessible_name(format!("{status} · {}", label(&preview)));
        if row.gained_focus() {
            row.scroll_to_me(None);
        }
        row.clicked() && !selected
    })
    .inner
}

fn thread_preview(message: &str, fits: impl Fn(&str) -> bool) -> String {
    const LIMIT: usize = 78;
    let message = message.trim();
    let line = message.lines().next().unwrap_or_default().trim_end();
    if let Some((end, ch)) = line.char_indices().nth(LIMIT - 1) {
        if line.len() == end + ch.len_utf8() && line == message && fits(line) {
            return line.into();
        }
        return preview_at_boundary(&line[..end], ch.is_whitespace(), fits);
    }
    if line == message && fits(line) {
        return line.into();
    }
    preview_at_boundary(line, true, fits)
}

fn preview_at_boundary(line: &str, at_boundary: bool, fits: impl Fn(&str) -> bool) -> String {
    let boundaries = at_boundary.then_some(line.len()).into_iter().chain(
        line.rmatch_indices(char::is_whitespace)
            .map(|(index, _)| index),
    );
    for end in boundaries {
        let preview = format!("{}…", line[..end].trim_end());
        if fits(&preview) {
            return preview;
        }
    }
    "…".into()
}

impl FeedbackUi {
    fn compose(&mut self, ui: &mut Ui, data: &mut ReviewData, app: &FlowsheetApp) {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (mode, enabled) in [
                (ComposerMode::Request, !data.is_review_copy()),
                (ComposerMode::Comment, self.request.is_some()),
                (ComposerMode::Reply, self.comment.is_some()),
            ] {
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::selectable(self.mode == Some(mode), mode.label()),
                    )
                    .clicked()
                {
                    self.mode = Some(mode);
                }
            }
        });
        let Some(mode) = self.mode else {
            return;
        };
        ui.heading(mode.label().trim_end_matches('…'));
        ui.horizontal(|ui| {
            let caption = ui.label("Creator");
            let was_empty = self.actor.trim().is_empty();
            let role = if was_empty {
                ValueRole::Required
            } else {
                ValueRole::Specified
            };
            let field = fields::field(ui, role, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.actor).desired_width(200.0))
            })
            .labelled_by(caption.id);
            if let Some(cue) = role.cue() {
                ui.label(value_text(ui, cue, role));
            }
            if field.changed() && was_empty != self.actor.trim().is_empty() {
                ui.request_repaint();
            }
        });
        if mode == ComposerMode::Reply {
            choose_revision(
                ui,
                "Addressed in revision",
                &mut self.addressed_revision,
                &data.history,
                None,
            );
            self.choose_response_run(ui, data);
        } else if mode == ComposerMode::Comment {
            self.choose_anchor(ui, &data.anchors);
        }
        let draft = &mut self.drafts[mode as usize];
        ui.add(
            egui::TextEdit::multiline(draft)
                .id_salt(mode.label())
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text(mode.message_label()),
        )
        .accessible_name(mode.message_label());
        let enabled = !self.actor.trim().is_empty() && !draft.trim().is_empty();
        let message = || draft.trim().to_owned();
        let action = match mode {
            ComposerMode::Request => ui
                .add_enabled(enabled, egui::Button::new("Save request"))
                .clicked()
                .then(|| ReviewAction::Request {
                    revision: data.revision,
                    snapshot: data.snapshot.clone(),
                    message: message(),
                }),
            ComposerMode::Comment => {
                let Some(request) = &self.request else {
                    return;
                };
                let anchor = data
                    .anchors
                    .get(self.anchor)
                    .map_or(ReviewAnchor::Revision, |choice| choice.anchor.clone());
                ui.add_enabled(enabled, egui::Button::new("Post comment"))
                    .clicked()
                    .then(|| ReviewAction::Comment {
                        request_id: request.clone(),
                        anchor,
                        message: message(),
                    })
            }
            ComposerMode::Reply => {
                let Some(comment) = &self.comment else {
                    return;
                };
                let resolved = data.is_resolved(comment);
                ui.horizontal_wrapped(|ui| {
                    let reply = ui
                        .add_enabled(enabled, egui::Button::new("Post reply"))
                        .clicked();
                    let resolve = ui
                        .add_enabled(
                            enabled,
                            egui::Button::new(if resolved {
                                "Reopen comment"
                            } else {
                                "Resolve comment"
                            }),
                        )
                        .clicked();
                    if reply {
                        Some(ReviewAction::Reply {
                            comment_id: comment.clone(),
                            message: message(),
                            addressed_revision: self.addressed_revision,
                            addressed_run: self.addressed_run.clone(),
                        })
                    } else {
                        resolve.then(|| ReviewAction::Resolve {
                            comment_id: comment.clone(),
                            resolved: !resolved,
                            message: message(),
                        })
                    }
                })
                .inner
            }
        };
        if let Some(action) = action {
            let created = ReviewStore::new(&data.store).append(self.actor.trim(), action);
            let notice = match created {
                Ok(event) => {
                    draft.clear();
                    if matches!(event.action, ReviewAction::Request { .. }) {
                        self.clear_thread();
                        self.drafts[ComposerMode::Comment as usize].clear();
                        self.request = Some(event.id.clone());
                        self.mode = None;
                    }
                    if matches!(event.action, ReviewAction::Comment { .. }) {
                        self.clear_thread();
                        self.comment = Some(event.id.clone());
                    }
                    data.events.push(event);
                    self.actor = app.preferences.your_name();
                    self.addressed_revision = None;
                    self.addressed_run = None;
                    Ok("Feedback saved.".into())
                }
                Err(error) => Err(error.to_string()),
            };
            self.set_notice(notice);
        }
    }

    fn choose_anchor(&mut self, ui: &mut Ui, anchors: &[AnchorChoice]) {
        const LABEL: &str = "Feedback anchor";
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(LABEL);
            let was_open = egui::ComboBox::is_open(ui.ctx(), ui.make_persistent_id(LABEL));
            let height = (ui.ctx().content_rect().height() * 0.30).min(220.0);
            let current = &anchors[self.anchor];
            let response = egui::ComboBox::from_id_salt(LABEL)
                .selected_text(&current.label)
                .width(ui.available_width().clamp(100.0, 420.0))
                .height(height + 64.0)
                .truncate()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    let search = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.anchor_search)
                                .hint_text("Search anchors")
                                .return_key(None)
                                .desired_width(ui.available_width()),
                        )
                        .accessible_name("Search anchors");
                    if !was_open {
                        search.request_focus();
                    }
                    let accept = search.has_focus()
                        && ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                        });
                    let query = self.anchor_search.to_lowercase();
                    let matching: Vec<_> = anchors
                        .iter()
                        .enumerate()
                        .filter(|(_, choice)| {
                            query
                                .split_whitespace()
                                .all(|word| choice.search.contains(word))
                        })
                        .collect();
                    let mut selected = None;
                    let mut results = ScrollArea::vertical()
                        .id_salt("matching anchors")
                        .max_height(height);
                    if search.changed() {
                        results = results.vertical_scroll_offset(0.0);
                    }
                    results.show(ui, |ui| {
                        for group in AnchorGroup::ALL {
                            let mut matches = matching
                                .iter()
                                .copied()
                                .filter(|(_, choice)| choice.group == group)
                                .peekable();
                            if matches.peek().is_none() {
                                continue;
                            }
                            if group != AnchorGroup::WholeRevision {
                                ui.strong(group.label());
                            }
                            for (index, choice) in matches {
                                ui.push_id(index, |ui| {
                                    let row = choice.show_utc(
                                        ui.add(
                                            egui::Button::selectable(
                                                index == self.anchor,
                                                &choice.label,
                                            )
                                            .wrap(),
                                        ),
                                    );
                                    if row.gained_focus() {
                                        row.scroll_to_me(None);
                                    }
                                    if row.clicked() {
                                        selected = Some(index);
                                    }
                                });
                            }
                        }
                        if matching.is_empty() {
                            ui.label("No matching anchors.");
                        }
                    });
                    if accept && let [(index, _)] = matching.as_slice() {
                        selected = Some(*index);
                    }
                    if selected.is_some() {
                        ui.close();
                        ui.ctx().request_repaint();
                    }
                    selected
                });
            let response_button = current.show_utc(response.response.labelled_by(label.id));
            if let Some(index) = response.inner.flatten() {
                self.anchor = index;
                self.anchor_search.clear();
                response_button.request_focus();
            }
        });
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
        let current = runs
            .iter()
            .find(|(_, run)| Some(&run.id) == self.addressed_run.as_ref())
            .copied();
        let selected = current.map_or_else(
            || "None".into(),
            |(index, run)| run_label(ui.ctx(), run_number(&data.runs, index), run),
        );
        let response = picker(ui, "Response run", selected, |ui| {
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
        if let Some((_, run)) = current {
            response.on_hover_text(format_utc(run.started_at_unix_s));
        }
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
    let selected = value.map_or_else(|| "None".into(), |number| format!("Revision {number}"));
    picker(ui, label, selected, |ui| {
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

fn picker(
    ui: &mut Ui,
    label: &str,
    selected: String,
    choices: impl FnOnce(&mut Ui),
) -> egui::Response {
    ui.horizontal_wrapped(|ui| {
        let caption = ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(selected)
            .truncate()
            .show_ui(ui, choices)
            .response
            .labelled_by(caption.id)
    })
    .inner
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

#[cfg(test)]
mod tests {
    use super::thread_preview;

    #[test]
    fn preview_shows_the_first_line_and_elides_only_at_word_boundaries() {
        let fits = |text: &str| text.chars().count() <= 16;
        assert_eq!(thread_preview("Confirm the design", fits), "Confirm the…");
        assert_eq!(thread_preview("Check ΔP\nSee notes", fits), "Check ΔP…");
        assert_eq!(thread_preview("Akzeptiert", fits), "Akzeptiert");
        assert_eq!(thread_preview("supercalifragilistic", fits), "…");

        let long = format!("{} unbreakable", "word ".repeat(15).trim_end());
        assert_eq!(
            thread_preview(&long, |_| true),
            format!("{}…", "word ".repeat(15).trim_end()),
        );
    }
}
