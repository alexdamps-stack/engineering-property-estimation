use eframe::egui::{
    self, Align, Button, Color32, Frame, Grid, Label, Layout, RichText, ScrollArea, Stroke, Ui,
    vec2,
};
use engineering_desktop_style::theme::Theme;
use flowsheet_project::revisions::{RevisionHistory, RevisionRecord};
use flowsheet_project::study_run::RunRecord;

use super::labels::{format_local, format_utc, run_by_id, run_label};
use super::runs::revision_numbers;
use super::{Action, FlowsheetApp, RevisionDialog, TrialMode};

pub(super) const WIDE_VIEWPORT: f32 = 900.0;
const DETAILS_WIDTH: f32 = 330.0;

impl RevisionDialog {
    pub(super) fn history(
        &mut self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        height: f32,
    ) -> Option<Action> {
        let toolbar = ui.horizontal(|ui| {
            let refresh = ui.button("↻").accessible_name("Refresh history");
            Theme::for_ui(ui).focus_outline(ui, &refresh, -2.0);
            if refresh.on_hover_text("Refresh history").clicked() {
                Some(Action::Refresh)
            } else if ui.button("Recorded Runs").clicked() {
                Some(Action::Runs(None))
            } else {
                None
            }
        });
        let history = match app.observed_history() {
            Ok(history) => history,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return toolbar.inner;
            }
        };
        let write_blocked = app.expected_revision_head().err();
        let notice_height = write_blocked.map_or(0.0, |message| {
            let response = if history.review_scope.is_some() {
                ui.label(message)
            } else {
                ui.colored_label(ui.visuals().error_fg_color, message)
            };
            response.rect.height() + ui.spacing().item_spacing.y
        });
        if history.revisions.is_empty() {
            ui.label("This project has no revisions.");
            return toolbar.inner;
        }

        let spacing = ui.spacing().item_spacing;
        let height =
            (height - toolbar.response.rect.height() - notice_height - 2.0 * spacing.y).max(0.0);
        let width = ui.available_width();
        let selection = if ui.ctx().content_rect().width() >= WIDE_VIEWPORT {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(width - DETAILS_WIDTH - spacing.x, height),
                    Layout::top_down(Align::Min),
                    |ui| self.history_table(ui, history, height),
                );
                ui.allocate_ui_with_layout(
                    vec2(DETAILS_WIDTH, height),
                    Layout::top_down(Align::Min),
                    |ui| self.history_details(ui, app, history, write_blocked, height),
                )
                .inner
            })
            .inner
        } else {
            let list_height = height * 0.49;
            self.history_table(ui, history, list_height);
            ui.separator();
            self.history_details(
                ui,
                app,
                history,
                write_blocked,
                (height - list_height - 2.0 * spacing.y).max(0.0),
            )
        };
        toolbar.inner.or(selection)
    }

    fn history_table(&mut self, ui: &mut Ui, history: &RevisionHistory, height: f32) {
        let width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(490.0);
        let gap = ui.spacing().item_spacing.x;
        let remaining = width - 4.0 * gap - 50.0 - 169.0 - 136.0;
        let widths = [
            50.0,
            169.0,
            136.0,
            (remaining * 0.4).min(130.0),
            remaining - (remaining * 0.4).min(130.0),
        ];
        let theme = Theme::for_ui(ui);
        let current_issue = history.current_issue_revision();
        let issued = history
            .issues
            .iter()
            .map(|issue| issue.revision)
            .collect::<std::collections::HashSet<_>>();
        let row_height = ui.spacing().interact_size.y.max(24.0);
        ScrollArea::both()
            .id_salt("revision table")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Grid::new("revision columns")
                    .min_col_width(0.0)
                    .striped(true)
                    .show(ui, |ui| {
                        for (title, width) in ["Rev", "Status", "Date", "Creator", "Note"]
                            .into_iter()
                            .zip(widths)
                        {
                            cell(ui, width, row_height, |ui| {
                                ui.strong(title);
                            });
                        }
                        ui.end_row();
                        for record in history.revisions.iter().rev() {
                            let number = record.number;
                            cell(ui, widths[0], row_height, |ui| {
                                ui.push_id(number, |ui| {
                                    let response = ui
                                        .selectable_label(
                                            self.selected == Some(number),
                                            number.to_string(),
                                        )
                                        .accessible_name(format!("Revision {number}"));
                                    theme.focus_outline(ui, &response, -2.0);
                                    if response.clicked() {
                                        self.selected = Some(number);
                                    }
                                });
                            });
                            cell(ui, widths[1], row_height, |ui| {
                                let status = if history
                                    .review_scope
                                    .as_ref()
                                    .is_some_and(|scope| scope.subject_revision != number)
                                {
                                    Badge::Comparison
                                } else if current_issue == Some(number) {
                                    Badge::Current
                                } else if issued.contains(&number) {
                                    Badge::Superseded
                                } else {
                                    Badge::Unissued
                                };
                                badge(ui, status, &theme);
                                if history.review_scope.is_none() && history.head() == Some(number)
                                {
                                    badge(ui, Badge::Latest, &theme);
                                }
                            });
                            cell(ui, widths[2], row_height, |ui| {
                                timestamp(ui, record.timestamp_unix_s);
                            });
                            cell(ui, widths[3], row_height, |ui| {
                                truncated(ui, &record.author);
                            });
                            cell(ui, widths[4], row_height, |ui| {
                                truncated(ui, &record.note);
                            });
                            ui.end_row();
                        }
                    });
            });
    }

    fn history_details(
        &self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        history: &RevisionHistory,
        write_blocked: Option<&str>,
        height: f32,
    ) -> Option<Action> {
        let record = history
            .revisions
            .iter()
            .find(|r| Some(r.number) == self.selected)?;
        let number = record.number;
        ScrollArea::vertical()
            .id_salt(("revision detail", number))
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.strong(format!("Revision {number} details"));
                if history
                    .review_scope
                    .as_ref()
                    .is_some_and(|scope| scope.subject_revision == number)
                {
                    ui.strong("Review requested");
                }
                let mut action = details(ui, history, record, &self.runs);
                ui.separator();

                ui.horizontal_wrapped(|ui| {
                    let compare_target =
                        history.revisions.iter().rev().find(|r| r.number != number);
                    action_menu(ui, "Compare", |ui| {
                        menu_action(
                            ui,
                            &mut action,
                            "With current draft",
                            Action::Compare(number),
                            app.revision_draft_reason(),
                        );
                        menu_action(
                            ui,
                            &mut action,
                            "With revision…",
                            Action::CompareSaved(
                                number,
                                compare_target.map_or(number, |r| r.number),
                            ),
                            compare_target
                                .is_none()
                                .then_some("Save another revision to compare."),
                        );
                    });
                    action_menu(ui, "Open copy", |ui| {
                        menu_action(
                            ui,
                            &mut action,
                            "Open read-only copy",
                            Action::Trial(number, TrialMode::ReadOnly),
                            None,
                        );
                        menu_action(
                            ui,
                            &mut action,
                            "Open editable copy",
                            Action::Trial(number, TrialMode::Editable),
                            None,
                        );
                    });
                    button_action(
                        ui,
                        &mut action,
                        Button::new("Runs"),
                        Action::Runs(Some(number)),
                        None,
                    );
                    button_action(
                        ui,
                        &mut action,
                        Button::new("Feedback"),
                        Action::Review(number),
                        None,
                    );
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let theme = Theme::for_ui(ui);
                    for (label, candidate, blocked, ink) in [
                        (
                            "Issue…",
                            Action::Issue(number),
                            write_blocked,
                            theme.warning,
                        ),
                        (
                            "Restore…",
                            Action::Restore(number),
                            write_blocked.or_else(|| app.revision_draft_reason()),
                            theme.error,
                        ),
                    ] {
                        let button = Button::new(RichText::new(label).strong().color(ink))
                            .stroke(Stroke::new(1.0, ink));
                        button_action(ui, &mut action, button, candidate, blocked);
                    }
                });
                action
            })
            .inner
    }
}

fn details(
    ui: &mut Ui,
    history: &RevisionHistory,
    record: &RevisionRecord,
    runs: &[RunRecord],
) -> Option<Action> {
    let number = record.number;
    if !record.note.is_empty() {
        ui.label(&record.note);
    }
    ui.label(format!("Creator · {}", record.author));
    if let Some(parent) = record.parent {
        ui.label(format!("Parent revision {parent}"));
    }
    if let Some(source) = record.restored_from {
        ui.label(format!("Restored from revision {source}"));
    }
    let mut issues = history
        .issues
        .iter()
        .rev()
        .filter(|issue| issue.revision == number)
        .peekable();
    let mut action = None;
    if issues.peek().is_some() {
        ui.add_space(4.0);
        ui.strong("Issue records");
        let copy = ui.link("Copy issued record");
        Theme::for_ui(ui).focus_outline(ui, &copy, -2.0);
        if copy.clicked() {
            action = Some(Action::CopyIssue(number));
        }
        for (index, issue) in issues.enumerate() {
            let status = if index == 0 && history.current_issue_revision() == Some(number) {
                "Current issue"
            } else {
                "Superseded issue"
            };
            ui.strong(format!("{status} · Issued by {}", issue.author));
            timestamp(ui, issue.timestamp_unix_s);
            ui.label(&issue.reason);
            if let Some(id) = &issue.cited_run {
                if let Some((number, run)) = run_by_id(runs, id) {
                    ui.label(format!("Cited run · {}", run_label(ui.ctx(), number, run)))
                        .on_hover_text(format_utc(run.started_at_unix_s));
                } else {
                    ui.label("Cited run · Recorded run unavailable");
                }
            }
        }
    }
    egui::CollapsingHeader::new("Verification")
        .id_salt(number)
        .show(ui, |ui| {
            ui.monospace(format!("Snapshot digest {}", record.snapshot));
            if let Some(shared) = revision_numbers(history, &record.snapshot, Some(number)) {
                ui.label(format!("Snapshot digest shared with {shared}"));
            }
            if let Some(lineage) = &history.lineage {
                ui.monospace(format!("Lineage ID {}", lineage.id));
                if let Some(digest) = &lineage.source_sha256 {
                    ui.monospace(format!("Original draft digest {digest}"));
                }
            }
            for run in history
                .issues
                .iter()
                .rev()
                .filter(|issue| issue.revision == number)
                .filter_map(|issue| issue.cited_run.as_deref())
            {
                ui.monospace(format!("Cited run {run}"));
            }
        });
    action
}

fn cell(ui: &mut Ui, width: f32, height: f32, content: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(vec2(width, height));
            content(ui);
        },
    );
}

fn timestamp(ui: &mut Ui, unix_s: u64) {
    truncated_with_tooltip(ui, &format_local(ui.ctx(), unix_s), &format_utc(unix_s));
}

fn truncated(ui: &mut Ui, text: &str) {
    truncated_with_tooltip(ui, text, text);
}

fn truncated_with_tooltip(ui: &mut Ui, text: &str, tooltip: &str) {
    ui.add(Label::new(text).truncate().show_tooltip_when_elided(false))
        .on_hover_text(tooltip);
}

fn button_action(
    ui: &mut Ui,
    action: &mut Option<Action>,
    button: Button<'_>,
    candidate: Action,
    blocked: Option<&str>,
) {
    let response = ui.add_enabled(blocked.is_none(), button);
    Theme::for_ui(ui).focus_outline(ui, &response, -2.0);
    if response
        .on_disabled_hover_text(blocked.unwrap_or(""))
        .clicked()
    {
        *action = Some(candidate);
    }
}

fn menu_action(
    ui: &mut Ui,
    action: &mut Option<Action>,
    label: &str,
    candidate: Action,
    blocked: Option<&str>,
) {
    button_action(ui, action, Button::new(label), candidate, blocked);
    if action.is_some() {
        ui.close();
    }
}

fn action_menu(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    let arrow = egui::Atom::paint(vec2(10.0, 10.0), |ui, args| {
        let rect = egui::Rect::from_center_size(args.rect.center(), vec2(8.0, 4.0));
        ui.painter().add(egui::Shape::rotated_triangle(
            rect,
            0.0,
            args.fallback_text_color,
        ));
    });
    let response = ui
        .menu_button((label, arrow), content)
        .response
        .accessible_name(label);
    Theme::for_ui(ui).focus_outline(ui, &response, -2.0);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_has_popup(egui::accesskit::HasPopup::Menu);
    });
}

#[derive(Clone, Copy)]
enum Badge {
    Current,
    Superseded,
    Unissued,
    Latest,
    Comparison,
}

impl Badge {
    fn style(self, theme: &Theme, visuals: &egui::Visuals) -> (&'static str, Color32, Color32) {
        let (label, ink) = match self {
            Self::Current => ("Issued · current", theme.ok),
            Self::Superseded => ("Superseded", theme.warning),
            Self::Unissued => ("Unissued", theme.stale),
            Self::Latest => ("Latest", theme.numeric_ink),
            Self::Comparison => ("Comparison snapshot", theme.method_ink),
        };
        (label, ink, visuals.window_fill())
    }
}

fn badge(ui: &mut Ui, badge: Badge, theme: &Theme) {
    let (label, ink, fill) = badge.style(theme, ui.visuals());
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, ink))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(ink));
        });
}

pub(super) fn default_revision(history: &RevisionHistory) -> Option<u64> {
    history
        .review_scope
        .as_ref()
        .map(|scope| scope.subject_revision)
        .or_else(|| history.head())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engineering_desktop_style::theme::{ThemePreset, contrast_ratio};

    #[test]
    fn history_badges_have_text_contrast_in_all_themes() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            for badge in [
                Badge::Current,
                Badge::Superseded,
                Badge::Unissued,
                Badge::Latest,
                Badge::Comparison,
            ] {
                let (label, ink, fill) = badge.style(&theme, &visuals);
                let ratio = contrast_ratio(ink, fill);
                assert!(
                    ratio >= 4.5,
                    "{preset:?}: {label} has {ratio:.2}:1 contrast"
                );
            }
        }
    }
}
