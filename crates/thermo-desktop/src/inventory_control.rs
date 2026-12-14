//! Controls and committed trajectory display for the isolated PI study.

use std::{ops::ControlFlow, time::Duration};

use eframe::egui::{self, Button, Id, ScrollArea, Ui};
use flowsheet_project::study_run::RunCapture;
use flowsheet_project::{
    InventoryControlRun, InventoryControlStudy, InventoryMol, InventoryPiSpec,
};

use crate::dialog_focus;
use crate::editor::Editor;
use crate::symbols::Theme;

fn run_group() -> Id {
    Id::unique("PI inventory run")
}

#[derive(Default)]
pub(crate) struct InventoryControlSession {
    run: Option<InventoryControlRun>,
    running: bool,
    error: Option<String>,
    capture: Option<RunCapture>,
}

pub(crate) fn show(
    ctx: &egui::Context,
    open: &mut bool,
    entering: &mut bool,
    opener: Option<Id>,
    editor: &mut Editor,
) {
    if editor.package.is_none() {
        *open = false;
        dialog_focus::restore(ctx, opener);
        return;
    }
    let mut session = std::mem::take(&mut editor.inventory_control_session);
    let popup_was_open = egui::Popup::is_any_open(ctx);
    let title = "PI inventory study";
    let window = crate::ui_style::tool_window(ctx, title, open)
        .default_size(egui::vec2(440.0, 420.0).min(ctx.content_rect().size()))
        .vscroll(true)
        .show(ctx, |ui| session.contents(ui, editor, entering));
    if let Some(window) = window {
        dialog_focus::name_window(ctx, window.response.id, title);
        if dialog_focus::window_escape(ctx, window.response.layer_id, popup_was_open) {
            *open = false;
        }
    }
    if !*open {
        session.pause();
        dialog_focus::restore(ctx, opener);
    }
    editor.inventory_control_session = session;
}

impl InventoryControlSession {
    pub(crate) fn pause(&mut self) {
        self.running = false;
        if let Some(capture) = self.capture.take()
            && let Err(error) = capture.cancel("Inventory study paused before completion.")
        {
            self.error = Some(format!("Could not save study record: {error}"));
        }
    }

    pub(crate) fn run_edit_group(&self) -> Option<Id> {
        self.running.then(run_group)
    }

    fn contents(&mut self, ui: &mut Ui, editor: &mut Editor, entering: &mut bool) {
        let Some(study) = editor.inventory_control else {
            let add = ui.button("Add PI inventory example");
            dialog_focus::initial(ui, &add, entering);
            if add.clicked() {
                editor.set_inventory_control(
                    "add PI inventory study",
                    None,
                    InventoryControlStudy::example(),
                );
                *entering = true;
                ui.request_repaint();
            }
            return;
        };
        if self
            .run
            .as_ref()
            .is_none_or(|run| run.checkpoint() != study)
        {
            self.pause();
            match study.resume() {
                Ok(run) => self.run = Some(run),
                Err(error) => {
                    ui.label(error);
                    return;
                }
            }
        }
        let run = self.run.as_ref().expect("study loaded");
        let spec = study.spec();
        ui.label("Single well-mixed inventory with a linear drain and a PI-controlled inlet.");
        let mut setpoint = spec.setpoint_mol.mol();
        let scale = spec.full_scale_inventory_mol.mol();
        ui.horizontal(|ui| {
            let label = ui.label("Setpoint (mol)");
            let field = ui
                .add_enabled(
                    !self.running,
                    crate::units::decimal_drag(ui, &mut setpoint)
                        .range(0.0..=scale)
                        .speed(scale / 200.0),
                )
                .labelled_by(label.id)
                .on_hover_text("Changing the setpoint resets the trajectory to time zero.");
            Theme::for_ui(ui).focus_outline(ui, &field, -1.0);
        });
        if setpoint != spec.setpoint_mol.mol() {
            match InventoryMol::new(setpoint)
                .map_err(str::to_owned)
                .and_then(|setpoint_mol| {
                    InventoryControlStudy::new(InventoryPiSpec {
                        setpoint_mol,
                        ..spec
                    })
                }) {
                Ok(study) => {
                    editor.set_inventory_control(
                        "change PI inventory setpoint",
                        crate::editor::edit_field(ui.ctx()),
                        study,
                    );
                    self.error = None;
                    ui.ctx().request_repaint();
                    return;
                }
                Err(error) => self.error = Some(error),
            }
        }
        let can_step = !run.progress().is_complete();
        let mut single_step = false;
        let mut reset = false;
        let mut start = false;
        ui.horizontal(|ui| {
            let step = ui.add_enabled(can_step && !self.running, Button::new("Step once"));
            if step.clicked() {
                single_step = true;
            }
            if ui
                .add_enabled(can_step && !self.running, Button::new("Run study"))
                .clicked()
            {
                start = true;
            }
            let pause = ui.add_enabled(self.running, Button::new("Pause study"));
            if pause.clicked() {
                self.pause();
            }
            let reset_button = ui.button("Reset study");
            let initial = if step.enabled() {
                &step
            } else if pause.enabled() {
                &pause
            } else {
                &reset_button
            };
            dialog_focus::initial(ui, initial, entering);
            reset = reset_button.clicked();
        });
        if reset {
            self.pause();
            self.error = None;
            editor.set_inventory_control("reset PI inventory study", None, study.reset());
            ui.ctx().request_repaint();
            return;
        }
        if single_step || start {
            let capture = editor.active_revision_store().and_then(|store| {
                store
                    .map(|store| {
                        let project = editor
                            .to_project()
                            .ok_or("The project inputs are unavailable.")?;
                        RunCapture::inventory(&store, &project).map_err(|error| error.to_string())
                    })
                    .transpose()
            });
            match capture {
                Ok(capture) => {
                    self.error = None;
                    self.capture = capture;
                    self.running = start;
                }
                Err(error) => {
                    single_step = false;
                    self.error = Some(format!("Could not record study inputs: {error}"));
                }
            }
        }
        let run = self.run.as_mut().expect("study loaded");
        if single_step || self.running {
            let (label, group, budget) = if self.running {
                ("run PI inventory study", Some(run_group()), 4)
            } else {
                ("step PI inventory study", None, 1)
            };
            self.error = run
                .advance(budget, |_| ControlFlow::Continue(()))
                .err()
                .map(|e| e.to_string());
            editor.set_inventory_control(label, group, run.checkpoint());
            if self.error.is_some() || run.progress().is_complete() {
                self.running = false;
            }
            if !self.running
                && let Some(capture) = self.capture.take()
            {
                let result = if let Some(error) = &self.error {
                    capture.fail(error)
                } else {
                    capture.complete_inventory(run.checkpoint())
                };
                if let Err(error) = result {
                    self.error = Some(format!("Could not save study record: {error}"));
                }
            }
        }
        if self.running {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        if let Some(error) = &self.error {
            ui.label(error);
        }
        let progress = run.progress();
        ui.label(format!(
            "Committed steps: {} / {}",
            progress.completed_steps, progress.total_steps
        ));
        let units = editor.display();
        let inlet_heading = format!("Held inlet ({})", units.fraction_symbol("fraction"));
        ui.monospace(format!(
            "{:>14} {:>14} {:>14}",
            "Time (s)", "Inventory (mol)", inlet_heading
        ));
        let text_height = ui.text_style_height(&egui::TextStyle::Monospace);
        let decimal = units.decimal();
        let history = run.history();
        ScrollArea::vertical().max_height(220.0).show_rows(
            ui,
            text_height,
            history.len(),
            |ui, rows| {
                for index in rows {
                    let sample = history[history.len() - 1 - index];
                    let inlet = sample.inlet_command.map_or_else(
                        || "—".into(),
                        |command| {
                            decimal.format(format!(
                                "{:.3}",
                                units.si_to_display(
                                    crate::units::Quantity::Fraction,
                                    command.fraction()
                                )
                            ))
                        },
                    );
                    ui.monospace(format!(
                        "{:>14} {:>15} {:>14}",
                        decimal.format(format!("{:.6}", sample.time_s)),
                        decimal.format(format!("{:.6}", sample.inventory.mol())),
                        inlet
                    ));
                }
            },
        );
    }
}
