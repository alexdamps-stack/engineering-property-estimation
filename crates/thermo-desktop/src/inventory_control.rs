//! Controls and committed trajectory display for the isolated PI study.

use std::{ops::ControlFlow, time::Duration};

use eframe::egui::{self, Button, ScrollArea, Ui};
use flowsheet_project::{
    InventoryControlRun, InventoryControlStudy, InventoryMol, InventoryPiSpec,
};

use crate::editor::Editor;

#[derive(Default)]
pub(crate) struct InventoryControlSession {
    run: Option<InventoryControlRun>,
    running: bool,
    error: Option<String>,
}

pub(crate) fn show(ctx: &egui::Context, open: &mut bool, editor: &mut Editor) {
    if editor.package.is_none() {
        *open = false;
        return;
    }
    let session = &mut editor.inventory_control_session;
    let study = &mut editor.inventory_control;
    egui::Window::new("PI inventory study")
        .open(open)
        .collapsible(false)
        .default_width(440.0)
        .show(ctx, |ui| session.contents(ui, study));
    if !*open {
        session.running = false;
    }
}

impl InventoryControlSession {
    fn contents(&mut self, ui: &mut Ui, saved: &mut Option<InventoryControlStudy>) {
        let Some(study) = *saved else {
            if ui.button("Add PI inventory example").clicked() {
                *saved = Some(InventoryControlStudy::example());
            }
            return;
        };
        if self
            .run
            .as_ref()
            .is_none_or(|run| run.checkpoint() != study)
        {
            self.running = false;
            match study.resume() {
                Ok(run) => self.run = Some(run),
                Err(error) => {
                    ui.label(error);
                    return;
                }
            }
        }
        let run = self.run.as_mut().expect("study loaded");
        let spec = study.spec();
        ui.label("Single well-mixed inventory with a linear drain and a PI-controlled inlet.");
        let mut setpoint = spec.setpoint_mol.mol();
        let scale = spec.full_scale_inventory_mol.mol();
        ui.horizontal(|ui| {
            ui.label("Setpoint (mol)");
            ui.add_enabled(
                !self.running,
                crate::units::decimal_drag(ui, &mut setpoint)
                    .range(0.0..=scale)
                    .speed(scale / 200.0),
            )
            .on_hover_text("Changing the setpoint resets the trajectory to time zero.");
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
                    *saved = Some(study);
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
        ui.horizontal(|ui| {
            if ui
                .add_enabled(can_step && !self.running, Button::new("Step once"))
                .clicked()
            {
                single_step = true;
            }
            if ui
                .add_enabled(can_step && !self.running, Button::new("Run study"))
                .clicked()
            {
                self.running = true;
            }
            if ui
                .add_enabled(self.running, Button::new("Pause study"))
                .clicked()
            {
                self.running = false;
            }
            reset = ui.button("Reset study").clicked();
        });
        if reset {
            self.running = false;
            self.error = None;
            *saved = Some(study.reset());
            ui.ctx().request_repaint();
            return;
        }
        if single_step || self.running {
            let budget = if self.running { 4 } else { 1 };
            self.error = run
                .advance(budget, |_| ControlFlow::Continue(()))
                .err()
                .map(|e| e.to_string());
            *saved = Some(run.checkpoint());
            if self.error.is_some() || run.progress().is_complete() {
                self.running = false;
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
        ui.monospace(format!(
            "{:>14} {:>14} {:>14}",
            "Time (s)", "Inventory (mol)", "Held inlet (%)"
        ));
        let text_height = ui.text_style_height(&egui::TextStyle::Monospace);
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
                        |command| format!("{:.3}", command.fraction() * 100.0),
                    );
                    ui.monospace(format!(
                        "{:>14.6} {:>15.6} {:>14}",
                        sample.time_s,
                        sample.inventory.mol(),
                        inlet
                    ));
                }
            },
        );
    }
}
