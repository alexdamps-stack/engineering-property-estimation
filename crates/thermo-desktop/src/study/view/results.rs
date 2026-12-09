use std::path::Path;

use egui::ScrollArea;

use crate::panels::write_delimited_row;

use super::*;

pub(super) struct Run {
    manifest: Arc<Manifest>,
    generation: Option<u64>,
    pub(super) dir: Option<PathBuf>,
    points: Vec<Option<Point>>,
    active: Vec<bool>,
    pub(super) summary: Option<RunSummary>,
    plot: Option<usize>,
    apply: Option<usize>,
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
            plot: None,
            apply: None,
        }
    }

    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let dir = path.parent().ok_or("The study has no run directory.")?;
        let manifest = Arc::new(execution::read(path)?);
        execution::validate(&manifest)?;
        let mut run = Self::new(manifest, None);
        run.dir = Some(dir.to_path_buf());
        run.summary = execution::load_summary(dir)?.or(Some(RunSummary {
            status: RunStatus::Interrupted,
            elapsed_ms: None,
        }));
        if run.is_ordered() {
            let points = execution::ordered::load_points(dir, &run.manifest)?;
            for (index, point) in points.into_iter().enumerate() {
                run.committed(index, point);
            }
        } else {
            for (index, point) in run.points.iter_mut().enumerate() {
                let path = execution::point_path(dir, index);
                if path.exists() {
                    *point = Some(execution::read(&path)?);
                }
            }
        }
        Ok(run)
    }

    pub(super) fn is_ordered(&self) -> bool {
        !self.manifest.mode.is_independent()
    }

    pub(super) fn resume_plan(&self) -> Option<(PathBuf, Arc<Manifest>)> {
        if self.is_ordered()
            && self.summary.is_some_and(|summary| {
                matches!(
                    summary.status,
                    RunStatus::Cancelled | RunStatus::Interrupted
                )
            })
        {
            Some((self.dir.clone()?, self.manifest.clone()))
        } else {
            None
        }
    }

    pub(super) fn begin_resume(&mut self) {
        self.summary = None;
        self.apply = None;
    }

    pub(super) fn finish(&mut self, summary: RunSummary) {
        self.active.fill(false);
        self.summary = Some(summary);
    }

    pub(super) fn finish_after_error(&mut self) {
        let failed = RunSummary {
            status: RunStatus::Failed,
            elapsed_ms: None,
        };
        let summary = if self.is_ordered() {
            self.dir.as_deref().map_or(failed, |dir| {
                execution::load_summary(dir)
                    .ok()
                    .flatten()
                    .unwrap_or(RunSummary {
                        status: RunStatus::Interrupted,
                        elapsed_ms: None,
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

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        running: bool,
        error: &mut Option<String>,
    ) -> bool {
        ui.separator();
        ui.heading("Study results");
        let completed = self.points.iter().flatten().count();
        let failures = self
            .points
            .iter()
            .flatten()
            .filter(|point| !matches!(point.status(), Status::Solved | Status::Cancelled))
            .count();
        let status = self
            .summary
            .map_or(if running { "Running" } else { "Failed" }, |summary| {
                summary.status.label()
            });
        ui.label(format!(
            "{status} · {completed}/{} points recorded · {failures} with issues",
            self.points.len()
        ));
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
        let resume = ui
            .horizontal(|ui| {
                let resume = !running
                    && self.resume_plan().is_some()
                    && ui.button("Resume ordered run").clicked();
                if ui.button("Export CSV…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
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
                let plot_picker = ComboBox::from_id_salt("study_plot_output")
                    .selected_text(self.plot.map_or("Plot output…", |index| {
                        &self.manifest.outputs[index].label
                    }))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.plot, None, "Hide plot");
                        for (index, output) in self.manifest.outputs.iter().enumerate() {
                            ui.selectable_value(&mut self.plot, Some(index), &output.label);
                        }
                    });
                ui.ctx()
                    .accesskit_node_builder(plot_picker.response.id, |node| {
                        node.set_label("Output to plot");
                    });
                resume
            })
            .inner;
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
                            ui.label((index + 1).to_string());
                            ui.label(self.point_status(index));
                            for (binding, value) in self.manifest.rows[index].iter().enumerate() {
                                let applied = point
                                    .as_ref()
                                    .and_then(|point| point.applied.get(binding))
                                    .copied();
                                ui.label(
                                    applied
                                        .or(*value)
                                        .map_or_else(|| "Baseline".into(), display),
                                );
                            }
                            for output in 0..self.manifest.outputs.len() {
                                let value = point
                                    .as_ref()
                                    .and_then(|point| point.outputs.get(output))
                                    .copied()
                                    .flatten();
                                ui.label(value.map_or_else(|| "—".into(), display));
                            }
                            if let Some(point) = point {
                                ui.push_id(index, |ui| {
                                    ui.menu_button("Attempts", |ui| {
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
                                    if self.generation == Some(editor.project_generation)
                                        && matches!(
                                            self.manifest.baseline,
                                            Baseline::Flowsheet { .. }
                                        )
                                        && matches!(
                                            point.status(),
                                            Status::Solved | Status::IncompleteOutput
                                        )
                                        && !running
                                        && ui.button("Preview inputs").clicked()
                                    {
                                        self.apply = Some(index);
                                    }
                                });
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(index) = self.apply {
            self.preview(ui, editor, index, error);
        }
        resume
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
