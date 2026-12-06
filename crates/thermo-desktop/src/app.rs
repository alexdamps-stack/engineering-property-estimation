//! Application shell following the main-window layout of
//! `docs/flowsheet-and-ui.md`, section 3: menu and toolbar, palette, canvas,
//! properties panel, bottom panel (messages and stream table), status bar,
//! plus the new-project and unsaved-changes dialogs.

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{
    self, Id, Key, Modifiers, Panel, Response, RichText, ScrollArea, Sense, Stroke, Ui,
    ViewportCommand, accesskit::Role, vec2,
};
use flowsheet_core::{CalculationStatus, PaletteCategory, UnitId, UnitKind};
use flowsheet_project::{CubicVariantChoice, Currency, PackageSelection, format_utc};

use crate::canvas;
use crate::canvas_dialog::CanvasDialog;
use crate::component_editor::ComponentEditor;
use crate::editor::{Editor, Selection, SolveBlocker};
use crate::inventory_control;
use crate::menu_bar::{self, Menu};
use crate::model_editor::ModelEditor;
use crate::panels::{self, BottomTab, ProjectAction};
use crate::preferences::{self, Preferences, PreferencesWindow};
use crate::project_setup::ProjectSetup;
use crate::property_analysis::PropertyAnalysis;
use crate::stream_overlay::StreamOverlay;
use crate::symbols::{Theme, draw_palette_unit};
use crate::ui_style;
use crate::units::DisplayUnitsExt;
use crate::workspace_layout::WorkspaceLayout;

pub(crate) mod commands;
use commands::{CommandDialog, CommandId, Workbench};

/// File-name suffix proposed for project files.
pub const PROJECT_SUFFIX: &str = ".flowsheet.json";

/// Interaction note recorded when a project is created in the dialog. The
/// dialog offers no interaction data, so the choice is explicit.
pub const DIALOG_INTERACTIONS: &str = "explicit synthetic zero-kij approximation selected in the desktop New project dialog; not measured mixture accuracy";

/// An action that replaces or closes the project and therefore asks about
/// unsaved changes first.
#[derive(Debug, Clone)]
enum Pending {
    CreateProject(PackageSelection),
    Open,
    Close,
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
enum WorkspaceTab {
    #[default]
    Flowsheet,
    Properties,
}

impl WorkspaceTab {
    fn label(self) -> &'static str {
        match self {
            Self::Flowsheet => "Flowsheet",
            Self::Properties => "Properties",
        }
    }
}

/// The thermo-desktop application.
#[derive(Default)]
pub struct FlowsheetApp {
    editor: Editor,
    bottom_tab: BottomTab,
    focus_messages: bool,
    diagnostic_notice: Option<panels::Message>,
    reveal_unit: Option<UnitId>,
    workspace_tab: WorkspaceTab,
    project_setup: Option<ProjectSetup>,
    property_analysis: PropertyAnalysis,
    utility_manager: panels::UtilityManager,
    component_editor: Option<ComponentEditor>,
    component_editor_origin: WorkspaceTab,
    model_editor: Option<ModelEditor>,
    model_editor_origin: WorkspaceTab,
    confirm: Option<Pending>,
    canvas_dialog: Option<CanvasDialog>,
    command_dialog: Option<CommandDialog>,
    project_workbench: Option<Workbench>,
    allow_close: bool,
    inventory_control_open: bool,
    title: String,
    /// Palette categories toggled away from [`palette_open_by_default`].
    palette_toggled: BTreeSet<PaletteCategory>,
    workspace_layout: WorkspaceLayout,
    preferences: Preferences,
    preferences_window: Option<PreferencesWindow>,
    restore_interface_scale: bool,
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

    /// Restores application-wide panel and appearance preferences from desktop storage.
    pub fn with_saved_workspace_layout(mut self, storage: Option<&dyn eframe::Storage>) -> Self {
        self.workspace_layout = WorkspaceLayout::load(storage);
        self.preferences = Preferences::load(storage);
        self.restore_interface_scale = true;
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

    fn request(&mut self, action: Pending) {
        if self.editor.is_modified() {
            self.confirm = Some(action);
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Pending) {
        match action {
            Pending::CreateProject(package) => {
                self.editor.new_project(package);
                self.editor.auto_solve = self.preferences.auto_solve;
                self.project_setup = None;
                self.component_editor = None;
                self.model_editor = None;
                self.workspace_tab = WorkspaceTab::Flowsheet;
            }
            Pending::Open => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Flowsheet project", &["json"])
                    .pick_file()
                {
                    match self.editor.open_path(&path) {
                        Ok(()) => {
                            self.project_setup = None;
                            self.component_editor = None;
                            self.model_editor = None;
                            self.workspace_tab = WorkspaceTab::Flowsheet;
                        }
                        Err(error) => self.editor.status = Some(error),
                    }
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

    /// Whether a modal dialog is open.
    fn dialog_open(&self) -> bool {
        self.confirm.is_some()
            || self
                .preferences_window
                .as_ref()
                .is_some_and(PreferencesWindow::is_open)
            || self
                .canvas_dialog
                .as_ref()
                .is_some_and(CanvasDialog::is_open)
            || self
                .command_dialog
                .as_ref()
                .is_some_and(CommandDialog::is_open)
    }

    fn editing_project_properties(&self) -> bool {
        self.workspace_tab == WorkspaceTab::Properties
            && (self.project_setup.is_some() || self.component_editor.is_some())
    }

    fn begin_project_setup(&mut self) {
        self.editor.drag = None;
        self.component_editor = None;
        self.model_editor = None;
        self.project_setup.get_or_insert_with(ProjectSetup::open);
        self.workspace_tab = WorkspaceTab::Properties;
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
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.restore_interface_scale) {
            self.preferences.apply_scale(&ctx);
        }
        ui_style::install(ui, self.preferences.theme, self.preferences.appearance);
        self.editor.poll_solve();
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.canvas_dialog = None;
            self.command_dialog = None;
            self.preferences_window = None;
            self.component_editor = None;
            self.model_editor = None;
            if self.editor.is_modified() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.confirm = Some(Pending::Close);
            } else {
                self.editor.cancel_solve();
            }
        }
        commands::project_shortcuts(self, &ctx);
        self.property_analysis
            .sync_project(self.editor.project_generation, self.editor.package.as_ref());
        self.property_analysis.poll();
        self.editor.poll_stream_phase();
        if self
            .model_editor
            .as_ref()
            .is_some_and(|editor| !editor.matches_inputs(&self.editor))
        {
            self.model_editor = None;
            self.editor.status = Some("Project inputs changed. Start a new model review.".into());
        }
        let cancel_solve_on_escape = self.editor.is_solving()
            && CommandId::CancelSolve.command().shortcut_pressed(&ctx)
            && !self.dialog_open()
            && !ctx.egui_wants_keyboard_input();
        self.update_title(&ctx);

        let menu_width = menu_bar::width(ui);
        let tab_width = menu_bar::button_row_width(
            ui,
            [
                WorkspaceTab::Flowsheet.label(),
                WorkspaceTab::Properties.label(),
            ],
        );
        if ctx.content_rect().height() < 450.0 && ui.available_width() >= menu_width + tab_width {
            // Share the header row at larger scales to leave room for the inspector and results.
            Panel::top("menu").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let width =
                        menu_width.max((ui.available_width() - ui.spacing().item_spacing.x) / 2.0);
                    ui.allocate_ui_with_layout(
                        vec2(width, ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| self.menu_bar(ui),
                    );
                    self.workspace_tabs(ui);
                });
            });
        } else {
            Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
            Panel::top("workspace_tabs").show(ui, |ui| self.workspace_tabs(ui));
        }
        match self.workspace_tab {
            WorkspaceTab::Flowsheet => self.show_flowsheet(ui, &ctx, cancel_solve_on_escape),
            WorkspaceTab::Properties => {
                self.show_status_bar(ui);
                if self.editor.package.is_some()
                    && !self.editing_project_properties()
                    && self.model_editor.is_none()
                {
                    Panel::top("properties_toolbar").show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| solve_controls(ui, &mut self.editor));
                    });
                    if cancel_solve_on_escape
                        && CommandId::CancelSolve.command().shortcut_pressed(&ctx)
                    {
                        CommandId::CancelSolve.command().execute(self, &ctx, None);
                    }
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.add_enabled_ui(!self.dialog_open(), |ui| self.show_project_properties(ui));
                });
            }
        }

        self.confirm_window(&ctx);
        if let Some(window) = &mut self.preferences_window
            && window.show(&ctx, &mut self.preferences)
        {
            self.preferences_window = None;
        }
        if let Some(dialog) = &mut self.canvas_dialog
            && dialog.show(&ctx, &mut self.editor)
        {
            self.canvas_dialog = None;
        }
        if let Some(dialog) = &mut self.command_dialog
            && dialog.show(&ctx, &mut self.editor)
        {
            self.command_dialog = None;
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
        self.editor
            .keep_edit_group(canvas::nudge_group(&ctx).or_else(|| crate::editor::edit_field(&ctx)));
        // Automatic recalculation waits until no pointer drag is in progress,
        // so dragging a value does not start a solve per frame.
        if !self.editing_project_properties()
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
        self.preferences.save(storage);
    }
}

impl FlowsheetApp {
    fn select_workspace_tab(&mut self, tab: WorkspaceTab) {
        if self.workspace_tab == WorkspaceTab::Properties
            && tab == WorkspaceTab::Flowsheet
            && let Some(editor) = &mut self.component_editor
        {
            editor.reset_review();
        }
        if tab != WorkspaceTab::Flowsheet {
            self.editor.drag = None;
        }
        self.workspace_tab = tab;
    }

    fn workspace_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::TabList);
                node.set_label("Workspace");
            });
            if self.dialog_open() {
                ui.disable();
            }
            let tabs = [WorkspaceTab::Flowsheet, WorkspaceTab::Properties];
            let responses =
                tabs.map(|tab| ui.selectable_label(self.workspace_tab == tab, tab.label()));
            for ((tab, response), other) in
                tabs.into_iter().zip(&responses).zip(responses.iter().rev())
            {
                let arrow = ui.is_enabled()
                    && response.has_focus()
                    && ui.input_mut(|input| {
                        input.consume_key(Modifiers::NONE, Key::ArrowLeft)
                            || input.consume_key(Modifiers::NONE, Key::ArrowRight)
                    });
                if response.clicked() || arrow {
                    let target = if arrow {
                        other.request_focus();
                        if tab == WorkspaceTab::Flowsheet {
                            WorkspaceTab::Properties
                        } else {
                            WorkspaceTab::Flowsheet
                        }
                    } else {
                        tab
                    };
                    self.select_workspace_tab(target);
                }
            }
            for (tab, response) in tabs.into_iter().zip(responses) {
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_role(Role::Tab);
                    node.clear_toggled();
                    node.set_selected(self.workspace_tab == tab);
                });
            }
        });
    }

    fn show_project_properties(&mut self, ui: &mut Ui) {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::TabPanel);
            node.set_label("Properties");
        });
        if self
            .component_editor
            .as_ref()
            .is_some_and(|editor| !editor.matches_package(&self.editor))
        {
            self.component_editor = None;
            self.editor.status = Some(
                "The property package changed. Review the current components before editing."
                    .into(),
            );
        }
        if self.editor.package.is_none() {
            self.project_setup.get_or_insert_with(ProjectSetup::open);
        }
        ui.vertical(|ui| {
            let width = if self.project_setup.is_some()
                || self.component_editor.is_some()
                || self.model_editor.is_some()
            {
                560.0
            } else {
                740.0
            };
            ui.set_width(ui.available_width().min(width));
            if let Some(setup) = &mut self.project_setup {
                let (selection, cancel) = setup.show(ui);
                if let Some(selection) = selection {
                    self.request(Pending::CreateProject(selection));
                } else if cancel {
                    self.project_setup = None;
                    self.workspace_tab = WorkspaceTab::Flowsheet;
                    ui.request_repaint();
                }
            } else if let Some(editor) = &mut self.component_editor {
                if editor.show(ui, &mut self.editor) {
                    ui.memory_mut(|mem| mem.request_focus(editor.return_focus));
                    self.component_editor = None;
                    self.workspace_tab = self.component_editor_origin;
                    ui.request_repaint();
                }
            } else if let Some(editor) = &mut self.model_editor {
                if editor.show(ui, &mut self.editor) {
                    ui.memory_mut(|mem| mem.request_focus(editor.return_focus));
                    self.model_editor = None;
                    self.workspace_tab = self.model_editor_origin;
                    ui.request_repaint();
                }
            } else {
                let workbench = if ui.is_sizing_pass() {
                    None
                } else {
                    self.project_workbench.take()
                };
                let action = ScrollArea::vertical()
                    .show(ui, |ui| {
                        panels::project_properties(
                            ui,
                            &mut self.editor,
                            &mut self.property_analysis,
                            &mut self.utility_manager,
                            workbench,
                        )
                    })
                    .inner;
                self.handle_project_action(action);
            }
        });
    }

    fn handle_project_action(&mut self, action: Option<ProjectAction>) {
        match action {
            Some(ProjectAction::New) => self.begin_project_setup(),
            Some(ProjectAction::EditComponents(trigger)) => {
                self.model_editor = None;
                if let Some(package) = &self.editor.package {
                    if self
                        .component_editor
                        .as_ref()
                        .is_none_or(|editor| !editor.matches_package(&self.editor))
                    {
                        self.component_editor = Some(ComponentEditor::new(package, trigger));
                        self.component_editor_origin = self.workspace_tab;
                    }
                    self.workspace_tab = WorkspaceTab::Properties;
                }
            }
            Some(ProjectAction::ChangeModel(trigger)) => {
                if self.model_editor.is_none() {
                    self.component_editor = None;
                    self.model_editor = ModelEditor::new(&self.editor, trigger);
                    self.model_editor_origin = self.workspace_tab;
                }
                self.workspace_tab = WorkspaceTab::Properties;
            }
            Some(ProjectAction::ConnectEnergy(trigger, port, direction)) => {
                self.canvas_dialog = Some(CanvasDialog::connect_energy(
                    trigger,
                    Some((port, direction)),
                ));
            }
            Some(ProjectAction::ShowCutter(unit)) => {
                self.select_workspace_tab(WorkspaceTab::Flowsheet);
                self.editor.selection = Some(Selection::Unit(unit));
                self.workspace_layout.inspector.visible = true;
                self.reveal_unit = Some(unit);
            }
            None => {}
        }
    }

    fn show_status_bar(&mut self, ui: &mut Ui) {
        let enabled = !self.dialog_open()
            && !self.editing_project_properties()
            && (self.workspace_tab == WorkspaceTab::Flowsheet || self.model_editor.is_none());
        if Panel::bottom("status_bar")
            .show(ui, |ui| status_bar(ui, &mut self.editor, enabled))
            .inner
        {
            self.select_workspace_tab(WorkspaceTab::Flowsheet);
            self.bottom_tab = BottomTab::Messages;
            self.workspace_layout.results.visible = true;
            self.focus_messages = true;
            ui.request_repaint();
        }
    }

    fn show_flowsheet(&mut self, ui: &mut Ui, ctx: &egui::Context, cancel_solve_on_escape: bool) {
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
        self.show_status_bar(ui);
        let focus_messages = std::mem::take(&mut self.focus_messages);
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
            activated = panels::bottom_panel(ui, ed, tab, &items, focus_messages)
        });
        let target_unit = activated.as_ref().and_then(|message| message.unit);
        if let Some(unit) = target_unit {
            ed.selection = Some(Selection::Unit(unit));
            self.workspace_layout.inspector.visible = true;
            self.diagnostic_notice = None;
            self.reveal_unit = Some(unit);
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
        let previous_canvas = ed.canvas_rect;
        let reveal = self.reveal_unit;
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let (response, menu) =
                canvas::show_revealing(ui, &mut self.editor, dialog_open, reveal, overlay.as_ref());
            commands::canvas_menu(self, &response, menu, dialog_open);
        });
        // Let the menu bar, canvas and dialogs handle their own Escape first.
        if cancel_solve_on_escape && CommandId::CancelSolve.command().shortcut_pressed(ctx) {
            self.editor.cancel_solve();
        }
        if reveal.is_some() {
            // Opening the inspector can grow it over several layout passes.
            if self.editor.canvas_rect == previous_canvas && !ctx.will_discard() {
                self.reveal_unit = None;
            } else {
                ctx.request_repaint();
            }
        }
        self.handle_project_action(project_action);
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        use CommandId::*;
        menu_bar::show(
            ui,
            !self.dialog_open() && !self.editing_project_properties(),
            |ui, menu, trigger| {
                let mut rows = |ui: &mut Ui, ids: &[CommandId]| {
                    commands::show_items(self, ui, trigger, ids.iter().copied());
                };
                match menu {
                    Menu::File => {
                        rows(ui, &[New, Open, Save, SaveAs]);
                        ui.separator();
                        rows(ui, &[Preferences, Exit]);
                    }
                    Menu::Edit => {
                        rows(ui, &[Undo, Redo]);
                        ui.separator();
                        rows(ui, &[Cut, Copy, Paste, Duplicate]);
                        ui.separator();
                        rows(ui, &[Delete, Rename]);
                    }
                    Menu::View => {
                        rows(ui, &[Fit, CopyTable]);
                        ui.separator();
                        menu_bar::submenu(ui, "Stream overlay", |ui| {
                            rows(ui, &StreamOverlay::ALL.map(Overlay));
                        });
                        menu_bar::submenu(ui, "Theme", |ui| {
                            let themes: Vec<_> = preferences::theme_options().map(Theme).collect();
                            rows(ui, &themes);
                        });
                        menu_bar::submenu(ui, "Interface scale", |ui| {
                            rows(ui, &preferences::SCALES.map(InterfaceScale));
                        });
                    }
                    Menu::Insert => {
                        rows(
                            ui,
                            &[
                                UnitKind::Feed,
                                UnitKind::Product,
                                UnitKind::EnergySource,
                                UnitKind::EnergySink,
                            ]
                            .map(Insert),
                        );
                        menu_bar::submenu(ui, "Unit operation", |ui| {
                            for category in palette_categories()
                                .filter(|category| *category != PaletteCategory::Streams)
                            {
                                menu_bar::submenu(ui, category.label(), |ui| {
                                    commands::show_items(
                                        self,
                                        ui,
                                        trigger,
                                        palette_kinds(category).map(Insert),
                                    );
                                });
                            }
                        });
                        commands::show_items(self, ui, trigger, [Connect, ConnectEnergy]);
                    }
                    Menu::Flowsheet => {
                        rows(ui, &[Solve, CancelSolve, AutoSolve]);
                        ui.separator();
                        rows(ui, &[Equipment]);
                    }
                    Menu::Tools => rows(
                        ui,
                        &[
                            Components,
                            PropertyModel,
                            CommandId::Workbench(commands::Workbench::Utilities),
                            CommandId::Workbench(commands::Workbench::PropertyAnalysis),
                            InventoryStudy,
                        ],
                    ),
                    Menu::Help => rows(ui, &[Shortcuts, SymbolReference, Units, About]),
                }
            },
        );
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("New")
                .on_hover_text("New project: choose components and package (Ctrl+N)")
                .clicked()
            {
                self.begin_project_setup();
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
            ui.separator();
            let ed = &mut self.editor;
            solve_controls(ui, ed);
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
            let units_width = crate::dropdown::inline_width(ui, "Units:", ed.units.label());
            ui.allocate_ui_with_layout(
                vec2(units_width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| panels::units_dropdown(ui, &mut ed.units),
            );
        });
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

fn solve_controls(ui: &mut Ui, ed: &mut Editor) {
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
}

fn status_bar(ui: &mut Ui, ed: &mut Editor, messages_enabled: bool) -> bool {
    let theme = Theme::for_ui(ui);
    let fps = ed.fingerprints();
    let failure = ed.failure.as_ref();
    let failed = failure.is_some_and(|f| f.inputs == fps.combined());
    let status = if ed
        .package
        .as_ref()
        .is_some_and(|p| p.variant == flowsheet_project::PackageChoice::Amine)
    {
        RichText::new("Pressure screening · Solve unavailable").color(theme.warning)
    } else if let Some((done, total, iteration)) = ed.solve_progress() {
        let mut text = format!("Solving {done}/{total}…");
        if iteration > 0 {
            text.push_str(&format!(" Recycle iteration {iteration}"));
        }
        RichText::new(text)
    } else if failed {
        RichText::new("✖ Solve failed").color(theme.error)
    } else if let Some(r) = &ed.results {
        let stale = ed.result_values().is_none()
            || r.units.len() != ed.fs.units().count()
            || r.streams.len() + r.energy_streams.len() != ed.fs.streams().count()
            || ed
                .fs
                .units()
                .any(|u| r.unit_currency(u.id, &fps) != Currency::Current)
            || ed
                .fs
                .streams()
                .any(|s| r.stream_currency(&ed.fs, s.id, &fps) != Currency::Current);
        if stale {
            RichText::new("Stale results").color(theme.stale).italics()
        } else {
            RichText::new("Solved · Current")
        }
    } else {
        RichText::new("Unsolved")
    };
    let model = ed.package.as_ref().map_or("None", |p| p.variant.label());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("Default package · {model}")).small());
        ui.separator();
        ui.label(status);
        if let Some(when) = failure.and_then(|f| f.completed_at_unix_s) {
            let label = if failed {
                "Last attempt (this session)"
            } else {
                "Earlier failed solve (this session)"
            };
            ui.label(RichText::new(format!("{label} · {}", format_utc(when))).small());
        } else if let Some(r) = &ed.results
            && r.solved_at_unix_s != 0
        {
            ui.label(
                RichText::new(format!(
                    "Last successful solve · {}",
                    format_utc(r.solved_at_unix_s)
                ))
                .small(),
            );
        }
        let messages = ui.add_enabled(
            messages_enabled,
            egui::Link::new(RichText::new("Open Messages").small()),
        );
        theme.focus_outline(ui, &messages, -2.0);
        messages.clicked()
    })
    .inner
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
    for category in palette_categories() {
        let open = palette_open_by_default(category) != toggled.contains(&category);
        let kinds: Vec<UnitKind> = palette_kinds(category).collect();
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
    Theme::for_ui(ui).focus_outline(ui, &response, 0.0);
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
        place_unit(ed, kind);
    }
}

fn palette_categories() -> impl Iterator<Item = PaletteCategory> {
    PaletteCategory::ALL
        .into_iter()
        .filter(|category| *category != PaletteCategory::Solids)
}

fn palette_kinds(category: PaletteCategory) -> impl Iterator<Item = UnitKind> {
    category
        .kinds()
        .filter(|kind| !matches!(kind, UnitKind::Multiplier | UnitKind::Selector))
}

fn place_unit(ed: &mut Editor, kind: UnitKind) {
    let hint = ed
        .content_bounds()
        .map(|b| egui::pos2(b.right() + 100.0, b.center().y))
        .unwrap_or(egui::Pos2::ZERO);
    ed.try_add_unit_near(kind, hint);
}
