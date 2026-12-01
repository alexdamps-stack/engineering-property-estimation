//! Application shell following the main-window layout of
//! `docs/flowsheet-and-ui.md`, section 3: menu and toolbar, palette, canvas,
//! properties panel, bottom panel (messages and stream table), status bar,
//! plus the new-project and unsaved-changes dialogs.

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{
    self, Id, Key, KeyboardShortcut, Modifiers, Panel, Response, RichText, ScrollArea, Sense,
    Stroke, Ui, ViewportCommand, accesskit::Role, vec2,
};
use flowsheet_core::{CalculationStatus, PaletteCategory, UnitKind};
use flowsheet_project::{CubicVariantChoice, PackageChoice, PackageSelection, format_utc};

use crate::canvas;
use crate::canvas_dialog::CanvasDialog;
use crate::component_dialog::{ComponentDialog, component_checkboxes};
use crate::dropdown::dropdown;
use crate::editor::{Editor, ItemStatus, Selection, SolveBlocker};
use crate::inventory_control;
use crate::menu_bar::{self, Menu};
use crate::panels::{self, BottomTab, ProjectAction};
use crate::stream_overlay::StreamOverlay;
use crate::symbols::{Theme, draw_palette_unit};
use crate::ui_style;
use crate::units::{DisplayUnits, DisplayUnitsExt};
use crate::workspace_layout::WorkspaceLayout;

/// File-name suffix proposed for project files.
pub const PROJECT_SUFFIX: &str = ".flowsheet.json";

/// Interaction note recorded when a project is created in the dialog. The
/// dialog offers no interaction data, so the choice is explicit.
pub const DIALOG_INTERACTIONS: &str = "explicit synthetic zero-kij approximation selected in the desktop New project dialog; not measured mixture accuracy";

/// New-project dialog state (proposal section 4.1, step 1).
#[derive(Debug, Clone)]
pub struct NewProjectDialog {
    /// Available components and whether each is selected, in database order.
    pub components: Vec<(String, bool)>,
    pub variant: PackageChoice,
    pub ph_minimum_temperature_k: f64,
    pub ph_maximum_temperature_k: f64,
    pub error: Option<String>,
}

impl NewProjectDialog {
    fn open() -> Self {
        let variant = PackageChoice::PengRobinsonBostonMathias;
        let mut dialog = Self {
            components: Vec::new(),
            variant,
            ph_minimum_temperature_k: 0.0,
            ph_maximum_temperature_k: 0.0,
            error: None,
        };
        dialog.select_model(variant);
        dialog
    }

    fn select_model(&mut self, variant: PackageChoice) {
        self.variant = variant;
        [self.ph_minimum_temperature_k, self.ph_maximum_temperature_k] =
            variant.temperature_range();
        self.error = None;
        match PackageSelection::available_components_for(variant) {
            Ok(ids) => {
                self.components = ids
                    .into_iter()
                    .map(|id| {
                        let selected = self
                            .components
                            .iter()
                            .any(|(previous, on)| *on && *previous == id);
                        (id, selected)
                    })
                    .collect();
            }
            Err(error) => {
                self.components.clear();
                self.error = Some(error.to_string());
            }
        }
    }

    /// The selection the dialog would create.
    pub fn selection(&self) -> PackageSelection {
        let mut s = PackageSelection::default_for(
            self.variant,
            self.components
                .iter()
                .filter(|(_, on)| *on)
                .map(|(id, _)| id.clone())
                .collect(),
            DIALOG_INTERACTIONS,
        );
        s.ph_minimum_temperature_k = self.ph_minimum_temperature_k;
        s.ph_maximum_temperature_k = self.ph_maximum_temperature_k;
        s
    }
}

/// An action that replaces or closes the project and therefore asks about
/// unsaved changes first.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    NewProject,
    Open,
    Demonstration,
    RecycleDemonstration,
    Close,
}

/// The thermo-desktop application.
#[derive(Default)]
pub struct FlowsheetApp {
    editor: Editor,
    bottom_tab: BottomTab,
    diagnostic_notice: Option<panels::Message>,
    new_project: Option<NewProjectDialog>,
    component_dialog: Option<ComponentDialog>,
    confirm: Option<Pending>,
    canvas_dialog: Option<CanvasDialog>,
    allow_close: bool,
    inventory_control_open: bool,
    title: String,
    /// Palette categories toggled away from [`palette_open_by_default`].
    palette_toggled: BTreeSet<PaletteCategory>,
    workspace_layout: WorkspaceLayout,
    stream_overlay: StreamOverlay,
}

impl FlowsheetApp {
    /// Starts with the demonstration flowsheet loaded.
    pub fn with_demonstration() -> Self {
        let mut app = Self::default();
        app.editor.load_demonstration();
        app
    }

    /// Starts with the A10 recycle demonstration loaded.
    pub fn with_recycle_demonstration() -> Self {
        let mut app = Self::default();
        app.editor
            .load_project(flowsheet_project::recycle_demonstration(
                CubicVariantChoice::PengRobinsonBostonMathias,
            ));
        app
    }

    /// Starts with a project file opened; failures are shown in the status line.
    pub fn with_file(path: PathBuf) -> Self {
        let mut app = Self::default();
        if let Err(e) = app.editor.open_path(&path) {
            app.editor.status = Some(e);
        }
        app
    }

    /// Restores application-wide panel preferences from the desktop storage.
    pub fn with_saved_workspace_layout(mut self, storage: Option<&dyn eframe::Storage>) -> Self {
        self.workspace_layout = WorkspaceLayout::load(storage);
        self
    }

    /// Editor state (for tests and embedding).
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Mutable editor state (for tests and embedding).
    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// The open new-project dialog, if any (for tests).
    pub fn new_project_dialog(&mut self) -> Option<&mut NewProjectDialog> {
        self.new_project.as_mut()
    }

    fn request(&mut self, action: Pending) {
        if self.editor.is_modified() {
            self.confirm = Some(action);
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Pending) {
        match action {
            Pending::NewProject => self.new_project = Some(NewProjectDialog::open()),
            Pending::Demonstration => self.editor.load_demonstration(),
            Pending::RecycleDemonstration => {
                self.editor
                    .load_project(flowsheet_project::recycle_demonstration(
                        CubicVariantChoice::PengRobinsonBostonMathias,
                    ))
            }
            Pending::Open => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Flowsheet project", &["json"])
                    .pick_file()
                    && let Err(e) = self.editor.open_path(&path)
                {
                    self.editor.status = Some(e);
                }
            }
            Pending::Close => self.allow_close = true,
        }
    }

    /// Saves to the current file, or asks for one. Returns `true` if saved.
    fn save(&mut self, choose: bool) -> bool {
        let ed = &mut self.editor;
        if ed.package.is_none() {
            ed.status = Some("Create a project with a property package before saving.".into());
            return false;
        }
        let path = match (&ed.path, choose) {
            (Some(p), false) => Some(p.clone()),
            _ => rfd::FileDialog::new()
                .add_filter("Flowsheet project", &["json"])
                .set_file_name(format!("project{PROJECT_SUFFIX}"))
                .save_file(),
        };
        let Some(path) = path else {
            return false;
        };
        match ed.save_to(&path) {
            Ok(()) => true,
            Err(e) => {
                ed.status = Some(e);
                false
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Leave keyboard input available to the active dialog.
        if self.dialog_open() {
            return;
        }

        let shortcut = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save(true);
        } else if shortcut(Modifiers::COMMAND, Key::S) {
            self.save(false);
        }
        if shortcut(Modifiers::COMMAND, Key::O) {
            self.request(Pending::Open);
        }
        if !self.dialog_open() && shortcut(Modifiers::COMMAND, Key::N) {
            self.request(Pending::NewProject);
        }
        // Open and New can show a dialog in this frame.
        if !self.dialog_open()
            && !ctx.egui_wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(Key::F5))
        {
            self.editor.start_solve(Some(ctx.clone()));
        }
    }

    /// Whether a modal dialog is open.
    fn dialog_open(&self) -> bool {
        self.confirm.is_some()
            || self.new_project.is_some()
            || self
                .component_dialog
                .as_ref()
                .is_some_and(ComponentDialog::is_open)
            || self
                .canvas_dialog
                .as_ref()
                .is_some_and(CanvasDialog::is_open)
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .editor
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(
                || "Untitled".to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        let marker = if self.editor.is_modified() {
            " •"
        } else {
            ""
        };
        let title = format!("{name}{marker} — Property Estimation Flowsheet");
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

impl eframe::App for FlowsheetApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        ui_style::install(ui);
        let ctx = ui.ctx().clone();
        self.editor.poll_solve();
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.canvas_dialog = None;
            self.component_dialog = None;
            if self.editor.is_modified() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.confirm = Some(Pending::Close);
            } else {
                self.editor.cancel_solve();
            }
        }
        self.shortcuts(&ctx);
        let cancel_solve_on_escape = self.editor.is_solving()
            && ctx.input(|i| i.key_pressed(Key::Escape))
            && !self.dialog_open()
            && !ctx.egui_wants_keyboard_input();
        self.update_title(&ctx);

        Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        let dialog_open = self.dialog_open();
        let mut overlay = self.stream_overlay.data(&mut self.editor);
        if let Some(data) = &overlay
            && Panel::top("stream_overlay")
                .show(ui, |ui| data.legend(ui, &self.editor, dialog_open))
                .inner
        {
            self.stream_overlay = StreamOverlay::Drafting;
            overlay = None;
            ui.ctx().request_repaint();
        }
        Panel::bottom("status_bar").show(ui, |ui| status_bar(ui, &mut self.editor));
        let tab = &mut self.bottom_tab;
        let toggled = &mut self.palette_toggled;
        let ed = &mut self.editor;
        let items = if self.workspace_layout.results.visible || self.diagnostic_notice.is_some() {
            panels::messages_of(ed)
        } else {
            Vec::new()
        };
        if self.diagnostic_notice.as_ref().is_some_and(|notice| {
            notice.unit.map(Selection::Unit) != ed.selection || !items.contains(notice)
        }) {
            self.diagnostic_notice = None;
        }
        let mut activated = None;
        self.workspace_layout.show_results(ui, |ui| {
            activated = panels::bottom_panel(ui, ed, tab, &items)
        });
        let target_unit = activated.as_ref().and_then(|message| message.unit);
        if let Some(unit) = target_unit {
            ed.selection = Some(Selection::Unit(unit));
            self.workspace_layout.inspector.visible = true;
            self.diagnostic_notice = None;
        }
        self.workspace_layout
            .show_palette(ui, |ui| palette(ui, ed, toggled));
        let mut project_action = None;
        self.workspace_layout
            .show_inspector(ui, |ui, width_limited| {
                project_action = panels::properties(
                    ui,
                    ed,
                    width_limited,
                    activated.as_ref(),
                    &mut self.diagnostic_notice,
                );
            });
        // Let the menu bar, Units or Model consume Escape before it can cancel a solve.
        if cancel_solve_on_escape && ctx.input(|i| i.key_pressed(Key::Escape)) {
            ed.cancel_solve();
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            canvas::show_revealing(ui, ed, dialog_open, target_unit, overlay.as_ref());
        });
        match project_action {
            Some(ProjectAction::New) => self.request(Pending::NewProject),
            Some(ProjectAction::EditComponents(trigger)) => {
                if let Some(package) = &self.editor.package {
                    self.component_dialog = Some(ComponentDialog::new(package, trigger));
                }
            }
            None => {}
        }

        self.new_project_window(&ctx);
        self.confirm_window(&ctx);
        if let Some(dialog) = &mut self.component_dialog
            && dialog.show(&ctx, &mut self.editor)
        {
            self.component_dialog = None;
        }
        if let Some(dialog) = &mut self.canvas_dialog
            && dialog.show(&ctx, &mut self.editor)
        {
            self.canvas_dialog = None;
        }
        if self.inventory_control_open
            && !self.dialog_open()
            && !self.allow_close
            && !ctx.input(|i| i.viewport().close_requested())
        {
            inventory_control::show(&ctx, &mut self.inventory_control_open, &mut self.editor);
        }

        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        // Automatic recalculation waits until no pointer drag is in progress,
        // so dragging a value does not start a solve per frame.
        if self.component_dialog.is_none()
            && !ctx.input(|i| i.pointer.any_down())
            && ctx.dragged_id().is_none()
        {
            self.editor.auto_solve_if_due(Some(ctx.clone()));
        }
        if self.editor.is_solving() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.workspace_layout.save(storage);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl FlowsheetApp {
    fn menu_bar(&mut self, ui: &mut Ui) {
        menu_bar::show(ui, !self.dialog_open(), |ui, menu, trigger| match menu {
            Menu::File => {
                if menu_bar::command(ui, "New project…  (Ctrl+N)") {
                    self.request(Pending::NewProject);
                }
                if menu_bar::command(ui, "Open…  (Ctrl+O)") {
                    self.request(Pending::Open);
                }
                if menu_bar::command(ui, "Save  (Ctrl+S)") {
                    self.save(false);
                }
                if menu_bar::command(ui, "Save as…  (Ctrl+Shift+S)") {
                    self.save(true);
                }
                ui.separator();
                if menu_bar::command(ui, "Load demonstration") {
                    self.request(Pending::Demonstration);
                }
                if menu_bar::command(ui, "Load recycle demonstration") {
                    self.request(Pending::RecycleDemonstration);
                }
                ui.separator();
                if menu_bar::command(ui, "Exit") {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Menu::Flowsheet => {
                let solve = solve_button(ui, &mut self.editor, "Solve  (F5)");
                if menu_bar::item(ui, &solve, Role::MenuItem) {
                    self.editor.start_solve(Some(ui.ctx().clone()));
                }
                let cancel =
                    ui.add_enabled(self.editor.is_solving(), egui::Button::new("Cancel  (Esc)"));
                if menu_bar::item(ui, &cancel, Role::MenuItem) {
                    self.editor.cancel_solve();
                }
                let auto = ui.checkbox(&mut self.editor.auto_solve, "Auto-solve after edits");
                menu_bar::item(ui, &auto, Role::MenuItemCheckBox);
                let inventory = ui.add_enabled(
                    self.editor.package.is_some(),
                    egui::Button::new("PI inventory study…"),
                );
                if menu_bar::item(ui, &inventory, Role::MenuItem) {
                    self.inventory_control_open = true;
                }
                ui.separator();
                if menu_bar::command(ui, "Equipment and streams…") {
                    self.canvas_dialog = Some(CanvasDialog::select(trigger));
                }
                if menu_bar::command(ui, "Connect…") {
                    self.canvas_dialog = Some(CanvasDialog::connect(trigger));
                }
            }
            Menu::View => {
                if menu_bar::command(ui, "Fit view") {
                    self.editor.fit_requested = true;
                }
                if menu_bar::command(ui, "Copy stream table (tab-separated)") {
                    let tsv = panels::stream_table_tsv(&mut self.editor);
                    ui.ctx().copy_text(tsv);
                    self.editor.status = Some("Stream table copied as tab-separated text.".into());
                }
                ui.separator();
                ui.label("Stream overlay");
                for mode in StreamOverlay::ALL {
                    let response = ui.radio(self.stream_overlay == mode, mode.menu_label());
                    if menu_bar::item(ui, &response, Role::MenuItemRadio) {
                        self.stream_overlay = mode;
                    }
                }
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("New")
                .on_hover_text("New project: choose components and package (Ctrl+N)")
                .clicked()
            {
                self.request(Pending::NewProject);
            }
            if ui
                .button("Open")
                .on_hover_text("Open a project file (Ctrl+O)")
                .clicked()
            {
                self.request(Pending::Open);
            }
            if ui
                .button("Save")
                .on_hover_text("Save the project (Ctrl+S)")
                .clicked()
            {
                self.save(false);
            }
            if ui
                .button("Demonstration")
                .on_hover_text("Mix two gas streams, cool, reduce pressure, separate phases")
                .clicked()
            {
                self.request(Pending::Demonstration);
            }
            ui.separator();
            let ed = &mut self.editor;
            if solve_button(ui, ed, "Solve (F5)").clicked() {
                ed.start_solve(Some(ui.ctx().clone()));
            }
            if ui
                .add_enabled(ed.is_solving(), egui::Button::new("Cancel"))
                .on_hover_text("Stop the calculation; results stay as they were (Esc)")
                .clicked()
            {
                ed.cancel_solve();
            }
            ui.checkbox(&mut ed.auto_solve, "Auto-solve")
                .on_hover_text("Recalculate after each completed edit");
            if let Some((done, total, iteration)) = ed.solve_progress() {
                ui.add(egui::Spinner::new());
                ui.label(format!("Solving… {done}/{total} units"));
                if iteration > 0 {
                    ui.label(format!("Recycle iteration {iteration}"));
                }
            }
            ui.separator();
            if ui.button("Fit view").clicked() {
                ed.fit_requested = true;
            }
            ui.label(RichText::new(format!("{:.0} %", ed.viewport.zoom * 100.0)).weak());
            ui.checkbox(&mut self.workspace_layout.inspector.visible, "Inspector")
                .on_hover_text("Show or hide the properties inspector");
            ui.checkbox(&mut self.workspace_layout.palette.visible, "Palette")
                .on_hover_text("Show or hide the unit operation palette");
            ui.checkbox(&mut self.workspace_layout.results.visible, "Results")
                .on_hover_text("Show or hide messages and the stream table");
            ui.separator();
            let units_label = "Units:";
            let units_width = crate::dropdown::inline_width(ui, units_label, ed.units.label());
            ui.allocate_ui_with_layout(
                vec2(units_width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    if let Some(units) = dropdown(
                        ui,
                        "display_units",
                        units_label,
                        ed.units,
                        DisplayUnits::label,
                        DisplayUnits::ALL.into_iter().map(|units| (units, None)),
                    ) {
                        ed.units = units;
                    }
                },
            );
        });
    }

    fn new_project_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.new_project else {
            return;
        };
        let mut create = None;
        let mut close = false;
        let response = egui::Modal::new(Id::unique("new_project")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("New project");
            ui.add_space(4.0);
            ui.strong("Property package");
            let mut variant = dialog.variant;
            ui.horizontal_wrapped(|ui| {
                for v in PackageChoice::ALL {
                    ui.radio_value(&mut variant, v, v.label());
                }
            });
            if variant != dialog.variant {
                dialog.select_model(variant);
            }
            ui.add_space(6.0);
            ui.strong("Components");
            ui.label(
                RichText::new("Order of selection is the database order shown here.")
                    .small()
                    .weak(),
            );
            component_checkboxes(ui, dialog.components.iter_mut().map(|(id, on)| (id.as_str(), on, true)));
            ui.add_space(6.0);
            let interactions = match variant {
                PackageChoice::Gerg2008 => "Embedded GERG-2008 interactions. Flash pressure range: 0.1–10 MPa.",
                PackageChoice::EosCg2021 => "CO₂ and normal hydrogen, single gas phase. Pressure range 0.1–2 MPa.",
                PackageChoice::NrtlIdealGas => "Embedded methanol–water interactions. Ideal-gas vapor. Flash pressure range: 100–500,000 Pa.",
                _ => "Binary interactions: all kij = 0, recorded as a synthetic approximation.",
            };
            ui.label(RichText::new(interactions).small());
            let [minimum, maximum] = variant.temperature_range();
            ui.horizontal(|ui| {
                ui.label("PH search interval");
                ui.add(
                    egui::DragValue::new(&mut dialog.ph_minimum_temperature_k)
                        .range(minimum..=maximum)
                        .suffix(" K"),
                );
                ui.label("to");
                ui.add(
                    egui::DragValue::new(&mut dialog.ph_maximum_temperature_k)
                        .range(minimum..=maximum)
                        .suffix(" K"),
                );
            });
            if let Some(e) = &dialog.error {
                ui.colored_label(Theme::from_visuals(ui.visuals()).error, e);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let any = dialog.components.iter().any(|(_, on)| *on);
                if ui.add_enabled(any, egui::Button::new("Create")).clicked() {
                    let selection = dialog.selection();
                    match selection.build() {
                        Ok(_) => create = Some(selection),
                        Err(e) => dialog.error = Some(e.to_string()),
                    }
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if let Some(selection) = create {
            self.editor.new_project(selection);
            self.new_project = None;
        } else if close || response.should_close() {
            self.new_project = None;
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let mut choice = None;
        let response = egui::Modal::new(Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Unsaved changes");
            ui.label("The project has changes that are not saved. Save them first?");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    choice = Some(0);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                self.confirm = None;
                if self.save(false) {
                    self.perform(action);
                }
            }
            Some(1) => {
                self.confirm = None;
                self.perform(action);
            }
            Some(_) => self.confirm = None,
            None if response.should_close() => self.confirm = None,
            None => {}
        }
    }
}

fn solve_button(ui: &mut Ui, ed: &mut Editor, label: &str) -> Response {
    let blocker = ed.solve_blocker();
    let solve = ui.add_enabled(blocker.is_none(), egui::Button::new(label));
    match blocker {
        Some(SolveBlocker::Running) => solve.on_disabled_hover_text("A calculation is running."),
        Some(SolveBlocker::Prerequisite(reason)) => solve.on_disabled_hover_text(reason),
        None => solve.on_hover_text("Calculate the flowsheet in the background"),
    }
}

fn status_bar(ui: &mut Ui, ed: &mut Editor) {
    let fps = ed.fingerprints();
    let issues = ed.input_issues();
    let theme = Theme::from_visuals(ui.visuals());
    let counts = ed
        .unit_statuses(&fps, &issues)
        .fold([0usize; 4], |mut c, (_, status)| {
            match status {
                ItemStatus::Solved => c[0] += 1,
                ItemStatus::Warning => c[1] += 1,
                ItemStatus::Failed => c[2] += 1,
                ItemStatus::Stale => c[3] += 1,
                _ => {}
            }
            c
        });
    ui.horizontal(|ui| {
        match &ed.package {
            Some(p) => {
                let data = ed
                    .package_cache
                    .get(p)
                    .provenance
                    .as_ref()
                    .map_or_else(|| "data ?".to_string(), |v| format!("data {}", v.data_version));
                ui.label(
                    RichText::new(format!(
                        "Package: {} · {} components · {data}",
                        p.variant.label(),
                        p.components.len()
                    ))
                    .small(),
                )
                .on_hover_text(&p.interaction_source);
            }
            None => {
                ui.label(RichText::new("Package: none — File > New project").weak());
            }
        }
        ui.separator();
        if let Some((done, total, iteration)) = ed.solve_progress() {
            ui.label(format!("Solving {done}/{total}…"));
            if iteration > 0 { ui.label(format!("Recycle iteration {iteration}")); }
        } else if counts[2] > 0 || ed.failure.is_some() {
            ui.colored_label(theme.error, "✖ Last solve failed — see Messages");
        } else if ed.results.is_some() && ed.result_values().is_none() {
            ui.label(RichText::new("Stale: project components changed").italics());
        } else if let Some(r) = &ed.results {
            let when = format_utc(r.solved_at_unix_s);
            if counts[3] > 0 {
                ui.label(
                    RichText::new(format!("Stale: {} unit(s) changed since {when}", counts[3]))
                        .italics(),
                );
            } else {
                ui.label(format!("Solved {when}"));
            }
        } else {
            ui.label(RichText::new("Not solved").weak());
        }
        ui.separator();
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "{} units, {} streams · {} solved, {} warning, {} failed, {} stale · {} open item(s)",
                    ed.fs.units().count(),
                    ed.fs.streams().count(),
                    counts[0],
                    counts[1],
                    counts[2],
                    counts[3],
                    ed.fs.recycle_diagnostics().len() + issues.len()
                ))
                .small()
                .weak(),
            )
            .truncate(),
        );
    });
}

/// Whether a palette category is open when the application starts: the
/// categories holding the calculated A8 units. The others open on click.
pub fn palette_open_by_default(category: PaletteCategory) -> bool {
    matches!(
        category,
        PaletteCategory::Streams
            | PaletteCategory::MixingSplitting
            | PaletteCategory::Separators
            | PaletteCategory::HeatTransfer
            | PaletteCategory::PressureChange
    )
}

impl FlowsheetApp {
    /// Whether a palette category is expanded.
    pub fn palette_category_open(&self, category: PaletteCategory) -> bool {
        palette_open_by_default(category) != self.palette_toggled.contains(&category)
    }

    /// Expands or collapses a palette category.
    pub fn set_palette_category_open(&mut self, category: PaletteCategory, open: bool) {
        if open == palette_open_by_default(category) {
            self.palette_toggled.remove(&category);
        } else {
            self.palette_toggled.insert(category);
        }
    }
}

fn palette(ui: &mut Ui, ed: &mut Editor, toggled: &mut BTreeSet<PaletteCategory>) {
    ScrollArea::both()
        .auto_shrink([false, true])
        .show(ui, |ui| palette_items(ui, ed, toggled));
}

fn palette_items(ui: &mut Ui, ed: &mut Editor, toggled: &mut BTreeSet<PaletteCategory>) {
    ui.add_space(ui_style::PANEL_TOP_SPACE);
    ui.heading(RichText::new("Unit operations").strong());
    ui.label(
        RichText::new("Grey items are drawn only: not calculated yet.")
            .small()
            .weak(),
    );
    ui.add_space(ui_style::PANEL_TOP_SPACE);
    ui.visuals_mut().collapsing_header_frame = true;
    ui.spacing_mut().indent = 2.0 * ui.spacing().item_spacing.x;
    // Keep the full project registry available to load and display saved units.
    for category in PaletteCategory::ALL
        .into_iter()
        .filter(|&category| category != PaletteCategory::Solids)
    {
        let open = palette_open_by_default(category) != toggled.contains(&category);
        let kinds: Vec<UnitKind> = category
            .kinds()
            .filter(|kind| !matches!(kind, UnitKind::Multiplier | UnitKind::Selector))
            .collect();
        let calculated = kinds.iter().filter(|k| k.calculation_planned()).count();
        let response = egui::CollapsingHeader::new(RichText::new(category.label()).strong())
            .id_salt(("palette", category))
            .open(Some(open))
            .show(ui, |ui| {
                for kind in &kinds {
                    palette_item(ui, ed, *kind);
                }
            });
        let header = response.header_response.on_hover_text(format!(
            "{} of {} calculated",
            calculated,
            kinds.len()
        ));
        if header.clicked() && !toggled.remove(&category) {
            toggled.insert(category);
        }
    }
    ui.add_space(ui_style::SECTION_SPACE);
    ui.separator();
    ui.label(
        RichText::new(
            "Dashed lines are energy streams (W, + in flow direction).\n\
             Drag from an outlet to an inlet to connect.\n\
             Drag blocks to move them.\n\
             Drag the background or scroll to pan; Ctrl+scroll to zoom.\n\
             Del removes the selection. F5 solves.",
        )
        .small()
        .weak(),
    );
}

/// One palette entry. Kinds without a calculation are drawn in the weak
/// text colour, and their hover text gives the reason and sub-issue.
fn palette_item(ui: &mut Ui, ed: &mut Editor, kind: UnitKind) {
    const ICON_HEIGHT: f32 = 30.0;
    const MIN_LABEL_WIDTH: f32 = 72.0;

    let drawn_only = match kind.calculation_status() {
        CalculationStatus::Calculated => None,
        CalculationStatus::DrawnOnly(reason) => Some(reason),
    };
    let padding = ui.spacing().button_padding;
    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width();
    let icon_width = (width - 2.0 * padding.x - gap - MIN_LABEL_WIDTH).clamp(28.0, 44.0);
    let label_x = padding.x + icon_width + gap;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout(
        kind.label().to_string(),
        font,
        egui::Color32::PLACEHOLDER,
        (width - label_x - padding.x).max(1.0),
    );
    // Keep the first line on the same baseline next to every preview.
    // Wrapped lines extend the row below it.
    let line_height = ui.text_style_height(&egui::TextStyle::Body);
    let label_y = padding.y + (ICON_HEIGHT - line_height).max(0.0) / 2.0;
    let height = (label_y + galley.size().y + padding.y).max(ICON_HEIGHT + 2.0 * padding.y);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 4, visuals.weak_bg_fill);
    }
    Theme::from_visuals(ui.visuals()).focus_outline(ui, &response, 0.0);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let color = if drawn_only.is_some() {
        ui.visuals().weak_text_color()
    } else {
        visuals.text_color()
    };
    let icon_area = egui::Rect::from_min_size(rect.min + padding, vec2(icon_width, ICON_HEIGHT));
    draw_palette_unit(ui.painter(), kind, icon_area, Stroke::new(1.2, color));
    ui.painter()
        .galley(rect.min + vec2(label_x, label_y), galley, color);
    let label = kind.label();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let hover = match drawn_only {
        None => format!("Place a {}", kind.label().to_lowercase()),
        Some(reason) => {
            let issue = kind
                .issue()
                .map_or_else(String::new, |n| format!(" (#{n})"));
            format!(
                "Place a {} — drawn only: it {reason}{issue}. A flowsheet containing it cannot be solved yet.",
                kind.label().to_lowercase()
            )
        }
    };
    if response.on_hover_text(hover).clicked() {
        let hint = ed
            .content_bounds()
            .map(|b| egui::pos2(b.right() + 100.0, b.center().y))
            .unwrap_or(egui::Pos2::ZERO);
        ed.add_unit_near(kind, hint);
    }
}
