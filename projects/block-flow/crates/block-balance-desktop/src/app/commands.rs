use block_balance::{Chart, Direction, Endpoint, FlowMedium, Id, ProcessExample, Quantity, Role};
use eframe::egui::{self, Context, Key, KeyboardShortcut, Modifiers, Popup, Response, Ui};
use engineering_desktop_style::commands::{command_button, shortcuts_available};

use super::{Action, App, Layout, View, block_position};
use crate::{canvas::MenuRequest, diagram::Placement};
use Command::*;
use engineering_desktop_style::dialog::DialogFocus;

#[derive(Clone, Copy)]
pub(crate) enum Command {
    New,
    Open,
    Save,
    SaveAs,
    ExportCsv,
    ExportSvg,
    Undo,
    Redo,
    Delete,
    GroupStage,
    UngroupStage,
    CollapseStage,
    ExpandStage,
    Diagram,
    Mass,
    Energy,
    Table,
    AddProcess,
    AddSource,
    AddSink,
    PlaceProcess,
    PlaceSource,
    PlaceSink,
    Fit,
    ZoomOut,
    ZoomIn,
    SankeyAppearance,
    Returns,
    Draw,
    Review,
    CanvasOnly,
    ShowPalette,
    ShowInspector,
    MaterialFlow,
    EnergyFlow,
    Library,
    Properties,
    Preferences,
    QuickStart,
    Search,
    Example,
    Plant(ProcessExample),
}

const MENUS: &[(&str, &[Command])] = &[
    (
        "File",
        &[New, Open, Save, SaveAs, ExportCsv, ExportSvg, Preferences],
    ),
    ("Edit", &[Undo, Redo, Delete, GroupStage, UngroupStage]),
    (
        "View",
        &[
            Diagram,
            Mass,
            Energy,
            Table,
            Fit,
            ZoomOut,
            ZoomIn,
            Returns,
            SankeyAppearance,
            CollapseStage,
            ExpandStage,
        ],
    ),
    (
        "Insert",
        &[
            AddProcess,
            AddSource,
            AddSink,
            PlaceProcess,
            PlaceSource,
            PlaceSink,
            MaterialFlow,
            EnergyFlow,
            Library,
        ],
    ),
    ("Tools", &[Properties]),
    ("Help", &[QuickStart, Search]),
];

const LAYOUT_COMMANDS: &[Command] = &[Draw, Review, CanvasOnly, ShowPalette, ShowInspector];

impl Command {
    pub(crate) fn label(self) -> &'static str {
        match self {
            New => "New",
            Open => "Open…",
            Save => "Save",
            SaveAs => "Save as…",
            ExportCsv => "Export CSV…",
            ExportSvg => "Export SVG…",
            Undo => "Undo",
            Redo => "Redo",
            Delete => "Delete selected",
            GroupStage => "Group blocks into stage…",
            UngroupStage => "Ungroup stage",
            CollapseStage => "Collapse stage",
            ExpandStage => "Expand stage",
            Diagram => "Block Flow",
            Mass => "Mass Sankey",
            Energy => "Energy Sankey",
            Table => "Balance Table",
            AddProcess => "Add process block",
            AddSource => "Add source",
            AddSink => "Add sink",
            PlaceProcess => "Place process block",
            PlaceSource => "Place source",
            PlaceSink => "Place sink",
            Fit => "Fit diagram",
            ZoomOut => "Zoom out",
            ZoomIn => "Zoom in",
            SankeyAppearance => "Appearance…",
            Returns => "Returns",
            Draw => "Draw",
            Review => "Review",
            CanvasOnly => "Canvas only",
            ShowPalette => "Show palette",
            ShowInspector => "Show inspector",
            MaterialFlow => "Add material flow",
            EnergyFlow => "Add energy flow",
            Library => "Block library…",
            Properties => "Process properties…",
            Preferences => "Preferences…",
            QuickStart => "Quick start",
            Search => "Command search…",
            Example => "Basic balance",
            Plant(example) => example.label(),
        }
    }

    fn shortcut(self) -> Option<KeyboardShortcut> {
        let (modifiers, key) = match self {
            New => (Modifiers::COMMAND, Key::N),
            Open => (Modifiers::COMMAND, Key::O),
            Save => (Modifiers::COMMAND, Key::S),
            SaveAs => (Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
            Search => (Modifiers::COMMAND, Key::K),
            Preferences => (Modifiers::COMMAND, Key::Comma),
            Undo => (Modifiers::COMMAND, Key::Z),
            Redo => (Modifiers::COMMAND, Key::Y),
            Delete => (Modifiers::NONE, Key::Delete),
            _ => return None,
        };
        Some(KeyboardShortcut::new(modifiers, key))
    }

    fn take_shortcut(self, ctx: &Context) -> bool {
        let alternate = matches!(self, Redo)
            .then(|| KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z));
        alternate
            .into_iter()
            .chain(self.shortcut())
            .any(|shortcut| ctx.input_mut(|input| input.consume_shortcut(&shortcut)))
    }

    fn view(self) -> Option<View> {
        match self {
            Diagram => Some(View::Diagram),
            Mass => Some(View::Mass),
            Energy => Some(View::Energy),
            Table => Some(View::Table),
            _ => None,
        }
    }

    fn disabled(self, app: &App) -> Option<&'static str> {
        match self {
            Fit | ZoomIn | ZoomOut if app.view == View::Table => {
                Some("Open Block Flow or a Sankey to adjust the view.")
            }
            Fit | ZoomIn | ZoomOut | Returns if app.sankey_quantity().is_some() => {
                let evaluation = app
                    .document
                    .evaluate_with_properties(app.property_worker.result());
                let chart = Chart::new(&app.document, &evaluation, app.sankey_quantity().unwrap());
                if chart.blocks.is_empty() {
                    Some("There is no chart to navigate.")
                } else if matches!(self, Returns)
                    && !chart.ribbons.iter().any(|ribbon| ribbon.is_return)
                {
                    Some("This chart has no return flows.")
                } else {
                    None
                }
            }
            SankeyAppearance | Returns if app.sankey_quantity().is_none() => {
                Some("Open a Mass or Energy Sankey.")
            }
            Draw | Review | CanvasOnly | ShowPalette | ShowInspector
                if app.sankey_quantity().is_some() =>
            {
                Some("Open Block Flow or the Balance Table to change the workspace layout.")
            }
            Undo if app.history.undo_label().is_none() => Some("Nothing to undo."),
            Redo if app.history.redo_label().is_none() => Some("Nothing to redo."),
            Delete if app.selected.is_none() => Some("Select a block or flow to delete."),
            Delete if app.selected.and_then(|id| app.document.stage(id)).is_some() => {
                Some("Use Ungroup stage to remove the stage.")
            }
            GroupStage if !app.can_add_stage() => {
                Some("Add at least two ungrouped process blocks.")
            }
            UngroupStage | CollapseStage | ExpandStage => {
                let Some(stage) = app.selected.and_then(|id| app.document.stage(id)) else {
                    return Some("Select a stage.");
                };
                match self {
                    CollapseStage if stage.collapsed => Some("The stage is already collapsed."),
                    ExpandStage if !stage.collapsed => Some("The stage is already expanded."),
                    _ => None,
                }
            }
            MaterialFlow | EnergyFlow => {
                let medium = self.medium();
                match app.connection() {
                    None => Some("Choose an outlet and inlet to connect."),
                    Some((from, to)) if !app.document.can_connect_ports(from, to, medium) => {
                        Some("Choose different blocks and compatible, unconnected ports.")
                    }
                    _ => None,
                }
            }
            ExportSvg => {
                let Some(quantity) = app.sankey_quantity() else {
                    return Some("Open a Mass or Energy Sankey to export SVG.");
                };
                let evaluation = app
                    .document
                    .evaluate_with_properties(app.property_worker.result());
                svg_disabled(&Chart::new(&app.document, &evaluation, quantity))
            }
            _ => None,
        }
    }

    fn medium(self) -> FlowMedium {
        if matches!(self, MaterialFlow) {
            FlowMedium::Material
        } else {
            FlowMedium::Energy
        }
    }
}

pub(crate) fn svg_disabled(chart: &Chart) -> Option<&'static str> {
    chart.export_blocker()
}

fn all() -> impl Iterator<Item = Command> {
    MENUS
        .iter()
        .flat_map(|(_, commands)| commands.iter().copied())
        .chain(LAYOUT_COMMANDS.iter().copied())
        .chain(examples())
}

fn examples() -> impl Iterator<Item = Command> {
    std::iter::once(Example).chain(
        ProcessExample::PLANTS
            .into_iter()
            .chain(ProcessExample::power_to_liquid())
            .map(Plant),
    )
}

impl App {
    pub(super) fn sankey_quantity(&self) -> Option<Quantity> {
        match self.view {
            View::Mass => Some(Quantity::Mass),
            View::Energy => Some(Quantity::Energy),
            _ => None,
        }
    }

    fn connection(&self) -> Option<(Endpoint, Endpoint)> {
        let endpoint = |id, port: Option<usize>, direction| {
            let block = self
                .document
                .blocks
                .iter()
                .find(|block| Some(block.id) == id)?;
            if block.template.is_none() {
                return Some(Endpoint::block(block.id));
            }
            let candidate = |index| Endpoint {
                block: block.id,
                port: Some(index),
            };
            if let Some(port) =
                port.filter(|&index| self.document.port_is_free(candidate(index), direction))
            {
                return Some(candidate(port));
            }
            let mut available = block
                .template
                .as_ref()?
                .ports
                .iter()
                .enumerate()
                .filter(|(_, port)| port.direction == direction)
                .map(|(index, _)| index)
                .map(candidate)
                .filter(|&port| self.document.port_is_free(port, direction));
            let first = available.next()?;
            available.next().is_none().then_some(first)
        };
        Some((
            endpoint(self.start, self.start_port, Direction::Outlet)?,
            endpoint(self.end, self.end_port, Direction::Inlet)?,
        ))
    }

    pub(super) fn command_menus(&mut self, ui: &mut Ui) {
        let height = ui.ctx().content_rect().height();
        egui::MenuBar::new().ui(ui, |ui| {
            for &(label, commands) in MENUS {
                let menu = ui.menu_button(label, |ui| {
                    if height < 340.0 {
                        egui::ScrollArea::vertical()
                            .max_height((height - 56.0).max(56.0))
                            .show(ui, |ui| self.menu_contents(ui, label, commands))
                            .inner
                    } else {
                        self.menu_contents(ui, label, commands)
                    }
                });
                if label == "View" {
                    self.fallback_focus = Some(menu.response.id);
                }
                if let Some(command) = menu.inner.flatten() {
                    self.execute(
                        command,
                        ui.ctx(),
                        Some(menu.response.id),
                        ui.visuals().dark_mode,
                    );
                }
            }
        });
    }

    fn menu_contents(&mut self, ui: &mut Ui, label: &str, commands: &[Command]) -> Option<Command> {
        let selected = self.menu_selection(ui, commands.iter().copied());
        match label {
            "File" => selected.or(self.examples_selection(ui).inner.flatten()),
            "View" => {
                ui.separator();
                let layout = ui.menu_button("Workspace layout", |ui| {
                    self.menu_selection(ui, LAYOUT_COMMANDS.iter().copied())
                });
                self.stages_menu(ui);
                selected.or(layout.inner.flatten())
            }
            _ => selected,
        }
    }

    fn menu_selection(
        &self,
        ui: &mut Ui,
        commands: impl IntoIterator<Item = Command>,
    ) -> Option<Command> {
        commands
            .into_iter()
            .filter(|&command| self.command_row(ui, command, true).clicked())
            .last()
    }

    fn examples_selection(&self, ui: &mut Ui) -> egui::InnerResponse<Option<Option<Command>>> {
        ui.menu_button("Examples", |ui| self.menu_selection(ui, examples()))
    }

    pub(super) fn examples_menu(&mut self, ui: &mut Ui) {
        let menu = self.examples_selection(ui);
        if let Some(command) = menu.inner.flatten() {
            self.execute(
                command,
                ui.ctx(),
                Some(menu.response.id),
                ui.visuals().dark_mode,
            );
        }
    }

    fn command_row(&self, ui: &mut Ui, command: Command, menu: bool) -> Response {
        let response = command_button(
            ui,
            command.label(),
            command.shortcut(),
            command.disabled(self),
            menu,
            match command {
                Draw => self.layout == Layout::DRAW,
                Review => self.layout == Layout::REVIEW,
                CanvasOnly => self.layout == Layout::CANVAS_ONLY,
                ShowPalette => self.layout.palette,
                ShowInspector => self.layout.inspector,
                Returns => self.sankey.show_returns(),
                _ => command.view() == Some(self.view),
            },
        );
        if menu && response.gained_focus() {
            response.scroll_to_me(None);
        }
        response
    }

    pub(super) fn command_button(&mut self, ui: &mut Ui, command: Command, menu: bool) -> Response {
        let response = self.command_row(ui, command, menu);
        if response.clicked() {
            self.execute(command, ui.ctx(), Some(response.id), ui.visuals().dark_mode);
        }
        response
    }

    pub(super) fn diagram_menu(&mut self, response: &Response, request: Option<MenuRequest>) {
        let ctx = &response.ctx;
        let id = Popup::default_response_id(response);
        if self.dialog_open() {
            Popup::close_id(ctx, id);
            return;
        }
        if let Some(request) = request {
            ctx.data_mut(|data| data.insert_temp(id, (request.anchor, request.keyboard)));
            Popup::open_id(ctx, id);
        }
        if !Popup::is_id_open(ctx, id) {
            return;
        }
        let Some((anchor, keyboard)) = ctx.data(|data| data.get_temp::<(egui::Pos2, bool)>(id))
        else {
            return;
        };
        let name = match self.selected {
            Some(id) if self.document.stage(id).is_some() => "Stage context menu",
            Some(id) if self.document.flows.iter().any(|flow| flow.id == id) => "Flow context menu",
            Some(_) => "Block context menu",
            None => "Canvas context menu",
        };
        let popup = Popup::menu(response)
            .open_memory(None)
            .at_position(anchor)
            .accessible_name(name)
            .show(|ui| {
                if keyboard && !ui.is_sizing_pass() {
                    response.request_focus();
                    ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::Down));
                    ui.data_mut(|data| data.insert_temp(id, (anchor, false)));
                }
                let commands: &[Command] =
                    if let Some(stage) = self.selected.and_then(|id| self.document.stage(id)) {
                        let toggle = if stage.collapsed {
                            ExpandStage
                        } else {
                            CollapseStage
                        };
                        &[toggle, UngroupStage, Search]
                    } else if self.selected.is_some() {
                        &[Delete, GroupStage, Search]
                    } else {
                        &[AddProcess, AddSource, AddSink, GroupStage, Search]
                    };
                if let Some(command) = self.menu_selection(ui, commands.iter().copied()) {
                    self.execute(command, ui.ctx(), Some(response.id), ui.visuals().dark_mode);
                }
            });
        if popup.is_some_and(|popup| popup.response.should_close())
            && !ctx.input(|input| input.pointer.any_click())
        {
            ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            response.request_focus();
            ctx.request_repaint();
        }
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.pending.is_some()
            || self.search.is_some()
            || self.quick_start_focus.is_some()
            || self.properties_open
            || self.preferences_focus.is_some()
            || self.library.open
            || self.stage_dialog.is_some()
            || (self.sankey_quantity().is_some() && self.sankey.dialog_open())
    }

    pub(super) fn shortcuts(&mut self, ctx: &Context) {
        if self.dialog_open() {
            return;
        }
        if !egui::Popup::is_any_open(ctx) && Preferences.take_shortcut(ctx) {
            self.execute(Preferences, ctx, None, ctx.theme() == egui::Theme::Dark);
            return;
        }
        if !shortcuts_available(ctx) {
            return;
        }
        // Check more specific bindings before Save and Undo.
        for command in [SaveAs, Save, New, Open, Search, Redo, Undo, Delete] {
            if matches!(command, Undo | Redo) && ctx.dragged_id().is_some() {
                continue;
            }
            if command.take_shortcut(ctx) {
                self.execute(command, ctx, None, ctx.theme() == egui::Theme::Dark);
                break;
            }
        }
    }

    pub(super) fn execute(
        &mut self,
        command: Command,
        ctx: &Context,
        opener: Option<egui::Id>,
        dark: bool,
    ) {
        self.record_edit("Edit document", Self::active_edit(ctx));
        if let Some(reason) = command.disabled(self) {
            self.feedback = Some(reason.into());
            return;
        }
        match command {
            New => self.request(Action::New, ctx, opener),
            Open => self.request(Action::Open, ctx, opener),
            Example => self.request(Action::Example, ctx, opener),
            Plant(example) => self.request(Action::ProcessExample(example), ctx, opener),
            Save | SaveAs => {
                if matches!(command, SaveAs) || self.path.is_none() {
                    self.restore_focus = Some(DialogFocus::new(
                        opener.or_else(|| ctx.memory(|mem| mem.focused())),
                    ));
                }
                self.save(matches!(command, SaveAs));
            }
            ExportCsv | ExportSvg => {
                self.restore_focus = Some(DialogFocus::new(
                    opener.or_else(|| ctx.memory(|mem| mem.focused())),
                ));
                let quantity = if matches!(command, ExportSvg) {
                    self.sankey_quantity()
                } else {
                    None
                };
                self.export(quantity, dark);
            }
            Undo | Redo => self.traverse_history(matches!(command, Redo)),
            Delete => {
                if let Some(id) = self.selected.take() {
                    self.document.remove(id);
                    if self.start == Some(id) {
                        self.start = None;
                        self.start_port = None;
                    }
                    if self.end == Some(id) {
                        self.end = None;
                        self.end_port = None;
                    }
                    self.sankey.document_changed();
                }
            }
            GroupStage => {
                self.open_stage_dialog(opener.or_else(|| ctx.memory(|mem| mem.focused())))
            }
            UngroupStage => {
                if let Some(id) = self.selected.take() {
                    self.document.remove(id);
                    self.sankey.document_changed();
                }
            }
            CollapseStage | ExpandStage => {
                if let Some(id) = self.selected {
                    self.document
                        .set_stage_collapsed(id, matches!(command, CollapseStage));
                    self.diagram.cancel_tool();
                    self.sankey.document_changed();
                }
            }
            Diagram | Mass | Energy | Table => {
                self.diagram.cancel_tool();
                self.view = command.view().unwrap();
            }
            AddProcess | AddSource | AddSink => {
                let role = match command {
                    AddProcess => Role::Process,
                    AddSource => Role::Source,
                    _ => Role::Sink,
                };
                let count = self.document.blocks.len();
                self.diagram.cancel_tool();
                match self.insert_block(role, block_position(count)) {
                    Ok(id) => self.selected = Some(id),
                    Err(error) => self.feedback = Some(error),
                }
                self.view = View::Diagram;
            }
            PlaceProcess | PlaceSource | PlaceSink => {
                let role = match command {
                    PlaceProcess => Role::Process,
                    PlaceSource => Role::Source,
                    _ => Role::Sink,
                };
                self.diagram.place(Placement::Block(role));
                self.view = View::Diagram;
            }
            Fit => match self.view {
                View::Diagram => self.diagram.fit(),
                View::Mass | View::Energy => self.sankey.fit(),
                View::Table => {}
            },
            ZoomOut | ZoomIn => {
                let factor = if matches!(command, ZoomOut) {
                    0.8
                } else {
                    1.25
                };
                match self.view {
                    View::Diagram => self.diagram.zoom_by(factor),
                    View::Mass | View::Energy => self.sankey.zoom_by(factor),
                    View::Table => {}
                }
            }
            SankeyAppearance => self.sankey.open_appearance(opener),
            Returns => self.sankey.toggle_returns(),
            Draw => self.layout = Layout::DRAW,
            Review => self.layout = Layout::REVIEW,
            CanvasOnly => self.layout = Layout::CANVAS_ONLY,
            ShowPalette => self.layout.palette = !self.layout.palette,
            ShowInspector => self.layout.inspector = !self.layout.inspector,
            MaterialFlow | EnergyFlow => {
                if let Some((from, to)) = self.connection() {
                    match self.document.connect_ports(from, to, command.medium()) {
                        Ok(id) => {
                            self.selected = Some(id);
                            self.view = View::Diagram;
                        }
                        Err(error) => self.feedback = Some(error),
                    }
                }
            }
            Library => self.library.open_from(opener),
            Properties => {
                self.properties_open = true;
                self.properties_focus = DialogFocus::new(opener);
            }
            Preferences => {
                self.preferences_focus = Some(DialogFocus::new(
                    opener.or_else(|| ctx.memory(|mem| mem.focused())),
                ));
            }
            QuickStart => {
                self.quick_start_focus = Some(DialogFocus::new(
                    opener.or_else(|| ctx.memory(|mem| mem.focused())),
                ));
            }
            Search => {
                self.search = Some(SearchDialog::new(
                    opener.or_else(|| ctx.memory(|mem| mem.focused())),
                ))
            }
        }
        self.record_edit(command.label(), None);
        ctx.request_repaint();
    }

    pub(super) fn show_search(&mut self, ctx: &Context) {
        let Some(mut search) = self.search.take() else {
            return;
        };
        if let Some(target) = search.closing {
            self.restore_focus = Some(search.ui.focus);
            match target {
                SearchOutcome::Dismiss => {}
                SearchOutcome::Run(Target::Command(command)) => self.execute(
                    command,
                    ctx,
                    search.ui.focus.opener(),
                    ctx.theme() == egui::Theme::Dark,
                ),
                SearchOutcome::Run(Target::Item(id)) => {
                    self.restore_focus = None;
                    self.reveal_item(id);
                }
            }
            return;
        }
        let dialog =
            search
                .ui
                .show(ctx, "Search commands, blocks and flows", |query| {
                    let query = query.to_lowercase();
                    all()
                        .filter(|&command| !matches!(command, Search))
                        .filter(|command| command.label().to_lowercase().contains(&query))
                        .map(|command| SearchResult {
                            target: Target::Command(command),
                            label: command.label().into(),
                            detail: if matches!(command, Example | Plant(_)) {
                                "Examples"
                            } else {
                                "Commands"
                            },
                            disabled: command.disabled(self),
                            shortcut: command.shortcut(),
                        })
                        .chain(self.document.blocks.iter().map(|block| {
                            SearchResult::item(Target::Item(block.id), &block.name, "Blocks")
                        }))
                        .chain(self.document.flows.iter().map(|flow| {
                            SearchResult::item(Target::Item(flow.id), &flow.name, "Flows")
                        }))
                        .chain(self.document.stages().iter().map(|stage| {
                            SearchResult::item(Target::Item(stage.id), &stage.name, "Stages")
                        }))
                        .filter(|result| result.label.to_lowercase().contains(&query))
                        .collect()
                });
        if let Some(outcome) = dialog {
            search.closing = Some(outcome.map_or(SearchOutcome::Dismiss, SearchOutcome::Run));
            ctx.request_repaint();
        }
        self.search = Some(search);
    }
}

use engineering_desktop_style::commands::{SearchResult, SearchUi};

#[derive(Clone, Copy)]
enum Target {
    Command(Command),
    Item(Id),
}

#[derive(Clone, Copy)]
enum SearchOutcome {
    Dismiss,
    Run(Target),
}

pub(super) struct SearchDialog {
    ui: SearchUi,
    closing: Option<SearchOutcome>,
}

impl SearchDialog {
    fn new(opener: Option<egui::Id>) -> Self {
        Self {
            ui: SearchUi::new(opener),
            closing: None,
        }
    }
}
