mod recent;
mod results;

use results::Run;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering};

use egui::{ComboBox, Context, Grid, Id, ScrollArea, TextEdit, Ui};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_project::SpreadsheetCsvDialect;
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::{
    app::commands::CommandId,
    dialog_focus,
    editor::Editor,
    panels::QuantityText,
    units::{DecimalPreference, DecimalSeparator},
};

use super::{
    execution::{self, Event, Job, MANIFEST, RunStatus, RunSummary},
    *,
};

#[derive(Default)]
pub(crate) struct Studies {
    open: bool,
    focus: dialog_focus::DialogFocus,
    popup_opened_here: bool,
    property: bool,
    generation: Option<u64>,
    roster: Vec<String>,
    flowsheet_draft: Draft,
    property_draft: Draft,
    fractions: Vec<QuantityText>,
    temperature: QuantityText,
    pressure: QuantityText,
    csv_format: Option<SpreadsheetCsvDialect>,
    job: Option<Job>,
    run: Option<Run>,
    error: Option<String>,
    recent: Option<recent::Recent>,
    recent_limit: usize,
    announcements: VecDeque<String>,
    announcement: String,
}

struct Draft {
    explicit: bool,
    scale_feeds: bool,
    inputs: Vec<InputDraft>,
    outputs: Vec<Output>,
    unit: Option<UnitId>,
    output_stream: Option<StreamId>,
    count: String,
    case_count: usize,
    timeout: String,
    workers: usize,
    ordered: bool,
    on_failure: OnFailure,
}

struct InputDraft {
    key: Input,
    start: QuantityText,
    end: QuantityText,
    cells: Vec<QuantityText>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            explicit: false,
            scale_feeds: true,
            inputs: vec![],
            outputs: vec![],
            unit: None,
            output_stream: None,
            count: "5".into(),
            case_count: 1,
            timeout: "120".into(),
            workers: serial_workers(),
            ordered: false,
            on_failure: OnFailure::Continue,
        }
    }
}

impl Studies {
    pub(crate) fn open(&mut self, property: bool, opener: Option<Id>) {
        if self.open {
            self.focus = dialog_focus::DialogFocus::new(self.focus.opener());
        } else if self.job.is_none() {
            self.property = property;
        }
        self.show_window(opener);
    }

    pub(crate) fn show_window(&mut self, opener: Option<Id>) {
        if !self.open {
            self.focus = dialog_focus::DialogFocus::new(opener);
            self.recent = None;
            self.recent_limit = recent::PAGE_SIZE;
        }
        self.open = true;
    }

    pub(crate) fn announcement(&self) -> &str {
        &self.announcement
    }

    fn announce(&mut self, ctx: &Context, message: impl Into<String>) {
        self.announcements.push_back(message.into());
        ctx.request_repaint();
    }

    pub(crate) fn poll(&mut self, ctx: &Context) {
        if let Some(message) = self.announcements.pop_front() {
            self.announcement = message;
            ctx.request_repaint();
        }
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
                            let status = if let Some(run) = &mut self.run {
                                run.finish(summary);
                                run.status_label(false)
                            } else {
                                summary.status.label()
                            };
                            self.announce(ctx, format!("Study {}.", status.to_lowercase()));
                        }
                        Err(error) => self.fail(ctx, error),
                    }
                    self.job = None;
                    self.recent = None;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.fail(ctx, "The study coordinator stopped unexpectedly.".into());
                    self.job = None;
                    self.recent = None;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
    }

    fn fail(&mut self, ctx: &Context, error: String) {
        let mut status = RunStatus::Failed;
        if let Some(run) = &mut self.run {
            run.finish_after_error();
            if let Some(summary) = run.summary {
                status = summary.status;
            }
        }
        self.announce(
            ctx,
            format!("Study {}. {error}", status.label().to_lowercase()),
        );
        self.error = Some(error);
    }

    pub(crate) fn show(&mut self, ctx: &Context, editor: &mut Editor, enabled: bool) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        let title = "Sensitivity and case studies";
        let popup_was_open = egui::Popup::is_any_open(ctx);
        let previous_text_edit = dialog_focus::previous_focus(ctx)
            .filter(|&id| egui::text_edit::TextEditState::load(ctx, id).is_some());
        let text_edit_owned_escape = ctx.text_edit_focused() || previous_text_edit.is_some();
        let escape_pressed = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        let size = ctx.content_rect().size();
        let height = (size.y - 32.0).max(0.0);
        let window = crate::ui_style::tool_window(ctx, title, &mut open)
            .enabled(enabled)
            .resizable(egui::Vec2b::new(true, false))
            .default_width((size.x - 24.0).clamp(120.0, 730.0))
            .default_height(height)
            .min_height(height)
            .max_height(height)
            .min_width(0.0)
            .show(ctx, |ui| self.content(ui, editor));
        let popup_is_open = egui::Popup::is_any_open(ctx);
        let study_popup_closed = self.popup_opened_here && !popup_is_open;
        if !popup_was_open || study_popup_closed {
            self.popup_opened_here = popup_is_open;
        }
        if let Some(window) = window {
            dialog_focus::name_window(ctx, window.response.id, title);
            if enabled
                && !text_edit_owned_escape
                && dialog_focus::window_escape(ctx, window.response.layer_id, popup_was_open)
            {
                open = false;
            } else if enabled
                && escape_pressed
                && (study_popup_closed
                    || (!popup_was_open
                        && previous_text_edit
                            .and_then(|id| ctx.read_response(id))
                            .is_some_and(|response| response.layer_id == window.response.layer_id)))
                && ctx.memory(|mem| mem.focused().is_none())
                && let Some(action) = window.inner
            {
                action.request_focus();
            }
        }
        if !open {
            dialog_focus::restore(ctx, self.focus.opener());
            self.popup_opened_here = false;
        }
        self.open = open;
    }

    fn sync_project(&mut self, editor: &Editor) {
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
            self.fractions = roster.iter().map(|_| QuantityText::default()).collect();
            if self.fractions.len() == 1 {
                self.fractions[0] =
                    QuantityText::from_si(1.0, editor.display(), Quantity::Fraction);
            }
        }
    }

    fn content(&mut self, ui: &mut Ui, editor: &mut Editor) -> egui::Response {
        self.sync_project(editor);
        let running = self.job.is_some();
        let action = ui
            .horizontal_wrapped(|ui| {
                let primary = if running {
                    StudyAction::Cancel
                } else if self
                    .run
                    .as_ref()
                    .is_some_and(|run| run.resume_reason().is_none())
                {
                    StudyAction::Resume
                } else {
                    StudyAction::Run
                };
                let primary_button = self.action_button(ui, editor, primary);
                let open = self.action_button(ui, editor, StudyAction::Open);
                let mut initial = if primary_button.enabled() {
                    primary_button
                } else {
                    open
                };
                if primary == StudyAction::Resume {
                    self.action_button(ui, editor, StudyAction::Run);
                } else if !running && self.run.as_ref().is_some_and(Run::is_ordered) {
                    self.action_button(ui, editor, StudyAction::Resume);
                }
                if self.run.is_some() {
                    let export = self.action_button(ui, editor, StudyAction::Export);
                    if !initial.enabled() && export.enabled() {
                        initial = export;
                    }
                    let format = self.csv_format.unwrap_or_else(|| {
                        if editor.display().decimal().csv_separator() == ';' {
                            SpreadsheetCsvDialect::SemicolonComma
                        } else {
                            SpreadsheetCsvDialect::CommaDot
                        }
                    });
                    let picker = ComboBox::from_id_salt("study_csv_format")
                        .selected_text(format.label())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.csv_format,
                                None,
                                "Follow decimal preference",
                            );
                            for format in [
                                SpreadsheetCsvDialect::CommaDot,
                                SpreadsheetCsvDialect::SemicolonComma,
                            ] {
                                ui.selectable_value(
                                    &mut self.csv_format,
                                    Some(format),
                                    format.label(),
                                );
                            }
                        });
                    name_control(ui, &picker.response, "Study CSV format".into());
                }
                if let Some(run) = &mut self.run {
                    run.plot_picker(ui, editor.display().absolute_pressure());
                }
                self.focus.initial(ui, &initial);
                initial
            })
            .inner;
        ui.separator();
        ScrollArea::vertical()
            .id_salt("study_content")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(crate::symbols::Theme::for_ui(ui).error, error);
                }
                if let Some(job) = &self.job {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if job.cancel.load(Ordering::Relaxed) {
                            "Cancelling…"
                        } else if self.run.as_ref().is_some_and(Run::is_ordered) {
                            "Running ordered continuation…"
                        } else {
                            "Running independent points…"
                        });
                    });
                } else {
                    egui::CollapsingHeader::new("Recent study runs").show(ui, |ui| {
                        self.show_recent(ui, editor.display().absolute_pressure());
                    });
                    self.show_setup(ui, editor);
                }
                if let Some(run) = &mut self.run {
                    run.show(ui, editor, self.job.is_some(), &mut self.error);
                }
            });
        action
    }

    fn show_setup(&mut self, ui: &mut Ui, editor: &mut Editor) {
        if editor.package.is_none() {
            ui.label("Create or open a project to start a study.");
            return;
        }
        egui::CollapsingHeader::new("Study setup")
            .default_open(self.run.is_none())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.property, false, "Flowsheet");
                    ui.selectable_value(&mut self.property, true, "Properties");
                });
                let property = self.property;
                let units = editor.display().absolute_pressure();
                if property {
                    self.property_setup(ui, units);
                } else {
                    self.flowsheet_draft.flowsheet_setup(ui, editor, units);
                }
                let draft = if property {
                    &mut self.property_draft
                } else {
                    &mut self.flowsheet_draft
                };
                let mode = draft.study_mode(property);
                draft.show_plan(ui, mode, (!property).then_some(&*editor), units);
                if let Err(reason) = self.validated_plan(editor) {
                    ui.label(reason);
                }
            });
    }

    fn show_recent(&mut self, ui: &mut Ui, units: UnitDisplay) {
        let recent = self
            .recent
            .get_or_insert_with(|| recent::discover(self.recent_limit));
        let mut selected = None;
        if recent.entries.is_empty() {
            ui.label("No recent study runs.");
        }
        for entry in &recent.entries {
            ui.push_id(&entry.path, |ui| {
                let title = entry.title(units);
                let open = ui.button(&title);
                name_control(
                    ui,
                    &open,
                    format!("Open {title} · {} · {}", entry.details, entry.state),
                );
                if open.clicked() {
                    selected = Some(entry.path.clone());
                }
                ui.label(&entry.details);
                ui.label(&entry.state);
            });
        }
        if recent.has_older && ui.button("Show older study runs").clicked() {
            self.recent_limit += recent::PAGE_SIZE;
            self.recent = None;
            ui.ctx().request_repaint();
        }
        if let Some(path) = selected {
            self.load(&path, ui.ctx());
        }
    }

    fn load(&mut self, path: &Path, ctx: &Context) {
        match Run::load(path) {
            Ok(run) => {
                self.announce(
                    ctx,
                    format!("Saved study opened. {}.", run.status_label(false)),
                );
                self.run = Some(run);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn action_button(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        action: StudyAction,
    ) -> egui::Response {
        let reason = self.disabled_reason(action, editor);
        let response =
            CommandId::Study(action)
                .command()
                .button(ui, action.label(), reason.as_deref());
        if response.clicked() {
            self.execute(action, editor, ui.ctx());
        }
        response
    }

    pub(crate) fn disabled_reason(
        &mut self,
        action: StudyAction,
        editor: &mut Editor,
    ) -> Option<String> {
        self.sync_project(editor);
        if let Some(job) = &self.job {
            match action {
                StudyAction::Cancel if job.cancel.load(Ordering::Relaxed) => {
                    return Some("The study is already cancelling.".into());
                }
                StudyAction::Cancel | StudyAction::Export => {}
                _ => return Some("A study is running.".into()),
            }
        }
        match action {
            StudyAction::Open => None,
            StudyAction::Run => self.validated_plan(editor).err(),
            StudyAction::Cancel => self.job.is_none().then(|| "No study is running.".into()),
            StudyAction::Resume => self.run.as_ref().map_or_else(
                || Some("Open a saved ordered study first.".into()),
                Run::resume_reason,
            ),
            StudyAction::Export => self.run.as_ref().map_or_else(
                || Some("Run a study or open a saved study first.".into()),
                Run::export_reason,
            ),
        }
    }

    pub(crate) fn execute(&mut self, action: StudyAction, editor: &mut Editor, ctx: &Context) {
        if let Some(reason) = self.disabled_reason(action, editor) {
            self.error = Some(reason);
            return;
        }
        match action {
            StudyAction::Open => {
                let mut dialog = rfd::FileDialog::new().add_filter("Study manifest", &["json"]);
                if let Some(root) = root() {
                    dialog = dialog.set_directory(root);
                }
                if let Some(path) = dialog.pick_file() {
                    self.load(&path, ctx);
                }
            }
            StudyAction::Run => {
                self.error = self.start(editor, ctx).err();
                if let Some(error) = &self.error {
                    self.announce(ctx, format!("Study failed to start. {error}"));
                } else {
                    self.announce(ctx, "Study started.");
                }
            }
            StudyAction::Cancel => {
                if let Some(job) = &self.job {
                    job.cancel.store(true, Ordering::Release);
                    self.announce(ctx, "Cancelling study.");
                }
            }
            StudyAction::Resume => {
                if let Some(run) = &mut self.run {
                    match run.resume(ctx) {
                        Ok(job) => {
                            self.job = Some(job);
                            self.error = None;
                            self.announce(ctx, "Study resumed.");
                        }
                        Err(error) => {
                            self.announce(ctx, format!("Study could not resume. {error}"));
                            self.error = Some(error);
                        }
                    }
                }
            }
            StudyAction::Export => {
                if let Some(run) = &self.run {
                    let units = editor.display().absolute_pressure();
                    let decimal = match self.csv_format {
                        None => units.decimal(),
                        Some(SpreadsheetCsvDialect::CommaDot) => DecimalPreference::Dot.resolve(),
                        Some(SpreadsheetCsvDialect::SemicolonComma) => {
                            DecimalPreference::Comma.resolve()
                        }
                    };
                    run.export(units, decimal, &mut self.error);
                }
            }
        }
    }

    fn property_setup(&mut self, ui: &mut Ui, units: UnitDisplay) {
        ui.label("Baseline for TP equilibrium");
        Grid::new("property_study_baseline").show(ui, |ui| {
            for (field, value) in [
                (Field::Temperature, &mut self.temperature),
                (Field::Pressure, &mut self.pressure),
            ] {
                quantity_row(
                    ui,
                    &field.display_label(units),
                    value,
                    units,
                    field.quantity(),
                    false,
                );
            }
            for (id, fraction) in self.roster.iter().zip(&mut self.fractions) {
                quantity_row(
                    ui,
                    &format!("{id} ({})", units.mole_fraction_symbol()),
                    fraction,
                    units,
                    Quantity::Fraction,
                    true,
                );
            }
        });
        let draft = &mut self.property_draft;
        draft.mode(ui);
        ui.menu_button("Add input…", |ui| {
            for field in [Field::Temperature, Field::Pressure] {
                draft.offer_input(ui, Input::Property(field), &field.display_label(units));
            }
        });
        ui.menu_button("Add output…", |ui| {
            for output in [Output::Enthalpy, Output::Entropy, Output::VaporFraction] {
                let label = output_label(&output, None);
                draft.offer_output(
                    ui,
                    output.clone(),
                    &quantity_label(&label, output.quantity(), units),
                );
            }
        });
        draft.bindings(ui, None, units);
    }

    fn draft(&self) -> &Draft {
        if self.property {
            &self.property_draft
        } else {
            &self.flowsheet_draft
        }
    }

    fn validated_plan(&self, editor: &mut Editor) -> Result<Vec<Vec<Option<f64>>>, String> {
        let selection = editor
            .package
            .as_ref()
            .ok_or("Create or open a project first.")?;
        let draft = self.draft();
        if draft.inputs.is_empty() {
            return Err("Add an input to plan the study.".into());
        }
        if draft.outputs.is_empty() {
            return Err("Add at least one output.".into());
        }
        let rows = draft.rows(
            (!self.property).then_some(editor),
            editor.display().absolute_pressure(),
        )?;
        draft.timeout_seconds()?;
        execution::check_selection(selection, self.property)?;
        let package = editor
            .package_cache
            .get(selection)
            .built
            .as_ref()
            .map_err(Clone::clone)?;
        if self.property {
            self.property_baseline(selection)?;
        } else {
            package
                .package()
                .require_flowsheet_equilibrium()
                .map_err(|error| error.to_string())?;
            for output in &draft.outputs {
                if !output_available(editor, output) {
                    return Err(format!(
                        "{} is no longer available. Update the study outputs.",
                        output_label(output, Some(editor))
                    ));
                }
            }
            self.flowsheet_input_values(editor)?;
            if !draft.study_mode(false).is_independent() {
                let project = editor
                    .study_project()
                    .ok_or("Select a property package first.")?;
                flowsheet_project::recycle_study_support(&project)?;
            }
        }
        root().ok_or("The local application storage directory is unavailable.")?;
        Ok(rows)
    }

    fn flowsheet_input_values(&self, editor: &Editor) -> Result<Vec<f64>, String> {
        self.draft()
            .input_keys(editor)
            .into_iter()
            .map(|key| {
                input_value(&editor.fs, key).ok_or_else(|| {
                    format!(
                        "{} is unavailable or owned by another specification.",
                        input_label(key, Some(editor))
                    )
                })
            })
            .collect()
    }

    fn property_baseline(&self, selection: &PackageSelection) -> Result<Baseline, String> {
        let fractions: Vec<_> = self
            .fractions
            .iter()
            .map(|value| {
                value
                    .si()?
                    .ok_or_else(|| "Enter each baseline mole fraction.".to_owned())
            })
            .collect::<Result<_, _>>()?;
        if (fractions.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err("Baseline mole fractions must sum to 1.".into());
        }
        let temperature_k = required(&self.temperature, "Baseline temperature")?;
        let pressure_pa = required(&self.pressure, "Baseline pressure")?;
        if temperature_k <= 0.0 || pressure_pa <= 0.0 {
            return Err("Enter a positive baseline temperature and absolute pressure.".into());
        }
        Ok(Baseline::Property {
            package: selection.clone(),
            fractions,
            temperature_k,
            pressure_pa,
        })
    }

    fn start(&mut self, editor: &mut Editor, ctx: &Context) -> Result<(), String> {
        let rows = self.validated_plan(editor)?;
        let selection = editor
            .package
            .as_ref()
            .ok_or("Select a property package first.")?;
        let draft = self.draft();
        let mut project = None;
        let mode = draft.study_mode(self.property);
        let package = editor
            .package_cache
            .get(selection)
            .built
            .as_ref()
            .map_err(Clone::clone)?;
        let provenance = package.provenance().clone();
        let baseline = if self.property {
            self.property_baseline(selection)?
        } else {
            let package = package.clone();
            let snapshot = editor
                .study_project()
                .ok_or("Select a property package first.")?;
            let input_values = self.flowsheet_input_values(editor)?;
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
            source_project: Some(editor.path.as_ref().map_or_else(
                || "Untitled project".into(),
                |path| path.display().to_string(),
            )),
            provenance,
            inputs: draft
                .input_keys(editor)
                .into_iter()
                .map(|key| Binding {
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
            grid: Some(!draft.explicit),
            timeout_seconds: draft.timeout_seconds()?,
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
    // Keep the selected feed first so the saved plot uses its displayed rate.
    fn feed_grid(&self, editor: &Editor) -> Option<Vec<Input>> {
        let [input] = self.inputs.as_slice() else {
            return None;
        };
        if self.explicit || self.ordered || !matches!(input.key, Input::Unit(_, Field::MolarFlow)) {
            return None;
        }
        let mut keys = vec![input.key];
        for unit in editor.fs.units() {
            if matches!(unit.spec, UnitSpec::ParticleFeed(_)) {
                return None;
            }
            if matches!(unit.spec, UnitSpec::Feed { .. }) {
                let key = Input::Unit(unit.id.0, Field::MolarFlow);
                if key != input.key {
                    keys.push(key);
                }
            }
        }
        ((2..=MAX_INPUTS).contains(&keys.len())
            && keys
                .iter()
                .all(|&key| input_value(&editor.fs, key).is_some_and(|v| v.is_finite() && v > 0.0)))
        .then_some(keys)
    }

    fn input_keys(&self, editor: &Editor) -> Vec<Input> {
        if self.scale_feeds
            && let Some(keys) = self.feed_grid(editor)
        {
            return keys;
        }
        self.inputs.iter().map(|input| input.key).collect()
    }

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

    fn flowsheet_setup(&mut self, ui: &mut Ui, editor: &Editor, units: UnitDisplay) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.ordered, false, "Independent points");
            ui.selectable_value(&mut self.ordered, true, "Ordered continuation");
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
                            self.offer_input(
                                ui,
                                Input::Unit(unit.id.0, field),
                                &field.display_label(units),
                            );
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
                        let label = quantity_label(label, key.quantity(), units);
                        self.offer_output(ui, key, &label);
                    }
                    if let Some(package) = editor.receiving_package(stream.id) {
                        ui.menu_button("Mole fraction", |ui| {
                            for component in &package.components {
                                self.offer_output(
                                    ui,
                                    Output::StreamFraction(id, component.clone()),
                                    &format!("{component} ({})", units.mole_fraction_symbol()),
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
                        self.offer_output(
                            ui,
                            Output::Duty(unit.id.0),
                            &format!("Duty ({})", units.symbol(Quantity::Duty)),
                        );
                        if let Some((_, Some(id))) = unit.spec.reaction_set()
                            && let Some(set) = editor.fs.reactions().sets().get(&id)
                        {
                            let library = editor.fs.reactions().reactions();
                            for &id in &set.reactions {
                                if let Some(reaction) = library.get(&id) {
                                    self.offer_output(
                                        ui,
                                        Output::ReactionExtent(unit.id.0, id.0),
                                        &format!(
                                            "{} extent ({})",
                                            reaction.name,
                                            units.symbol(Quantity::MolarFlow)
                                        ),
                                    );
                                }
                            }
                        }
                    });
                }
            });
        });
        self.bindings(ui, Some(editor), units);
    }

    fn offer_input(&mut self, ui: &mut Ui, key: Input, label: &str) {
        let limit = if self.explicit { MAX_INPUTS } else { 1 };
        if ui
            .add_enabled(
                self.inputs.len() < limit && !self.inputs.iter().any(|input| input.key == key),
                egui::Button::new(label),
            )
            .clicked()
        {
            self.inputs.push(InputDraft {
                key,
                start: QuantityText::default(),
                end: QuantityText::default(),
                cells: (0..self.case_count)
                    .map(|_| QuantityText::default())
                    .collect(),
            });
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

    fn bindings(&mut self, ui: &mut Ui, editor: Option<&Editor>, units: UnitDisplay) {
        let mut remove_input = None;
        for (index, input) in self.inputs.iter().enumerate() {
            let label = display_input_label(input.key, editor, units);
            ui.push_id(("study_input", input.key), |ui| {
                ui.horizontal(|ui| {
                    ui.label(&label);
                    let remove = ui.button("Remove input");
                    name_control(ui, &remove, format!("Remove input {label}"));
                    if remove.clicked() {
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
            let label = quantity_label(&output_label(output, editor), output.quantity(), units);
            ui.push_id(("study_output", index), |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Output  {label}"));
                    let remove = ui.button("Remove output");
                    name_control(ui, &remove, format!("Remove output {label}"));
                    if remove.clicked() {
                        remove_output = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove_output {
            self.outputs.remove(index);
        }
    }

    fn case_rows(&mut self, ui: &mut Ui, editor: Option<&Editor>, units: UnitDisplay) {
        ui.label("Leave a cell blank to use its captured baseline value.");
        let labels: Vec<_> = self
            .inputs
            .iter()
            .map(|input| display_input_label(input.key, editor, units))
            .collect();
        let mut remove_row = None;
        ScrollArea::horizontal()
            .id_salt("case_inputs")
            .show(ui, |ui| {
                Grid::new("study_cases").striped(true).show(ui, |ui| {
                    ui.strong("Case");
                    for label in &labels {
                        ui.strong(label);
                    }
                    ui.label("");
                    ui.end_row();
                    for index in 0..self.case_count {
                        let case = index + 1;
                        ui.label(case.to_string());
                        for (input, label) in self.inputs.iter_mut().zip(&labels) {
                            let cell = &mut input.cells[index];
                            let quantity = input.key.field().quantity();
                            cell.redisplay(units, quantity);
                            let inherited = cell.text.trim().is_empty();
                            let role = if inherited {
                                ValueRole::Default
                            } else {
                                ValueRole::Specified
                            };
                            let response = fields::number_edit(
                                ui,
                                role,
                                TextEdit::singleline(&mut cell.text)
                                    .id_salt(("case_cell", input.key, index))
                                    .hint_text(egui::RichText::new("Baseline").italics())
                                    .desired_width(115.0),
                            );
                            if inherited {
                                fields::describe(
                                    ui,
                                    &response,
                                    role,
                                    Some("Uses the captured baseline"),
                                );
                            }
                            if response.changed() {
                                cell.parse_edit(units, quantity, quantity == Quantity::Fraction);
                            }
                            name_control(ui, &response, format!("Case {case} · {label}"));
                        }
                        ui.push_id(index, |ui| {
                            let remove = ui
                                .add_enabled(self.case_count > 1, egui::Button::new("Remove case"));
                            name_control(ui, &remove, format!("Remove case {case}"));
                            if remove.clicked() {
                                remove_row = Some(index);
                            }
                        });
                        ui.end_row();
                    }
                });
            });
        if let Some(index) = remove_row {
            self.case_count -= 1;
            for input in &mut self.inputs {
                input.cells.remove(index);
            }
        }
        if ui
            .add_enabled(self.case_count < MAX_POINTS, egui::Button::new("Add case"))
            .clicked()
        {
            self.case_count += 1;
            for input in &mut self.inputs {
                input.cells.push(QuantityText::default());
            }
        }
    }

    fn rows(
        &self,
        editor: Option<&Editor>,
        units: UnitDisplay,
    ) -> Result<Vec<Vec<Option<f64>>>, String> {
        match self.inputs.as_slice() {
            [] => Err("Add an input to plan the study.".into()),
            inputs if self.explicit => (0..self.case_count)
                .map(|index| {
                    inputs
                        .iter()
                        .map(|input| {
                            let cell = &input.cells[index];
                            if cell.text.trim().eq_ignore_ascii_case("baseline") {
                                return Ok(None);
                            }
                            cell.si().map_err(|error| {
                                let label = display_input_label(input.key, editor, units);
                                format!("Case {}, {label}. {error}", index + 1)
                            })
                        })
                        .collect()
                })
                .collect(),
            [input] => {
                let start = required(&input.start, "Grid start")?;
                let end = required(&input.end, "Grid end")?;
                let count = self
                    .count
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a whole point count.")?;
                let mut rows = grid(start, end, count)?;
                if self.scale_feeds
                    && let Some(editor) = editor
                    && let Some(keys) = self.feed_grid(editor)
                {
                    let reference = input_value(&editor.fs, keys[0]).unwrap();
                    for row in &mut rows {
                        let k = row[0].unwrap() / reference;
                        if !k.is_normal() || k <= 0.0 {
                            return Err("Proportional feed rates must be positive.".into());
                        }
                        for &key in &keys[1..] {
                            let rate = k * input_value(&editor.fs, key).unwrap();
                            if !rate.is_normal() {
                                return Err(
                                    "A scaled feed rate is outside the numerical range.".into()
                                );
                            }
                            row.push(Some(rate));
                        }
                    }
                }
                Ok(rows)
            }
            _ => Err("Select one input for a linear grid.".into()),
        }
    }

    fn timeout_seconds(&self) -> Result<u64, String> {
        let seconds = self
            .timeout
            .trim()
            .parse()
            .map_err(|_| "Enter a whole timeout in seconds.")?;
        if !(1..=3600).contains(&seconds) {
            return Err("Enter a timeout from 1 to 3600 seconds.".into());
        }
        Ok(seconds)
    }

    fn show_plan(
        &mut self,
        ui: &mut Ui,
        mode: StudyMode,
        editor: Option<&Editor>,
        units: UnitDisplay,
    ) {
        if self.explicit && !self.inputs.is_empty() {
            self.case_rows(ui, editor, units);
        } else if let [input] = self.inputs.as_mut_slice() {
            ui.label(format!(
                "Grid input · {}",
                display_input_label(input.key, editor, units)
            ));
            Grid::new(("study_grid", input.key)).show(ui, |ui| {
                let quantity = input.key.field().quantity();
                quantity_row(
                    ui,
                    "Start",
                    &mut input.start,
                    units,
                    quantity,
                    quantity == Quantity::Fraction,
                );
                quantity_row(
                    ui,
                    "End",
                    &mut input.end,
                    units,
                    quantity,
                    quantity == Quantity::Fraction,
                );
                text_row(ui, "Point count", &mut self.count);
            });
        }
        if let Some(keys) = editor.and_then(|editor| self.feed_grid(editor)) {
            ui.checkbox(&mut self.scale_feeds, format!("Scale all {} feeds proportionally", keys.len()))
                .on_hover_text("Use the selected feed for the grid and keep every other feed in its original ratio. All rates are saved with the study.");
            if self.scale_feeds {
                ui.small(
                    "All feed ratios stay fixed. Clear the box to vary only the selected feed.",
                );
            }
        }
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
        if let Ok(rows) = self.rows(editor, units) {
            ui.label(format!("{} planned points", rows.len()));
        }
    }
}

fn root() -> Option<PathBuf> {
    eframe::storage_dir("thermo-desktop").map(|dir| dir.join("studies"))
}

fn name_control(ui: &Ui, response: &egui::Response, label: String) {
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
}

fn text_row(ui: &mut Ui, label: &str, value: &mut String) {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(115.0))
        .labelled_by(label.id);
    ui.end_row();
}

fn quantity_row(
    ui: &mut Ui,
    label: &str,
    value: &mut QuantityText,
    units: UnitDisplay,
    quantity: Quantity,
    molar: bool,
) {
    value.redisplay(units, quantity);
    let label = ui.label(label);
    let role = if value.text.trim().is_empty() {
        ValueRole::Required
    } else {
        ValueRole::Specified
    };
    let edit = fields::number_edit(
        ui,
        role,
        TextEdit::singleline(&mut value.text).min_size(egui::vec2(115.0, 0.0)),
    )
    .labelled_by(label.id);
    if edit.changed() {
        value.parse_edit(units, quantity, molar);
    }
    ui.end_row();
}

fn required(value: &QuantityText, name: &str) -> Result<f64, String> {
    value
        .si()?
        .ok_or_else(|| format!("Enter a finite number for {name}."))
}

fn display_input_label(input: Input, editor: Option<&Editor>, units: UnitDisplay) -> String {
    quantity_label(&input_label(input, editor), input.field().quantity(), units)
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
                    .receiving_package(stream(*id))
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

#[cfg(test)]
mod tests {
    #[test]
    fn scoped_mixture_outputs_follow_receiving_scope() {
        let (mut ed, local, _) = crate::editor::scoped_mixture(&["methane", "propane"]);
        let key = Output::StreamFraction(local.0, "ethane".into());
        assert!(super::output_available(&ed, &key));
        ed.subflowsheets[0].package = None;
        assert!(!super::output_available(&ed, &key));
    }

    #[test]
    fn proportional_grid_keeps_the_selected_feed_first_and_preserves_ratios() {
        let mut editor = Editor::default();
        editor.load_project(
            flowsheet_project::Project::from_json(include_str!(
                "../../../../examples/stress-tests/condensate-standard.flowsheet.json"
            ))
            .unwrap(),
        );
        let units = editor.display();
        let mut draft = Draft {
            inputs: vec![InputDraft {
                key: Input::Unit(2, Field::MolarFlow),
                start: QuantityText::from_si(5.0, units, Quantity::MolarFlow),
                end: QuantityText::from_si(40.0, units, Quantity::MolarFlow),
                cells: vec![],
            }],
            ..Default::default()
        };
        let rows = draft.rows(Some(&editor), units).unwrap();
        assert_eq!(
            draft.input_keys(&editor),
            [2, 1, 14].map(|id| Input::Unit(id, Field::MolarFlow))
        );
        assert_eq!(rows[0], [Some(5.0), Some(25.0), Some(0.1625)]);
        assert_eq!(rows[4], [Some(40.0), Some(200.0), Some(1.3)]);
        draft.ordered = true;
        assert_eq!(draft.input_keys(&editor).len(), 1);
        assert_eq!(draft.rows(Some(&editor), units).unwrap()[0].len(), 1);
        draft.ordered = false;
        assert_eq!(draft.rows(Some(&editor), units).unwrap(), rows);
        draft.scale_feeds = false;
        assert_eq!(
            draft.input_keys(&editor),
            [Input::Unit(2, Field::MolarFlow)]
        );
        assert_eq!(
            draft.rows(Some(&editor), units).unwrap()[0],
            vec![Some(5.0)]
        );
    }

    use std::sync::{atomic::AtomicBool, mpsc};

    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;

    #[test]
    fn case_drafts_store_si_and_redisplay_using_the_new_units() {
        use crate::units::{DisplayOptions, DisplayUnits, UnitOverride};
        use std::collections::BTreeMap;

        let mut draft = Draft {
            explicit: true,
            ..Default::default()
        };
        let units = UnitDisplay {
            set: DisplayUnits::Si,
            options: DisplayOptions::new(
                &BTreeMap::from([
                    (Quantity::Temperature, UnitOverride::ProcessMetric),
                    (Quantity::Pressure, UnitOverride::BarGauge),
                ]),
                100_000.0,
                DecimalPreference::Comma.resolve(),
                4,
            ),
        }
        .absolute_pressure();
        for (field, text) in [(Field::Temperature, "26,85"), (Field::Pressure, "0,5")] {
            let mut cell = QuantityText::default();
            cell.text = text.into();
            cell.parse_edit(units, field.quantity(), false);
            draft.inputs.push(InputDraft {
                key: Input::Property(field),
                start: QuantityText::default(),
                end: QuantityText::default(),
                cells: vec![cell],
            });
        }
        let values = vec![vec![Some(300.0), Some(50_000.0)]];
        assert_eq!(draft.rows(None, units).unwrap(), values);
        assert_eq!(units.symbol(Quantity::Pressure), "bar(a)");

        let mut editor = Editor::default();
        editor.load_demonstration();
        let feed = editor
            .fs
            .units()
            .find(|unit| unit.kind == flowsheet_core::UnitKind::Feed)
            .unwrap()
            .id;
        let bindings: Vec<_> = draft
            .inputs
            .iter()
            .map(|input| {
                let key = Input::Unit(feed.0, input.key.field());
                Binding {
                    key,
                    label: input_label(key, Some(&editor)),
                }
            })
            .collect();
        apply_row(&mut editor.fs, &bindings, &values[0]).unwrap();
        let temperature = input_value(&editor.fs, bindings[0].key).unwrap();
        assert_eq!(
            units.decimal().format(engineering_units::format_edit_value(
                units.si_to_display(Quantity::Temperature, temperature)
            )),
            "26,85"
        );
        let pressure = input_value(&editor.fs, bindings[1].key).unwrap();
        assert_eq!(pressure, 50_000.0);

        let si = UnitDisplay::from(DisplayUnits::Si);
        for input in &mut draft.inputs {
            input.cells[0].redisplay(si, input.key.field().quantity());
        }
        assert_eq!(draft.inputs[0].cells[0].text, "300");
        assert_eq!(draft.inputs[1].cells[0].text, "50000");
        assert_eq!(draft.rows(None, si).unwrap(), values);
        let field = &mut draft.inputs[0].cells[0];
        field.text = "baseline".into();
        field.parse_edit(si, Quantity::Temperature, false);
        assert_eq!(
            draft.rows(None, si).unwrap(),
            vec![vec![None, Some(50_000.0)]]
        );
    }

    #[test]
    fn study_announces_cancel_and_terminal_status_without_progress_updates() {
        let ctx = Context::default();
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut studies = Studies {
            job: Some(Job {
                receiver,
                cancel: cancel.clone(),
            }),
            ..Default::default()
        };
        studies.announce(&ctx, "Study started.");
        sender.send(Event::Dispatched(0)).unwrap();
        studies.poll(&ctx);
        assert_eq!(studies.announcement(), "Study started.");
        sender.send(Event::Dispatched(1)).unwrap();
        studies.poll(&ctx);
        assert_eq!(studies.announcement(), "Study started.");

        studies.execute(StudyAction::Cancel, &mut Editor::default(), &ctx);
        assert!(cancel.load(Ordering::Acquire));
        sender
            .send(Event::End(Ok(RunSummary {
                status: RunStatus::Cancelled,
                elapsed_ms: None,
                committed_points: Some(0),
            })))
            .unwrap();
        studies.poll(&ctx);
        assert_eq!(studies.announcement(), "Cancelling study.");
        studies.poll(&ctx);
        assert_eq!(studies.announcement(), "Study cancelled.");
    }

    #[test]
    fn running_study_keeps_its_job_and_result_tools_when_scrolled_or_closed() {
        let package = PackageSelection::zero_interactions(
            flowsheet_project::PackageChoice::PengRobinson,
            vec!["methane".into()],
            "study test",
        );
        let manifest = Arc::new(Manifest {
            version: 1,
            captured_at: 0,
            source_project: None,
            provenance: package.provenance().unwrap(),
            baseline: Baseline::Property {
                package,
                fractions: vec![1.0],
                temperature_k: 300.0,
                pressure_pa: 100_000.0,
            },
            inputs: vec![Binding {
                key: Input::Property(Field::Temperature),
                label: "Temperature (K)".into(),
            }],
            outputs: vec![Binding {
                key: Output::Enthalpy,
                label: "Molar enthalpy (J/mol)".into(),
            }],
            rows: vec![vec![None]; MAX_POINTS],
            grid: None,
            timeout_seconds: 30,
            workers: 1,
            mode: StudyMode::Independent,
        });
        let (_sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut studies = Studies {
            job: Some(Job {
                receiver,
                cancel: cancel.clone(),
            }),
            run: Some(Run::new(manifest, None)),
            ..Default::default()
        };
        studies.open(true, None);
        let mut h = Harness::builder()
            .with_pixels_per_point(2.0)
            .with_size(egui::vec2(450.0, 245.0))
            .build_ui_state(
                |ui, (studies, editor)| studies.show(ui.ctx(), editor, true),
                (studies, Editor::default()),
            );
        let cancel_rect = h.get_by_label("Cancel study").rect();
        let plot_rect = h.get_by_label("Output to plot").rect();
        assert!(h.ctx.content_rect().contains_rect(cancel_rect));
        assert!(h.ctx.content_rect().contains_rect(plot_rect));
        let last = "Point 100, status: Pending";
        let before = h.get_by_label(last).rect();
        let body = h.get_by_label("Study results").rect().center();
        h.event(egui::Event::PointerMoved(body));
        h.step();
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, -1600.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(12);
        assert!(h.get_by_label(last).rect().top() < before.top());
        assert_eq!(h.get_by_label("Cancel study").rect(), cancel_rect);
        assert_eq!(h.get_by_label("Output to plot").rect(), plot_rect);

        h.get_by_label("Close window").click_accesskit();
        h.run_steps(3);
        assert!(!h.state().0.open);
        assert!(!cancel.load(Ordering::Acquire));
        h.state_mut().0.open(true, None);
        h.run_steps(3);
        assert!(h.get_by_label("Cancel study").is_focused());
    }
}
