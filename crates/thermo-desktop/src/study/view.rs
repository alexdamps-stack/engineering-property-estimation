mod results;

use results::Run;

use std::path::PathBuf;
use std::sync::{Arc, atomic::Ordering};

use egui::{ComboBox, Context, Grid, Ui, Window};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::editor::Editor;

use super::{
    execution::{self, Event, Job, MANIFEST, RunStatus, RunSummary},
    *,
};

#[derive(Default)]
pub(crate) struct Studies {
    open: bool,
    property: bool,
    generation: Option<u64>,
    roster: Vec<String>,
    flowsheet_draft: Draft,
    property_draft: Draft,
    fractions: Vec<String>,
    temperature: String,
    pressure: String,
    job: Option<Job>,
    run: Option<Run>,
    error: Option<String>,
}

struct Draft {
    explicit: bool,
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    unit: Option<UnitId>,
    output_stream: Option<StreamId>,
    start: String,
    end: String,
    count: String,
    cases: String,
    timeout: String,
    workers: usize,
    ordered: bool,
    on_failure: OnFailure,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            explicit: false,
            inputs: vec![],
            outputs: vec![],
            unit: None,
            output_stream: None,
            start: String::new(),
            end: String::new(),
            count: "5".into(),
            cases: String::new(),
            timeout: "120".into(),
            workers: serial_workers(),
            ordered: false,
            on_failure: OnFailure::Continue,
        }
    }
}

impl Studies {
    pub(crate) fn open(&mut self, property: bool) {
        self.open = true;
        if self.job.is_none() {
            self.property = property;
        }
    }

    pub(crate) fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        loop {
            match job.receiver.try_recv() {
                Ok(Event::Started(dir)) => {
                    if let Some(run) = &mut self.run {
                        run.dir = Some(dir);
                    }
                }
                Ok(Event::Dispatched(index)) => {
                    if let Some(run) = &mut self.run {
                        run.dispatched(index);
                    }
                }
                Ok(Event::Point(index, point)) => {
                    if let Some(run) = &mut self.run {
                        run.committed(index, point);
                    }
                }
                Ok(Event::End(result)) => {
                    match result {
                        Ok(summary) => {
                            if let Some(run) = &mut self.run {
                                run.finish(summary);
                            }
                        }
                        Err(error) => self.fail(error),
                    }
                    self.job = None;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.fail("The study coordinator stopped unexpectedly.".into());
                    self.job = None;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
    }

    fn fail(&mut self, error: String) {
        self.error = Some(error);
        if let Some(run) = &mut self.run {
            run.finish_after_error();
        }
    }

    pub(crate) fn show(&mut self, ctx: &Context, editor: &mut Editor, enabled: bool) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        let title = "Sensitivity and case studies";
        let window = Window::new(title)
            .open(&mut open)
            .enabled(enabled)
            .default_width(730.0)
            .vscroll(true)
            .show(ctx, |ui| self.content(ui, editor));
        if let Some(window) = window {
            crate::dialog_focus::name_window(ctx, window.response.id, title);
        }
        self.open = open;
    }

    fn content(&mut self, ui: &mut Ui, editor: &mut Editor) {
        let roster = editor
            .package
            .as_ref()
            .map_or(&[][..], |p| p.components.as_slice());
        if self.generation != Some(editor.project_generation) {
            self.generation = Some(editor.project_generation);
            self.flowsheet_draft = Draft::default();
        }
        if self.roster != roster {
            self.roster = roster.to_vec();
            self.fractions = vec![String::new(); roster.len()];
            if self.fractions.len() == 1 {
                self.fractions[0] = "1".into();
            }
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                ui.selectable_value(&mut self.property, false, "Flowsheet");
                ui.selectable_value(&mut self.property, true, "Properties");
                if ui.button("Open saved run…").clicked() {
                    let mut dialog = rfd::FileDialog::new().add_filter("Study manifest", &["json"]);
                    if let Some(root) = root() {
                        dialog = dialog.set_directory(root);
                    }
                    if let Some(path) = dialog.pick_file() {
                        match Run::load(&path) {
                            Ok(run) => {
                                self.run = Some(run);
                                self.error = None;
                            }
                            Err(error) => self.error = Some(error),
                        }
                    }
                }
            });
        });
        if self.job.is_none() && editor.package.is_some() {
            egui::CollapsingHeader::new("Study setup")
                .default_open(true)
                .show(ui, |ui| {
                    if self.property {
                        self.property_setup(ui);
                    } else {
                        self.flowsheet_draft.flowsheet_setup(ui, editor);
                    }
                    let draft = if self.property {
                        &mut self.property_draft
                    } else {
                        &mut self.flowsheet_draft
                    };
                    let mode = draft.study_mode(self.property);
                    let rows = draft.plan(ui, mode);
                    let ready = rows.as_ref().is_ok_and(|_| !draft.outputs.is_empty());
                    let start_label = if mode.is_independent() {
                        "Run independent points"
                    } else {
                        "Run Ordered Continuation"
                    };
                    if ui
                        .add_enabled(ready, egui::Button::new(start_label))
                        .clicked()
                    {
                        self.error = self
                            .start(editor, rows.expect("validated plan"), ui.ctx())
                            .err();
                    }
                });
        } else if editor.package.is_none() && self.job.is_none() {
            ui.label("Create or open a project to start a study.");
        }
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                let cancelling = job.cancel.load(Ordering::Relaxed);
                ui.label(if cancelling {
                    "Cancelling…"
                } else if self.run.as_ref().is_some_and(Run::is_ordered) {
                    "Running Ordered Continuation…"
                } else {
                    "Running independent points…"
                });
                if ui
                    .add_enabled(!cancelling, egui::Button::new("Cancel study"))
                    .clicked()
                {
                    job.cancel.store(true, Ordering::Release);
                }
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(crate::symbols::Theme::for_ui(ui).error, error);
        }
        if let Some(run) = &mut self.run
            && run.show(ui, editor, self.job.is_some(), &mut self.error)
            && let Some((dir, manifest)) = run.resume_plan()
        {
            match execution::resume(dir, manifest, ui.ctx().clone()) {
                Ok(job) => {
                    self.job = Some(job);
                    run.begin_resume();
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn property_setup(&mut self, ui: &mut Ui) {
        ui.label("Baseline for TP equilibrium");
        Grid::new("property_study_baseline").show(ui, |ui| {
            text_row(ui, "Temperature (K)", &mut self.temperature);
            text_row(ui, "Absolute pressure (Pa)", &mut self.pressure);
            for (id, fraction) in self.roster.iter().zip(&mut self.fractions) {
                text_row(ui, &format!("{id} (mol/mol)"), fraction);
            }
        });
        let draft = &mut self.property_draft;
        draft.mode(ui);
        ui.menu_button("Add input…", |ui| {
            for field in [Field::Temperature, Field::Pressure] {
                draft.offer_input(ui, Input::Property(field), field.label());
            }
        });
        ui.menu_button("Add output…", |ui| {
            for output in [Output::Enthalpy, Output::Entropy, Output::VaporFraction] {
                let label = output_label(&output, None);
                draft.offer_output(ui, output, &label);
            }
        });
        draft.bindings(ui, None);
    }

    fn start(
        &mut self,
        editor: &Editor,
        rows: Vec<Vec<Option<f64>>>,
        ctx: &Context,
    ) -> Result<(), String> {
        let selection = editor
            .package
            .as_ref()
            .ok_or("Select a property package first.")?;
        let draft = if self.property {
            &self.property_draft
        } else {
            &self.flowsheet_draft
        };
        let mut project = None;
        let mode = draft.study_mode(self.property);
        let package = execution::prepare(selection, self.property)?;
        let baseline = if self.property {
            let fractions: Vec<_> = self
                .fractions
                .iter()
                .map(|value| {
                    number(value, "Mole fraction").and_then(|fraction| {
                        if (0.0..=1.0).contains(&fraction) {
                            Ok(fraction)
                        } else {
                            Err("Each mole fraction must be between 0 and 1.".into())
                        }
                    })
                })
                .collect::<Result<_, _>>()?;
            if (fractions.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
                return Err("Baseline mole fractions must sum to 1.".into());
            }
            let temperature_k = number(&self.temperature, "Baseline temperature")?;
            let pressure_pa = number(&self.pressure, "Baseline pressure")?;
            if temperature_k <= 0.0 || pressure_pa <= 0.0 {
                return Err("Enter a positive baseline temperature and absolute pressure.".into());
            }
            Baseline::Property {
                package: selection.clone(),
                fractions,
                temperature_k,
                pressure_pa,
            }
        } else {
            let snapshot = editor
                .study_project()
                .ok_or("Select a property package first.")?;
            if !mode.is_independent() {
                flowsheet_project::recycle_study_support(&snapshot)?;
            }
            for output in &draft.outputs {
                if !output_available(editor, output) {
                    return Err(format!(
                        "{} is no longer available. Update the study outputs.",
                        output_label(output, Some(editor))
                    ));
                }
            }
            let input_values = draft
                .inputs
                .iter()
                .map(|&input| {
                    input_value(&snapshot.flowsheet, input).ok_or_else(|| {
                        format!(
                            "{} is unavailable or owned by another specification.",
                            input_label(input, Some(editor))
                        )
                    })
                })
                .collect::<Result<_, _>>()?;
            let fingerprint = execution::fingerprint(&snapshot, &package);
            let revision = snapshot.flowsheet.revision();
            project = Some(snapshot);
            Baseline::Flowsheet {
                fingerprint,
                revision,
                input_values,
            }
        };
        let manifest = Arc::new(Manifest {
            version: if mode.is_independent() { 1 } else { 2 },
            baseline,
            captured_at: execution::now(),
            provenance: package.provenance().clone(),
            inputs: draft
                .inputs
                .iter()
                .map(|&key| Binding {
                    key,
                    label: input_label(key, Some(editor)),
                })
                .collect(),
            outputs: draft
                .outputs
                .iter()
                .map(|key| Binding {
                    key: key.clone(),
                    label: output_label(key, Some(editor)),
                })
                .collect(),
            workers: if mode.is_independent() {
                draft.workers.min(execution::worker_limit()).min(rows.len())
            } else {
                serial_workers()
            },
            mode,
            rows,
            timeout_seconds: draft
                .timeout
                .trim()
                .parse()
                .map_err(|_| "Enter a whole timeout in seconds.")?,
        });
        execution::validate(&manifest)?;
        let root = root().ok_or("The local application storage directory is unavailable.")?;
        self.job = Some(execution::launch(
            root,
            manifest.clone(),
            project,
            ctx.clone(),
        )?);
        self.run = Some(Run::new(manifest, Some(editor.project_generation)));
        Ok(())
    }
}

impl Draft {
    fn study_mode(&self, property: bool) -> StudyMode {
        if self.ordered && !property {
            StudyMode::OrderedContinuation {
                on_failure: self.on_failure,
            }
        } else {
            StudyMode::Independent
        }
    }

    fn mode(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.inputs.len() <= 1, |ui| {
                ui.selectable_value(&mut self.explicit, false, "Linear grid");
            });
            ui.selectable_value(&mut self.explicit, true, "Case rows");
        });
    }

    fn flowsheet_setup(&mut self, ui: &mut Ui, editor: &Editor) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.ordered, false, "Independent points");
            ui.selectable_value(&mut self.ordered, true, "Ordered Continuation");
        });
        if self.ordered {
            ui.label("Runs one point at a time in the planned order, using the last accepted recycle seed.");
            ui.horizontal(|ui| {
                ui.label("After a point fails");
                ui.selectable_value(
                    &mut self.on_failure,
                    OnFailure::Continue,
                    "Continue with last accepted seed",
                );
                ui.selectable_value(&mut self.on_failure, OnFailure::Stop, "Stop the run");
            });
        }
        self.mode(ui);
        ui.horizontal(|ui| {
            let unit_picker = ComboBox::from_id_salt("study_input_unit")
                .selected_text(
                    self.unit
                        .and_then(|id| editor.fs.unit(id))
                        .map_or("Select input unit", |u| &u.name),
                )
                .show_ui(ui, |ui| {
                    for unit in editor.fs.units().filter(|unit| {
                        let mut spec = unit.spec.clone();
                        Field::ALL
                            .iter()
                            .any(|field| field.slot(&mut spec).is_some_and(|slot| slot.is_some()))
                    }) {
                        ui.selectable_value(&mut self.unit, Some(unit.id), &unit.name);
                    }
                });
            ui.ctx()
                .accesskit_node_builder(unit_picker.response.id, |node| {
                    node.set_label("Input unit");
                });
            if let Some(unit) = self.unit.and_then(|id| editor.fs.unit(id)) {
                ui.menu_button("Add input…", |ui| {
                    let mut spec = unit.spec.clone();
                    for field in Field::ALL {
                        if field.slot(&mut spec).is_some_and(|slot| slot.is_some()) {
                            self.offer_input(ui, Input::Unit(unit.id.0, field), field.label());
                        }
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            let stream_picker = ComboBox::from_id_salt("study_output_stream")
                .selected_text(
                    self.output_stream
                        .and_then(|id| editor.fs.stream(id))
                        .map_or("Select output stream", |s| &s.name),
                )
                .show_ui(ui, |ui| {
                    for stream in editor.fs.material_streams() {
                        ui.selectable_value(&mut self.output_stream, Some(stream.id), &stream.name);
                    }
                });
            ui.ctx()
                .accesskit_node_builder(stream_picker.response.id, |node| {
                    node.set_label("Output stream");
                });
            if let Some(stream) = self.output_stream.and_then(|id| editor.fs.stream(id)) {
                ui.menu_button("Add stream output…", |ui| {
                    let id = stream.id.0;
                    for (key, label) in [
                        (Output::StreamFlow(id), "Molar flow"),
                        (Output::StreamTemperature(id), "Temperature"),
                        (Output::StreamPressure(id), "Absolute pressure"),
                    ] {
                        self.offer_output(ui, key, label);
                    }
                    if let Some(package) = &editor.package {
                        ui.menu_button("Mole fraction", |ui| {
                            for component in &package.components {
                                self.offer_output(
                                    ui,
                                    Output::StreamFraction(id, component.clone()),
                                    component,
                                );
                            }
                        });
                    }
                });
            }
            ui.menu_button("Add unit or recycle output…", |ui| {
                self.offer_output(ui, Output::RecycleResidual, "Recycle closure residual");
                for unit in editor.fs.units() {
                    ui.menu_button(&unit.name, |ui| {
                        self.offer_output(ui, Output::Duty(unit.id.0), "Duty");
                        if let Some((_, Some(id))) = unit.spec.reaction_set()
                            && let Some(set) = editor.fs.reactions().sets().get(&id)
                        {
                            let library = editor.fs.reactions().reactions();
                            for &id in &set.reactions {
                                if let Some(reaction) = library.get(&id) {
                                    self.offer_output(
                                        ui,
                                        Output::ReactionExtent(unit.id.0, id.0),
                                        &format!("{} extent", reaction.name),
                                    );
                                }
                            }
                        }
                    });
                }
            });
        });
        self.bindings(ui, Some(editor));
    }

    fn offer_input(&mut self, ui: &mut Ui, key: Input, label: &str) {
        let limit = if self.explicit { MAX_INPUTS } else { 1 };
        if ui
            .add_enabled(
                self.inputs.len() < limit && !self.inputs.contains(&key),
                egui::Button::new(label),
            )
            .clicked()
        {
            self.inputs.push(key);
            ui.close();
        }
    }

    fn offer_output(&mut self, ui: &mut Ui, key: Output, label: &str) {
        if ui
            .add_enabled(
                self.outputs.len() < MAX_OUTPUTS && !self.outputs.contains(&key),
                egui::Button::new(label),
            )
            .clicked()
        {
            self.outputs.push(key);
            ui.close();
        }
    }

    fn bindings(&mut self, ui: &mut Ui, editor: Option<&Editor>) {
        let mut remove_input = None;
        for (index, &input) in self.inputs.iter().enumerate() {
            let label = input_label(input, editor);
            ui.push_id(("study_input", index), |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Input {}  {label}", index + 1));
                    if ui.button("Remove input").clicked() {
                        remove_input = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove_input {
            self.inputs.remove(index);
        }
        let mut remove_output = None;
        for (index, output) in self.outputs.iter().enumerate() {
            let label = output_label(output, editor);
            ui.push_id(("study_output", index), |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Output  {label}"));
                    if ui.button("Remove output").clicked() {
                        remove_output = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove_output {
            self.outputs.remove(index);
        }
    }

    fn plan(&mut self, ui: &mut Ui, mode: StudyMode) -> Result<Vec<Vec<Option<f64>>>, String> {
        let rows = if self.explicit {
            let label = ui.label("Case rows in input order");
            ui.label("Enter comma-separated values, one case per line. Use a decimal point. Leave a field empty or enter baseline to keep its captured value.");
            ui.add(
                egui::TextEdit::multiline(&mut self.cases)
                    .desired_rows(4)
                    .desired_width(410.0),
            )
            .labelled_by(label.id);
            cases(&self.cases, self.inputs.len())
        } else {
            Grid::new("study_grid").show(ui, |ui| {
                text_row(ui, "Start", &mut self.start);
                text_row(ui, "End", &mut self.end);
                text_row(ui, "Point count", &mut self.count);
            });
            number(&self.start, "Grid start").and_then(|start| {
                let end = number(&self.end, "Grid end")?;
                let count = self
                    .count
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a whole point count.")?;
                grid(start, end, count)
            })
        };
        Grid::new("study_execution").show(ui, |ui| {
            let timeout_label = if mode.is_independent() {
                "Point timeout (s)"
            } else {
                "Attempt timeout (s)"
            };
            text_row(ui, timeout_label, &mut self.timeout);
            if mode.is_independent() {
                let label = ui.label("Concurrent workers");
                let limit = execution::worker_limit();
                ui.add_enabled(
                    limit > 1,
                    egui::DragValue::new(&mut self.workers).range(1..=limit),
                )
                .labelled_by(label.id);
                ui.end_row();
            }
        });
        if self.inputs.is_empty() {
            ui.label("Add an input to plan the study.");
            return Err("Select an input.".into());
        }
        if self.outputs.is_empty() {
            ui.label("Add at least one output.");
        }
        match &rows {
            Ok(rows) => {
                ui.label(format!("{} planned points", rows.len()));
            }
            Err(error) => {
                ui.label(error);
            }
        }
        rows
    }
}

fn root() -> Option<PathBuf> {
    eframe::storage_dir("thermo-desktop").map(|dir| dir.join("studies"))
}

fn text_row(ui: &mut Ui, label: &str, value: &mut String) {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(115.0))
        .labelled_by(label.id);
    ui.end_row();
}

fn number(text: &str, name: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("Enter a finite number for {name}."))
}

fn unit_name(editor: Option<&Editor>, id: u64) -> String {
    editor
        .and_then(|ed| ed.fs.unit(UnitId(id)))
        .map_or_else(|| UnitId(id).to_string(), |unit| unit.name.clone())
}

fn input_label(input: Input, editor: Option<&Editor>) -> String {
    match input {
        Input::Unit(id, field) => format!("{} · {}", unit_name(editor, id), field.label()),
        Input::Property(field) => field.label().into(),
    }
}

fn output_label(output: &Output, editor: Option<&Editor>) -> String {
    let stream_name = |id| {
        editor
            .and_then(|ed| ed.fs.stream(stream(id)))
            .map_or_else(|| stream(id).to_string(), |s| s.name.clone())
    };
    match output {
        Output::StreamFlow(id) => format!("{} · Molar flow (mol/s)", stream_name(*id)),
        Output::StreamTemperature(id) => format!("{} · Temperature (K)", stream_name(*id)),
        Output::StreamPressure(id) => format!("{} · Absolute pressure (Pa)", stream_name(*id)),
        Output::StreamFraction(id, component) => {
            format!("{} · {component} (mol/mol)", stream_name(*id))
        }
        Output::Duty(id) => format!("{} · Duty (W)", unit_name(editor, *id)),
        Output::ReactionExtent(unit, id) => {
            let reaction = editor
                .and_then(|ed| {
                    ed.fs
                        .reactions()
                        .reactions()
                        .get(&flowsheet_core::ReactionId(*id))
                })
                .map_or_else(
                    || format!("Reaction {id}"),
                    |reaction| reaction.name.clone(),
                );
            format!("{} · {reaction} extent (mol/s)", unit_name(editor, *unit))
        }
        Output::RecycleResidual => "Recycle closure residual (scaled)".into(),
        Output::Enthalpy => "Molar enthalpy (J/mol)".into(),
        Output::Entropy => "Molar entropy (J/mol/K)".into(),
        Output::VaporFraction => "Vapor fraction (mol/mol)".into(),
    }
}

fn output_available(editor: &Editor, output: &Output) -> bool {
    use flowsheet_core::PortMedium;
    let material = |id| editor.fs.stream_medium(stream(id)) == Some(PortMedium::Material);
    match output {
        Output::StreamFlow(id) | Output::StreamTemperature(id) | Output::StreamPressure(id) => {
            material(*id)
        }
        Output::StreamFraction(id, component) => {
            material(*id)
                && editor
                    .package
                    .as_ref()
                    .is_some_and(|package| package.components.contains(component))
        }
        Output::Duty(id) => editor.fs.unit(UnitId(*id)).is_some(),
        Output::ReactionExtent(unit, id) => editor
            .fs
            .unit(UnitId(*unit))
            .and_then(|unit| unit.spec.reaction_set())
            .and_then(|(_, set)| set)
            .and_then(|id| editor.fs.reactions().sets().get(&id))
            .is_some_and(|set| set.reactions.contains(&flowsheet_core::ReactionId(*id))),
        Output::RecycleResidual => true,
        _ => false,
    }
}

impl Studies {
    pub(crate) fn prepare_preview(&mut self, editor: &Editor, worker: &std::path::Path, results: bool) {
        use std::sync::atomic::AtomicBool;

        let snapshot = editor.study_project().unwrap();
        let feed = editor.fs.units().find(|u| u.kind == flowsheet_core::UnitKind::Feed).unwrap().id;
        let product = editor.fs.material_streams().find(|s| s.name == "Hydrogen product").unwrap().id;
        let input = Input::Unit(feed.0, Field::MolarFlow);
        let output = Output::StreamFraction(product.0, "hydrogen".into());
        self.open(false);
        self.generation = Some(editor.project_generation);
        self.flowsheet_draft = Draft {
            ordered: true,
            unit: Some(feed),
            output_stream: Some(product),
            inputs: vec![input],
            outputs: vec![output.clone(), Output::RecycleResidual],
            start: "13".into(),
            end: "65".into(),
            ..Draft::default()
        };
        if !results { return; }
        let package = execution::prepare(&snapshot.package, false).unwrap();
        let plan = Manifest {
            version: 1,
            captured_at: execution::now(),
            baseline: Baseline::Flowsheet {
                fingerprint: execution::fingerprint(&snapshot, &package),
                revision: snapshot.flowsheet.revision(),
                input_values: vec![input_value(&editor.fs, input).unwrap()],
            },
            provenance: package.provenance().clone(),
            inputs: vec![Binding { key: input, label: input_label(input, Some(editor)) }],
            outputs: self.flowsheet_draft.outputs.iter().map(|key| Binding {
                label: output_label(key, Some(editor)),
                key: key.clone(),
            }).collect(),
            rows: grid(13.0, 65.0, 5).unwrap(),
            timeout_seconds: 30,
            workers: 1,
            mode: StudyMode::OrderedContinuation { on_failure: OnFailure::Continue },
        };
        let dir = execution::create_run(&std::env::temp_dir().join("flowsheet-study-preview"), &plan, Some(&snapshot)).unwrap();
        let summary = execution::coordinate(worker, &dir, &plan, &AtomicBool::new(false), &|_| {}).unwrap();
        assert_eq!(summary.status, RunStatus::Completed);
        self.run = Some(Run::load(&dir.join(MANIFEST)).unwrap());
    }
}