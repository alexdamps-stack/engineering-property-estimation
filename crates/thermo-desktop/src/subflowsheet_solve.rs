use eframe::egui::{ComboBox, DragValue, ScrollArea, Ui};
use flowsheet_core::{BlockConvergence, RecycleSolver, StreamId};
use flowsheet_project::{BlockSolveSettings, Currency, Fingerprints, SubflowsheetTree};

use crate::{canvas, editor::Editor};

#[derive(Clone)]
pub(crate) struct SettingsDraft {
    enabled: bool,
    method: RecycleSolver,
    tolerance: String,
    maximum_iterations: usize,
}

impl SettingsDraft {
    pub(crate) fn new(settings: Option<BlockSolveSettings>) -> Self {
        let defaults = settings.unwrap_or_default();
        Self {
            enabled: settings.is_some(),
            method: defaults.method,
            tolerance: format!("{:e}", defaults.tolerance),
            maximum_iterations: defaults.maximum_iterations,
        }
    }

    pub(crate) fn controls(&mut self, ui: &mut Ui, focus: bool) {
        let toggle = ui.checkbox(&mut self.enabled, "Solve as block");
        if focus {
            toggle.request_focus();
        }
        ui.add_enabled_ui(self.enabled, |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Method");
                ComboBox::from_id_salt("block recycle method")
                    .selected_text(self.method.label())
                    .show_ui(ui, |ui| {
                        for solver in RecycleSolver::ALL {
                            ui.selectable_value(&mut self.method, solver, solver.label());
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.horizontal(|ui| {
                let label = ui.label("Tolerance");
                ui.text_edit_singleline(&mut self.tolerance)
                    .labelled_by(label.id);
            });
            ui.horizontal(|ui| {
                let label = ui.label("Iteration limit");
                ui.add(DragValue::new(&mut self.maximum_iterations).range(1..=usize::MAX))
                    .labelled_by(label.id);
            });
        });
    }

    pub(crate) fn settings(&self) -> Result<Option<BlockSolveSettings>, &'static str> {
        if !self.enabled {
            return Ok(None);
        }
        let tolerance = self
            .tolerance
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|t| *t > 0.0 && *t <= 1e-8)
            .ok_or("Enter a tolerance greater than zero and at most 1e-8.")?;
        Ok(Some(BlockSolveSettings {
            method: self.method,
            tolerance,
            maximum_iterations: self.maximum_iterations,
        }))
    }
}

pub(crate) fn show_settings(ui: &mut Ui, ed: &mut Editor, index: usize) {
    let window = &ed.subflowsheets[index];
    let tag = window.tag;
    let saved = window.solve_as_block;
    let id = ui.make_persistent_id(("block settings", ed.project_generation, tag));
    let mut draft = ui.data_mut(|data| {
        data.get_temp::<(Option<BlockSolveSettings>, SettingsDraft)>(id)
            .filter(|(basis, _)| *basis == saved)
            .map_or_else(|| SettingsDraft::new(saved), |(_, draft)| draft)
    });
    draft.controls(ui, false);
    let settings = draft.settings();
    if let Err(message) = settings {
        ui.label(message);
    }
    if ui
        .add_enabled(
            settings.is_ok_and(|settings| settings != saved),
            egui::Button::new("Apply solve settings"),
        )
        .clicked()
        && let Ok(settings) = settings
    {
        ed.edit_infallible(
            "change sub-flowsheet solve settings".into(),
            None,
            |inputs| {
                inputs.subflowsheets[index].solve_as_block = settings;
            },
        );
    } else {
        ui.data_mut(|data| data.insert_temp(id, (saved, draft)));
    }
    show_report(ui, ed, tag);
}

pub(crate) fn report_summary(report: &BlockConvergence) -> String {
    if report.tears.is_empty() {
        return "Block completed without internal tears.".into();
    }
    let residual = report.tears.iter().map(|(_, r)| *r).fold(0.0_f64, f64::max);
    format!(
        "Block converged in {} iterations. Max scaled residual {:.2e}. Requested method {}.",
        report.iterations,
        residual,
        report.method.label(),
    )
}

pub(crate) fn residual_history(ui: &mut Ui, history: &[String]) {
    if !history.is_empty() {
        ui.collapsing("Residual history", |ui| {
            ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                for line in history {
                    ui.label(line);
                }
            });
        });
    }
}

pub(crate) fn residual_lines(report: &BlockConvergence) -> Vec<String> {
    report
        .residual_history
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let value = r.map_or_else(|| "Unavailable".to_owned(), |r| format!("{r:.2e}"));
            format!("Pass {}   {value}", i + 1)
        })
        .collect()
}

pub(crate) fn report_currency(
    ed: &Editor,
    fingerprints: &Fingerprints,
    tag: u64,
    report: &BlockConvergence,
) -> Currency {
    let Some(results) = &ed.results else {
        return Currency::Missing;
    };
    let tree = SubflowsheetTree::new(&ed.subflowsheets);
    let Some(index) = tree.by_tag(tag) else {
        return Currency::Missing;
    };
    if tree
        .units(index)
        .all(|id| results.unit_currency(id, fingerprints) == Currency::Current)
        && report.tears.iter().all(|(id, _)| {
            results.stream_currency(&ed.fs, StreamId(*id), fingerprints) == Currency::Current
        })
    {
        Currency::Current
    } else {
        Currency::Stale
    }
}

pub(crate) fn show_report(ui: &mut Ui, ed: &mut Editor, tag: u64) {
    let fingerprints = ed.fingerprints();
    let Some(report) = ed.results.as_ref().and_then(|r| r.block_recycles.get(&tag)) else {
        return;
    };
    ui.separator();
    ui.strong("Block convergence");
    if report_currency(ed, &fingerprints, tag, report) == Currency::Stale {
        ui.label("Earlier result. Recalculate to update.");
    }
    ui.label(report_summary(report));
    if !report.tears.is_empty() {
        ui.label("Tear streams");
        for &(id, residual) in &report.tears {
            let id = StreamId(id);
            let name = ed
                .fs
                .stream(id)
                .map_or_else(|| id.to_string(), |s| canvas::stream_full_label(&ed.fs, s));
            ui.label(format!("{name}   {residual:.2e}"));
        }
    }
    residual_history(ui, &residual_lines(report));
}
