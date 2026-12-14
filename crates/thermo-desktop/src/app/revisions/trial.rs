use eframe::egui::{
    self, Color32, Context, Event, Id, Panel, RichText, Stroke, Ui, ViewportCommand,
    accesskit::{Action, ActionRequest},
    vec2,
};
use engineering_desktop_style::theme::Theme;
use flowsheet_project::Project;
use flowsheet_project::study_run::{
    RunKind, RunOutcome, RunRecord, RunResult, list_runs, run_baseline, run_result,
};

use super::labels::{format_utc, run_by_id, run_label};
use super::{FlowsheetApp, RevisionDialog};
use crate::app::{WorkspaceTab, commands::CommandId, workspace_tabs};
use crate::{canvas, dialog_focus, editor::Selection, panels, ui_style};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TrialMode {
    ReadOnly,
    Editable,
}

#[derive(Clone, Copy)]
enum TrialReturn {
    Draft,
    Review,
}

fn banner_icon(ui: &mut Ui, mode: TrialMode, ink: Color32) {
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let point = |x, y| rect.min + vec2(x, y) * size;
    let stroke = Stroke::new(size / 10.0, ink);
    let painter = ui.painter();
    match mode {
        TrialMode::ReadOnly => {
            painter.add(egui::Shape::line(
                vec![
                    point(0.30, 0.47),
                    point(0.30, 0.31),
                    point(0.36, 0.17),
                    point(0.50, 0.11),
                    point(0.64, 0.17),
                    point(0.70, 0.31),
                    point(0.70, 0.47),
                ],
                stroke,
            ));
            painter.rect_stroke(
                egui::Rect::from_min_max(point(0.17, 0.47), point(0.83, 0.89)),
                1.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.circle_filled(point(0.50, 0.68), stroke.width * 0.5, ink);
        }
        TrialMode::Editable => {
            painter.add(egui::Shape::closed_line(
                vec![
                    point(0.11, 0.89),
                    point(0.20, 0.59),
                    point(0.68, 0.11),
                    point(0.89, 0.32),
                    point(0.41, 0.80),
                ],
                stroke,
            ));
            painter.line_segment([point(0.57, 0.22), point(0.78, 0.43)], stroke);
        }
    }
}

pub(in crate::app) struct RevisionTrial {
    mode: TrialMode,
    source: String,
    pub(super) app: Box<FlowsheetApp>,
    recorded_run: Option<RunRecord>,
    show_results: bool,
    pub(super) origin: Option<RevisionDialog>,
    confirm_return: Option<TrialReturn>,
    entering: bool,
}

impl FlowsheetApp {
    pub(super) fn open_recorded_trial(
        &mut self,
        ctx: &Context,
        run_id: &str,
        revision: Option<u64>,
        replay: bool,
        show_results: bool,
    ) -> Result<(), String> {
        let store = self.revision_store()?;
        let runs = list_runs(&store).map_err(|e| e.to_string())?;
        let (number, run) = run_by_id(&runs, run_id).ok_or("The recorded run is unavailable.")?;
        if let Some(number) = revision
            && run.snapshot != self.revision_snapshot(number)?
        {
            return Err("The recorded run does not match this revision.".into());
        }
        let label = run_label(ctx, number, run);
        let source = if let Some(revision) = revision {
            format!("Revision {revision} · {label}")
        } else {
            label
        };
        let mut baseline = run_baseline(&store, &run.id).map_err(|e| e.to_string())?;
        if replay {
            run.check_replay(&baseline).map_err(|e| e.to_string())?;
            self.open_revision_trial(
                baseline,
                source,
                TrialMode::Editable,
                Some(run.clone()),
                false,
            );
        } else {
            if matches!(run.outcome, Some(RunOutcome::Completed { .. })) {
                match run_result(&store, &run.id).map_err(|e| e.to_string())? {
                    RunResult::Flowsheet(results) => baseline.results = Some(*results),
                    RunResult::InventoryStudy(study) => baseline.inventory_control = Some(study),
                }
            }
            self.open_revision_trial(
                baseline,
                source,
                TrialMode::ReadOnly,
                Some(run.clone()),
                show_results,
            );
        }
        Ok(())
    }

    pub(super) fn open_revision_trial(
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
        app.editor.display_options = self.preferences.units.display_options();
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

    pub(in crate::app) fn show_revision_trial(&mut self, ui: &mut Ui) {
        let Some(mut trial) = self.revisions.trial.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        ui_style::install(
            ui,
            trial.app.preferences.theme,
            trial.app.preferences.appearance,
        );
        let theme = Theme::for_ui(ui);
        let (state, (ink, fill)) = match trial.mode {
            TrialMode::ReadOnly => ("Read-only copy", theme.read_only_banner),
            TrialMode::Editable => ("Editable copy", theme.editable_banner),
        };
        let title = format!("{state} · {}", trial.source);
        if self.title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title.clone();
        }
        let label = if trial.mode == TrialMode::Editable {
            format!("{title} · changes are not saved to the draft")
        } else {
            title
        };
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        let back = Panel::top("revision trial banner")
            .frame(egui::Frame::new().fill(fill).inner_margin(8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    banner_icon(ui, trial.mode, ink);
                    let banner = ui.label(RichText::new(&label).strong().color(ink));
                    if let Some(run) = &trial.recorded_run {
                        banner.on_hover_text(format_utc(run.started_at_unix_s));
                    }
                    let enabled = trial.confirm_return.is_none() && !trial.app.dialog_open();
                    let review = trial
                        .origin
                        .is_some()
                        .then(|| ui.add_enabled(enabled, egui::Button::new("Return to review")));
                    let draft = ui.add_enabled(enabled, egui::Button::new("Return to draft"));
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
        if trial.mode == TrialMode::ReadOnly {
            // egui's numeric widgets read value actions even when disabled.
            ui.input_mut(|input| {
                input.events.retain(|event| {
                    !matches!(
                        event,
                        Event::AccessKitActionRequest(ActionRequest {
                            action: Action::SetValue
                                | Action::Increment
                                | Action::Decrement
                                | Action::ReplaceSelectedText,
                            ..
                        })
                    )
                });
            });
        }
        ui.push_id("detached revision workspace", |ui| {
            if trial.mode == TrialMode::Editable {
                if trial.confirm_return.is_none() {
                    trial.app.show_workspace(ui);
                }
            } else {
                let tabs = [WorkspaceTab::Flowsheet, WorkspaceTab::Properties];
                let labels = [tabs[0].label(), tabs[1].label(), "Recorded results"];
                let selected = if trial.show_results {
                    tabs.len()
                } else {
                    usize::from(trial.app.workspace_tab == WorkspaceTab::Properties)
                };
                let (next, _) = workspace_tabs::show(
                    ui,
                    &labels[..tabs.len() + usize::from(trial.recorded_run.is_some())],
                    selected,
                    true,
                );
                trial.show_results = next == tabs.len();
                if let Some(&tab) = tabs.get(next) {
                    trial.app.workspace_tab = tab;
                }
                if trial.show_results
                    && let Some(run) = &trial.recorded_run
                {
                    if egui::CentralPanel::default()
                        .show(ui, |ui| {
                            workspace_tabs::describe_panel(ui, "Recorded results");
                            trial.app.show_recorded_outcome(ui, run)
                        })
                        .inner
                    {
                        trial.show_results = false;
                        trial.app.workspace_tab = WorkspaceTab::Flowsheet;
                    }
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
            let title = "Discard copy changes?";
            let modal =
                dialog_focus::modal(&ctx, Id::unique("discard detached trial"), title, |ui| {
                    ui.heading(title);
                    ui.label(match destination {
                        TrialReturn::Draft => "Return to the draft and discard the copy’s changes.",
                        TrialReturn::Review => "Return to review and discard the copy’s changes.",
                    });
                    ui.horizontal(|ui| {
                        let keep = ui.button("Keep editing");
                        dialog_focus::initial(ui, &keep, &mut trial.entering);
                        (
                            keep.clicked(),
                            ui.button("Discard changes and return").clicked(),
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

    fn show_recorded_outcome(&mut self, ui: &mut Ui, run: &RunRecord) -> bool {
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
            Some(RunOutcome::Completed { .. }) => return self.show_copy_results(ui, false),
        }
        false
    }

    fn show_copy_results(&mut self, ui: &mut Ui, docked: bool) -> bool {
        let status = self.editor.results.is_none().then_some("Not solved");
        let items = panels::messages_of(&mut self.editor);
        let previous_results_tab = self.bottom_tab;
        let table_with_notice = docked
            && ui_style::short_workspace(ui)
            && self.bottom_tab != panels::BottomTab::Messages
            && matches!(
                self.editor.solve_blocker(),
                Some(crate::editor::SolveBlocker::Prerequisite(_))
            );
        let mut action = None;
        let mut show = |ui: &mut Ui| {
            action = panels::bottom_panel(
                ui,
                &mut self.editor,
                &mut self.bottom_tab,
                &items,
                &mut self.message_filter,
                None,
                status,
            );
        };
        if docked {
            self.workspace_layout
                .show_results(ui, table_with_notice, show);
        } else {
            show(ui);
        }
        if self.bottom_tab != previous_results_tab {
            ui.request_repaint();
        }
        let selection = match action {
            Some(panels::BottomPanelAction::Message(message)) => message.unit.map(Selection::Unit),
            Some(panels::BottomPanelAction::Tear(id)) => Some(Selection::Stream(id)),
            Some(panels::BottomPanelAction::Command(command)) => {
                if matches!(
                    command,
                    CommandId::CopyMessages
                        | CommandId::CopyTable
                        | CommandId::CopyEnergyStreams
                        | CommandId::ExportTable(_)
                ) {
                    command.command().execute(self, ui.ctx(), None);
                }
                None
            }
            None => None,
        };
        if let Some(selection) = selection {
            // Message links in a copy locate the item without opening an editor.
            self.editor.select(Some(selection));
            self.reveal_target = Some(selection);
            ui.request_repaint();
        }
        selection.is_some()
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
                    .accessible_name("Inspect item");
                if ui.button("Fit").clicked() {
                    editor.fit_requested = true;
                }
            });
            if selection != editor.selection {
                editor.select(selection);
                self.reveal_target = selection;
                ui.request_repaint();
            }
        });
        self.show_copy_results(ui, true);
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
        let previous_canvas = self.editor.canvas_rect;
        let reveal = self.reveal_target;
        egui::CentralPanel::no_frame().show(ui, |ui| {
            workspace_tabs::describe_panel(ui, WorkspaceTab::Flowsheet.label());
            canvas::show_read_only(ui, &mut self.editor, reveal);
        });
        if reveal.is_some() {
            // Keep the item in view while its inspector settles at the new size.
            if self.editor.canvas_rect == previous_canvas && !ui.ctx().will_discard() {
                self.reveal_target = None;
            } else {
                ui.request_repaint();
            }
        }
    }
}
