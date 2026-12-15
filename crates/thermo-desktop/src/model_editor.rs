use eframe::egui::{self, Id, Key, Modifiers, ScrollArea, Ui};
use flowsheet_project::PackageChoice;

use crate::dropdown::{dropdown, trigger_id};
use crate::editor::Editor;
use crate::model_edit::{ModelChange, ModelEditBasis};
use crate::symbols::Theme;

fn choice_label(choice: PackageChoice) -> std::borrow::Cow<'static, str> {
    let descriptor = choice.descriptor();
    descriptor.secondary_code().map_or_else(
        || descriptor.display_name.into(),
        |code| format!("{} · {code}", descriptor.display_name).into(),
    )
}

pub(crate) struct ModelEditor {
    basis: ModelEditBasis,
    proposed: PackageChoice,
    review: Option<ModelChange>,
    error: Option<String>,
    pub(crate) return_focus: Id,
    entering: bool,
}

impl ModelEditor {
    pub(crate) fn new(ed: &Editor, return_focus: Id) -> Option<Self> {
        let basis = ModelEditBasis::new(ed)?;
        Some(Self {
            proposed: basis.package().variant,
            basis,
            review: None,
            error: None,
            return_focus,
            entering: true,
        })
    }

    pub(crate) fn matches_inputs(&self, ed: &Editor) -> bool {
        self.basis.matches(ed)
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, ed: &mut Editor) -> bool {
        let close = ui.push_id("change_project_model", |ui| {
            let entering =
                ui.is_enabled() && !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            if self.review.is_some() {
                self.show_review(ui, ed, entering)
            } else {
                self.show_draft(ui, ed, entering)
            }
        });
        close.inner
            || ui.is_enabled()
                && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    }

    fn show_draft(&mut self, ui: &mut Ui, ed: &Editor, entering: bool) -> bool {
        const DRAFT_MODEL: &str = "draft_model";
        ui.heading("Change package");
        let package = self.basis.package();
        ui.label(format!(
            "Current package · {}",
            package.variant.descriptor().display_name
        ));
        ui.horizontal(|ui| {
            if entering {
                ui.memory_mut(|mem| mem.request_focus(trigger_id(ui, DRAFT_MODEL)));
                ui.request_repaint();
            }
            if let Some(proposed) = dropdown(
                ui,
                DRAFT_MODEL,
                "Proposed package",
                self.proposed,
                choice_label,
                PackageChoice::ALL
                    .into_iter()
                    .map(|choice| (choice, package.model_change_refusal(choice))),
            ) {
                self.proposed = proposed;
                self.error = None;
            }
            crate::package_display::maturity_badge(ui, self.proposed.descriptor().maturity);
        });
        if let Some(error) = &self.error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.proposed != package.variant,
                    egui::Button::new("Review package change"),
                )
                .clicked()
            {
                match ModelChange::preview(ed, self.proposed) {
                    Ok(review) => {
                        self.review = Some(review);
                        self.entering = true;
                        ui.request_repaint();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            ui.button("Cancel").clicked()
        })
        .inner
    }

    fn show_review(&mut self, ui: &mut Ui, ed: &mut Editor, entering: bool) -> bool {
        let review = self.review.as_ref().expect("review is open");
        ui.heading("Review package change");
        ui.label(format!(
            "Current {} · Proposed {}",
            self.basis.package().variant.descriptor().display_name,
            self.proposed.descriptor().display_name
        ));
        let theme = Theme::for_ui(ui);
        let height = ui.ctx().content_rect().height() * 0.53;
        ScrollArea::vertical()
            .id_salt("model_change_review")
            .max_height(height)
            .show(ui, |ui| {
                let page = ui.input_mut(|input| {
                    i32::from(input.consume_key(Modifiers::NONE, Key::PageUp))
                        - i32::from(input.consume_key(Modifiers::NONE, Key::PageDown))
                });
                if page != 0 {
                    ui.scroll_with_delta(egui::vec2(0.0, page as f32 * height));
                }
                for blocker in &review.blockers {
                    ui.colored_label(theme.error, blocker);
                }
                for effect in &review.effects {
                    ui.label(effect);
                }
                if ed.results.is_some() {
                    ui.label("Results from the current package will be marked stale. Solve again to update them.");
                }
                if ed.is_solving() {
                    ui.label("Applying cancels the running calculation.");
                }
                if !review.prerequisites.is_empty() {
                    ui.add_space(8.0);
                    ui.strong("Before solving");
                    ui.label("Select the named units on the Flowsheet or open its Messages panel.");
                    for prerequisite in &review.prerequisites {
                        ui.colored_label(theme.warning, prerequisite);
                    }
                }
            });
        if let Some(error) = &self.error {
            ui.colored_label(theme.error, error);
        }
        let can_apply = review.blockers.is_empty();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let back = ui.button("Back");
            if entering {
                back.request_focus();
                ui.request_repaint();
            }
            if back.clicked() {
                self.review = None;
                self.error = None;
                self.entering = true;
                ui.request_repaint();
            }
            let cancel = ui.button("Cancel").clicked();
            if ui
                .add_enabled(can_apply, egui::Button::new("Apply package change"))
                .on_disabled_hover_text("Resolve the package requirements above before applying.")
                .clicked()
            {
                if !self.matches_inputs(ed) {
                    self.error =
                        Some("Project inputs changed. Review the package change again.".into());
                } else {
                    match ed.change_package_model(self.proposed) {
                        Ok(()) => return true,
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            cancel
        })
        .inner
    }
}
