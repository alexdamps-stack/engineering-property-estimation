use std::path::Path;

use egui::ScrollArea;

use crate::panels::write_delimited_row;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    Property,
    Matching,
    Changed,
    DifferentProject,
    Unavailable,
}

impl Capture {
    fn label(self) -> &'static str {
        match self {
            Self::Property => "Results use the captured property inputs.",
            Self::Matching => "The captured calculation matches the current flowsheet.",
            Self::Changed => {
                "The current flowsheet calculation differs from the captured baseline."
            }
            Self::DifferentProject => "The study was captured from a different project.",
            Self::Unavailable => "The current flowsheet baseline is unavailable for comparison.",
        }
    }
}

pub(super) struct Run {
    manifest: Arc<Manifest>,
    generation: Option<u64>,
    pub(super) dir: Option<PathBuf>,
    points: Vec<Option<Point>>,
    active: Vec<bool>,
    pub(super) summary: Option<RunSummary>,
    resume_error: Option<String>,
    legacy: bool,
    plot: Option<usize>,
    apply: Option<usize>,
    reveal: bool,
}

impl Run {
    pub(super) fn new(manifest: Arc<Manifest>, generation: Option<u64>) -> Self {
        let points = (0..manifest.rows.len()).map(|_| None).collect();
        let active = vec![false; manifest.rows.len()];
        Self {
            manifest,
            generation,
            dir: None,
            points,
            active,
            summary: None,
            resume_error: None,
            legacy: false,
            plot: None,
            apply: None,
            reveal: false,
        }
    }

    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let dir = path.parent().ok_or("The study has no run directory.")?;
        let saved = execution::inspect(path, dir)?;
        let mut run = Self::new(Arc::new(saved.manifest), None);
        run.dir = Some(dir.to_path_buf());
        run.points = saved.points;
        run.legacy = saved.legacy;
        run.finish(saved.summary);
        run.reveal = true;
        Ok(run)
    }

    pub(super) fn is_ordered(&self) -> bool {
        !self.manifest.mode.is_independent()
    }

    pub(super) fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub(super) fn recorded_points(&self) -> usize {
        self.points.iter().flatten().count()
    }

    pub(super) fn resume_reason(&self) -> Option<String> {
        if !self.is_ordered() {
            return Some("Only Ordered Continuation runs can resume.".into());
        }
        let Some(summary) = self.summary else {
            return Some("The ordered study is running.".into());
        };
        match summary.status {
            RunStatus::Completed | RunStatus::CompletedWithFailures => {
                Some("All study points have been recorded.".into())
            }
            RunStatus::StoppedOnFailure => {
                Some("The run stopped under its point failure policy.".into())
            }
            RunStatus::Failed => {
                Some("The run failed before a resumable checkpoint was available.".into())
            }
            RunStatus::Cancelled | RunStatus::Interrupted => self.resume_error.clone(),
        }
    }

    pub(super) fn export_reason(&self) -> Option<String> {
        self.points
            .iter()
            .all(Option::is_none)
            .then(|| "No study points have been recorded.".into())
    }

    pub(super) fn resume(&mut self, ctx: &Context) -> Result<Job, String> {
        let dir = self
            .dir
            .as_ref()
            .ok_or("The study has no saved checkpoint.")?;
        execution::inspect(&dir.join(MANIFEST), dir)?;
        execution::check_resume(dir, &self.manifest)?;
        let job = execution::resume(dir.clone(), self.manifest.clone(), ctx.clone())?;
        self.summary = None;
        self.apply = None;
        Ok(job)
    }

    pub(super) fn finish(&mut self, summary: RunSummary) {
        self.active.fill(false);
        self.summary = Some(summary);
        self.resume_error = if self.is_ordered()
            && matches!(
                summary.status,
                RunStatus::Cancelled | RunStatus::Interrupted
            ) {
            self.dir
                .as_deref()
                .ok_or_else(|| "The study has no saved checkpoint.".into())
                .and_then(|dir| execution::check_resume(dir, &self.manifest))
                .err()
        } else {
            None
        };
    }

    pub(super) fn finish_after_error(&mut self) {
        let failed = RunSummary {
            status: RunStatus::Failed,
            elapsed_ms: None,
            committed_points: None,
        };
        let summary = if self.is_ordered() {
            self.dir.as_deref().map_or(failed, |dir| {
                execution::load_summary(dir)
                    .ok()
                    .flatten()
                    .unwrap_or(RunSummary {
                        status: RunStatus::Interrupted,
                        elapsed_ms: None,
                        committed_points: None,
                    })
            })
        } else {
            failed
        };
        self.finish(summary);
    }

    pub(super) fn dispatched(&mut self, index: usize) {
        self.active[index] = true;
    }

    pub(super) fn committed(&mut self, index: usize, point: Point) {
        self.active[index] = false;
        self.points[index] = Some(point);
    }

    fn capture(&self, editor: &mut Editor) -> Capture {
        let Baseline::Flowsheet { fingerprint, .. } = &self.manifest.baseline else {
            return Capture::Property;
        };
        let Some(selection) = &editor.package else {
            return Capture::Unavailable;
        };
        if self
            .generation
            .is_some_and(|generation| generation != editor.project_generation)
        {
            return Capture::DifferentProject;
        }
        let Ok(package) = &editor.package_cache.get(selection).built else {
            return Capture::Unavailable;
        };
        if package.package().require_flowsheet_equilibrium().is_err() {
            return Capture::Unavailable;
        }
        if editor.fingerprints().combined().to_string() == *fingerprint {
            Capture::Matching
        } else {
            Capture::Changed
        }
    }

    pub(super) fn status_label(&self, running: bool) -> &'static str {
        match self.summary.map(|summary| summary.status) {
            None if running => "Running",
            None => "Failed",
            Some(RunStatus::CompletedWithFailures)
                if self
                    .points
                    .iter()
                    .all(|point| point.as_ref().is_some_and(Point::converged)) =>
            {
                RunStatus::Completed.label()
            }
            Some(RunStatus::StoppedOnFailure)
                if self
                    .points
                    .iter()
                    .flatten()
                    .next_back()
                    .is_some_and(|point| point.status() == Status::IncompleteOutput) =>
            {
                "Stopped on unavailable output"
            }
            Some(status) => status.label(),
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        running: bool,
        error: &mut Option<String>,
    ) {
        ui.separator();
        let heading = ui.heading("Study results");
        if !ui.is_sizing_pass() && std::mem::take(&mut self.reveal) {
            heading.scroll_to_me(Some(egui::Align::TOP));
        }
        let capture = self.capture(editor);
        ui.strong(capture.label());
        if self.legacy {
            ui.strong("Legacy independent run. The point files have no study plan identity.");
        }
        let completed = self.recorded_points();
        let failures = self
            .points
            .iter()
            .flatten()
            .filter(|point| !point.converged() && point.status() != Status::Cancelled)
            .count();
        let incomplete = self
            .points
            .iter()
            .flatten()
            .filter(|point| point.status() == Status::IncompleteOutput)
            .count();
        let status = self.status_label(running);
        ui.label(format!(
            "{status} · {completed}/{} points recorded · {failures} failed",
            self.points.len()
        ));
        if incomplete > 0 {
            ui.label(format!("{incomplete} converged with unavailable outputs"));
        }
        let workers = self.manifest.workers;
        let execution = if running {
            format!(
                "{} of {workers} workers active",
                self.active.iter().filter(|&&active| active).count()
            )
        } else if let Some(ms) = self.summary.and_then(|summary| summary.elapsed_ms) {
            format!(
                "{workers} worker slots · {:.2} s elapsed",
                ms as f64 / 1000.0
            )
        } else {
            format!("{workers} worker slots")
        };
        ui.label(execution);
        if let StudyMode::OrderedContinuation { on_failure } = self.manifest.mode {
            ui.label(self.manifest.mode.label());
            ui.label(match on_failure {
                OnFailure::Continue => "Continue with last accepted seed on failure",
                OnFailure::Stop => "Stop on point failure",
            });
        }
        ui.label(format!(
            "{} · {} · data {}",
            self.manifest.provenance.model,
            self.manifest.provenance.model_version,
            self.manifest.provenance.data_version
        ));
        if let Baseline::Flowsheet {
            revision,
            fingerprint,
            ..
        } = &self.manifest.baseline
        {
            ui.label(format!(
                "Captured flowsheet revision {revision} · {fingerprint}"
            ));
        }
        if let Some(dir) = &self.dir {
            ui.label(dir.join(MANIFEST).display().to_string());
        }
        if !running && let Some(reason) = self.resume_reason() {
            ui.label(reason);
        }
        if let Some(output) = self.plot {
            self.show_plot(ui, output);
        }
        ScrollArea::horizontal()
            .id_salt("study_table")
            .show(ui, |ui| {
                Grid::new("study_results_grid")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Point");
                        ui.strong("Status");
                        for input in &self.manifest.inputs {
                            ui.strong(&input.label);
                        }
                        for output in &self.manifest.outputs {
                            ui.strong(&output.label);
                        }
                        ui.strong("Diagnostics");
                        ui.end_row();
                        for (index, point) in self.points.iter().enumerate() {
                            let number = index + 1;
                            result_label(ui, &number.to_string(), format!("Point {number}"));
                            let status = self.point_status(index);
                            result_label(ui, status, format!("Point {number}, status: {status}"));
                            for (binding, value) in self.manifest.rows[index].iter().enumerate() {
                                let applied = point
                                    .as_ref()
                                    .and_then(|point| point.applied.get(binding))
                                    .copied();
                                let value = applied
                                    .or(*value)
                                    .map_or_else(|| "Baseline".into(), display);
                                result_cell(
                                    ui,
                                    number,
                                    &self.manifest.inputs[binding].label,
                                    &value,
                                );
                            }
                            for output in 0..self.manifest.outputs.len() {
                                let value = match point
                                    .as_ref()
                                    .and_then(|point| point.outputs.get(output))
                                {
                                    Some(Some(value)) => display(*value),
                                    Some(None) => "Unavailable".into(),
                                    None => "—".into(),
                                };
                                result_cell(
                                    ui,
                                    number,
                                    &self.manifest.outputs[output].label,
                                    &value,
                                );
                            }
                            if let Some(point) = point {
                                ui.push_id(index, |ui| {
                                    let attempts = ui.menu_button("Attempts", |ui| {
                                        for attempt in &point.attempts {
                                            ui.label(format!(
                                                "{} · {} ms",
                                                attempt.status.label(),
                                                attempt.elapsed_ms
                                            ));
                                            if let Some(start) = attempt.start {
                                                ui.label(start.label());
                                            }
                                            if !attempt.detail.is_empty() {
                                                ui.label(&attempt.detail);
                                            }
                                        }
                                    });
                                    name_control(
                                        ui,
                                        &attempts.response,
                                        format!("Attempts for point {number}"),
                                    );
                                    if self.generation == Some(editor.project_generation)
                                        && matches!(
                                            self.manifest.baseline,
                                            Baseline::Flowsheet { .. }
                                        )
                                        && point.converged()
                                        && !running
                                    {
                                        let preview = ui.button("Preview inputs");
                                        name_control(
                                            ui,
                                            &preview,
                                            format!("Preview inputs for point {number}"),
                                        );
                                        if preview.clicked() {
                                            self.apply = Some(index);
                                        }
                                    }
                                });
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(index) = self.apply {
            self.preview(ui, editor, index, capture, error);
        }
    }

    pub(super) fn plot_picker(&mut self, ui: &mut Ui) {
        let picker = ComboBox::from_id_salt("study_plot_output")
            .width(140.0)
            .truncate()
            .selected_text(self.plot.map_or("Plot output…", |index| {
                &self.manifest.outputs[index].label
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.plot, None, "Hide plot");
                for (index, output) in self.manifest.outputs.iter().enumerate() {
                    ui.selectable_value(&mut self.plot, Some(index), &output.label);
                }
            });
        name_control(ui, &picker.response, "Output to plot".into());
    }

    pub(super) fn export(&self, error: &mut Option<String>) {
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("study-results.csv")
            .add_filter("CSV", &["csv"])
            .save_file()
        {
            *error = if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            {
                flowsheet_project::write_atomically(&path, self.csv().as_bytes())
                    .err()
                    .map(|e| e.to_string())
            } else {
                Some("Choose a filename ending in .csv.".into())
            };
        }
    }

    fn point_status(&self, index: usize) -> &'static str {
        self.points[index].as_ref().map_or_else(
            || {
                if self.summary.is_some() {
                    "Not run"
                } else if self.active[index] {
                    "Running"
                } else {
                    "Pending"
                }
            },
            |point| point.status().label(),
        )
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        index: usize,
        capture: Capture,
        error: &mut Option<String>,
    ) {
        let Baseline::Flowsheet { input_values, .. } = &self.manifest.baseline else {
            return;
        };
        let Some(point) = &self.points[index] else {
            return;
        };
        let values = &point.applied;
        let mut conflict = self.generation != Some(editor.project_generation);
        ui.separator();
        ui.strong(format!("Apply inputs from point {}", index + 1));
        ui.label(capture.label());
        match capture {
            Capture::Changed | Capture::DifferentProject => {
                ui.label("The study outcome came from a different baseline. Recalculate the flowsheet after applying these inputs.");
            }
            Capture::Unavailable => {
                ui.label("The study outcome could not be verified against this baseline. Recalculate the flowsheet after applying these inputs.");
            }
            Capture::Matching | Capture::Property => {}
        }
        for ((binding, captured), requested) in
            self.manifest.inputs.iter().zip(input_values).zip(values)
        {
            let current = input_value(&editor.fs, binding.key);
            ui.label(format!(
                "{} · captured {} · current {} · proposed {}",
                input_label(binding.key, Some(editor)),
                display(*captured),
                current.map_or_else(|| "Unavailable".into(), display),
                display(*requested)
            ));
            conflict |= current != Some(*captured) && current != Some(*requested);
        }
        if conflict {
            ui.label("The current project has conflicting input changes. Run a new study from the current inputs.");
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !conflict && values.len() == self.manifest.inputs.len(),
                    egui::Button::new("Apply inputs to model"),
                )
                .clicked()
            {
                let result = editor.edit(None, |inputs| {
                    let row: Vec<_> = values.iter().copied().map(Some).collect();
                    apply_row(&mut inputs.flowsheet, &self.manifest.inputs, &row)?;
                    Ok::<_, String>(((), "Apply study inputs".into()))
                });
                *error = result.err();
                self.apply = None;
            }
            if ui.button("Close preview").clicked() {
                self.apply = None;
            }
        });
    }

    fn show_plot(&self, ui: &mut Ui, output: usize) {
        let ys: Vec<_> = self
            .points
            .iter()
            .map(|point| {
                let point = point.as_ref()?;
                point
                    .outputs
                    .get(output)
                    .copied()
                    .flatten()
                    .filter(|v| v.is_finite())
            })
            .collect();
        let (min, max) = ys
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), &y| {
                (min.min(y), max.max(y))
            });
        if !min.is_finite() {
            ui.label("No recorded values for this output.");
            return;
        }
        ui.label(&self.manifest.outputs[output].label);
        let (rect, painter) = ui.allocate_painter(
            egui::vec2(ui.available_width(), 145.0),
            egui::Sense::hover(),
        );
        let plot = rect.rect.shrink2(egui::vec2(12.0, 12.0));
        let color = ui.visuals().widgets.active.fg_stroke.color;
        painter.line_segment(
            [plot.left_bottom(), plot.right_bottom()],
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        let scale = min.abs().max(max.abs()).max(f64::MIN_POSITIVE);
        let spread = max / scale - min / scale;
        let mut previous = None;
        let count = ys.len().saturating_sub(1).max(1) as f32;
        for (index, value) in ys.into_iter().enumerate() {
            let current = value.map(|value| {
                let y = if spread > 0.0 {
                    ((value / scale - min / scale) / spread) as f32
                } else {
                    0.5
                };
                egui::pos2(
                    plot.left() + plot.width() * index as f32 / count,
                    plot.bottom() - plot.height() * y,
                )
            });
            if let Some(position) = current {
                painter.circle_filled(position, 3.0, color);
                if let Some(prior) = previous {
                    painter.line_segment([prior, position], (1.5, color));
                }
            }
            previous = current;
        }
        ui.label(format!(
            "Point order · values {} to {}",
            display(min),
            display(max)
        ));
    }

    fn csv(&self) -> String {
        let mut records = String::from('\u{feff}');
        let header = [
            "Point".into(),
            "Status".into(),
            "Attempts".into(),
            "Diagnostics".into(),
        ]
        .into_iter()
        .chain(self.legacy.then_some("Study verification".into()))
        .chain(
            self.manifest
                .inputs
                .iter()
                .map(|binding| format!("Requested {}", binding.label)),
        )
        .chain(
            self.manifest
                .inputs
                .iter()
                .map(|binding| format!("Applied {}", binding.label)),
        )
        .chain(
            self.manifest
                .outputs
                .iter()
                .map(|binding| binding.label.clone()),
        )
        .collect::<Vec<_>>();
        write_delimited_row(&mut records, ',', header.iter().map(String::as_str));
        for (index, row) in self.manifest.rows.iter().enumerate() {
            let point = self.points[index].as_ref();
            let info = [
                (index + 1).to_string(),
                self.point_status(index).into(),
                point.map_or(0, |point| point.attempts.len()).to_string(),
                point.map_or_else(String::new, |point| {
                    point
                        .attempts
                        .iter()
                        .map(|attempt| {
                            let start = attempt
                                .start
                                .map_or_else(String::new, |start| format!("{} · ", start.label()));
                            format!(
                                "{start}{} ({} ms) {}",
                                attempt.status.label(),
                                attempt.elapsed_ms,
                                attempt.detail
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }),
            ];
            let requested = row
                .iter()
                .map(|value| value.map_or_else(String::new, |value| value.to_string()));
            let applied = (0..row.len()).map(|i| {
                point
                    .and_then(|point| point.applied.get(i))
                    .map_or_else(String::new, f64::to_string)
            });
            let outputs = (0..self.manifest.outputs.len()).map(|i| {
                point
                    .and_then(|point| point.outputs.get(i))
                    .copied()
                    .flatten()
                    .map_or_else(String::new, |value| value.to_string())
            });
            let cells: Vec<_> = info
                .into_iter()
                .chain(self.legacy.then_some("Legacy independent run".into()))
                .chain(requested)
                .chain(applied)
                .chain(outputs)
                .collect();
            write_delimited_row(&mut records, ',', cells.iter().map(String::as_str));
        }
        records
    }
}

fn display(value: f64) -> String {
    if value != 0.0 && !(0.001..1e7).contains(&value.abs()) {
        format!("{value:.6e}")
    } else {
        format!("{value:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

fn result_cell(ui: &mut Ui, point: usize, quantity: &str, value: &str) {
    let spoken = if value == "—" {
        "No recorded value"
    } else {
        value
    };
    result_label(ui, value, format!("Point {point}, {quantity}: {spoken}"));
}

fn result_label(ui: &mut Ui, text: &str, accessible_text: String) {
    let response = ui.label(text);
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_value(accessible_text));
}

#[cfg(test)]
mod tests {
    use egui_kittest::{Harness, kittest::Queryable};
    use flowsheet_core::{RecycleSolver, UnitKind};

    use super::*;

    #[test]
    fn capture_tracks_calculation_changes_and_the_apply_preview() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/stress-tests/hydrogen-standard.flowsheet.json");
        let mut editor = Editor::default();
        editor.open_path(&path).unwrap();
        let feed = editor
            .fs
            .units()
            .find(|unit| unit.kind == UnitKind::Feed)
            .unwrap()
            .id;
        let key = Input::Unit(feed.0, Field::MolarFlow);
        let captured = input_value(&editor.fs, key).unwrap();
        let project = editor.study_project().unwrap();
        let package = execution::prepare(&project.package, false).unwrap();
        let mut run = Run::new(
            Arc::new(Manifest {
                version: 1,
                captured_at: 0,
                source_project: None,
                baseline: Baseline::Flowsheet {
                    fingerprint: execution::fingerprint(&project, &package),
                    revision: project.flowsheet.revision(),
                    input_values: vec![captured],
                },
                provenance: package.provenance().clone(),
                inputs: vec![Binding {
                    key,
                    label: "Feed flow (mol/s)".into(),
                }],
                outputs: vec![Binding {
                    key: Output::RecycleResidual,
                    label: "Recycle residual (unitless)".into(),
                }],
                rows: vec![vec![None]],
                timeout_seconds: 30,
                workers: 1,
                mode: StudyMode::Independent,
            }),
            Some(editor.project_generation),
        );
        assert_eq!(run.capture(&mut editor), Capture::Matching);
        editor.layout.insert(feed, egui::pos2(5.0, 5.0));
        assert_eq!(run.capture(&mut editor), Capture::Matching);
        let method = editor.recycle_solver;
        editor.recycle_solver = RecycleSolver::ALL
            .into_iter()
            .find(|&solver| solver != method)
            .unwrap();
        assert_eq!(run.capture(&mut editor), Capture::Changed);
        run.committed(
            0,
            Point {
                applied: vec![captured],
                outputs: vec![None],
                attempts: vec![Attempt {
                    status: Status::IncompleteOutput,
                    elapsed_ms: 0,
                    detail: String::new(),
                    start: None,
                }],
            },
        );
        run.finish(RunSummary {
            status: RunStatus::Completed,
            elapsed_ms: None,
            committed_points: Some(1),
        });
        run.apply = Some(0);
        {
            let h = Harness::builder()
                .with_size(egui::vec2(1000.0, 600.0))
                .build_ui(|ui| {
                    run.show(ui, &mut editor, false, &mut None);
                });
            h.get_by_label("Point 1, status: Converged · outputs unavailable");
            h.get_by_label("Point 1, Recycle residual (unitless): Unavailable");
            h.get_by_label(format!("Point 1, Feed flow (mol/s): {}", display(captured)).as_str());
            h.get_by_label("Attempts for point 1");
            h.get_by_label("Preview inputs for point 1");
            h.get_by_label("The study outcome came from a different baseline. Recalculate the flowsheet after applying these inputs.");
        }
        editor.open_path(&path).unwrap();
        assert_eq!(run.capture(&mut editor), Capture::DifferentProject);
        editor.clear();
        assert_eq!(run.capture(&mut editor), Capture::Unavailable);
    }
}
