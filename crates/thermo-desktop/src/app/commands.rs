//! Shared command definitions and dispatch for the desktop editor.

use std::borrow::Cow;

use eframe::egui::{
    self, Context, Event, FocusDirection, Id, Key, KeyboardShortcut, Modifiers, Popup, Pos2,
    Response, Ui, ViewportCommand,
    accesskit::{Action, HasPopup},
    gui_zoom::kb_shortcuts,
};
use flowsheet_core::{PortDirection, PortMedium, PortRef, RecycleSolver, UnitKind, UnitSpec};

use super::{FlowsheetApp, Pending, WorkspaceTab, palette_categories, palette_kinds};
use crate::appearance::ThemePreset;
use crate::canvas::MenuRequest;
use crate::canvas_dialog::CanvasDialog;
use crate::editor::{Arrangement, Editor, Selection, SolveBlocker};
use crate::menu_bar;
use crate::panels::{self, PropertiesSection};
use crate::preferences::{self, PreferencesWindow};
use crate::stream_overlay::StreamOverlay;
use crate::view::snap;
use crate::workspace_layout::LayoutPreset;

mod dialog;
mod search;
mod specialist;
pub(super) use dialog::CommandDialog;
pub(super) use search::{SearchDialog, show_search};
use specialist::utility_profile_commands;
pub(crate) use specialist::{AnalysisAction, ColumnCatalogAction, UtilityAction, WorksheetAction};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Workbench {
    Utilities,
    PropertyAnalysis,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CsvSeparator {
    Preferred,
    Comma,
    Semicolon,
}

impl CsvSeparator {
    pub(crate) const ALL: [Self; 3] = [Self::Preferred, Self::Comma, Self::Semicolon];

    fn character(self, preferred: char) -> char {
        match self {
            Self::Preferred => preferred,
            Self::Comma => ',',
            Self::Semicolon => ';',
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReactionAction {
    Rename,
    Duplicate,
    MoveUp,
    MoveDown,
    AddToSet,
    Remove,
}

impl ReactionAction {
    pub(crate) const ALL: [Self; 6] = [
        Self::Rename,
        Self::Duplicate,
        Self::MoveUp,
        Self::MoveDown,
        Self::AddToSet,
        Self::Remove,
    ];

    pub(crate) fn command(self) -> Command {
        CommandId::Reaction(self).command()
    }

    pub(crate) fn menu_label(self) -> &'static str {
        match self {
            Self::Rename => "Rename",
            Self::Duplicate => "Duplicate",
            Self::MoveUp => "Move up",
            Self::MoveDown => "Move down",
            Self::AddToSet => "Add to set",
            Self::Remove => "Remove",
        }
    }
}

// Keep enumeration alongside the variants so new commands automatically appear in search.
macro_rules! command_ids {
    ($($id:ident $(($ty:ty) => $values:expr)?),+ $(,)?) => {
        /// Stable identity independent of presentation and current availability.
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum CommandId {
            $($id $(($ty))?,)+
        }

        impl CommandId {
            fn all() -> Vec<Self> {
                let mut ids = Vec::new();
                $(command_ids!(@add ids, $id $(, $values)?);)+
                ids
            }
        }
    };
    (@add $ids:ident, $id:ident) => { $ids.push(Self::$id) };
    (@add $ids:ident, $id:ident, $values:expr) => {
        $ids.extend(($values).into_iter().map(Self::$id))
    };
}

command_ids! {
    New,
    Open,
    OpenExample,
    Save,
    SaveAs,
    SaveRevision,
    RevisionHistory,
    BackUpProject,
    OpenProjectPackage,
    Preferences,
    CommandSearch,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    SelectAll,
    Arrange(Arrangement) => Arrangement::ALL,
    Delete,
    Rename,
    CreateSubflowsheet,
    AddToSubflowsheet,
    ToggleSubflowsheet,
    SubflowsheetSolveSettings,
    SaveSubflowsheetTemplate,
    UngroupSubflowsheet,
    OpenInspector,
    OpenModelBuilder,
    PlaceModule,
    ConnectModulePorts,
    DisconnectModulePorts,
    EditModuleSource,
    ShowInStreamTable,
    ShowInEnergyStreams,
    Fit,
    ZoomOut,
    ZoomIn,
    ZoomReset,
    ToggleInspector,
    TogglePalette,
    ToggleResults,
    ToggleMinimap,
    ToggleSpecifiedInputs,
    ToggleCanvasOnly,
    ApplyLayout(LayoutPreset) => LayoutPreset::ALL,
    ResetLayout,
    CopyTable,
    CopyMessages,
    CopyEnergyStreams,
    StreamRows,
    ExportTable(CsvSeparator) => CsvSeparator::ALL,
    Overlay(StreamOverlay) => StreamOverlay::ALL,
    Theme(Option<ThemePreset>) => preferences::theme_options(),
    InterfaceScale(u16) => preferences::SCALES,
    ScaleUp,
    ScaleDown,
    ResetScale,
    Insert(UnitKind) => palette_categories().flat_map(palette_kinds),
    InsertSubflowsheetTemplate,
    Connect,
    ConnectEnergy,
    Solve,
    CancelSolve,
    AutoSolve,
    RecycleMethod(RecycleSolver) => RecycleSolver::ALL,
    Equipment,
    Components,
    PropertyModel,
    EditComponents,
    ChangeModel,
    EditReactions,
    Reaction(ReactionAction) => ReactionAction::ALL,
    Workbench(Workbench) => [Workbench::Utilities, Workbench::PropertyAnalysis],
    Analysis(AnalysisAction) => AnalysisAction::ALL,
    CalculatePhasePlot,
    Worksheet(WorksheetAction) => WorksheetAction::ALL,
    ColumnCatalog(ColumnCatalogAction) => ColumnCatalogAction::ALL,
    Utility(UtilityAction) => UtilityAction::GENERAL,
    InventoryStudy,
    CaseStudies,
    Study(crate::study::StudyAction) => crate::study::StudyAction::ALL,
    Shortcuts,
    SymbolReference,
    Units,
    About,
}

pub(crate) struct Command {
    pub(crate) id: CommandId,
    pub(crate) label: &'static str,
    pub(crate) shortcut: Option<KeyboardShortcut>,
    pub(crate) alternate_shortcut: Option<KeyboardShortcut>,
}

#[derive(Clone, Copy)]
pub(crate) enum Check {
    None,
    Checkbox(bool),
    Radio(bool),
}

impl CommandId {
    pub(crate) fn result_reason(self, editor: &Editor) -> Option<&'static str> {
        (self == Self::CopyEnergyStreams && editor.fs.energy_streams().next().is_none())
            .then_some("Add an energy stream first.")
    }

    pub(crate) fn command(self) -> Command {
        use Key::*;
        use Modifiers as M;

        let cmd = |key| Some(KeyboardShortcut::new(M::COMMAND, key));
        let shifted = |key| Some(KeyboardShortcut::new(M::COMMAND | M::SHIFT, key));
        let plain = |key| Some(KeyboardShortcut::new(M::NONE, key));
        let (label, shortcut) = match self {
            Self::New => ("New project…", cmd(N)),
            Self::Open => ("Open…", cmd(O)),
            Self::OpenExample => ("Open example…", None),
            Self::Save => ("Save", cmd(S)),
            Self::SaveAs => ("Save as…", shifted(S)),
            Self::SaveRevision => ("Save revision…", None),
            Self::RevisionHistory => ("Revision history…", None),
            Self::BackUpProject => ("Back up project…", None),
            Self::OpenProjectPackage => ("Open project package…", None),
            Self::Preferences => ("Preferences…", cmd(Comma)),
            Self::CommandSearch => ("Command search…", cmd(K)),
            Self::Exit => ("Exit", None),
            Self::Undo => ("Undo", cmd(Z)),
            Self::Redo => ("Redo", cmd(Y)),
            Self::Cut => ("Cut", cmd(X)),
            Self::Copy => ("Copy", cmd(C)),
            Self::Paste => ("Paste", cmd(V)),
            Self::Duplicate => ("Duplicate", cmd(D)),
            Self::SelectAll => ("Select all", cmd(A)),
            Self::Arrange(arrangement) => (arrangement.label(), None),
            Self::Delete => ("Delete", plain(Delete)),
            Self::Rename => ("Rename tag…", plain(F2)),
            Self::CreateSubflowsheet => ("Create sub-flowsheet", None),
            Self::AddToSubflowsheet => ("Add to sub-flowsheet", None),
            Self::ToggleSubflowsheet => ("Minimize sub-flowsheet", None),
            Self::SubflowsheetSolveSettings => ("Sub-flowsheet solve settings\u{2026}", None),
            Self::SaveSubflowsheetTemplate => ("Save as template\u{2026}", None),
            Self::UngroupSubflowsheet => ("Ungroup sub-flowsheet", None),
            Self::OpenInspector => ("Open inspector", plain(Enter)),
            Self::OpenModelBuilder => ("Open model builder", None),
            Self::PlaceModule => ("Place module…", None),
            Self::ConnectModulePorts => ("Connect module ports", None),
            Self::DisconnectModulePorts => ("Disconnect module ports…", None),
            Self::EditModuleSource => ("Edit module source", None),
            Self::ShowInStreamTable => ("Show in stream table", None),
            Self::ShowInEnergyStreams => ("Show in energy streams", None),
            Self::Fit => ("Fit view", plain(F)),
            Self::ZoomOut => ("Zoom out", plain(Minus)),
            Self::ZoomIn => ("Zoom in", plain(Plus)),
            Self::ZoomReset => ("Zoom to 100 %", None),
            Self::ToggleInspector => ("Inspector", None),
            Self::TogglePalette => ("Palette", None),
            Self::ToggleResults => ("Results", None),
            Self::ToggleMinimap => ("Minimap", None),
            Self::ToggleSpecifiedInputs => ("Specified inputs", None),
            Self::ToggleCanvasOnly => ("Toggle canvas only", plain(F11)),
            Self::ApplyLayout(preset) => (preset.label(), None),
            Self::ResetLayout => ("Reset layout", None),
            Self::CopyTable => ("Copy stream table (tab-separated)", None),
            Self::CopyMessages => ("Copy messages (tab-separated)", None),
            Self::CopyEnergyStreams => ("Copy energy streams (tab-separated)", None),
            Self::StreamRows => ("Choose stream table rows", None),
            Self::ExportTable(CsvSeparator::Preferred) => ("Export stream table as CSV", None),
            Self::ExportTable(CsvSeparator::Comma) => ("Export stream table as CSV (comma)", None),
            Self::ExportTable(CsvSeparator::Semicolon) => {
                ("Export stream table as CSV (semicolon)", None)
            }
            Self::Overlay(mode) => (mode.menu_label(), None),
            Self::Theme(preset) => (preferences::theme_label(preset), None),
            Self::InterfaceScale(scale) => (preferences::scale_label(scale), None),
            Self::ScaleUp => (
                "Increase interface scale",
                Some(kb_shortcuts::ZOOM_IN_SECONDARY),
            ),
            Self::ScaleDown => ("Decrease interface scale", Some(kb_shortcuts::ZOOM_OUT)),
            Self::ResetScale => ("Reset interface scale", Some(kb_shortcuts::ZOOM_RESET)),
            Self::Insert(kind) => (kind.label(), None),
            Self::InsertSubflowsheetTemplate => ("Sub-flowsheet from template\u{2026}", None),
            Self::Connect => ("Connect…", None),
            Self::ConnectEnergy => ("Connect energy stream…", None),
            Self::Solve => ("Solve", plain(F5)),
            Self::CancelSolve => ("Cancel", plain(Escape)),
            Self::AutoSolve => ("Auto-solve after edits", None),
            Self::RecycleMethod(solver) => (solver.label(), None),
            Self::Equipment => ("Equipment and streams…", None),
            Self::Components => ("Components…", None),
            Self::PropertyModel => ("Property package…", None),
            Self::EditComponents => ("Edit components", None),
            Self::ChangeModel => ("Change package", None),
            Self::EditReactions => ("Edit in Properties → Reactions", None),
            Self::Reaction(action) => (
                match action {
                    ReactionAction::Rename => "Rename reaction",
                    ReactionAction::Duplicate => "Duplicate reaction",
                    ReactionAction::MoveUp => "Move reaction up",
                    ReactionAction::MoveDown => "Move reaction down",
                    ReactionAction::AddToSet => "Add reaction to set",
                    ReactionAction::Remove => "Remove reaction",
                },
                None,
            ),
            Self::Workbench(Workbench::Utilities) => ("Utilities…", None),
            Self::Workbench(Workbench::PropertyAnalysis) => ("Property analysis…", None),
            Self::Analysis(action) => (action.label(), None),
            Self::CalculatePhasePlot => ("Calculate phase plot", None),
            Self::Worksheet(action) => (action.label(), None),
            Self::ColumnCatalog(action) => (action.label(), None),
            Self::Utility(action) => (action.label(), None),
            Self::InventoryStudy => ("PI inventory study…", None),
            Self::CaseStudies => ("Sensitivity and case studies…", None),
            Self::Study(action) => (action.label(), None),
            Self::Shortcuts => ("Keyboard shortcuts", cmd(Slash)),
            Self::SymbolReference => ("Symbol reference (ISO 10628)", None),
            Self::Units => ("Units and conventions", None),
            Self::About => ("About", None),
        };
        Command {
            id: self,
            label,
            shortcut,
            alternate_shortcut: match self {
                Self::Redo => shifted(Z),
                Self::ScaleUp => Some(kb_shortcuts::ZOOM_IN),
                _ => None,
            },
        }
    }
}

impl Command {
    pub(crate) fn button(&self, ui: &mut Ui, label: &str, reason: Option<&str>) -> Response {
        let response = ui.add_enabled(reason.is_none(), egui::Button::new(label));
        if let Some(reason) = reason {
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_description(reason));
            response.on_disabled_hover_text(reason)
        } else {
            response
        }
    }

    pub(crate) fn shortcut_label(&self, ctx: &Context) -> Option<String> {
        self.shortcut.map(|shortcut| format_shortcut(ctx, shortcut))
    }

    fn shortcut_labels(&self, ctx: &Context) -> Option<String> {
        let mut label = self.shortcut_label(ctx)?;
        if let Some(alternate) = self.alternate_shortcut {
            label.push_str(" / ");
            label.push_str(&format_shortcut(ctx, alternate));
        }
        Some(label)
    }

    pub(crate) fn take_shortcut(&self, ctx: &Context) -> bool {
        [self.alternate_shortcut, self.shortcut]
            .into_iter()
            .flatten()
            .any(|shortcut| ctx.input_mut(|input| input.consume_shortcut(&shortcut)))
    }

    fn take_edit_shortcut(&self, ctx: &Context, editor: &Editor) -> bool {
        // Native eframe sends clipboard events in place of the key press.
        // Match the in-session unit payload's text so TSV is still ordinary text.
        self.take_shortcut(ctx)
            || ctx.input_mut(|input| {
                let Some(index) = input
                    .events
                    .iter()
                    .position(|event| match (self.id, event) {
                        (CommandId::Cut, Event::Cut) | (CommandId::Copy, Event::Copy) => {
                            editor.can_copy()
                        }
                        (CommandId::Paste, Event::Paste(text)) => editor.clipboard_matches(text),
                        _ => false,
                    })
                else {
                    return false;
                };
                input.events.remove(index);
                true
            })
    }

    fn menu_label(&self, editor: &Editor) -> Cow<'static, str> {
        match self.id {
            CommandId::Undo if editor.can_undo() => editor.undo_label().into(),
            CommandId::Redo if editor.can_redo() => editor.redo_label().into(),
            CommandId::Rename if editor.selected_window().is_some() => "Rename…".into(),
            CommandId::ToggleSubflowsheet
                if editor
                    .window_for_command()
                    .is_some_and(|i| editor.subflowsheets[i].minimized) =>
            {
                "Restore sub-flowsheet".into()
            }
            CommandId::Utility(action)
                if let Some(id) = action.profile()
                    && let Some(profile) = editor.utilities.profile(id) =>
            {
                format!("{} · {}", self.label, profile.name).into()
            }
            _ => self.label.into(),
        }
    }

    fn trial_reason(&self, app: &FlowsheetApp) -> Option<&'static str> {
        use CommandId::*;
        (app.detached_trial
            && matches!(
                self.id,
                New | Open
                    | OpenExample
                    | Save
                    | SaveAs
                    | SaveRevision
                    | RevisionHistory
                    | BackUpProject
                    | OpenProjectPackage
                    | Exit
                    | Preferences
                    | InterfaceScale(_)
                    | ScaleUp
                    | ScaleDown
                    | ResetScale
            ))
        .then_some("Return to the draft to use this command.")
    }

    pub(crate) fn disabled_reason(&self, app: &mut FlowsheetApp) -> Option<String> {
        use CommandId::*;
        if let Some(reason) = self.trial_reason(app) {
            return Some(reason.into());
        }
        if matches!(self.id, SaveRevision | RevisionHistory) {
            return app
                .revision_command_reason(self.id == SaveRevision)
                .map(str::to_owned);
        }
        if self.id == BackUpProject && app.editor.path.is_none() {
            return Some("Save the project before backing it up.".into());
        }
        if let Study(action) = self.id {
            return app.studies.disabled_reason(action, &mut app.editor);
        }
        if matches!(
            self.id,
            Analysis(_) | Utility(_) | EditComponents | ChangeModel
        ) && (app.editing_project_properties()
            || app.workspace_tab == WorkspaceTab::Properties && app.model_editor.is_some())
        {
            return Some("Finish reviewing the current project settings first.".into());
        }
        if self.id == OpenModelBuilder {
            return app.builder_entry_reason().map(str::to_owned);
        }
        let in_builder = app.workspace_tab == WorkspaceTab::ModelBuilder;
        if matches!(
            self.id,
            PlaceModule | ConnectModulePorts | DisconnectModulePorts | EditModuleSource
        ) || in_builder && matches!(self.id, Fit | ZoomIn | ZoomOut | ZoomReset)
        {
            return app
                .model_builder
                .as_ref()
                .filter(|_| in_builder)
                .map_or_else(
                    || Some("Open the model builder first.".into()),
                    |builder| {
                        builder
                            .command_reason(self.id, &app.editor)
                            .map(str::to_owned)
                    },
                );
        }
        let editor = &mut app.editor;
        match self.id {
            ApplyLayout(_)
            | ResetLayout
            | ToggleCanvasOnly
            | ToggleMinimap
            | ToggleSpecifiedInputs
            | Overlay(_)
                if in_builder =>
            {
                Some("This control applies to the flowsheet.".into())
            }
            Undo if !editor.can_undo() => Some("Nothing to undo.".into()),
            Redo if !editor.can_redo() => Some("Nothing to redo.".into()),
            Cut | Copy | Paste | Duplicate | SelectAll | Arrange(_) | Fit | ZoomOut | ZoomIn
            | ZoomReset | ToggleInspector | TogglePalette | ToggleResults
                if app.workspace_tab != WorkspaceTab::Flowsheet =>
            {
                Some("Open the flowsheet first.".into())
            }
            Cut | Copy | Duplicate if !editor.can_copy() => {
                Some("Select a unit on the canvas first.".into())
            }
            Paste if !editor.can_paste() => Some("Copy or cut a unit first.".into()),
            Delete | Rename | OpenInspector | ShowInStreamTable | ShowInEnergyStreams
            | CalculatePhasePlot | Worksheet(_) | ColumnCatalog(_)
                if app.workspace_tab == WorkspaceTab::ModelBuilder =>
            {
                Some("Open the flowsheet first.".into())
            }
            Delete | Rename if app.workspace_tab == WorkspaceTab::Properties => {
                Some("Open the flowsheet to edit the selection.".into())
            }
            SelectAll if editor.fs.units().next().is_none() => {
                Some("Place a unit on the canvas first.".into())
            }
            Arrange(arrangement)
                if editor.selected_units().count() < arrangement.minimum_units() =>
            {
                let count = arrangement.minimum_units();
                Some(format!("Select at least {count} units on the canvas."))
            }
            CreateSubflowsheet | AddToSubflowsheet | ToggleSubflowsheet | SubflowsheetSolveSettings
            | SaveSubflowsheetTemplate | UngroupSubflowsheet
                if app.workspace_tab != WorkspaceTab::Flowsheet =>
            {
                Some("Open the flowsheet first.".into())
            }
            CreateSubflowsheet if !editor.can_create_window() => Some(
                "Select at least two units or a whole sub-flowsheet. You can nest up to eight levels."
                    .into(),
            ),
            AddToSubflowsheet if editor.subflowsheets.is_empty() => {
                Some("Create a sub-flowsheet first.".into())
            }
            AddToSubflowsheet if editor.window_destinations().next().is_none() => Some(
                "Select units or whole sub-flowsheets that can move into another sub-flowsheet."
                    .into(),
            ),
            ToggleSubflowsheet | SubflowsheetSolveSettings | SaveSubflowsheetTemplate | UngroupSubflowsheet if editor.window_for_command().is_none() => {
                Some("Select a single sub-flowsheet or units within it.".into())
            }
            SaveSubflowsheetTemplate | InsertSubflowsheetTemplate if editor.package.is_none() => {
                Some("Choose a project property package first.".into())
            }
            Rename if editor.selected_window().is_some() => None,
            Rename | ShowInStreamTable | ShowInEnergyStreams if editor.selection_count() > 1 => {
                Some("Select a single item first.".into())
            }
            Delete | Rename | OpenInspector | ShowInStreamTable if editor.selection.is_none() => {
                Some("Select equipment or a stream first.".into())
            }
            ShowInStreamTable
                if matches!(editor.selection, Some(Selection::Stream(id))
                    if editor.fs.stream_medium(id) == Some(flowsheet_core::PortMedium::Energy)) =>
            {
                Some("Use Show in energy streams for this selection.".into())
            }
            ShowInEnergyStreams
                if !matches!(editor.selection, Some(Selection::Stream(id))
                    if editor.fs.stream_medium(id) == Some(flowsheet_core::PortMedium::Energy)) =>
            {
                Some("Select an energy stream first.".into())
            }
            EditReactions if selected_reactor(editor).is_none() => {
                Some("Select a single reactor first.".into())
            }
            Reaction(action) => {
                if app.workspace_tab != WorkspaceTab::Properties
                    || app.properties_section != PropertiesSection::Reactions
                {
                    Some("Open Properties → Reactions first.".into())
                } else {
                    app.reaction_editor
                        .command_reason(action, editor)
                        .map(str::to_owned)
                }
            }
            Components | PropertyModel | EditComponents | ChangeModel | EditReactions
            | Workbench(_) | InventoryStudy | RecycleMethod(_)
                if editor.package.is_none() =>
            {
                Some("Create or open a project first.".into())
            }
            Solve | AutoSolve
                if app.workspace_tab == WorkspaceTab::Properties && app.model_editor.is_some() =>
            {
                Some("Finish reviewing the package change first.".into())
            }
            Solve => solve_disabled_reason(editor),
            AutoSolve => editor
                .package_solve_blocker()
                .map(|blocker| blocker.reason()),
            CancelSolve if !editor.is_solving() => Some("No calculation is running.".into()),
            CopyTable | CopyMessages | CopyEnergyStreams | StreamRows | ExportTable(_)
                if in_builder =>
            {
                Some("Open the flowsheet first.".into())
            }
            CopyTable | CopyMessages | CopyEnergyStreams | StreamRows | ExportTable(_) => {
                self.id.result_reason(editor).map(str::to_owned)
            }
            Analysis(action) => {
                let package = editor
                    .package
                    .as_ref()
                    .map(|p| &editor.package_cache.get(p).built);
                app.property_analysis.command_reason(action, package)
            }
            CalculatePhasePlot => {
                match editor.selection.filter(|_| editor.selection_count() == 1) {
                    Some(Selection::Stream(id))
                        if editor.fs.stream_medium(id) == Some(PortMedium::Material) =>
                    {
                        editor.phase_plot_reason(id)
                    }
                    _ => Some("Select a single material stream first.".into()),
                }
            }
            Worksheet(action) => panels::worksheet_command_reason(editor, action),
            ColumnCatalog(action) => {
                panels::column_catalog_reason(editor, action).map(str::to_owned)
            }
            Utility(action) => app.utility_manager.command_reason(editor, action),
            _ => None,
        }
    }

    pub(crate) fn check(&self, app: &FlowsheetApp) -> Check {
        match self.id {
            CommandId::AutoSolve => Check::Checkbox(app.editor.auto_solve),
            CommandId::RecycleMethod(solver) => Check::Radio(app.editor.recycle_solver == solver),
            CommandId::ToggleMinimap => Check::Checkbox(app.minimap_visible()),
            CommandId::ToggleSpecifiedInputs => Check::Checkbox(app.preferences.specified_inputs),
            CommandId::ToggleCanvasOnly => {
                Check::Checkbox(app.workspace_layout.preset() == Some(LayoutPreset::CanvasOnly))
            }
            CommandId::ToggleInspector => {
                Check::Checkbox(app.workspace_layout.panels.inspector.visible)
            }
            CommandId::TogglePalette => {
                Check::Checkbox(app.workspace_layout.panels.palette.visible)
            }
            CommandId::ToggleResults => {
                Check::Checkbox(app.workspace_layout.panels.results.visible)
            }
            CommandId::ApplyLayout(preset) => {
                Check::Radio(app.workspace_layout.preset() == Some(preset))
            }
            CommandId::Overlay(mode) => Check::Radio(app.stream_overlay == mode),
            CommandId::Theme(preset) => Check::Radio(app.preferences.theme == preset),
            CommandId::InterfaceScale(scale) => {
                Check::Radio(app.preferences.appearance.scale == scale)
            }
            _ => Check::None,
        }
    }

    pub(crate) fn execute(&self, app: &mut FlowsheetApp, ctx: &Context, return_focus: Option<Id>) {
        self.execute_at(app, ctx, return_focus, None);
    }

    fn execute_at(
        &self,
        app: &mut FlowsheetApp,
        ctx: &Context,
        return_focus: Option<Id>,
        position: Option<Pos2>,
    ) {
        use CommandId::*;
        if self.trial_reason(app).is_some() {
            return;
        }
        let return_focus = return_focus.or_else(|| ctx.memory(|mem| mem.focused()));
        // The property editors need a focus target even when started outside a menu.
        let trigger = || return_focus.unwrap_or(Id::NULL);
        match self.id {
            OpenModelBuilder => {
                if app.builder_entry_reason().is_none()
                    && let Some(Selection::Unit(unit)) = app.editor.selection
                {
                    app.open_model_builder(unit, trigger(), None);
                }
            }
            PlaceModule | ConnectModulePorts | DisconnectModulePorts | EditModuleSource => {
                if app.workspace_tab == WorkspaceTab::ModelBuilder
                    && let Some(builder) = &mut app.model_builder
                {
                    builder.run_command(self.id, &app.editor, trigger(), None);
                    ctx.request_repaint();
                }
            }
            New => app.begin_project_setup(return_focus),
            Open => app.request(Pending::Open, return_focus),
            OpenExample => {
                app.example_picker = Some(super::examples::ExamplePicker::new(return_focus))
            }
            OpenProjectPackage => app.request(Pending::OpenProjectPackage, return_focus),
            BackUpProject => app.back_up_project(),
            Save | SaveAs => {
                app.save(self.id == SaveAs);
            }
            SaveRevision | RevisionHistory => {
                app.open_revision_dialog(self.id == SaveRevision, return_focus);
            }
            Preferences => app.preferences_window = Some(PreferencesWindow::new(return_focus)),
            CommandSearch => app.search_dialog = Some(SearchDialog::new(return_focus)),
            Exit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Undo | Redo => {
                let changed = if self.id == Undo {
                    app.editor.undo()
                } else {
                    app.editor.redo()
                };
                if changed {
                    ctx.request_repaint();
                }
            }
            Cut | Copy => {
                let tag = if self.id == Cut {
                    app.editor.cut()
                } else {
                    app.editor.copy()
                };
                if let Some(tag) = tag {
                    ctx.copy_text(tag);
                    ctx.request_repaint();
                }
            }
            Paste | Duplicate => {
                let added = if self.id == Paste {
                    app.editor.paste_at(position)
                } else {
                    app.editor.duplicate()
                };
                if added.is_some() {
                    ctx.request_repaint();
                }
            }
            SelectAll => {
                app.editor.select_all();
                ctx.request_repaint();
            }
            Arrange(arrangement) => {
                app.editor.arrange_selection(arrangement);
                ctx.request_repaint();
            }
            Delete => {
                if let Some(dialog) = CommandDialog::delete(&app.editor, return_focus) {
                    app.command_dialog = Some(dialog);
                } else {
                    app.editor.delete_selection();
                }
                ctx.request_repaint();
            }
            Rename => app.command_dialog = CommandDialog::rename(&app.editor, return_focus),
            CreateSubflowsheet => {
                app.editor.create_window();
                ctx.request_repaint();
            }
            AddToSubflowsheet => {
                app.command_dialog = Some(CommandDialog::add_to_subflowsheet(return_focus));
            }
            SubflowsheetSolveSettings => {
                if let Some(index) = app.editor.window_for_command() {
                    app.command_dialog = Some(CommandDialog::block_settings(
                        &app.editor.subflowsheets[index],
                        return_focus,
                    ));
                }
            }
            SaveSubflowsheetTemplate => {
                if let Some(index) = app.editor.window_for_command() {
                    app.command_dialog = Some(CommandDialog::save_template(
                        app.editor.subflowsheets[index].tag,
                        return_focus,
                    ));
                }
            }
            InsertSubflowsheetTemplate => {
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                app.command_dialog = Some(CommandDialog::insert_template(return_focus));
            }
            ToggleSubflowsheet | UngroupSubflowsheet => {
                if let Some(index) = app.editor.window_for_command() {
                    if self.id == ToggleSubflowsheet {
                        app.editor.toggle_window(index);
                    } else {
                        app.editor.ungroup_window(index);
                    }
                    ctx.request_repaint();
                }
            }
            OpenInspector => {
                if app.workspace_tab == WorkspaceTab::Properties {
                    app.select_workspace_tab(WorkspaceTab::Flowsheet);
                    app.reveal_target = app.editor.selection;
                    app.focus_inspector = true;
                }
                app.workspace_layout.panels.inspector.visible = true;
                ctx.request_repaint();
            }
            ShowInStreamTable | ShowInEnergyStreams => {
                app.bottom_tab = match self.id {
                    ShowInEnergyStreams => panels::BottomTab::EnergyStreams,
                    _ => panels::BottomTab::StreamTable,
                };
                if app.workspace_tab == WorkspaceTab::Properties {
                    app.select_workspace_tab(WorkspaceTab::Flowsheet);
                    app.reveal_target = app.editor.selection;
                    app.focus_results = Some(app.bottom_tab);
                }
                app.workspace_layout.panels.results.visible = true;
                ctx.request_repaint();
            }
            Fit => {
                if app.workspace_tab == WorkspaceTab::ModelBuilder {
                    if let Some(builder) = &mut app.model_builder {
                        builder.run_command(Fit, &app.editor, trigger(), None);
                    }
                } else {
                    app.editor.fit_requested = true;
                }
                ctx.request_repaint();
            }
            ZoomOut | ZoomIn | ZoomReset => {
                const STEP: f32 = 1.2;
                let zoom = active_zoom(app);
                let target = match self.id {
                    ZoomOut => zoom / STEP,
                    ZoomIn => zoom * STEP,
                    _ => 1.0,
                };
                set_canvas_zoom(app, ctx, target);
            }
            ToggleMinimap => app.preferences.minimap = Some(!app.minimap_visible()),
            ToggleSpecifiedInputs => {
                app.preferences.specified_inputs = !app.preferences.specified_inputs
            }
            ToggleInspector => app.workspace_layout.panels.inspector.visible ^= true,
            TogglePalette => app.workspace_layout.panels.palette.visible ^= true,
            ToggleResults => app.workspace_layout.panels.results.visible ^= true,
            ToggleCanvasOnly => {
                app.workspace_layout.toggle_canvas_only();
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                ctx.request_repaint();
            }
            ApplyLayout(preset) => {
                app.workspace_layout.apply(preset);
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                ctx.request_repaint();
            }
            ResetLayout => {
                app.workspace_layout.apply(LayoutPreset::Inspect);
                ctx.request_repaint();
            }
            CopyTable => {
                ctx.copy_text(panels::stream_table_tsv(&mut app.editor));
                app.editor.status = Some("Stream table copied as tab-separated text.".into());
                ctx.request_repaint();
            }
            CopyMessages | CopyEnergyStreams => {
                let (table, name) = if self.id == CopyMessages {
                    let items = panels::messages_of(&mut app.editor);
                    (panels::messages_tsv(&items, app.message_filter), "Messages")
                } else {
                    (
                        panels::energy_streams_tsv(&mut app.editor),
                        "Energy streams",
                    )
                };
                ctx.copy_text(table);
                app.editor.status = Some(format!("{name} copied as tab-separated text."));
                ctx.request_repaint();
            }
            StreamRows => {
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                app.workspace_layout.panels.results.visible = true;
                app.bottom_tab = panels::BottomTab::StreamTable;
                panels::open_stream_rows(ctx);
            }
            ExportTable(separator) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("CSV file", &["csv"])
                    .set_file_name("stream-table.csv")
                    .save_file()
                {
                    let preferred = app.editor.display().decimal().csv_separator();
                    app.export_stream_table(
                        &path,
                        separator.character(preferred),
                        panels::csv_component_ids(ctx),
                    );
                    ctx.request_repaint();
                }
            }
            Overlay(mode) => app.stream_overlay = mode,
            Theme(preset) => {
                app.preferences.theme = preset;
                ctx.request_repaint();
            }
            InterfaceScale(scale) => app.preferences.set_scale(ctx, scale),
            ScaleUp | ScaleDown | ResetScale => {
                let current = app.preferences.appearance.scale;
                let next = match self.id {
                    ScaleUp => preferences::SCALES
                        .into_iter()
                        .find(|&scale| scale > current),
                    ScaleDown => preferences::SCALES
                        .into_iter()
                        .rev()
                        .find(|&scale| scale < current),
                    _ => Some(100),
                };
                if let Some(scale) = next {
                    app.preferences.set_scale(ctx, scale);
                }
            }
            Insert(kind) => {
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                let added = if let Some(position) = position {
                    app.editor.try_add_unit_at(kind, position)
                } else {
                    let hint = app
                        .editor
                        .content_bounds()
                        .map(|bounds| egui::pos2(bounds.right() + 100.0, bounds.center().y))
                        .unwrap_or(Pos2::ZERO);
                    app.editor.try_add_unit_near(kind, hint)
                };
                if let Some(unit) = added {
                    app.palette.record_placement(kind);
                    if position.is_none() {
                        app.reveal_target = Some(Selection::Unit(unit));
                    }
                    ctx.request_repaint();
                }
            }
            Connect => {
                let anchor = unique_free_port(&app.editor, PortMedium::Material);
                app.canvas_dialog = Some(CanvasDialog::connect(trigger(), anchor));
            }
            ConnectEnergy => {
                app.select_workspace_tab(WorkspaceTab::Flowsheet);
                app.workspace_layout.panels.inspector.visible = true;
                let anchor = unique_free_port(&app.editor, PortMedium::Energy);
                app.canvas_dialog = Some(CanvasDialog::connect_energy(trigger(), anchor));
            }
            Solve => app.editor.start_solve(Some(ctx.clone())),
            CancelSolve => app.editor.cancel_solve(),
            AutoSolve => app.editor.set_auto_solve(!app.editor.auto_solve),
            RecycleMethod(solver) => app.editor.set_recycle_solver(solver),
            Equipment => app.canvas_dialog = Some(CanvasDialog::select(trigger())),
            Components => app.open_properties_section(PropertiesSection::Components),
            PropertyModel => app.open_properties_section(PropertiesSection::PropertyModel),
            EditComponents => {
                app.handle_project_action(Some(panels::ProjectAction::EditComponents(trigger())))
            }
            ChangeModel => {
                app.handle_project_action(Some(panels::ProjectAction::ChangeModel(trigger())))
            }
            EditReactions => {
                if let Some(unit) = selected_reactor(&app.editor) {
                    let assignment = unit.spec.reaction_set();
                    let set = assignment.and_then(|(kind, id)| {
                        id.filter(|id| {
                            app.editor
                                .fs
                                .reactions()
                                .sets()
                                .get(id)
                                .is_some_and(|set| set.kind == kind)
                        })
                    });
                    app.open_reactions(set, None);
                    app.reaction_editor
                        .require_set_kind(assignment.map(|(kind, _)| kind));
                }
            }
            Reaction(action) => app
                .reaction_editor
                .execute(action, &mut app.editor, trigger()),
            Utility(action) => {
                app.open_properties_section(PropertiesSection::Utilities);
                app.utility_manager.execute(&mut app.editor, action);
                ctx.request_repaint();
            }
            Analysis(action) => {
                app.open_properties_section(PropertiesSection::PropertyAnalysis);
                if let Some(package) = &app.editor.package
                    && let Ok(package) = &app.editor.package_cache.get(package).built
                {
                    app.property_analysis.execute(action, package, ctx);
                }
                ctx.request_repaint();
            }
            CalculatePhasePlot => {
                if let Some(Selection::Stream(id)) = app.editor.selection {
                    app.reveal_selection(Selection::Stream(id));
                    app.editor.calculate_phase_plot(id, ctx);
                }
            }
            Worksheet(action) => {
                if let Some(Selection::Unit(id)) = app.editor.selection {
                    app.reveal_selection(Selection::Unit(id));
                    panels::execute_worksheet_command(&mut app.editor, ctx, id, action);
                }
            }
            ColumnCatalog(action) => {
                if let Some(Selection::Unit(id)) = app.editor.selection {
                    app.reveal_selection(Selection::Unit(id));
                    panels::open_column_catalog(&app.editor, ctx, id, action);
                }
            }
            Workbench(workbench) => {
                app.open_properties_section(match workbench {
                    self::Workbench::Utilities => PropertiesSection::Utilities,
                    self::Workbench::PropertyAnalysis => PropertiesSection::PropertyAnalysis,
                });
            }
            InventoryStudy => {
                if !app.inventory_control_open {
                    app.inventory_control_entering = true;
                    app.inventory_control_opener = return_focus;
                }
                app.inventory_control_open = true;
            }
            CaseStudies => app
                .studies
                .open(app.workspace_tab == WorkspaceTab::Properties, return_focus),
            Study(action) => {
                use crate::study::StudyAction;
                match action {
                    StudyAction::Open => app
                        .studies
                        .open(app.workspace_tab == WorkspaceTab::Properties, return_focus),
                    StudyAction::Run | StudyAction::Resume => app.studies.show_window(return_focus),
                    _ => {}
                }
                app.studies.execute(action, &mut app.editor, ctx);
            }
            Shortcuts | Units | About => {
                app.command_dialog = Some(CommandDialog::information(self.id, return_focus));
            }
            SymbolReference => {
                ctx.open_url(egui::OpenUrl::new_tab(
                    "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/docs/design-reference/iso-10628/README.md",
                ));
            }
        }
    }
}

pub(crate) fn solve_disabled_reason(editor: &mut Editor) -> Option<String> {
    editor.solve_blocker().map(|blocker| match blocker {
        SolveBlocker::Running => "A calculation is running.".into(),
        SolveBlocker::Prerequisite(reason) => reason,
    })
}

pub(super) fn group_inspector_items(app: &mut FlowsheetApp) -> Vec<(Command, Option<String>)> {
    use CommandId::*;
    let template = app
        .editor
        .window_for_selection()
        .map(|_| SaveSubflowsheetTemplate);
    template
        .into_iter()
        .chain([Cut, Copy, Duplicate, Delete])
        .chain(Arrangement::ALL.map(Arrange))
        .map(|id| {
            let command = id.command();
            let disabled = command.disabled_reason(app);
            (command, disabled)
        })
        .collect()
}

pub(super) fn inspector_items(app: &mut FlowsheetApp) -> Vec<(Command, Option<String>)> {
    use CommandId::*;
    if app.editor.selection_count() != 1 {
        return Vec::new();
    }
    let items: &[_] = match app.editor.selection {
        Some(Selection::Unit(_)) if selected_reactor(&app.editor).is_some() => &[
            Rename,
            EditReactions,
            ShowInStreamTable,
            Cut,
            Copy,
            Duplicate,
            Delete,
        ],
        Some(Selection::Unit(_)) => &[Rename, ShowInStreamTable, Cut, Copy, Duplicate, Delete],
        Some(Selection::Stream(id)) => &[Rename, stream_table_command(&app.editor, id), Delete],
        None => &[],
    };
    items
        .iter()
        .copied()
        .chain(selection_specialist_items(&app.editor))
        .map(|id| {
            let command = id.command();
            let disabled = command.disabled_reason(app);
            (command, disabled)
        })
        .collect()
}

fn selection_specialist_items(editor: &Editor) -> Vec<CommandId> {
    use CommandId::*;
    if editor.selection_count() != 1 {
        return Vec::new();
    }
    match editor.selection {
        Some(Selection::Unit(id)) => match editor.fs.unit(id).map(|unit| &unit.spec) {
            Some(UnitSpec::Columns(_)) => ColumnCatalogAction::ALL.map(ColumnCatalog).to_vec(),
            Some(UnitSpec::SimpleLogical(
                flowsheet_core::units::SimpleLogicalSpec::Spreadsheet(_),
            )) => WorksheetAction::ALL.map(Worksheet).to_vec(),
            _ => Vec::new(),
        },
        Some(Selection::Stream(id)) if editor.fs.stream_medium(id) == Some(PortMedium::Energy) => {
            vec![CopyEnergyStreams]
        }
        Some(Selection::Stream(_)) => vec![CalculatePhasePlot, CopyTable, StreamRows],
        None => Vec::new(),
    }
}

fn selected_reactor(editor: &Editor) -> Option<&flowsheet_core::Unit> {
    if let Some(Selection::Unit(id)) = editor.selection
        && editor.selection_count() == 1
    {
        editor
            .fs
            .unit(id)
            .filter(|unit| unit.kind.group() == flowsheet_core::UnitGroup::Reactors)
    } else {
        None
    }
}

fn stream_table_command(editor: &Editor, id: flowsheet_core::StreamId) -> CommandId {
    if editor.fs.stream_medium(id) == Some(flowsheet_core::PortMedium::Energy) {
        CommandId::ShowInEnergyStreams
    } else {
        CommandId::ShowInStreamTable
    }
}

fn unique_free_port(editor: &Editor, medium: PortMedium) -> Option<(PortRef, PortDirection)> {
    let mut ports = selected_free_ports(editor, medium);
    ports.next().filter(|_| ports.next().is_none())
}

fn selected_free_ports(
    editor: &Editor,
    medium: PortMedium,
) -> impl Iterator<Item = (PortRef, PortDirection)> + '_ {
    editor
        .selection
        .filter(|_| editor.selection_count() == 1)
        .and_then(|item| match item {
            Selection::Unit(id) => editor.fs.unit(id),
            Selection::Stream(_) => None,
        })
        .into_iter()
        .flat_map(move |unit| {
            unit.ports()
                .into_iter()
                .enumerate()
                .filter_map(move |(index, spec)| {
                    let port = PortRef::new(unit.id, index);
                    (spec.medium == medium && editor.fs.stream_at(port).is_none())
                        .then_some((port, spec.direction))
                })
        })
}

pub(super) fn active_zoom(app: &FlowsheetApp) -> f32 {
    if app.workspace_tab == WorkspaceTab::ModelBuilder
        && let Some(builder) = &app.model_builder
    {
        return builder.zoom();
    }
    app.editor.viewport.zoom
}

pub(super) fn set_canvas_zoom(app: &mut FlowsheetApp, ctx: &Context, zoom: f32) {
    if app.workspace_tab == WorkspaceTab::ModelBuilder {
        if let Some(builder) = &mut app.model_builder
            && builder
                .command_reason(CommandId::ZoomReset, &app.editor)
                .is_none()
        {
            builder.set_zoom(zoom);
            ctx.request_repaint();
        }
        return;
    }
    let editor = &mut app.editor;
    let canvas = editor.canvas_rect;
    if canvas.is_positive() {
        editor
            .viewport
            .set_zoom_about(canvas, canvas.center(), zoom);
        editor.fit_requested = false;
        editor.refit_on_resize = false;
        ctx.request_repaint();
    }
}

pub(super) fn project_shortcuts(app: &mut FlowsheetApp, ctx: &Context) {
    use CommandId::*;
    // Use egui's standard bindings with the same scale choices as the View menu.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    if ctx.memory(|mem| mem.top_modal_layer().is_some()) {
        return;
    }
    for id in [ResetScale, ScaleUp, ScaleDown] {
        let command = id.command();
        if command.take_shortcut(ctx) {
            command.execute(app, ctx, None);
            break;
        }
    }
    for id in [Preferences, CommandSearch] {
        let command = id.command();
        if !app.dialog_open() && command.take_shortcut(ctx) {
            command.execute(app, ctx, None);
        }
    }
    // Save As takes precedence when the input also matches Save.
    for id in [SaveAs, Save, OpenExample, Open, New, Shortcuts] {
        if app.dialog_open() || app.editing_project_properties() {
            break;
        }
        let command = id.command();
        if command.take_shortcut(ctx) {
            command.execute(app, ctx, None);
        }
    }
    if app.dialog_open() || app.editing_project_properties() {
        return;
    }
    let canvas_only = ToggleCanvasOnly.command();
    let fresh_f11 = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::F11,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    });
    if fresh_f11 && canvas_only.disabled_reason(app).is_none() && canvas_only.take_shortcut(ctx) {
        canvas_only.execute(app, ctx, None);
    }
    let text_focused = ctx.text_edit_focused();
    let quantity_committed =
        app.workspace_tab == WorkspaceTab::Flowsheet && panels::committed_quantity_focused(ctx);
    let solve = Solve.command();
    if (app.workspace_tab == WorkspaceTab::Flowsheet || app.model_editor.is_none())
        && (!text_focused || quantity_committed)
        && !Popup::is_any_open(ctx)
        && solve.take_shortcut(ctx)
    {
        solve.execute(app, ctx, None);
    }
    if (!text_focused || quantity_committed)
        && !egui::Popup::is_any_open(ctx)
        && app.editor.drag.is_none()
    {
        // Redo takes precedence because Ctrl+Shift+Z also matches Ctrl+Z.
        for id in [Redo, Undo, Cut, Copy, Paste, Duplicate, SelectAll, Rename] {
            if text_focused && !matches!(id, Undo | Redo) {
                continue;
            }
            if app.workspace_tab != WorkspaceTab::Flowsheet && !matches!(id, Undo | Redo) {
                continue;
            }
            let command = id.command();
            if command.take_edit_shortcut(ctx, &app.editor) {
                if command.disabled_reason(app).is_none() {
                    command.execute(app, ctx, None);
                }
                break;
            }
        }
    }
}

pub(super) fn show_items(
    app: &mut FlowsheetApp,
    ui: &mut Ui,
    trigger: Id,
    items: impl IntoIterator<Item = CommandId>,
) {
    show_items_at(app, ui, trigger, items, None);
}

fn show_items_at(
    app: &mut FlowsheetApp,
    ui: &mut Ui,
    trigger: Id,
    items: impl IntoIterator<Item = CommandId>,
    position: Option<Pos2>,
) {
    for id in items {
        let command = id.command();
        let disabled = command.disabled_reason(app);
        if id == CommandId::AddToSubflowsheet && disabled.is_none() {
            let mut destination = None;
            menu_bar::submenu(ui, command.label, |ui| {
                for (index, path) in app.editor.window_destinations() {
                    if menu_bar::context_action(ui, &path) {
                        destination = Some(index);
                    }
                }
            });
            if let Some(index) = destination {
                app.editor.add_to_window(index);
                ui.request_repaint();
            }
            continue;
        }
        if menu_bar::command(
            ui,
            &command,
            &command.menu_label(&app.editor),
            disabled.as_deref(),
            command.check(app),
        ) {
            command.execute_at(app, ui.ctx(), Some(trigger), position);
            if id == CommandId::OpenInspector
                && position.is_some()
                && !ui.input(|input| input.pointer.any_click())
            {
                focus_inspector_from_canvas(app, ui.ctx(), trigger);
            }
        }
    }
}

pub(super) const SUBFLOWSHEET_COMMANDS: [CommandId; 6] = [
    CommandId::CreateSubflowsheet,
    CommandId::AddToSubflowsheet,
    CommandId::ToggleSubflowsheet,
    CommandId::SubflowsheetSolveSettings,
    CommandId::SaveSubflowsheetTemplate,
    CommandId::UngroupSubflowsheet,
];

pub(crate) fn show_shortcuts(ui: &mut Ui) {
    use CommandId::*;
    egui::Grid::new("shortcuts").striped(true).show(ui, |ui| {
        for id in [
            New,
            Open,
            Save,
            SaveAs,
            Preferences,
            CommandSearch,
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            Duplicate,
            SelectAll,
            Solve,
            CancelSolve,
            Delete,
            Rename,
            OpenInspector,
            ZoomOut,
            ZoomIn,
            Fit,
            ToggleCanvasOnly,
            Shortcuts,
            ScaleUp,
            ScaleDown,
            ResetScale,
        ] {
            let command = id.command();
            if let Some(shortcut) = command.shortcut_labels(ui.ctx()) {
                ui.label(command.label.trim_end_matches('…'));
                ui.label(shortcut);
                ui.end_row();
            }
        }
        for (label, shortcut) in [
            ("Filter units", "/"),
            ("Focus first palette result", "Down arrow"),
            ("Place focused unit", "Enter"),
            ("Clear palette filter", "Esc"),
        ] {
            ui.label(label);
            ui.label(shortcut);
            ui.end_row();
        }
        for id in [ToggleInspector, TogglePalette, ToggleResults] {
            ui.label(id.command().label);
            ui.label("View menu");
            ui.end_row();
        }
    });
}

fn format_shortcut(ctx: &Context, shortcut: KeyboardShortcut) -> String {
    let label = ctx.format_shortcut(&shortcut);
    let key = shortcut.logical_key;
    if matches!(key, Key::Comma | Key::Equals | Key::Minus | Key::Plus)
        && let Some(prefix) = label.strip_suffix(key.name())
    {
        return format!("{prefix}{}", key.symbol_or_name());
    }
    label
}

pub(super) fn canvas_menu(
    app: &mut FlowsheetApp,
    response: &Response,
    request: Option<MenuRequest>,
    dialog_open: bool,
) {
    use CommandId::*;
    let ctx = &response.ctx;
    let id = Popup::default_response_id(response);
    if dialog_open {
        Popup::close_id(ctx, id);
        return;
    }
    if app.editor.drag.is_none() && crate::canvas::delete_requested(response) {
        Delete.command().execute(app, ctx, Some(response.id));
        return;
    }
    ctx.accesskit_node_builder(response.id, |node| {
        node.set_has_popup(HasPopup::Menu);
        node.add_action(Action::ShowContextMenu);
    });
    if let Some(request) = request {
        let ed = &app.editor;
        let position = snap(ed.viewport.to_world(response.rect, request.anchor));
        ctx.data_mut(|data| data.insert_temp(id, (request.anchor, position, request.keyboard)));
        Popup::open_id(ctx, id);
    } else if !Popup::is_any_open(ctx) && response.has_focus() && !ctx.text_edit_focused() {
        let shortcut = [Solve, ZoomOut, ZoomIn, Fit]
            .into_iter()
            .map(CommandId::command)
            .find(|command| command.take_shortcut(ctx));
        let inspect = OpenInspector.command();
        if let Some(command) = shortcut {
            command.execute(app, ctx, Some(response.id));
        } else if app.editor.drag.is_none()
            && app.editor.selection.is_some()
            && inspect.take_shortcut(ctx)
        {
            inspect.execute(app, ctx, Some(response.id));
            focus_inspector_from_canvas(app, ctx, response.id);
        }
    }
    if !Popup::is_id_open(ctx, id) {
        return;
    }
    let Some((anchor, position, keyboard)) =
        ctx.data(|data| data.get_temp::<(Pos2, Pos2, bool)>(id))
    else {
        return;
    };
    let selection = app.editor.selection;
    let grouped = app.editor.selection_count() > 1;
    let name = if grouped {
        "Selection context menu"
    } else {
        match selection {
            Some(Selection::Unit(_)) => "Unit context menu",
            Some(Selection::Stream(_)) => "Stream context menu",
            None => "Canvas context menu",
        }
    };
    let popup = Popup::menu(response)
        .open_memory(None)
        .at_position(anchor)
        .accessible_name(name)
        .style(crate::ui_style::menu)
        .show(|ui| {
            if keyboard && !ui.is_sizing_pass() {
                response.request_focus();
                ui.memory_mut(|mem| mem.move_focus(FocusDirection::Down));
                ui.data_mut(|data| data.insert_temp(id, (anchor, position, false)));
            }
            let rows = |app: &mut FlowsheetApp, ui: &mut Ui, ids: &[CommandId]| {
                show_items_at(app, ui, response.id, ids.iter().copied(), Some(position));
            };
            let windows = SUBFLOWSHEET_COMMANDS
                .into_iter()
                .filter(|id| id.command().disabled_reason(app).is_none())
                .collect::<Vec<_>>();
            rows(app, ui, &windows);
            if grouped {
                if app.editor.selected_window().is_some() {
                    rows(app, ui, &[Rename]);
                }
                rows(app, ui, &[OpenInspector, Cut, Copy, Duplicate, Delete]);
                if app.editor.selected_units().count() > 1 {
                    menu_bar::submenu(ui, "Arrange", |ui| {
                        rows(app, ui, &Arrangement::ALL.map(Arrange));
                    });
                }
                return;
            }
            match selection {
                Some(Selection::Unit(_)) => {
                    if matches!(selection, Some(Selection::Unit(id))
                        if app.editor.fs.unit(id).is_some_and(|unit| unit.kind == UnitKind::UserUnit))
                    {
                        rows(app, ui, &[OpenModelBuilder]);
                    }
                    if selected_reactor(&app.editor).is_some() {
                        rows(app, ui, &[EditReactions]);
                    }
                    rows(app, ui, &[OpenInspector, Rename, Connect]);
                    if selected_free_ports(&app.editor, PortMedium::Energy).next().is_some() {
                        rows(app, ui, &[ConnectEnergy]);
                    }
                    rows(
                        app,
                        ui,
                        &[
                            ShowInStreamTable,
                            Cut,
                            Copy,
                            Duplicate,
                            Delete,
                        ],
                    );
                }
                Some(Selection::Stream(id)) => {
                    let table = stream_table_command(&app.editor, id);
                    rows(app, ui, &[OpenInspector, Rename, table, Delete])
                }
                None => {
                    menu_bar::submenu(ui, "Add unit here", |ui| {
                        for category in palette_categories() {
                            menu_bar::submenu(ui, category.label(), |ui| {
                                show_items_at(
                                    app,
                                    ui,
                                    response.id,
                                    palette_kinds(category).map(Insert),
                                    Some(position),
                                );
                            });
                        }
                    });
                    rows(app, ui, &[Paste, Fit]);
                    menu_bar::submenu(ui, "Stream overlay", |ui| {
                        rows(app, ui, &StreamOverlay::ALL.map(Overlay));
                    });
                }
            }
            rows(app, ui, &selection_specialist_items(&app.editor));
        });
    if popup.is_some_and(|popup| popup.response.should_close())
        && !ctx.input(|input| input.pointer.any_click())
    {
        ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        response.request_focus();
        ctx.request_repaint();
    }
}

fn focus_inspector_from_canvas(app: &mut FlowsheetApp, ctx: &Context, canvas: Id) {
    app.focus_inspector = true;
    app.reveal_target = app.editor.selection;
    ctx.data_mut(|data| data.insert_temp(crate::canvas::inspector_return_id(), canvas));
}
