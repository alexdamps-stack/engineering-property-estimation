//! Application shell following the main-window layout of
//! `docs/flowsheet-and-ui.md`, section 3: menu and toolbar, palette, canvas,
//! properties panel, bottom panel (messages and stream table), status bar,
//! plus the new-project and unsaved-changes dialogs.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Id, Key, Modifiers, Panel, RichText, ScrollArea, Ui, ViewportCommand, accesskit::Role,
    vec2,
};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::UserUnitSpec;
use flowsheet_core::units::simple_logical::module_assembly::ModuleTarget;
use flowsheet_core::{PaletteCategory, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{CubicVariantChoice, Currency, PackageSelection, format_utc};

use crate::canvas;
use crate::canvas_dialog::{CanvasDialog, CanvasDialogOutcome};
use crate::component_editor::ComponentEditor;
use crate::dialog_focus;
use crate::editor::{Arrangement, Editor, Selection};
use crate::inventory_control;
use crate::menu_bar::{self, Menu};
use crate::model_builder::ModelBuilder;
use crate::model_editor::ModelEditor;
use crate::panels::{self, BottomTab, ProjectAction, PropertiesSection};
use crate::preferences::{self, Preferences, PreferencesWindow};
use crate::project_setup::ProjectSetup;
use crate::property_analysis::PropertyAnalysis;
use crate::stream_overlay::StreamOverlay;
use crate::symbols::Theme;
use crate::ui_style;
use crate::workspace_layout::{LayoutPreset, WorkspaceLayout};

pub(crate) mod commands;
mod toolbar;
use commands::{CommandDialog, CommandId, CsvSeparator};
mod palette;
mod revisions;
pub use palette::palette_open_by_default;
use palette::{Palette, palette_categories, palette_kinds};

/// File-name suffix proposed for project files.
pub const PROJECT_SUFFIX: &str = ".flowsheet.json";

/// Interaction note recorded when a project is created in the dialog. The
/// dialog offers no interaction data, so the choice is explicit.
pub const DIALOG_INTERACTIONS: &str = "explicit synthetic zero-kij approximation selected in desktop property package setup; not measured mixture accuracy";

/// An action that replaces or closes the project and therefore asks about
/// unsaved changes first.
#[derive(Debug, Clone)]
enum Pending {
    CreateProject(PackageSelection),
    Open,
    OpenProjectPackage,
    Close,
}

#[derive(Clone)]
enum Confirmation {
    SourceDraft(Pending),
    ReactionDrafts(Pending),
    ProjectChanges(Pending),
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
enum WorkspaceTab {
    #[default]
    Flowsheet,
    Properties,
    ModelBuilder,
}

impl WorkspaceTab {
    fn label(self) -> &'static str {
        match self {
            Self::Flowsheet => "Flowsheet",
            Self::Properties => "Properties",
            Self::ModelBuilder => "Model builder",
        }
    }
}

/// The thermo-desktop application.
#[derive(Default)]
pub struct FlowsheetApp {
    editor: Editor,
    bottom_tab: BottomTab,
    focus_results: Option<BottomTab>,
    focus_inspector: bool,
    message_filter: panels::MessageFilter,
    diagnostic_notice: Option<panels::Message>,
    project_feedback: Option<ProjectFeedback>,
    reveal_target: Option<Selection>,
    workspace_tab: WorkspaceTab,
    project_setup: Option<ProjectSetup>,
    project_setup_origin: WorkspaceTab,
    project_setup_opener: Option<Id>,
    property_analysis: PropertyAnalysis,
    utility_manager: panels::UtilityManager,
    reaction_editor: panels::ReactionEditor,
    component_editor: Option<ComponentEditor>,
    component_editor_origin: WorkspaceTab,
    model_editor: Option<ModelEditor>,
    model_editor_origin: WorkspaceTab,
    model_builder: Option<ModelBuilder>,
    confirm: Option<Confirmation>,
    confirm_opener: Option<Id>,
    confirm_entering: bool,
    canvas_dialog: Option<CanvasDialog>,
    command_dialog: Option<CommandDialog>,
    search_dialog: Option<commands::SearchDialog>,
    properties_section: PropertiesSection,
    reveal_properties_section: bool,
    allow_close: bool,
    inventory_control_open: bool,
    inventory_control_opener: Option<Id>,
    inventory_control_entering: bool,
    workspace_focus_fallback: Option<Id>,
    title: String,
    palette: Palette,
    workspace_layout: WorkspaceLayout,
    preferences: Preferences,
    preferences_window: Option<PreferencesWindow>,
    restore_interface_scale: bool,
    stream_overlay: StreamOverlay,
    zoom_draft: Option<String>,
    revisions: revisions::RevisionWorkspace,
    detached_trial: bool,
}

struct ProjectFeedback {
    message: String,
    is_error: bool,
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

    /// Starts with a project file opened and reports failures in shared feedback.
    pub fn with_file(path: PathBuf) -> Self {
        let mut app = Self::default();
        if let Err(error) = app.editor.open_path(&path) {
            app.show_project_error(error);
        } else {
            app.observe_revision_history();
        }
        app
    }

    /// Restores application-wide panel, appearance and palette preferences.
    pub fn with_saved_workspace_layout(mut self, storage: Option<&dyn eframe::Storage>) -> Self {
        self.workspace_layout = WorkspaceLayout::load(storage);
        self.palette.load_recents(storage);
        self.preferences = Preferences::load(storage);
        self.editor.display_options = self.preferences.units.display_options();
        self.restore_interface_scale = true;
        self.editor.stream_table_rows = panels::StreamTableRows::load(storage);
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

    fn request(&mut self, action: Pending, opener: Option<Id>) {
        self.confirm_opener = opener;
        self.confirm_entering = true;
        if self.has_source_draft() {
            self.confirm = Some(Confirmation::SourceDraft(action));
        } else {
            self.confirm_reaction_drafts(action);
        }
    }

    fn has_source_draft(&self) -> bool {
        self.model_builder
            .as_ref()
            .is_some_and(ModelBuilder::has_dirty_source)
    }

    fn has_reaction_drafts(&self) -> bool {
        self.reaction_editor
            .has_equation_drafts(self.editor.fs.reactions())
    }

    fn confirm_reaction_drafts(&mut self, action: Pending) {
        if self.has_reaction_drafts() {
            self.confirm = Some(Confirmation::ReactionDrafts(action));
        } else {
            self.confirm_project_changes(action);
        }
    }

    fn confirm_project_changes(&mut self, action: Pending) {
        if self.editor.is_modified() {
            self.confirm = Some(Confirmation::ProjectChanges(action));
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Pending) {
        match action {
            Pending::CreateProject(package) => {
                self.project_feedback = None;
                self.reaction_editor = panels::ReactionEditor::default();
                self.editor.new_project(package);
                self.editor.units = self.preferences.units.default_set;
                self.editor.auto_solve = self.preferences.auto_solve;
                self.project_setup = None;
                self.component_editor = None;
                self.model_editor = None;
                self.model_builder = None;
                self.workspace_tab = WorkspaceTab::Flowsheet;
                self.reset_revision_history();
            }
            Pending::Open => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Flowsheet project", &["json"])
                    .pick_file()
                {
                    self.open_project_path(&path);
                }
            }
            Pending::OpenProjectPackage => self.open_project_package(),
            Pending::Close => self.allow_close = true,
        }
    }

    fn open_project_package(&mut self) {
        let Some(archive) = rfd::FileDialog::new()
            .add_filter("Flowsheet project package", &["flowpack"])
            .pick_file()
        else {
            return;
        };
        let Some(parent) = rfd::FileDialog::new()
            .set_title("Choose where to create the restored project folder")
            .pick_folder()
        else {
            return;
        };
        let stem = archive
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Flowsheet");
        let location = parent.join(format!("{stem} - restored"));
        match flowsheet_project::review_package::restore_package(&archive, &location) {
            Ok(project) => {
                self.open_project_path(&project);
                if self.editor.path.as_deref() == Some(project.as_path())
                    && flowsheet_project::revisions::RevisionStore::for_project(&project)
                        .and_then(|store| store.is_review_copy())
                        .unwrap_or(false)
                {
                    self.open_revision_dialog(false, None);
                }
            }
            Err(error) => {
                self.show_project_error(format!("Could not open project package: {error}"))
            }
        }
    }

    fn back_up_project(&mut self) {
        let Some(path) = self.editor.path.as_deref() else {
            return;
        };
        let stem = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Flowsheet");
        let Some(destination) = rfd::FileDialog::new()
            .set_title("Back up the saved project")
            .add_filter("Flowsheet project package", &["flowpack"])
            .set_file_name(format!("{stem}-backup.flowpack"))
            .save_file()
        else {
            return;
        };
        let result = flowsheet_project::revisions::RevisionStore::for_project(path)
            .map_err(|error| error.to_string())
            .and_then(|store| {
                flowsheet_project::review_package::write_project_backup(&store, &destination)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(()) => {
                self.project_feedback = Some(ProjectFeedback {
                    message: format!("Backed up the saved project to {}.", destination.display()),
                    is_error: false,
                })
            }
            Err(error) => {
                self.show_project_error(format!("Could not back up the project: {error}"))
            }
        }
    }

    fn open_project_path(&mut self, path: &Path) {
        match self.editor.open_path(path) {
            Ok(()) => {
                self.project_feedback = self.editor.status.take().map(|message| ProjectFeedback {
                    message,
                    is_error: false,
                });
                self.reaction_editor = panels::ReactionEditor::default();
                self.project_setup = None;
                self.component_editor = None;
                self.model_editor = None;
                self.model_builder = None;
                self.workspace_tab = WorkspaceTab::Flowsheet;
                self.reset_revision_history();
            }
            Err(error) => self.show_project_error(error),
        }
    }

    fn show_project_error(&mut self, message: String) {
        self.project_feedback = Some(ProjectFeedback {
            message,
            is_error: true,
        });
    }

    /// Saves to the current file, or asks for one. Returns `true` if saved.
    fn save(&mut self, choose: bool) -> bool {
        if self.detached_trial {
            return false;
        }
        let has_source_draft = self.has_source_draft();
        let ed = &mut self.editor;
        if ed.package.is_none() {
            self.show_project_error(
                "Choose a property package in Properties before saving.".into(),
            );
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
        let previous_path = ed.path.clone();
        match ed.save_to(&path) {
            Ok(()) => {
                ed.status = None;
                let mut message = format!("Project saved to {}.", path.display());
                if has_source_draft {
                    message.push_str("\nIn the model builder, choose Save to module library to save the source draft, then save the project again.");
                }
                self.project_feedback = Some(ProjectFeedback {
                    message,
                    is_error: false,
                });
                self.observe_revision_save(previous_path.as_deref(), &path);
                true
            }
            Err(error) => {
                self.show_project_error(error);
                false
            }
        }
    }

    /// Whether a modal dialog is open.
    fn dialog_open(&self) -> bool {
        self.revisions.dialog.is_some()
            || self.confirm.is_some()
            || self.reaction_editor.confirming()
            || (self.workspace_tab == WorkspaceTab::ModelBuilder
                && self
                    .model_builder
                    .as_ref()
                    .is_some_and(ModelBuilder::dialog_open))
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
            || self
                .search_dialog
                .as_ref()
                .is_some_and(commands::SearchDialog::is_open)
    }

    fn editing_project_properties(&self) -> bool {
        self.workspace_tab == WorkspaceTab::Properties
            && (self.project_setup.is_some() || self.component_editor.is_some())
    }

    fn begin_project_setup(&mut self, opener: Option<Id>) {
        self.editor.drag = None;
        self.component_editor = None;
        self.model_editor = None;
        if !self
            .project_setup
            .as_ref()
            .is_some_and(|setup| setup.replace_project)
        {
            self.project_setup_origin = self.workspace_tab;
            self.project_setup_opener = opener;
            self.project_setup = Some(ProjectSetup::open(true));
        }
        self.workspace_tab = WorkspaceTab::Properties;
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = if self.detached_trial {
            "Detached revision trial".to_owned()
        } else {
            self.editor
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(
                    || "Untitled".to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
        };
        let marker =
            if self.editor.is_modified() || self.has_source_draft() || self.has_reaction_drafts() {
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
        if self.revisions.trial.is_some() {
            self.show_revision_trial(ui);
        } else {
            self.show_workspace(ui);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.workspace_layout.save(storage);
        self.preferences.save(storage);
        self.palette.save_recents(storage);
        self.editor.stream_table_rows.save(storage);
    }
}

impl FlowsheetApp {
    fn show_workspace(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.restore_interface_scale) {
            self.preferences.apply_scale(&ctx);
        }
        self.editor.display_options = self.preferences.units.display_options();
        engineering_desktop_style::numbers::install_decimal(
            &ctx,
            self.editor.display_options.decimal,
        );
        ui_style::install(ui, self.preferences.theme, self.preferences.appearance);
        self.editor.poll_solve();
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && !self.detached_trial
        {
            self.canvas_dialog = None;
            self.command_dialog = None;
            self.search_dialog = None;
            self.preferences_window = None;
            self.revisions.dialog = None;
            self.component_editor = None;
            self.model_editor = None;
            if self.editor.is_modified() || self.has_source_draft() || self.has_reaction_drafts() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                if self.confirm.is_none() {
                    self.request(Pending::Close, dialog_focus::previous_focus(&ctx));
                }
            } else {
                self.editor.cancel_solve();
            }
        }
        commands::project_shortcuts(self, &ctx);
        if self
            .model_builder
            .as_ref()
            .is_some_and(|builder| !builder.matches(&self.editor))
        {
            self.model_builder = None;
        }
        if self.workspace_tab == WorkspaceTab::ModelBuilder && self.model_builder.is_none() {
            self.select_workspace_tab(WorkspaceTab::Flowsheet);
        }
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
        let previous_focus = dialog_focus::previous_focus(&ctx);
        let text_edit_owned_escape = ctx.text_edit_focused()
            || previous_focus
                .is_some_and(|id| egui::text_edit::TextEditState::load(&ctx, id).is_some());
        let dialog_was_open =
            self.dialog_open() || ctx.memory(|mem| mem.top_modal_layer().is_some());
        let workspace_owns_escape =
            !dialog_was_open && !self.editing_project_properties() && !text_edit_owned_escape;
        self.update_title(&ctx);

        let popup_open = egui::Popup::is_any_open(&ctx);
        Panel::top("menu").show(ui, |ui| self.workspace_header(ui));
        if !self.dialog_open()
            && !self.inventory_control_open
            && !self.editing_project_properties()
            && self.model_editor.is_none()
            && self.workspace_tab != WorkspaceTab::ModelBuilder
            && palette::take_filter_shortcut(&ctx)
        {
            self.select_workspace_tab(WorkspaceTab::Flowsheet);
            self.workspace_layout.panels.palette.visible = true;
            palette::focus_filter(&ctx);
        }
        Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        if let Some(feedback) = &self.project_feedback {
            let dismiss = Panel::bottom("project_feedback")
                .show(ui, |ui| project_feedback(ui, feedback))
                .inner;
            if dismiss {
                self.project_feedback = None;
            }
        }
        let mut canvas_response = None;
        match self.workspace_tab {
            WorkspaceTab::Flowsheet => canvas_response = Some(self.show_flowsheet(ui, &ctx)),
            WorkspaceTab::Properties => {
                let items = panels::messages_of(&mut self.editor);
                self.show_status_bar(ui, panels::MessageCounts::of(&items));
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.add_enabled_ui(!self.dialog_open(), |ui| self.show_project_properties(ui));
                });
            }
            WorkspaceTab::ModelBuilder => {
                let items = panels::messages_of(&mut self.editor);
                self.show_status_bar(ui, panels::MessageCounts::of(&items));
                let dialog_open = self.dialog_open();
                let mut close = false;
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(builder) = &mut self.model_builder {
                        close = ui
                            .add_enabled_ui(!dialog_open, |ui| builder.show(ui, &mut self.editor))
                            .inner;
                    }
                });
                if close {
                    let trigger = self.model_builder.as_ref().map(|builder| builder.trigger);
                    ctx.data_mut(|data| {
                        data.insert_temp(Id::unique("builder_return_focus"), trigger)
                    });
                    self.select_workspace_tab(WorkspaceTab::Flowsheet);
                    ctx.request_repaint();
                }
            }
        }
        self.confirm_window(&ctx);
        self.reaction_editor
            .show_confirmation(&ctx, &mut self.editor);
        if let Some(window) = &mut self.preferences_window
            && window.show(&ctx, &mut self.preferences, self.editor.units)
        {
            self.preferences_window = None;
        }
        if let Some(dialog) = &mut self.canvas_dialog {
            match dialog.show(&ctx, &mut self.editor) {
                CanvasDialogOutcome::Open => {}
                CanvasDialogOutcome::Closed => self.canvas_dialog = None,
                CanvasDialogOutcome::Reveal(target) => self.reveal_selection(target),
            }
        }
        if let Some(dialog) = &mut self.command_dialog
            && dialog.show(&ctx, &mut self.editor)
        {
            self.command_dialog = None;
        }
        commands::show_search(self, &ctx);
        self.show_revision_dialog(&ctx);
        if self.inventory_control_open
            && !self.dialog_open()
            && !self.allow_close
            && !ctx.input(|i| i.viewport().close_requested())
        {
            inventory_control::show(
                &ctx,
                &mut self.inventory_control_open,
                &mut self.inventory_control_entering,
                self.inventory_control_opener,
                &mut self.editor,
            );
        }
        // Popups, dialogs and auxiliary windows have first use of Escape.
        if workspace_owns_escape
            && !self.dialog_open()
            && !popup_open
            && !egui::Popup::is_any_open(&ctx)
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
            })
        {
            let handled = canvas_response.as_ref().is_some_and(|response| {
                canvas::cancel_interaction(response, &mut self.editor, previous_focus)
            });
            if !handled && self.editor.is_solving() {
                let cancel = CommandId::CancelSolve.command();
                if cancel.take_shortcut(&ctx) {
                    cancel.execute(self, &ctx, None);
                }
            }
        }
        dialog_focus::finish_frame(&ctx, self.workspace_focus_fallback, self.dialog_open());

        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.editor.keep_edit_group(
            self.editor
                .inventory_control_session
                .run_edit_group()
                .or_else(|| canvas::nudge_group(&ctx))
                .or_else(|| {
                    if self.workspace_tab != WorkspaceTab::ModelBuilder {
                        return None;
                    }
                    self.model_builder.as_ref()?.nudge_group(&ctx)
                })
                .or_else(|| crate::editor::edit_field(&ctx)),
        );
        // Automatic recalculation waits until no pointer drag is in progress,
        // so dragging a value does not start a solve per frame.
        if self.revisions.dialog.is_none()
            && !self.editing_project_properties()
            && !ctx.input(|i| i.pointer.any_down())
            && ctx.dragged_id().is_none()
        {
            self.editor.auto_solve_if_due(Some(ctx.clone()));
        }
        if self.editor.is_solving() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn select_workspace_tab(&mut self, tab: WorkspaceTab) {
        if self.workspace_tab != tab {
            self.zoom_draft = None;
        }
        if tab != WorkspaceTab::ModelBuilder && !self.has_source_draft() {
            self.model_builder = None;
        }
        if self.workspace_tab == WorkspaceTab::Properties
            && tab == WorkspaceTab::Flowsheet
            && let Some(editor) = &mut self.component_editor
        {
            editor.reset_review();
        }
        if tab != WorkspaceTab::Flowsheet {
            self.editor.drag = None;
        }
        if tab == WorkspaceTab::Properties
            && self.workspace_tab != tab
            && self.project_setup.is_none()
        {
            self.project_setup_origin = self.workspace_tab;
            self.project_setup_opener = self.workspace_focus_fallback;
        }
        self.workspace_tab = tab;
    }

    fn reveal_selection(&mut self, target: Selection) {
        self.select_workspace_tab(WorkspaceTab::Flowsheet);
        self.editor.select(Some(target));
        self.workspace_layout.panels.inspector.visible = true;
        self.reveal_target = Some(target);
    }

    fn workspace_header(&mut self, ui: &mut Ui) {
        let tabs = [
            WorkspaceTab::Flowsheet,
            WorkspaceTab::Properties,
            WorkspaceTab::ModelBuilder,
        ];
        let tabs = &tabs[..2 + usize::from(self.model_builder.is_some())];
        let labels = || tabs.iter().map(|tab| tab.label());
        if menu_bar::width(ui) + menu_bar::button_row_width(ui, labels()) > ui.available_width() {
            // Tighten horizontal spacing at high interface scales, preserving text and height.
            ui.spacing_mut().button_padding.x = 1.0;
            ui.spacing_mut().item_spacing.x = 1.0;
        }
        let menu_width = menu_bar::width(ui);
        let tab_width = menu_bar::button_row_width(ui, labels());
        if self.model_builder.is_some() && menu_width + tab_width > ui.available_width() {
            self.menu_bar(ui);
            self.workspace_tabs(ui, tabs);
            return;
        }
        ui.horizontal(|ui| {
            let width = menu_width.max(ui.available_width() - tab_width);
            ui.allocate_ui_with_layout(
                vec2(width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| self.menu_bar(ui),
            );
            self.workspace_tabs(ui, tabs);
        });
    }

    fn workspace_tabs(&mut self, ui: &mut Ui, tabs: &[WorkspaceTab]) {
        ui.horizontal(|ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::TabList);
                node.set_label("Workspace");
            });
            if self.dialog_open() {
                ui.disable();
            }
            let responses: Vec<_> = tabs
                .iter()
                .map(|&tab| ui.selectable_label(self.workspace_tab == tab, tab.label()))
                .collect();
            if let Some(trigger) = ui
                .data_mut(|data| data.remove_temp::<Option<Id>>(Id::unique("builder_return_focus")))
            {
                ui.memory_mut(|mem| {
                    mem.request_focus(
                        trigger
                            .filter(|id| *id != Id::NULL)
                            .unwrap_or(responses[0].id),
                    )
                });
            }
            for (index, response) in responses.iter().enumerate() {
                if response.clicked() {
                    self.select_workspace_tab(tabs[index]);
                }
                if ui.is_enabled() && response.has_focus() {
                    let neighbor = ui.input_mut(|input| {
                        if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                            Some((index + tabs.len() - 1) % tabs.len())
                        } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                            Some((index + 1) % tabs.len())
                        } else {
                            None
                        }
                    });
                    if let Some(neighbor) = neighbor {
                        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                        responses[neighbor].request_focus();
                        self.select_workspace_tab(tabs[neighbor]);
                    }
                }
            }
            for (&tab, response) in tabs.iter().zip(responses) {
                if self.workspace_tab == tab {
                    self.workspace_focus_fallback = Some(response.id);
                }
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
            self.project_setup
                .get_or_insert_with(|| ProjectSetup::open(false));
        }
        ui.vertical(|ui| {
            if self.project_setup.is_some()
                || self.component_editor.is_some()
                || self.model_editor.is_some()
            {
                ui.set_width(ui.available_width().min(560.0));
            }
            if let Some(setup) = &mut self.project_setup {
                let (selection, cancel) = setup.show(ui);
                if let Some((selection, opener)) = selection {
                    if setup.replace_project {
                        self.request(Pending::CreateProject(selection), Some(opener));
                    } else {
                        self.editor.edit_infallible(
                            "apply property package".into(),
                            None,
                            |inputs| {
                                inputs.package = Some(selection);
                            },
                        );
                        self.editor.units = self.preferences.units.default_set;
                        self.editor.auto_solve = self.preferences.auto_solve;
                        self.project_setup = None;
                        self.select_workspace_tab(WorkspaceTab::Flowsheet);
                        dialog_focus::restore(ui.ctx(), self.project_setup_opener.take());
                        ui.request_repaint();
                    }
                } else if cancel {
                    self.project_setup = None;
                    self.select_workspace_tab(self.project_setup_origin);
                    dialog_focus::restore(ui.ctx(), self.project_setup_opener.take());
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
                self.show_property_content(ui);
            }
        });
    }

    fn show_property_content(&mut self, ui: &mut Ui) {
        const SECTION_LIST_WIDTH: f32 = 172.0;
        const CONTENT_PANE_MIN_WIDTH: f32 = 740.0;
        let wide = ui.available_width() >= SECTION_LIST_WIDTH + CONTENT_PANE_MIN_WIDTH;
        let reveal = !ui.is_sizing_pass() && std::mem::take(&mut self.reveal_properties_section);
        let mut scroll = ScrollArea::vertical();
        if wide {
            Panel::left("property_sections")
                .exact_size(SECTION_LIST_WIDTH)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    right: 12,
                    ..Default::default()
                }))
                .show(ui, |ui| {
                    ScrollArea::vertical().show(ui, |ui| {
                        panels::property_sections(ui, &mut self.properties_section, reveal);
                    });
                });
            scroll = scroll.id_salt(self.properties_section.label());
        } else {
            ui.set_width(ui.available_width().min(CONTENT_PANE_MIN_WIDTH));
        }
        let selected = wide.then_some(self.properties_section);
        let action = egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: if wide { 12 } else { 0 },
                ..Default::default()
            })
            .show(ui, |ui| {
                scroll
                    .show(ui, |ui| {
                        if let Some(section) = selected {
                            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                                node.set_role(Role::TabPanel);
                                node.set_label(section.label());
                            });
                        }
                        panels::project_properties(
                            ui,
                            &mut self.editor,
                            &mut self.property_analysis,
                            &mut self.utility_manager,
                            &mut self.reaction_editor,
                            selected,
                            (!wide && reveal).then_some(self.properties_section),
                        )
                    })
                    .inner
            })
            .inner;
        self.handle_project_action(action);
    }

    fn open_properties_section(&mut self, section: PropertiesSection) {
        self.model_editor = None;
        self.select_workspace_tab(WorkspaceTab::Properties);
        self.properties_section = section;
        self.reveal_properties_section = true;
    }

    fn open_reactions(
        &mut self,
        set: Option<flowsheet_core::ReactionSetId>,
        reaction: Option<flowsheet_core::ReactionId>,
    ) {
        self.component_editor = None;
        self.reaction_editor.select(set, reaction);
        self.open_properties_section(PropertiesSection::Reactions);
    }

    fn handle_project_action(&mut self, action: Option<ProjectAction>) {
        match action {
            Some(ProjectAction::OpenReaction(set, reaction)) => {
                self.open_reactions(Some(set), Some(reaction))
            }
            Some(ProjectAction::SetupPackage(opener)) => {
                if self
                    .project_setup
                    .as_ref()
                    .is_some_and(|setup| setup.replace_project)
                {
                    self.project_setup = None;
                }
                self.select_workspace_tab(WorkspaceTab::Properties);
                self.project_setup_opener = Some(opener);
            }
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
                self.reveal_selection(Selection::Unit(unit));
            }
            Some(ProjectAction::SelectionCommand(command, response)) => {
                command
                    .command()
                    .execute(self, &response.ctx, Some(response.id));
            }
            Some(ProjectAction::OpenModelBuilder(unit, trigger, target)) => {
                self.open_model_builder(unit, trigger, target)
            }
            None => {}
        }
    }

    fn builder_entry_reason(&self) -> Option<&'static str> {
        if self.workspace_tab == WorkspaceTab::ModelBuilder {
            return Some("The model builder is already open.");
        }
        let Some(Selection::Unit(unit)) = self
            .editor
            .selection
            .filter(|_| self.editor.selection_count() == 1)
        else {
            return Some("Select a single User unit first.");
        };
        ModelBuilder::entry_reason(&self.editor, unit, self.model_builder.as_ref())
    }

    fn open_model_builder(&mut self, unit: UnitId, trigger: Id, diagnostic: Option<ModuleTarget>) {
        if let Some(reason) =
            ModelBuilder::entry_reason(&self.editor, unit, self.model_builder.as_ref())
        {
            self.editor.status = Some(reason.into());
            return;
        }
        if self.editor.module_assembly(unit).is_none()
            && let Err(error) = self.editor.set_spec(
                unit,
                UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                    Default::default(),
                ))),
                Some(trigger),
            )
        {
            self.editor.status = Some(error.to_string());
            return;
        }
        self.model_editor = None;
        if !self.has_source_draft() {
            self.model_builder = Some(ModelBuilder::new(unit, trigger, &self.editor, diagnostic));
        }
        self.select_workspace_tab(WorkspaceTab::ModelBuilder);
    }

    fn show_status_bar(&mut self, ui: &mut Ui, counts: panels::MessageCounts) {
        let enabled = !self.dialog_open()
            && !self.editing_project_properties()
            && (self.workspace_tab == WorkspaceTab::Flowsheet || self.model_editor.is_none());
        if let Some(severity) = Panel::bottom("status_bar")
            .show(ui, |ui| status_bar(ui, &mut self.editor, counts, enabled))
            .inner
        {
            self.select_workspace_tab(WorkspaceTab::Flowsheet);
            self.bottom_tab = BottomTab::Messages;
            self.message_filter = panels::MessageFilter::only(severity);
            self.workspace_layout.panels.results.visible = true;
            self.focus_results = Some(BottomTab::Messages);
            ui.request_repaint();
        }
    }

    fn minimap_visible(&self) -> bool {
        self.preferences
            .minimap
            .unwrap_or_else(|| self.editor.fs.units().nth(30).is_some())
    }

    fn show_flowsheet(&mut self, ui: &mut Ui, ctx: &egui::Context) -> egui::Response {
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
        let items = panels::messages_of(&mut self.editor);
        self.show_status_bar(ui, panels::MessageCounts::of(&items));
        let focus_results = self.focus_results.take();
        if self.diagnostic_notice.as_ref().is_some_and(|notice| {
            notice.unit.map(Selection::Unit) != self.editor.selection || !items.contains(notice)
        }) {
            self.diagnostic_notice = None;
        }
        let mut action = None;
        self.workspace_layout.show_results(ui, |ui| {
            action = panels::bottom_panel(
                ui,
                &mut self.editor,
                &mut self.bottom_tab,
                &items,
                &mut self.message_filter,
                focus_results,
            )
        });
        let activated = match action {
            Some(panels::BottomPanelAction::Message(message)) => Some(message),
            Some(panels::BottomPanelAction::Command(command)) => {
                command.command().execute(self, ctx, None);
                None
            }
            None => None,
        };
        if let Some(message) = &activated
            && let (Some(unit), Some(target)) = (message.unit, message.module_target)
            && self.editor.module_assembly(unit).is_some()
        {
            self.editor.select(Some(Selection::Unit(unit)));
            let trigger = ctx.memory(|mem| mem.focused()).unwrap_or(Id::NULL);
            self.open_model_builder(unit, trigger, Some(target));
            if self.workspace_tab == WorkspaceTab::ModelBuilder {
                ctx.request_repaint();
            }
        }
        let ed = &mut self.editor;
        let target_unit = activated.as_ref().and_then(|message| message.unit);
        if let Some(unit) = target_unit {
            ed.select(Some(Selection::Unit(unit)));
            self.workspace_layout.panels.inspector.visible = true;
            self.diagnostic_notice = None;
            self.reveal_target = Some(Selection::Unit(unit));
        }
        let palette_enabled = !dialog_open && !self.inventory_control_open;
        let mut insert = None;
        self.workspace_layout.show_palette(ui, |ui| {
            insert = self.palette.show(ui, palette_enabled);
        });
        if let Some(kind) = insert {
            CommandId::Insert(kind).command().execute(self, ctx, None);
        }
        let inspector_items = if self.editor.selection_count() > 1 {
            commands::group_inspector_items(self)
        } else {
            commands::inspector_items(self)
        };
        let focus_inspector = std::mem::take(&mut self.focus_inspector);
        let ed = &mut self.editor;
        let mut project_action = None;
        self.workspace_layout
            .show_inspector(ui, |ui, width_limited| {
                project_action = panels::properties(
                    ui,
                    ed,
                    width_limited,
                    activated.as_ref(),
                    &mut self.diagnostic_notice,
                    &inspector_items,
                    focus_inspector,
                );
            });
        let previous_canvas = ed.canvas_rect;
        let selection_before_canvas = ed.selection;
        let reveal = self.reveal_target;
        let show_minimap = self.minimap_visible();
        let canvas_response = egui::CentralPanel::no_frame()
            .show(ui, |ui| {
                let (response, menu, connection_error) = canvas::show_revealing(
                    ui,
                    &mut self.editor,
                    dialog_open,
                    reveal,
                    overlay.as_ref(),
                    show_minimap,
                );
                if let Some(error) = connection_error {
                    self.editor.status = None;
                    self.show_project_error(error);
                }
                commands::canvas_menu(self, &response, menu, dialog_open);
                response
            })
            .inner;
        if self.bottom_tab == BottomTab::StreamTable
            && self.editor.selection != selection_before_canvas
        {
            ui.request_repaint();
        }
        if reveal.is_some() {
            // Opening the inspector can grow it over several layout passes.
            if self.editor.canvas_rect == previous_canvas && !ctx.will_discard() {
                self.reveal_target = None;
            } else {
                ctx.request_repaint();
            }
        }
        self.handle_project_action(project_action);
        canvas_response
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        use CommandId::*;
        menu_bar::show(
            ui,
            !self.dialog_open() && !self.editing_project_properties(),
            |ui, menu, trigger| {
                let builder = self.workspace_tab == WorkspaceTab::ModelBuilder;
                let profiles = matches!(menu, Menu::Tools)
                    .then(|| commands::utility_profile_commands(&self.editor));
                let mut rows = |ui: &mut Ui, ids: &[CommandId]| {
                    commands::show_items(self, ui, trigger, ids.iter().copied());
                };
                match menu {
                    Menu::File => {
                        rows(ui, &[New, Open, Save, SaveAs]);
                        ui.separator();
                        rows(
                            ui,
                            &[
                                SaveRevision,
                                RevisionHistory,
                                BackUpProject,
                                OpenProjectPackage,
                            ],
                        );
                        ui.separator();
                        rows(ui, &[Preferences, Exit]);
                    }
                    Menu::Edit => {
                        rows(ui, &[Undo, Redo]);
                        ui.separator();
                        rows(ui, &[Cut, Copy, Paste, Duplicate]);
                        ui.separator();
                        rows(ui, &[SelectAll, Delete, Rename]);
                        menu_bar::submenu(ui, "Arrange", |ui| {
                            rows(ui, &Arrangement::ALL.map(Arrange));
                        });
                    }
                    Menu::View => {
                        rows(ui, &[Fit, ZoomOut, ZoomIn, ZoomReset]);
                        ui.separator();
                        rows(ui, &[CopyTable]);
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
                            ui.separator();
                            rows(ui, &[ScaleUp, ScaleDown, ResetScale]);
                        });
                        rows(
                            ui,
                            &[ToggleInspector, TogglePalette, ToggleResults, ToggleMinimap],
                        );
                        ui.separator();
                        menu_bar::submenu(ui, "Export stream table", |ui| {
                            rows(ui, &CsvSeparator::ALL.map(ExportTable));
                        });
                        menu_bar::submenu(ui, "Results tools", |ui| {
                            rows(ui, &[CopyMessages, CopyEnergyStreams, StreamRows]);
                        });
                        ui.separator();
                        menu_bar::submenu(ui, "Layout", |ui| {
                            rows(ui, &LayoutPreset::ALL.map(ApplyLayout));
                        });
                        rows(ui, &[ToggleCanvasOnly, ResetLayout]);
                    }
                    Menu::Insert => {
                        if builder {
                            rows(
                                ui,
                                &[PlaceModule, ConnectModulePorts, DisconnectModulePorts],
                            );
                            return;
                        }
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
                        if builder {
                            rows(ui, &[EditModuleSource]);
                        } else {
                            rows(ui, &[Equipment, OpenModelBuilder]);
                        }
                    }
                    Menu::Tools => {
                        rows(
                            ui,
                            &[Components, EditComponents, PropertyModel, ChangeModel],
                        );
                        rows(ui, &[Workbench(commands::Workbench::Utilities)]);
                        menu_bar::submenu(ui, "Utility profile actions", |ui| {
                            rows(ui, &commands::UtilityAction::GENERAL.map(Utility));
                            if let Some(profiles) = &profiles {
                                rows(ui, profiles);
                            }
                        });
                        rows(ui, &[Workbench(commands::Workbench::PropertyAnalysis)]);
                        menu_bar::submenu(ui, "Analysis actions", |ui| {
                            rows(ui, &commands::AnalysisAction::ALL.map(Analysis));
                            rows(ui, &[CalculatePhasePlot]);
                        });
                        menu_bar::submenu(ui, "Worksheet", |ui| {
                            rows(ui, &commands::WorksheetAction::ALL.map(Worksheet));
                        });
                        menu_bar::submenu(ui, "Column catalogs", |ui| {
                            rows(ui, &commands::ColumnCatalogAction::ALL.map(ColumnCatalog));
                        });
                        rows(ui, &[InventoryStudy]);
                    }
                    Menu::Help => rows(
                        ui,
                        &[Shortcuts, SymbolReference, Units, About, CommandSearch],
                    ),
                }
            },
        );
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(confirmation) = self.confirm.clone() else {
            return;
        };
        let action = match confirmation {
            Confirmation::ProjectChanges(action) => action,
            Confirmation::SourceDraft(action) | Confirmation::ReactionDrafts(action) => {
                let source = matches!(self.confirm, Some(Confirmation::SourceDraft(_)));
                let (title, description, discard) = if source {
                    (
                        "Unsaved module source",
                        "The source draft belongs to this project. Save it in the model builder or discard it to continue.",
                        "Discard source draft and continue",
                    )
                } else {
                    (
                        "Unapplied reaction equations",
                        "Reaction equation drafts belong to this session. Apply them in the Reactions section of Properties or discard them to continue.",
                        "Discard equation drafts and continue",
                    )
                };
                let response = dialog_focus::modal(ctx, Id::unique(title), title, |ui| {
                    ui.set_width(360.0);
                    ui.heading(title);
                    ui.label(description);
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let keep = ui.button("Keep editing");
                        dialog_focus::initial(ui, &keep, &mut self.confirm_entering);
                        if keep.clicked() {
                            self.confirm = None;
                            if source {
                                self.select_workspace_tab(WorkspaceTab::ModelBuilder);
                            } else {
                                self.open_properties_section(PropertiesSection::Reactions);
                            }
                            dialog_focus::restore(ctx, self.confirm_opener.take());
                        }
                        let discard = ui.button(discard);
                        dialog_focus::tab_edges(ui, &keep, &discard);
                        if discard.clicked() {
                            self.confirm = None;
                            self.confirm_entering = true;
                            if source {
                                self.confirm_reaction_drafts(action);
                            } else {
                                self.confirm_project_changes(action);
                            }
                        }
                    });
                });
                if response.should_close() {
                    self.confirm = None;
                    dialog_focus::restore(ctx, self.confirm_opener.take());
                }
                return;
            }
        };
        let mut choice = None;
        let response = dialog_focus::modal(
            ctx,
            Id::unique("unsaved_changes"),
            "Unsaved changes",
            |ui| {
                ui.set_width(360.0);
                ui.heading("Unsaved changes");
                ui.label("The project has changes that are not saved. Save them first?");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let save = ui.button("Save");
                    if save.clicked() {
                        choice = Some(0);
                    }
                    if ui.button("Discard").clicked() {
                        choice = Some(1);
                    }
                    let cancel = ui.button("Cancel");
                    dialog_focus::initial(ui, &cancel, &mut self.confirm_entering);
                    dialog_focus::tab_edges(ui, &save, &cancel);
                    if cancel.clicked() {
                        choice = Some(2);
                    }
                });
            },
        );
        if choice.is_none() && !response.should_close() {
            return;
        }
        self.confirm = None;
        if choice == Some(1) || choice == Some(0) && self.save(false) {
            self.perform(action);
        }
        dialog_focus::restore(ctx, self.confirm_opener.take());
    }
}

fn project_feedback(ui: &mut Ui, feedback: &ProjectFeedback) -> bool {
    let theme = Theme::for_ui(ui);
    let dismiss = ui
        .horizontal_wrapped(|ui| {
            ui.strong(if feedback.is_error {
                "Project error"
            } else {
                "Project feedback"
            });
            let dismiss = ui
                .button("Dismiss")
                .accessible_name("Dismiss project feedback");
            theme.focus_outline(ui, &dismiss, -2.0);
            dismiss.clicked()
        })
        .inner;
    egui::ScrollArea::vertical()
        .id_salt(&feedback.message)
        .max_height((ui.ctx().content_rect().height() * 0.26).max(28.0))
        .show_viewport(ui, |ui, viewport| {
            let message = ui.add(
                egui::Label::new(&feedback.message)
                    .wrap()
                    .selectable(true)
                    .sense(egui::Sense::focusable_noninteractive()),
            );
            if message.has_focus() {
                let pages = ui.input_mut(|input| {
                    input.count_and_consume_key(Modifiers::NONE, Key::PageUp) as f32
                        - input.count_and_consume_key(Modifiers::NONE, Key::PageDown) as f32
                });
                if pages != 0.0 {
                    ui.scroll_with_delta(vec2(0.0, pages * viewport.height() * 0.8));
                }
            }
            if feedback.is_error {
                ui.ctx().accesskit_node_builder(message.id, |node| {
                    node.set_role(Role::Alert);
                    node.set_label(feedback.message.as_str());
                    node.clear_value();
                    node.set_live(egui::accesskit::Live::Assertive);
                });
            }
        });
    dismiss
}

fn status_bar(
    ui: &mut Ui,
    ed: &mut Editor,
    counts: panels::MessageCounts,
    messages_enabled: bool,
) -> Option<panels::MessageSeverity> {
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
    let timestamp = if let Some(when) = failure.and_then(|f| f.completed_at_unix_s) {
        let label = if failed {
            "Last attempt (this session)"
        } else {
            "Earlier failed solve (this session)"
        };
        Some(format!("{label} · {}", format_utc(when)))
    } else if let Some(r) = &ed.results
        && r.solved_at_unix_s != 0
    {
        Some(format!(
            "Last successful solve · {}",
            format_utc(r.solved_at_unix_s)
        ))
    } else {
        None
    };
    let count_link = |ui: &mut Ui, severity: panels::MessageSeverity, label: &str, name: &str| {
        let (glyph, color) = severity.style(&theme);
        let link = ui
            .add_enabled(
                messages_enabled,
                egui::Link::new(
                    RichText::new(format!("{glyph} {label}"))
                        .small()
                        .color(color),
                ),
            )
            .accessible_name(format!("Show {name}"));
        theme.focus_outline(ui, &link, -2.0);
        link.on_hover_text(name).clicked().then_some(severity)
    };
    if ui_style::short_workspace(ui) {
        ui.spacing_mut().interact_size.y = 22.0;
        return ui
            .horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut selected = None;
                    for (severity, label, name) in counts.groups().into_iter().rev() {
                        let count = label.split_whitespace().next().unwrap_or(&label);
                        selected = count_link(ui, severity, count, &name).or(selected);
                    }
                    ui.separator();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(RichText::new(model).small())
                            .on_hover_text(format!("Default package · {model}"));
                        let label = ui.add(egui::Label::new(status).truncate());
                        if let Some(timestamp) = timestamp {
                            label.on_hover_text(timestamp);
                        }
                    });
                    selected
                })
                .inner
            })
            .inner;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("Default package · {model}")).small());
        ui.separator();
        ui.label(status);
        if let Some(timestamp) = timestamp {
            ui.label(RichText::new(timestamp).small());
        }
        let mut selected = None;
        for (severity, label, name) in counts.groups() {
            selected = count_link(ui, severity, &label, &name).or(selected);
        }
        selected
    })
    .inner
}
