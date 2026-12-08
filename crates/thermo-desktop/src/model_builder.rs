//! Internal workspace for the selected User unit's physical module graph.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, ComboBox, Id, Pos2, ScrollArea, Ui};
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::UserUnitSpec;
use flowsheet_core::units::simple_logical::module_assembly::{
    ModuleAssemblySpec, ModuleDefinition, ModuleDiagnostic, ModuleEndpoint, ModuleField,
    ModuleInstance, ModuleKind, ModuleLink, ModuleParameterRef, ModuleParameterSpec,
    ModuleQuantity, ModuleTarget,
};
use flowsheet_core::{PortDirection, UnitId, UnitSpec};

use crate::app::commands::{Check, CommandId};
use crate::dialog_focus;
use crate::editor::{Editor, ItemStatus, edit_field};
use crate::model_builder_visual;
use crate::panels::{result_value, status_style};
use crate::symbols::Theme;
use crate::ui_style::section_heading;
use crate::units::{Quantity, UnitDisplay, decimal_drag};

mod canvas;
mod source;

pub(crate) use source::source_limits;

type Positions = BTreeMap<u32, [f32; 2]>;

const BUILT_INS: [ModuleKind; 5] = [
    ModuleKind::ProcessInlet,
    ModuleKind::HeatTransferLaw,
    ModuleKind::MaterialEnergyBalance,
    ModuleKind::OutletProperties,
    ModuleKind::ProcessOutlet,
];

#[derive(Clone, Debug)]
enum PaletteEntry {
    BuiltIn(ModuleKind),
    Authored(ModuleDefinition),
}

impl PaletteEntry {
    fn name(&self) -> &str {
        match self {
            Self::BuiltIn(kind) => kind.label(),
            Self::Authored(definition) => &definition.name,
        }
    }

    fn visual_kind(&self) -> model_builder_visual::ModuleKind {
        match self {
            Self::BuiltIn(kind) => visual_kind(*kind),
            Self::Authored(_) => model_builder_visual::ModuleKind::Authored,
        }
    }
}

struct PendingDelete {
    module: u32,
    return_focus: ReturnFocus,
    entering: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnFocus {
    Source(u32),
    InspectorDelete(u32),
    Card(u32),
}

impl ReturnFocus {
    fn module(self) -> u32 {
        match self {
            Self::Source(id) | Self::InspectorDelete(id) | Self::Card(id) => id,
        }
    }
}

pub(crate) struct ModelBuilder {
    unit: UnitId,
    generation: u64,
    pub(crate) trigger: Id,
    entering: bool,
    command_dialog: Option<(CommandId, Id, Option<Pos2>, bool)>,
    pending_delete: Option<PendingDelete>,
    filter: String,
    selected: Option<u32>,
    other_selected: BTreeSet<u32>,
    selected_wire: Option<ModuleLink>,
    output: Option<ModuleEndpoint>,
    input: Option<ModuleEndpoint>,
    rejection: Option<ModuleDiagnostic>,
    view: canvas::View,
    module_to_reveal: Option<u32>,
    diagnostic_focus: Option<ModuleTarget>,
    source: Option<source::Draft>,
    return_focus: Option<ReturnFocus>,
}

enum Edit {
    LoadStarter,
    Place(PaletteEntry, Option<Pos2>),
    Connect(ModuleLink),
    Disconnect(ModuleLink),
    Move(Positions, Option<Id>),
    Delete(u32),
    SetParameter(u32, String, f64, Option<Id>),
    Expose(ModuleParameterRef, bool),
    SaveSource(source::Draft, bool),
    Replace(u32, PaletteEntry),
}

impl ModelBuilder {
    pub(crate) fn new(
        unit: UnitId,
        trigger: Id,
        ed: &Editor,
        diagnostic: Option<ModuleTarget>,
    ) -> Self {
        let mut builder = Self {
            unit,
            generation: ed.project_generation,
            trigger,
            entering: true,
            command_dialog: None,
            pending_delete: None,
            filter: String::new(),
            selected: None,
            other_selected: BTreeSet::new(),
            selected_wire: None,
            output: None,
            input: None,
            rejection: None,
            view: canvas::View::default(),
            module_to_reveal: None,
            diagnostic_focus: None,
            source: None,
            return_focus: None,
        };
        if let (Some(assembly), Some(target)) = (ed.module_assembly(unit), diagnostic) {
            builder.locate_diagnostic(assembly, target);
        }
        builder
    }

    pub(crate) fn matches(&self, ed: &Editor) -> bool {
        self.generation == ed.project_generation
            && (self.has_dirty_source() || ed.module_assembly(self.unit).is_some())
    }

    pub(crate) fn is_for_unit(&self, unit: UnitId) -> bool {
        self.unit == unit
    }

    pub(crate) fn has_dirty_source(&self) -> bool {
        self.source.as_ref().is_some_and(source::Draft::is_dirty)
    }

    pub(crate) fn dialog_open(&self) -> bool {
        self.pending_delete.is_some() || self.command_dialog.is_some()
    }

    pub(crate) fn entry_reason(
        ed: &Editor,
        unit: UnitId,
        builder: Option<&Self>,
    ) -> Option<&'static str> {
        let spec = match ed.fs.unit(unit).map(|unit| &unit.spec) {
            Some(UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(spec))) => spec,
            _ => return Some("Select a single User unit first."),
        };
        if builder.is_some_and(|builder| builder.has_dirty_source() && !builder.is_for_unit(unit)) {
            return Some("Save or cancel the open source draft before opening another model.");
        }
        Self::mode_reason(spec)
    }

    pub(crate) fn mode_reason(spec: &UserUnitSpec) -> Option<&'static str> {
        (!matches!(
            spec,
            UserUnitSpec::Unconfigured | UserUnitSpec::ModuleAssembly(_)
        ))
        .then_some("Choose Module assembly as the operating mode first.")
    }

    pub(crate) fn zoom(&self) -> f32 {
        self.view.zoom()
    }

    pub(crate) fn set_zoom(&mut self, zoom: f32) {
        self.view.set_zoom(zoom);
    }

    fn select_module(&mut self, id: Option<u32>) {
        self.selected = id;
        self.other_selected.clear();
        self.selected_wire = None;
    }

    fn focus_module(&mut self, id: u32) {
        if self.other_selected.remove(&id) {
            self.other_selected.extend(self.selected.replace(id));
        } else if self.selected != Some(id) {
            self.select_module(Some(id));
        }
    }

    fn toggle_module(&mut self, id: u32) {
        self.selected_wire = None;
        if self.selected == Some(id) {
            self.selected = self.other_selected.pop_first();
        } else if !self.other_selected.remove(&id) {
            self.other_selected.extend(self.selected.replace(id));
        }
    }

    fn module_selected(&self, id: u32) -> bool {
        self.selected == Some(id) || self.other_selected.contains(&id)
    }

    pub(crate) fn nudge_group(&self, ctx: &egui::Context) -> Option<Id> {
        self.view.nudge_group(ctx)
    }

    pub(crate) fn command_reason(&self, id: CommandId, ed: &Editor) -> Option<&'static str> {
        self.graph_command_reason(id, ed.module_assembly(self.unit))
    }

    fn graph_command_reason(
        &self,
        id: CommandId,
        assembly: Option<&ModuleAssemblySpec>,
    ) -> Option<&'static str> {
        use CommandId::*;
        if self.source.is_some() {
            return Some("Close the source editor to use the module graph.");
        }
        let Some(assembly) = assembly else {
            return Some("Restore the assembly with Undo first.");
        };
        match id {
            ConnectModulePorts if assembly.modules.is_empty() => Some("Place a module first."),
            DisconnectModulePorts if assembly.links.is_empty() => Some("Connect ports first."),
            EditModuleSource
                if self
                    .selected
                    .and_then(|id| instance(assembly, id))
                    .is_none_or(|module| {
                        !matches!(
                            module.kind,
                            ModuleKind::Authored { .. } | ModuleKind::HeatTransferLaw
                        )
                    }) =>
            {
                Some("Select a heat-transfer law or an authored module first.")
            }
            _ => None,
        }
    }

    pub(crate) fn run_command(
        &mut self,
        id: CommandId,
        ed: &Editor,
        opener: Id,
        position: Option<Pos2>,
    ) {
        if let Some(assembly) = ed.module_assembly(self.unit) {
            self.run_graph_command(id, assembly, opener, position);
        }
    }

    fn run_graph_command(
        &mut self,
        id: CommandId,
        assembly: &ModuleAssemblySpec,
        opener: Id,
        position: Option<Pos2>,
    ) {
        use CommandId::*;
        if self.graph_command_reason(id, Some(assembly)).is_some() {
            return;
        }
        match id {
            Fit => self.view.fit = true,
            ZoomIn => self.set_zoom(self.zoom() * 1.2),
            ZoomOut => self.set_zoom(self.zoom() / 1.2),
            ZoomReset => self.set_zoom(1.0),
            EditModuleSource => {
                if let Some(module) = self.selected.and_then(|id| instance(assembly, id)) {
                    self.open_source(assembly, module);
                }
            }
            PlaceModule | ConnectModulePorts | DisconnectModulePorts => {
                self.command_dialog = Some((id, opener, position, true));
            }
            _ => {}
        }
    }

    fn graph_commands(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        opener: Id,
        position: Pos2,
    ) {
        use CommandId::*;
        for id in [
            PlaceModule,
            ConnectModulePorts,
            DisconnectModulePorts,
            EditModuleSource,
            Fit,
            ZoomOut,
            ZoomIn,
            ZoomReset,
        ] {
            let command = id.command();
            if crate::menu_bar::command(
                ui,
                &command,
                command.label,
                self.graph_command_reason(id, Some(assembly)),
                Check::None,
            ) {
                self.run_graph_command(id, assembly, opener, Some(position));
                ui.ctx().request_repaint();
            }
        }
    }

    fn show_command_dialog(
        &mut self,
        ctx: &egui::Context,
        assembly: &ModuleAssemblySpec,
        palette: &[PaletteEntry],
        edit: &mut Option<Edit>,
    ) {
        use CommandId::{ConnectModulePorts, DisconnectModulePorts, PlaceModule};
        let Some((id, opener, position, mut entering)) = self.command_dialog else {
            return;
        };
        let dialog_id = Id::unique("module_graph_command");
        let title = if id == ConnectModulePorts {
            "Module ports"
        } else {
            id.command().label.trim_end_matches('…')
        };
        let dialog = dialog_focus::modal(ctx, dialog_id, title, |ui| {
            ui.set_width((ctx.content_rect().width() - 32.0).clamp(128.0, 420.0));
            ui.heading(title);
            let link = self
                .output
                .zip(self.input)
                .map(|(from, to)| ModuleLink { from, to });
            let compatibility = link.map(|link| assembly.check_link(link));
            let cancel = ui
                .horizontal(|ui| {
                    let cancel = ui.button("Cancel");
                    if id == ConnectModulePorts {
                        let connect = ui.add_enabled(
                            matches!(compatibility, Some(Ok(()))),
                            egui::Button::new("Connect ports"),
                        );
                        if connect.clicked()
                            && let Some(link) = link
                        {
                            *edit = Some(Edit::Connect(link));
                        }
                    }
                    cancel
                })
                .inner;
            dialog_focus::initial(ui, &cancel, &mut entering);
            let status_height = if id == ConnectModulePorts {
                let (message, color) = match compatibility {
                    Some(Err(error)) => (error.to_string(), Theme::for_ui(ui).warning),
                    Some(Ok(())) => ("Ports can be connected.".into(), ui.visuals().text_color()),
                    None => (
                        "Choose an output and an input.".into(),
                        ui.visuals().text_color(),
                    ),
                };
                let status = ui.colored_label(color, &message);
                ui.ctx().accesskit_node_builder(status.id, |node| {
                    node.set_role(egui::accesskit::Role::Status);
                    node.set_label(message);
                    node.clear_value();
                    node.set_live(egui::accesskit::Live::Polite);
                    node.set_live_atomic();
                });
                status.rect.height() + ui.spacing().item_spacing.y
            } else {
                0.0
            };
            let list_height = (ctx.content_rect().height() - 115.0).max(80.0);
            ScrollArea::vertical()
                .max_height((list_height - status_height).max(48.0))
                .show(ui, |ui| match id {
                    PlaceModule => {
                        self.palette(ui, palette, edit);
                        if let Some(Edit::Place(_, at)) = edit {
                            *at = position;
                        }
                    }
                    ConnectModulePorts => self.port_list(ui, assembly, edit),
                    DisconnectModulePorts => self.disconnect_form(ui, assembly, edit, None),
                    _ => {}
                });
            cancel.clicked()
        });
        if edit.is_some() || self.view.reveal_wire || dialog.inner || dialog.should_close() {
            self.command_dialog = None;
            dialog_focus::restore(ctx, (opener != Id::NULL).then_some(opener));
        } else {
            self.command_dialog = Some((id, opener, position, entering));
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, ed: &mut Editor) -> bool {
        let mut edit = None;
        let Some(assembly) = ed.module_assembly(self.unit) else {
            let back = ui.button("Back to flowsheet").clicked();
            ui.label("Restore the assembly with Undo to save this draft.");
            self.source_editor(ui, None, &mut edit);
            return back;
        };
        let mut close = false;
        let tag = &ed.fs.unit(self.unit).expect("builder unit").name;
        ui.horizontal_wrapped(|ui| {
            let back = ui.button("Back to flowsheet");
            if ui.is_enabled() && std::mem::take(&mut self.entering) {
                back.request_focus();
            }
            close = back.clicked();
            ui.heading(format!("{tag} · Model builder"));
            if assembly.modules.is_empty() && ui.button("Load starter heater").clicked() {
                edit = Some(Edit::LoadStarter);
            }
            if !assembly.modules.is_empty() && self.source.is_none() {
                let ports = ui.button("Module ports");
                if ports.clicked() {
                    self.command_dialog =
                        Some((CommandId::ConnectModulePorts, ports.id, None, true));
                }
            }
        });

        self.other_selected
            .retain(|id| instance(assembly, *id).is_some());
        self.selected = self
            .selected
            .filter(|id| instance(assembly, *id).is_some())
            .or_else(|| self.other_selected.pop_first());
        self.selected_wire = self
            .selected_wire
            .filter(|wire| assembly.links.contains(wire));
        self.output = self
            .output
            .filter(|end| has_port(assembly, *end, PortDirection::Outlet));
        self.input = self
            .input
            .filter(|end| has_port(assembly, *end, PortDirection::Inlet));
        let positions = ed
            .module_layout
            .get(&self.unit)
            .cloned()
            .unwrap_or_default();
        let palette = catalog(ed, self.unit);
        let diagnostic = assembly.diagnostic();
        let assembly = assembly.clone();
        let fps = ed.fingerprints();
        let status = ed.unit_status(self.unit, &fps, &ed.input_issues());
        let theme = Theme::for_ui(ui);
        let (glyph, label, color) = status_style(status, &theme);
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(color, format!("{glyph} {label}"));
            if status == ItemStatus::Failed
                && let Some(failure) = ed.unit_failure(self.unit, &fps)
            {
                self.diagnostic_link(ui, &assembly, failure.module_target, &failure.message);
            } else if self.rejection.is_none()
                && let Some(diagnostic) = &diagnostic
            {
                let target = diagnostic.target;
                let message = diagnostic.to_string();
                self.diagnostic_link(ui, &assembly, target, &message);
            }
            if let Some(rejection) = &self.rejection {
                let target = rejection.target;
                let message = rejection.to_string();
                self.diagnostic_link(ui, &assembly, target, &message);
            }
        });
        if self.source.is_some() {
            self.source_editor(ui, Some(&assembly), &mut edit);
        } else {
            if diagnostic.is_some() {
                starter_checklist(ui, &assembly);
            }
            let wide = ui.available_width() >= 1030.0;
            let mut inspector_menu = None;
            if !wide {
                ui.horizontal_wrapped(|ui| {
                    ui.menu_button("Module palette", |ui| self.palette(ui, &palette, &mut edit));
                    let menu = ui.menu_button("Module inspector", |ui| {
                        self.inspector(ui, ed, &assembly, &palette, status, &mut edit);
                    });
                    if self
                        .diagnostic_focus
                        .is_some_and(|target| matches!(target.field, ModuleField::Parameter(_)))
                    {
                        egui::Popup::open_id(
                            ui.ctx(),
                            egui::Popup::default_response_id(&menu.response),
                        );
                        ui.ctx().request_repaint();
                    }
                    inspector_menu = Some(menu.response);
                });
            }
            ui.separator();
            if wide {
                egui::Panel::left(ui.scope_id().with("module_palette"))
                    .exact_size(177.0)
                    .show(ui, |ui| self.palette(ui, &palette, &mut edit));
                egui::Panel::right(ui.scope_id().with("module_inspector"))
                    .default_size(245.0)
                    .size_range(210.0..=360.0)
                    .resizable(true)
                    .show(ui, |ui| {
                        self.inspector(ui, ed, &assembly, &palette, status, &mut edit)
                    });
            }
            if !wide && let Some(module) = self.selected.and_then(|id| instance(&assembly, id)) {
                egui::Panel::bottom(ui.scope_id().with("selected_module_detail")).show(ui, |ui| {
                    ScrollArea::vertical().max_height(68.0).show(ui, |ui| {
                        section_heading(ui, &module.name);
                        ui.horizontal_wrapped(|ui| {
                            for port in module.kind.ports() {
                                ui.label(format!(
                                    "{} {}",
                                    direction_label(port.direction),
                                    port_label(port.port)
                                ));
                            }
                        });
                    });
                });
            }
            let mut graph_fallback = false;
            if ui.is_enabled()
                && let Some(target) = self.return_focus.take()
            {
                if matches!(target, ReturnFocus::InspectorDelete(_))
                    && let Some(menu) = inspector_menu
                {
                    menu.request_focus();
                    ui.ctx().request_repaint();
                } else {
                    graph_fallback = true;
                    if instance(&assembly, target.module()).is_some() {
                        self.module_to_reveal = Some(target.module());
                        self.view.reveal_focus(target.module());
                    }
                }
            }
            self.canvas(ui, &assembly, &positions, &mut edit, graph_fallback);
        }
        self.show_command_dialog(ui.ctx(), &assembly, &palette, &mut edit);
        self.confirm_delete(ui.ctx(), &assembly, &mut edit);
        if let Some(edit) = edit {
            self.apply(ed, assembly, positions, edit);
            ui.ctx().request_repaint();
        }
        close
    }

    fn diagnostic_link(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        target: Option<ModuleTarget>,
        message: &str,
    ) {
        let theme = Theme::for_ui(ui);
        if let Some(target) = target.filter(|target| instance(assembly, target.module).is_some()) {
            let response = ui
                .link(message)
                .accessible_name(format!("Locate module {}: {message}", target.module));
            theme.focus_outline(ui, &response, -1.0);
            if response.clicked() && !self.has_dirty_source() {
                self.locate_diagnostic(assembly, target);
                ui.ctx().request_repaint();
            }
        } else {
            ui.colored_label(theme.warning, message);
        }
    }

    fn locate_diagnostic(&mut self, assembly: &ModuleAssemblySpec, target: ModuleTarget) {
        self.select_module(Some(target.module));
        self.module_to_reveal = Some(target.module);
        self.diagnostic_focus = None;
        if let ModuleField::SourceLine(line) = target.field {
            if let Some(draft) = self
                .source
                .as_mut()
                .filter(|draft| draft.module == target.module)
            {
                draft.reveal_line = Some(line);
            } else {
                self.source = source::draft_for_diagnostic(assembly, target.module, line);
            }
        } else {
            self.source = None;
            self.diagnostic_focus = Some(target);
        }
    }

    fn focus_diagnostic(&mut self, response: &egui::Response, module: u32, field: ModuleField) {
        if response.enabled() && self.diagnostic_focus == Some(ModuleTarget { module, field }) {
            if response.has_focus() {
                self.diagnostic_focus = None;
            } else {
                response.scroll_to_me(Some(egui::Align::Center));
                response.request_focus();
                response.ctx.request_repaint();
            }
        }
    }

    fn palette(&mut self, ui: &mut Ui, items: &[PaletteEntry], edit: &mut Option<Edit>) {
        ui.set_min_width(155.0);
        section_heading(ui, "Modules");
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Search modules")
                    .desired_width(155.0),
            )
            .accessible_name("Search modules");
        let filter = self.filter.trim().to_lowercase();
        let mut matches = items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.name().to_lowercase().contains(&filter)
                    || item.visual_kind().label().to_lowercase().contains(&filter)
            })
            .peekable();
        if matches.peek().is_none() {
            ui.label("No modules match. Clear the filter to see all modules.");
            if ui.button("Clear filter").clicked() {
                self.filter.clear();
                search.request_focus();
                ui.request_repaint();
            }
            return;
        }
        ScrollArea::vertical()
            .id_salt("module_catalog")
            .max_height(ui.available_height().clamp(150.0, 620.0))
            .show(ui, |ui| {
                for (index, item) in matches {
                    let id = ui.scope_id().with(index);
                    let name = item.name();
                    let visual = item.visual_kind();
                    let response = ui
                        .dnd_drag_source(id, item.clone(), |ui| {
                            ui.button(format!("{} {name}", visual.glyph()))
                                .accessible_name(format!("Place {name}"))
                        })
                        .inner;
                    Theme::for_ui(ui).focus_outline(ui, &response, -1.0);
                    if response.clicked() {
                        *edit = Some(Edit::Place(item.clone(), None));
                        ui.close();
                    }
                }
            });
    }

    fn inspector(
        &mut self,
        ui: &mut Ui,
        ed: &Editor,
        assembly: &ModuleAssemblySpec,
        catalog: &[PaletteEntry],
        status: ItemStatus,
        edit: &mut Option<Edit>,
    ) {
        ScrollArea::vertical()
            .id_salt("module_inspector")
            .max_height(ui.available_height().clamp(180.0, 680.0))
            .show(ui, |ui| {
                let module = self.selected.and_then(|id| instance(assembly, id));
                ComboBox::from_id_salt("selected_module")
                    .selected_text(module.map_or("Select a module", |module| module.name.as_str()))
                    .show_ui(ui, |ui| {
                        for module in &assembly.modules {
                            if ui
                                .selectable_label(self.selected == Some(module.id), &module.name)
                                .clicked()
                            {
                                self.select_module(Some(module.id));
                                self.module_to_reveal = Some(module.id);
                            }
                        }
                    })
                    .response
                    .accessible_name("Select a module");
                if let Some(module) = module {
                    self.instance_form(ui, assembly, module, catalog, ed.display(), edit);
                }
                if !assembly.exposed_parameters.is_empty() {
                    ui.separator();
                    section_heading(ui, "Exposed on User unit");
                    for parameter in &assembly.exposed_parameters {
                        if let Some(module) = instance(assembly, parameter.module) {
                            ui.label(format!("{} · {}", module.name, parameter.name));
                        }
                    }
                }
                if !assembly.modules.is_empty() {
                    ui.separator();
                    self.connection_form(ui, assembly, edit);
                }
                if let Some(values) = ed
                    .unit_result_values(self.unit, status)
                    .and_then(|result| result.equation_values.as_ref())
                    // The Equation model accepts only identifiers without periods.
                    // A stale assembly result still carries its component balances.
                    .filter(|values| {
                        values
                            .keys()
                            .any(|name| name.starts_with("component_residual_mol_s."))
                    })
                {
                    ui.separator();
                    section_heading(ui, "Solved values");
                    let stale = status == ItemStatus::Stale;
                    if stale {
                        ui.label("Inputs changed since the last solve");
                    }
                    for (name, value) in values {
                        result_value(ui, format_result(ed.display(), name, *value), stale);
                    }
                }
            });
    }

    fn instance_form(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        module: &ModuleInstance,
        catalog: &[PaletteEntry],
        units: UnitDisplay,
        edit: &mut Option<Edit>,
    ) {
        section_heading(ui, &module.name);
        law_relation(ui, assembly, module);
        if matches!(
            module.kind,
            ModuleKind::ProcessInlet | ModuleKind::ProcessOutlet
        ) {
            ui.label("Material boundary exposed on the User unit.");
        }
        for port in module.kind.ports() {
            ui.label(format!(
                "{} · {}",
                direction_label(port.direction),
                port_label(port.port)
            ));
        }
        for parameter in module.kind.parameters() {
            let mut value = module
                .parameter(parameter.name)
                .unwrap_or(parameter.default);
            let (input, changed) =
                parameter_input(ui, parameter.name, parameter, &mut value, units);
            if !ui.is_sizing_pass() {
                self.focus_diagnostic(&input, module.id, ModuleField::Parameter(parameter.name));
            }
            if changed {
                *edit = Some(Edit::SetParameter(
                    module.id,
                    parameter.name.to_owned(),
                    value,
                    edit_field(ui.ctx()),
                ));
            }
            let parameter_ref = ModuleParameterRef {
                module: module.id,
                name: parameter.name.to_owned(),
            };
            let mut exposed = assembly.exposed_parameters.contains(&parameter_ref);
            if ui
                .checkbox(&mut exposed, format!("Expose {}", parameter.name))
                .changed()
            {
                *edit = Some(Edit::Expose(parameter_ref, exposed));
            }
        }
        self.source_actions(ui, assembly, module, catalog, edit);
        let delete = ui.button("Delete module");
        self.restore_inspector_focus(ui, &delete, ReturnFocus::InspectorDelete(module.id));
        if delete.clicked() {
            self.request_delete(assembly, ReturnFocus::InspectorDelete(module.id), edit);
            ui.close();
        }
    }

    fn restore_inspector_focus(&mut self, ui: &Ui, response: &egui::Response, target: ReturnFocus) {
        if self.return_focus == Some(target) && response.enabled() && !ui.is_sizing_pass() {
            self.return_focus = None;
            response.request_focus();
            response.scroll_to_me(None);
            ui.ctx().request_repaint();
        }
    }

    fn request_delete(
        &mut self,
        assembly: &ModuleAssemblySpec,
        return_focus: ReturnFocus,
        edit: &mut Option<Edit>,
    ) {
        let module = return_focus.module();
        if assembly
            .links
            .iter()
            .any(|link| link.from.module == module || link.to.module == module)
        {
            self.pending_delete = Some(PendingDelete {
                module,
                return_focus,
                entering: true,
            });
        } else {
            *edit = Some(Edit::Delete(module));
            self.return_focus = Some(return_focus);
        }
    }

    fn confirm_delete(
        &mut self,
        ctx: &egui::Context,
        assembly: &ModuleAssemblySpec,
        edit: &mut Option<Edit>,
    ) {
        let Some(pending) = &mut self.pending_delete else {
            return;
        };
        let id = pending.module;
        let Some(module) = instance(assembly, id) else {
            self.pending_delete = None;
            return;
        };
        let wires = assembly
            .links
            .iter()
            .filter(|link| link.from.module == id || link.to.module == id)
            .count();
        let dialog_id = Id::unique(("delete_module", self.unit));
        let area = egui::Modal::default_area(dialog_id)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name("Delete module");
        let dialog = egui::Modal::new(dialog_id).area(area).show(ctx, |ui| {
            ui.set_width(ui.ctx().content_rect().width().min(360.0));
            ui.heading(format!("Delete {}?", module.name));
            ui.label(if wires == 1 {
                "This removes 1 wire connected to the module.".to_owned()
            } else {
                format!("This removes all {wires} wires connected to the module.")
            });
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel");
                if !ui.is_sizing_pass() && std::mem::take(&mut pending.entering) {
                    cancel.request_focus();
                }
                (cancel.clicked(), ui.button("Delete").clicked())
            })
            .inner
        });
        ctx.accesskit_node_builder(dialog_id, |node| node.set_modal());
        let (cancel, delete) = dialog.inner;
        if delete {
            *edit = Some(Edit::Delete(id));
        } else if !cancel && !dialog.should_close() {
            return;
        }
        self.return_focus = Some(pending.return_focus);
        self.pending_delete = None;
        ctx.request_repaint();
    }

    fn connection_form(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        edit: &mut Option<Edit>,
    ) {
        section_heading(ui, "Connect ports");
        endpoint_choice(ui, assembly, PortDirection::Outlet, &mut self.output);
        endpoint_choice(ui, assembly, PortDirection::Inlet, &mut self.input);
        if let (Some(from), Some(to)) = (self.output, self.input)
            && ui.button("Connect ports").clicked()
        {
            *edit = Some(Edit::Connect(ModuleLink { from, to }));
        }
        self.disconnect_form(ui, assembly, edit, self.selected);
    }

    fn port_list(&mut self, ui: &mut Ui, assembly: &ModuleAssemblySpec, edit: &mut Option<Edit>) {
        for (direction, selected) in [
            (PortDirection::Outlet, &mut self.output),
            (PortDirection::Inlet, &mut self.input),
        ] {
            section_heading(
                ui,
                if direction == PortDirection::Outlet {
                    "Outputs"
                } else {
                    "Inputs"
                },
            );
            for module in &assembly.modules {
                for port in module
                    .kind
                    .ports()
                    .iter()
                    .filter(|port| port.direction == direction)
                {
                    let endpoint = ModuleEndpoint {
                        module: module.id,
                        port: port.port,
                    };
                    let label = endpoint_label(assembly, endpoint);
                    let is_selected = *selected == Some(endpoint);
                    let visible = if is_selected {
                        format!("Selected · {label}")
                    } else {
                        label.clone()
                    };
                    let response = ui
                        .add(
                            egui::Button::new(visible)
                                .selected(is_selected)
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        )
                        .accessible_name(format!("{} {label}", direction_label(direction)));
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.clear_toggled();
                        node.set_selected(is_selected);
                    });
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        *selected = Some(endpoint);
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        if !assembly.links.is_empty() {
            section_heading(ui, "Connected ports");
            self.disconnect_form(ui, assembly, edit, None);
        }
    }

    fn disconnect_form(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        edit: &mut Option<Edit>,
        selected: Option<u32>,
    ) {
        for link in &assembly.links {
            if selected.is_none_or(|id| link.from.module == id || link.to.module == id) {
                ui.horizontal_wrapped(|ui| {
                    let label = format!(
                        "{} to {}",
                        endpoint_label(assembly, link.from),
                        endpoint_label(assembly, link.to)
                    );
                    ui.label(&label);
                    let trace = ui.button("Trace").accessible_name(format!("Trace {label}"));
                    if trace.gained_focus() {
                        trace.scroll_to_me(None);
                    }
                    if trace.clicked() {
                        self.select_module(None);
                        self.selected_wire = Some(*link);
                        self.view.reveal_wire = true;
                        ui.close();
                        ui.ctx().request_repaint();
                    }
                    let disconnect = ui
                        .button("Disconnect")
                        .accessible_name(format!("Disconnect {label}"));
                    if disconnect.gained_focus() {
                        disconnect.scroll_to_me(None);
                    }
                    if disconnect.clicked() {
                        *edit = Some(Edit::Disconnect(*link));
                    }
                });
            }
        }
    }

    fn apply(
        &mut self,
        ed: &mut Editor,
        mut assembly: ModuleAssemblySpec,
        mut positions: Positions,
        edit: Edit,
    ) {
        let mut group = None;
        let mut saved_source = None;
        let label = match edit {
            Edit::LoadStarter => {
                let definitions = std::mem::take(&mut assembly.definitions);
                assembly = ModuleAssemblySpec::heater_starter();
                assembly.definitions = definitions;
                positions = [
                    (1, [12.0, 150.0]),
                    (2, [286.0, 12.0]),
                    (3, [563.0, 200.0]),
                    (4, [286.0, 220.0]),
                    (5, [840.0, 150.0]),
                ]
                .into();
                self.view.fit = true;
                "load starter heater"
            }
            Edit::Place(entry, position) => {
                let Some(id) = next_id(assembly.modules.iter().map(|module| module.id)) else {
                    self.reject(None, "No module IDs are available.");
                    return;
                };
                let name = entry.name().to_owned();
                let Some(kind) = import(&mut assembly, entry) else {
                    self.reject(None, "No definition IDs are available.");
                    return;
                };
                let position =
                    position.unwrap_or_else(|| canvas::free_position(&assembly, &positions));
                let mut module = ModuleInstance::new(id, kind);
                module.name = name;
                assembly.modules.push(module);
                positions.insert(id, [position.x, position.y]);
                self.select_module(Some(id));
                self.module_to_reveal = Some(id);
                "place module"
            }
            Edit::Connect(link) => {
                if let Err(diagnostic) = assembly.check_link(link) {
                    self.rejection = Some(diagnostic);
                    return;
                }
                assembly.links.push(link);
                self.output = None;
                self.input = None;
                "connect modules"
            }
            Edit::Disconnect(link) => {
                assembly.links.retain(|candidate| *candidate != link);
                self.selected_wire = None;
                "disconnect modules"
            }
            Edit::Move(moved, gesture) => {
                let count = moved.len();
                positions.extend(moved);
                group = gesture;
                if count == 1 {
                    "move module"
                } else {
                    "move modules"
                }
            }
            Edit::Delete(id) => {
                assembly.modules.retain(|module| module.id != id);
                assembly
                    .links
                    .retain(|link| link.from.module != id && link.to.module != id);
                assembly
                    .exposed_parameters
                    .retain(|parameter| parameter.module != id);
                positions.remove(&id);
                self.other_selected.remove(&id);
                if self.selected == Some(id) {
                    self.selected = self.other_selected.pop_first();
                }
                "delete module"
            }
            Edit::SetParameter(id, name, value, field) => {
                let Some(module) = assembly.modules.iter_mut().find(|module| module.id == id)
                else {
                    return;
                };
                module.parameter_overrides.insert(name, value);
                group = field;
                "edit module parameter"
            }
            Edit::Expose(parameter, exposed) => {
                if exposed {
                    assembly.exposed_parameters.push(parameter);
                } else {
                    assembly
                        .exposed_parameters
                        .retain(|candidate| *candidate != parameter);
                }
                "edit exposed parameters"
            }
            Edit::SaveSource(draft, replace_instance) => {
                if let Err(error) = source::save(&mut assembly, &draft, replace_instance) {
                    self.reject(Some(draft.module), &error);
                    return;
                }
                saved_source = Some(draft.module);
                "save module definition"
            }
            Edit::Replace(id, entry) => {
                let Some(kind) = import(&mut assembly, entry) else {
                    self.reject(Some(id), "No definition IDs are available.");
                    return;
                };
                if let Err(error) = replace(&mut assembly, id, kind) {
                    self.reject(Some(id), &error);
                    return;
                }
                "replace module"
            }
        };
        match ed.edit_module_assembly(self.unit, assembly, positions, label, group) {
            Ok(()) => {
                self.rejection = None;
                if let Some(module) = saved_source {
                    self.close_source(module);
                }
            }
            Err(error) => self.reject(self.selected, &error),
        }
    }

    fn reject(&mut self, module: Option<u32>, message: &str) {
        self.rejection = Some(ModuleDiagnostic {
            target: module.map(|module| ModuleTarget {
                module,
                field: ModuleField::Module,
            }),
            message: message.to_owned(),
        });
    }
}

fn endpoint_choice(
    ui: &mut Ui,
    assembly: &ModuleAssemblySpec,
    direction: PortDirection,
    selected: &mut Option<ModuleEndpoint>,
) {
    let label = format!("Connection {}", direction_label(direction).to_lowercase());
    ComboBox::from_id_salt(&label)
        .selected_text(selected.map_or_else(|| label.clone(), |end| endpoint_label(assembly, end)))
        .show_ui(ui, |ui| {
            for module in &assembly.modules {
                for port in module
                    .kind
                    .ports()
                    .iter()
                    .filter(|port| port.direction == direction)
                {
                    let end = ModuleEndpoint {
                        module: module.id,
                        port: port.port,
                    };
                    ui.selectable_value(selected, Some(end), endpoint_label(assembly, end));
                }
            }
        })
        .response
        .accessible_name(label);
}

fn has_port(assembly: &ModuleAssemblySpec, end: ModuleEndpoint, direction: PortDirection) -> bool {
    instance(assembly, end.module).is_some_and(|module| {
        module
            .kind
            .ports()
            .iter()
            .any(|port| port.port == end.port && port.direction == direction)
    })
}

fn instance(assembly: &ModuleAssemblySpec, id: u32) -> Option<&ModuleInstance> {
    assembly.modules.iter().find(|module| module.id == id)
}

fn port_label(port: flowsheet_core::units::simple_logical::module_assembly::ModulePort) -> String {
    let unit = port.quantity().unit();
    if unit.is_empty() {
        format!("{} (material)", port.label())
    } else {
        format!("{} ({unit})", port.label())
    }
}

fn endpoint_label(assembly: &ModuleAssemblySpec, end: ModuleEndpoint) -> String {
    let name =
        instance(assembly, end.module).map_or("Missing module", |module| module.name.as_str());
    format!("{name} · {}", port_label(end.port))
}

fn starter_checklist(ui: &mut Ui, assembly: &ModuleAssemblySpec) {
    egui::CollapsingHeader::new("Starter heater checklist")
        .default_open(assembly.modules.is_empty() && ui.available_height() > 350.0)
        .show(ui, |ui| {
            ui.label("The assembly models a heater with one process inlet and outlet and a calculated heat duty.");
            ui.small("Connect a Feed and Product on the flowsheet. When the assembly is ready, choose Back to flowsheet and Solve (F5).");
            let starter = ModuleAssemblySpec::heater_starter();
            let placed = |role| assembly.modules.iter().find(|module| match role {
                ModuleKind::HeatTransferLaw => matches!(module.kind, ModuleKind::HeatTransferLaw | ModuleKind::Authored { .. }),
                _ => module.kind == role,
            });
            ScrollArea::vertical()
                .id_salt("starter_heater_checklist")
                .max_height((ui.available_height() * 0.3).clamp(54.0, 170.0))
                .show(ui, |ui| {
                    for kind in BUILT_INS {
                        let task = if placed(kind).is_some() { "Placed" } else { "Add" };
                        ui.label(format!("{task} {}", kind.label()));
                    }
                    for link in &starter.links {
                        let from = instance(&starter, link.from.module).expect("starter source");
                        let to = instance(&starter, link.to.module).expect("starter destination");
                        let linked = placed(from.kind).zip(placed(to.kind)).is_some_and(|(source, target)| {
                            assembly.links.contains(&ModuleLink {
                                from: ModuleEndpoint { module: source.id, port: link.from.port },
                                to: ModuleEndpoint { module: target.id, port: link.to.port },
                            })
                        });
                        let task = if linked { "Connected" } else { "Connect" };
                        ui.label(format!(
                            "{task} {} · {} to {} · {}",
                            from.name, link.from.port.label(), to.name, link.to.port.label()
                        ));
                    }
                });
        });
}

pub(crate) fn assembly_law_summary(ui: &mut Ui, assembly: &ModuleAssemblySpec) {
    if let Some(module) = assembly.modules.iter().find(|module| {
        matches!(
            module.kind,
            ModuleKind::HeatTransferLaw | ModuleKind::Authored { .. }
        )
    }) {
        section_heading(ui, "Heat-transfer law");
        law_relation(ui, assembly, module);
    }
}

fn law_relation(ui: &mut Ui, assembly: &ModuleAssemblySpec, module: &ModuleInstance) {
    match module.kind {
        ModuleKind::HeatTransferLaw => {
            ui.strong("Relation");
            ui.monospace(source::HEATER_EQUATION);
        }
        ModuleKind::Authored { definition } => {
            if let Some(definition) = assembly
                .definitions
                .iter()
                .find(|item| item.id == definition)
            {
                ui.label(format!("Definition · {}", definition.name));
                egui::CollapsingHeader::new("Relation")
                    .default_open(true)
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt(("law_relation", module.id))
                            .max_height(105.0)
                            .show(ui, |ui| {
                                for line in definition.implementation.source().lines() {
                                    let code = line.split('#').next().unwrap_or("").trim();
                                    if !code.is_empty() {
                                        ui.monospace(code);
                                    }
                                }
                            });
                    });
            }
        }
        _ => {}
    }
}

fn direction_label(direction: PortDirection) -> &'static str {
    match direction {
        PortDirection::Outlet => "Output",
        PortDirection::Inlet => "Input",
    }
}

fn visual_kind(kind: ModuleKind) -> model_builder_visual::ModuleKind {
    use model_builder_visual::ModuleKind as Visual;
    match kind {
        ModuleKind::ProcessInlet | ModuleKind::ProcessOutlet => Visual::Boundary,
        ModuleKind::HeatTransferLaw => Visual::Correlation,
        ModuleKind::MaterialEnergyBalance => Visual::Balance,
        ModuleKind::OutletProperties => Visual::Property,
        ModuleKind::Authored { .. } => Visual::Authored,
    }
}

fn catalog(ed: &Editor, unit: UnitId) -> Vec<PaletteEntry> {
    let mut items: Vec<_> = BUILT_INS.into_iter().map(PaletteEntry::BuiltIn).collect();
    for id in
        std::iter::once(unit).chain(ed.fs.units().map(|unit| unit.id).filter(|id| *id != unit))
    {
        if let Some(assembly) = ed.module_assembly(id) {
            for definition in &assembly.definitions {
                if !items.iter().any(|entry| matches!(entry, PaletteEntry::Authored(existing) if same_definition(existing, definition))) {
                    items.push(PaletteEntry::Authored(definition.clone()));
                }
            }
        }
    }
    items
}

fn same_definition(a: &ModuleDefinition, b: &ModuleDefinition) -> bool {
    a.name == b.name
        && a.implementation == b.implementation
        && a.interface_version == b.interface_version
}

fn import(assembly: &mut ModuleAssemblySpec, entry: PaletteEntry) -> Option<ModuleKind> {
    match entry {
        PaletteEntry::BuiltIn(kind) => Some(kind),
        PaletteEntry::Authored(mut definition) => {
            if let Some(existing) = assembly
                .definitions
                .iter()
                .find(|existing| same_definition(existing, &definition))
            {
                return Some(ModuleKind::Authored {
                    definition: existing.id,
                });
            }
            definition.id = next_id(assembly.definitions.iter().map(|definition| definition.id))?;
            let id = definition.id;
            assembly.definitions.push(definition);
            Some(ModuleKind::Authored { definition: id })
        }
    }
}

fn replace(assembly: &mut ModuleAssemblySpec, id: u32, kind: ModuleKind) -> Result<(), String> {
    let module = assembly
        .modules
        .iter_mut()
        .find(|module| module.id == id)
        .ok_or("The selected module was removed.")?;
    if module.kind.ports() != kind.ports() {
        return Err("The replacement needs the same port interface.".into());
    }
    module.kind = kind;
    Ok(())
}

fn next_id(ids: impl Iterator<Item = u32>) -> Option<u32> {
    ids.max().unwrap_or(0).checked_add(1)
}

fn parameter_input(
    ui: &mut Ui,
    label: &str,
    parameter: &ModuleParameterSpec,
    value: &mut f64,
    units: UnitDisplay,
) -> (egui::Response, bool) {
    let quantity = parameter_quantity(parameter);
    let original = units.si_to_display(quantity, *value);
    let mut shown = original;
    let min = units.si_to_display(quantity, parameter.min);
    let max = units.si_to_display(quantity, parameter.max);
    let symbol = units.symbol(quantity);
    let range = format!("{} to {} {symbol}", units.value(min), units.value(max));
    let response = ui
        .horizontal_wrapped(|ui| {
            let label = ui.label(label);
            let drag = decimal_drag(ui, &mut shown)
                .range(min..=max)
                .speed(units.drag_speed(quantity))
                .max_decimals(6)
                .clamp_existing_to_range(false)
                .custom_parser(move |text| units.parse_quantity(quantity, text));
            let response = ui.add(drag).labelled_by(label.id).on_hover_text(range);
            ui.label(symbol);
            response
        })
        .inner;
    let si = units.display_to_si(quantity, shown);
    let changed = response.changed() && shown != original && si.is_finite();
    if changed {
        *value = si;
    }
    (response, changed)
}

fn parameter_quantity(parameter: &ModuleParameterSpec) -> Quantity {
    match parameter.quantity {
        ModuleQuantity::Temperature => Quantity::Temperature,
        // The outlet properties parameter is the difference p_in - p_out.
        ModuleQuantity::Pressure => Quantity::PressureDrop,
        ModuleQuantity::ThermalConductance => Quantity::ThermalConductance,
        ModuleQuantity::Power => Quantity::Duty,
        ModuleQuantity::Material => unreachable!("material ports are not scalar parameters"),
    }
}

fn format_result(units: UnitDisplay, name: &str, value: f64) -> String {
    let quantity = match name {
        "T_in" | "T_out" => Some(Quantity::Temperature),
        "p_in" | "p_out" => Some(Quantity::Pressure),
        "h_in" | "h_out" => Some(Quantity::MolarEnthalpy),
        "n_in" | "n_out" => Some(Quantity::MolarFlow),
        "Q" | "energy_residual_w" => Some(Quantity::Duty),
        name if name.starts_with("component_residual_mol_s.") => Some(Quantity::MolarFlow),
        _ => None,
    };
    if let Some(quantity) = quantity {
        let value = units.si_to_display(quantity, value);
        let number = units.table_scalar(value);
        format!("{name} = {number} {}", units.symbol(quantity))
    } else {
        let number = units.decimal().format(format!("{value:.7e}"));
        format!("{name} = {number} (SI)")
    }
}

pub(crate) fn exposed_form(
    ui: &mut Ui,
    assembly: &mut ModuleAssemblySpec,
    units: UnitDisplay,
) -> Option<(ModuleTarget, Id)> {
    section_heading(ui, "Exposed parameters");
    if assembly.exposed_parameters.is_empty() {
        ui.label("Open the model builder, select a module and enable Expose beside the parameter.");
        return None;
    }
    let mut locate = None;
    for exposed in &assembly.exposed_parameters {
        let Some(module) = assembly
            .modules
            .iter_mut()
            .find(|module| module.id == exposed.module)
        else {
            continue;
        };
        let Some(parameter) = module
            .kind
            .parameters()
            .iter()
            .find(|parameter| parameter.name == exposed.name)
        else {
            continue;
        };
        let mut value = module
            .parameter(parameter.name)
            .unwrap_or(parameter.default);
        let label = format!("{} · {}", module.name, parameter.name);
        ui.push_id((exposed.module, parameter.name), |ui| {
            if parameter_input(ui, &label, parameter, &mut value, units).1 {
                module
                    .parameter_overrides
                    .insert(parameter.name.to_owned(), value);
            }
            if let Some(meaning) = match parameter.name {
                "UA" => Some("Overall heat-transfer conductance."),
                "T_utility" => Some("Utility temperature used by the heat-transfer law."),
                "dp" => Some("Pressure drop from the process inlet to the outlet."),
                _ => None,
            } {
                ui.small(meaning);
            }
            let quantity = parameter_quantity(parameter);
            let default = units.value(units.si_to_display(quantity, parameter.default));
            let overridden = module.parameter_overrides.contains_key(parameter.name);
            let state = if overridden { "Overridden" } else { "In use" };
            ui.small(format!(
                "Default {default} {} · {state}",
                units.symbol(quantity)
            ));
            ui.horizontal_wrapped(|ui| {
                let source = ui
                    .button("Go to module")
                    .accessible_name(format!("Go to {label}"));
                if source.clicked() {
                    locate = Some((
                        ModuleTarget {
                            module: module.id,
                            field: ModuleField::Parameter(parameter.name),
                        },
                        source.id,
                    ));
                }
                if ui
                    .add_enabled(overridden, egui::Button::new("Reset to default"))
                    .accessible_name(format!("Reset {label} to default"))
                    .clicked()
                {
                    module.parameter_overrides.remove(parameter.name);
                }
            });
        });
    }
    locate
}
