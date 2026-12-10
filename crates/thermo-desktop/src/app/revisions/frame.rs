use eframe::egui::{Align, Button, Context, Id, Layout, ScrollArea, Ui};

use super::{Action, FlowsheetApp, ProjectFeedback, RevisionDialog, Screen};
use crate::dialog_focus;

pub(super) struct PrimaryAction {
    pub(super) label: &'static str,
    pub(super) action: Action,
    pub(super) enabled: bool,
}

impl FlowsheetApp {
    pub(in crate::app) fn show_revision_dialog(&mut self, ctx: &Context) {
        let Some(mut view) = self.revisions.dialog.take() else {
            return;
        };
        let reissue_title = view
            .existing_issue(self)
            .map(|issue| format!("Re-issue revision {}", issue.revision));
        let title = reissue_title
            .as_deref()
            .unwrap_or_else(|| view.screen.title());
        let modal = dialog_focus::modal(ctx, Id::unique("project revisions"), title, |ui| {
            let history = matches!(view.screen, Screen::History);
            let max_width = if history { 1_000.0 } else { 720.0 };
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(220.0, max_width));
            // Keep the body height independent of the modal's previous position.
            let modal_height = (ctx.content_rect().height() - 32.0).max(0.0);
            ui.set_max_height(modal_height);
            let mut action = None;
            if !matches!(view.screen, Screen::History) && ui.link("← Revision history").clicked()
            {
                action = Some(Action::History);
            }
            ui.heading(title);
            ui.add_space(4.0);
            if let Some(message) = &view.message {
                if message.is_error {
                    ui.colored_label(ui.visuals().error_fg_color, &message.message);
                } else {
                    ui.label(&message.message);
                }
            }

            let footer_height = ui.spacing().interact_size.y + 2.0 * ui.spacing().item_spacing.y;
            let height = (modal_height - ui.min_size().y - footer_height).max(0.0);
            let body_action = if self.editor.path.is_none() {
                ui.label("Save the draft to choose where to keep its revision history.");
                None
            } else if history {
                view.history(ui, self, height)
            } else {
                ScrollArea::vertical()
                    .id_salt(("revision screen body", title))
                    .max_height(height)
                    .show(ui, |ui| view.content(ui, self))
                    .inner
            };
            action = action.or(body_action);

            ui.separator();
            ui.horizontal(|ui| {
                let close = ui.button("Close");
                dialog_focus::initial(ui, &close, &mut view.entering);
                if close.clicked() {
                    action = Some(Action::Close);
                }
                if let Some(primary) = view.primary(self) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut button =
                            ui.add_enabled(primary.enabled, Button::new(primary.label));
                        if matches!(primary.action, Action::OpenOutcome) {
                            button = button.on_hover_text(
                                "View the outcome and any results recorded for this run.",
                            );
                        } else if matches!(primary.action, Action::Submit)
                            && let Some(hint) = view.form_hint(self)
                        {
                            ui.ctx().accesskit_node_builder(button.id, |node| {
                                node.set_description(hint);
                            });
                            button = button.on_disabled_hover_text(hint);
                        }
                        if button.clicked() {
                            action = Some(primary.action);
                        }
                    });
                }
            });
            action
        });
        if modal.should_close() || matches!(modal.inner, Some(Action::Close)) {
            dialog_focus::restore(ctx, view.opener);
            return;
        }
        if let Some(mut action) = modal.inner {
            if matches!(action, Action::History) && matches!(view.screen, Screen::Save) {
                view.switch_to(Screen::History);
                action = Action::Refresh;
            }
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
}

impl RevisionDialog {
    fn content(&mut self, ui: &mut Ui, app: &FlowsheetApp) -> Option<Action> {
        match self.screen {
            Screen::History => None,
            Screen::Runs(revision) => self.runs(ui, app, revision),
            Screen::Review(number) => self.feedback.show(ui, app, number),
            Screen::Compare(pair) => self.compare(ui, app, pair),
            Screen::Save | Screen::Issue(_) | Screen::Restore(_) | Screen::SaveRun => {
                self.form(ui, app)
            }
        }
    }

    fn primary(&self, app: &FlowsheetApp) -> Option<PrimaryAction> {
        if app.editor.path.is_none() {
            return Some(PrimaryAction {
                label: "Save Draft First",
                action: Action::SaveDraft,
                enabled: true,
            });
        }
        match self.screen {
            Screen::Save | Screen::Issue(_) | Screen::Restore(_) | Screen::SaveRun => {
                self.form_primary(app)
            }
            Screen::Runs(_) if self.selected_run.is_some() => Some(PrimaryAction {
                label: "View results",
                action: Action::OpenOutcome,
                enabled: true,
            }),
            _ => None,
        }
    }
}
