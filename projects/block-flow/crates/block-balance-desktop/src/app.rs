pub(crate) mod commands;
mod quick_start;
mod stages;

use std::path::PathBuf;

use block_balance::UtilityMaterialPair;
use block_balance::{
    Balance, BuiltinTemplate, Chart, Direction, Document, Endpoint, EnergyKind, EnergySpec,
    Evaluation, FlowMedium, FlowSpec, Id, MassSpec, ProcessExample, Quantity, Rate, Role, Status,
    UtilityMassBasis, write_atomically,
};
use edit_history::EditHistory;
use eframe::egui::{self, ComboBox, Panel, ScrollArea, Ui, ViewportCommand};
use engineering_desktop_style::dialog::{DialogFocus, name_dialog};
use engineering_units::{Quantity as Measure, UnitOverride};
use rfd::FileDialog;

use crate::numbers::{
    decimal, field_with_unit, install_project_units, project_units, quantity_field,
};
use crate::{diagram, preferences::Preferences, sankey, templates, thermo};
use commands::{Command, SearchDialog};
use thermo::PropertyStatus;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Diagram,
    Mass,
    Energy,
    Table,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Layout {
    palette: bool,
    inspector: bool,
}

impl Layout {
    const KEY: &str = "block_flow_workspace_layout";
    const DRAW: Self = Self {
        palette: true,
        inspector: true,
    };
    const REVIEW: Self = Self {
        palette: false,
        inspector: true,
    };
    const CANVAS_ONLY: Self = Self {
        palette: false,
        inspector: false,
    };

    fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        match storage
            .and_then(|storage| storage.get_string(Self::KEY))
            .as_deref()
        {
            Some("01") => Self::REVIEW,
            Some("00") => Self::CANVAS_ONLY,
            Some("10") => Self {
                palette: true,
                inspector: false,
            },
            _ => Self::DRAW,
        }
    }

    fn save(self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            Self::KEY,
            format!("{}{}", u8::from(self.palette), u8::from(self.inspector)),
        );
    }
}

enum Action {
    New,
    Open,
    Example,
    ProcessExample(ProcessExample),
    UnitExample(BuiltinTemplate),
    Close,
}

pub struct App {
    document: Document,
    saved: Document,
    tracked: Document,
    history: EditHistory<Document, egui::Id>,
    path: Option<PathBuf>,
    source_version: Option<u32>,
    selected: Option<Id>,
    start: Option<Id>,
    end: Option<Id>,
    start_port: Option<usize>,
    end_port: Option<usize>,
    view: View,
    layout: Layout,
    preferences: Preferences,
    preferences_focus: Option<DialogFocus>,
    scale_applied: bool,
    diagram: diagram::DiagramView,
    sankey: sankey::SankeyView,
    stage_pane: Option<(Id, bool, egui::Rect)>,
    pending: Option<Action>,
    pending_focus: DialogFocus,
    restore_focus: Option<DialogFocus>,
    focus_document: bool,
    fallback_focus: Option<egui::Id>,
    search: Option<SearchDialog>,
    quick_start_focus: Option<DialogFocus>,
    stage_dialog: Option<stages::StageDialog>,
    feedback: Option<String>,
    allow_close: bool,
    properties_open: bool,
    properties_focus: DialogFocus,
    property_worker: thermo::PropertyWorker,
    library: templates::Library,
}

impl App {
    pub fn new(path: Option<PathBuf>) -> Self {
        let mut app = Self {
            document: Document::default(),
            saved: Document::default(),
            tracked: Document::default(),
            history: EditHistory::default(),
            path: None,
            source_version: None,
            selected: None,
            start: None,
            end: None,
            start_port: None,
            end_port: None,
            view: View::Diagram,
            layout: Layout::DRAW,
            preferences: Preferences::default(),
            preferences_focus: None,
            scale_applied: false,
            diagram: diagram::DiagramView::default(),
            sankey: sankey::SankeyView::default(),
            stage_pane: None,
            pending: None,
            pending_focus: DialogFocus::default(),
            restore_focus: None,
            focus_document: false,
            fallback_focus: None,
            search: None,
            quick_start_focus: None,
            stage_dialog: None,
            feedback: None,
            allow_close: false,
            properties_open: false,
            properties_focus: DialogFocus::default(),
            property_worker: thermo::PropertyWorker::default(),
            library: templates::Library::default(),
        };
        if let Some(path) = path {
            app.open(path);
        }
        app
    }

    pub fn with_saved_workspace_layout(mut self, storage: Option<&dyn eframe::Storage>) -> Self {
        self.layout = Layout::load(storage);
        self.preferences = Preferences::load(storage);
        self
    }

    fn open(&mut self, path: PathBuf) {
        match Document::open_with_source_version(&path) {
            Ok((document, version)) => {
                self.replace(document, Some(path), true);
                self.source_version = (version < Document::FORMAT_VERSION).then_some(version);
            }
            Err(error) => self.feedback = Some(format!("Open failed: {error}")),
        }
    }

    fn replace(&mut self, document: Document, path: Option<PathBuf>, saved: bool) {
        self.saved = if saved {
            document.clone()
        } else {
            Document::default()
        };
        self.tracked = document.clone();
        self.document = document;
        self.history = EditHistory::default();
        self.focus_document = true;
        self.path = path;
        self.source_version = None;
        self.selected = None;
        self.start = None;
        self.end = None;
        self.start_port = None;
        self.end_port = None;
        self.view = View::Diagram;
        self.diagram = diagram::DiagramView::default();
        self.sankey = sankey::SankeyView::default();
        self.feedback = None;
        self.properties_open = false;
        self.library.open = false;
        self.stage_dialog = None;
    }

    fn active_edit(ctx: &egui::Context) -> Option<egui::Id> {
        ctx.dragged_id().or_else(|| {
            ctx.text_edit_focused()
                .then(|| ctx.memory(|memory| memory.focused()))
                .flatten()
        })
    }

    fn record_edit(&mut self, label: &str, group: Option<egui::Id>) {
        self.history.keep_group(group);
        if self.document != self.tracked {
            let before = std::mem::replace(&mut self.tracked, self.document.clone());
            self.history.record(label.to_owned(), before, group);
        }
    }

    fn traverse_history(&mut self, redo: bool) {
        let before = self.document.clone();
        let recovered = if redo {
            self.history.redo(before)
        } else {
            self.history.undo(before)
        };
        let Some(document) = recovered else { return };
        self.tracked = document.clone();
        self.document = document;
        let has_block = |id| self.document.blocks.iter().any(|block| block.id == id);
        self.selected = self.selected.filter(|&id| {
            has_block(id)
                || self.document.stage(id).is_some()
                || self.document.flows.iter().any(|flow| flow.id == id)
        });
        self.start = self.start.filter(|&id| has_block(id));
        self.end = self.end.filter(|&id| has_block(id));
        if self.start.is_none() {
            self.start_port = None;
        }
        if self.end.is_none() {
            self.end_port = None;
        }
        self.sankey.document_changed();
    }

    fn request(&mut self, action: Action, ctx: &egui::Context, opener: Option<egui::Id>) {
        let focus = DialogFocus::new(opener.or_else(|| ctx.memory(|mem| mem.focused())));
        if self.saved == self.document {
            if matches!(action, Action::Open) {
                self.restore_focus = Some(focus);
            }
            self.perform(action, ctx);
        } else {
            self.pending_focus = focus;
            self.pending = Some(action);
        }
    }

    fn perform(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::New => self.replace(Document::default(), None, true),
            Action::Open => {
                if let Some(path) = FileDialog::new()
                    .set_title("Open balance")
                    .add_filter("Block Flow document", &["blockflow", "balance.json"])
                    .pick_file()
                {
                    self.open(path);
                }
            }
            Action::Example => self.replace(Document::example(), None, false),
            Action::ProcessExample(example) => {
                self.replace(example.document(), None, false);
                self.view = View::Energy;
            }
            Action::UnitExample(template) => self.replace(template.example(), None, false),
            Action::Close => {
                self.allow_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn save(&mut self, choose: bool) -> bool {
        let path = if choose || self.path.is_none() {
            FileDialog::new()
                .set_title("Save balance")
                .set_file_name("project.blockflow")
                .add_filter("Block Flow document", &["blockflow", "balance.json"])
                .save_file()
        } else {
            self.path.clone()
        };
        let Some(path) = path else { return false };
        self.save_to(path)
    }

    fn save_migration_copy(&mut self, path: PathBuf) -> bool {
        if self.path.as_ref().is_some_and(|original| {
            *original == path
                || original
                    .canonicalize()
                    .ok()
                    .zip(path.canonicalize().ok())
                    .is_some_and(|(original, copy)| original == copy)
        }) {
            self.feedback = Some("Choose a different file for the copy.".into());
            return false;
        }
        self.save_to(path)
    }

    fn migration_notice(&mut self, ui: &mut Ui) {
        let Some(version) = self.source_version else {
            return;
        };
        let target = Document::FORMAT_VERSION;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "Opened format {version}. Saving updates this file to format {target}."
            ));
            let copy = ui
                .button("Save as copy…")
                .on_hover_text("Keep the original file in its older format.");
            if copy.clicked() {
                let mut dialog = FileDialog::new()
                    .set_title("Save balance copy")
                    .set_file_name("project-copy.blockflow")
                    .add_filter("Block Flow document", &["blockflow", "balance.json"]);
                if let Some(directory) = self
                    .path
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .filter(|directory| !directory.as_os_str().is_empty())
                {
                    dialog = dialog.set_directory(directory);
                }
                self.restore_focus = Some(DialogFocus::new(Some(copy.id)));
                if let Some(path) = dialog.save_file() {
                    self.save_migration_copy(path);
                }
            }
        });
    }

    fn save_to(&mut self, path: PathBuf) -> bool {
        match self.document.save(&path) {
            Ok(()) => {
                // Keep history across saves, with dirty state based on the saved contents.
                self.saved = self.document.clone();
                self.history.keep_group(None);
                self.feedback = Some(format!("Saved {}", path.display()));
                self.path = Some(path);
                self.source_version = None;
                true
            }
            Err(error) => {
                self.feedback = Some(format!("Save failed: {error}"));
                false
            }
        }
    }

    fn export(&mut self, quantity: Option<Quantity>, system_dark: bool) {
        let evaluation = self
            .document
            .evaluate_with_properties(self.property_worker.result());
        let (contents, name, extension) = match quantity {
            Some(quantity) => {
                match Chart::new(&self.document, &evaluation, quantity)
                    .with_decimal(self.preferences.decimal.resolve())
                    .svg_for_theme(system_dark)
                {
                    Ok(svg) => (
                        svg,
                        if quantity == Quantity::Mass {
                            "mass.svg"
                        } else {
                            "energy.svg"
                        },
                        "svg",
                    ),
                    Err(error) => {
                        self.feedback = Some(error.into());
                        return;
                    }
                }
            }
            None => {
                let contents = if self.preferences.localized_csv {
                    evaluation.csv_with_decimal(&self.document, self.preferences.decimal.resolve())
                } else {
                    evaluation.csv(&self.document)
                };
                (contents, "balances.csv", "csv")
            }
        };
        if let Some(path) = FileDialog::new()
            .set_title(if quantity.is_some() {
                "Export SVG"
            } else {
                "Export CSV"
            })
            .set_file_name(name)
            .add_filter(extension, &[extension])
            .save_file()
        {
            self.feedback = Some(match write_atomically(&path, contents.as_bytes()) {
                Ok(()) => format!("Exported {}", path.display()),
                Err(error) => format!("Export failed: {error}"),
            });
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        self.command_menus(ui);
        let views = [
            Command::Diagram,
            Command::Mass,
            Command::Energy,
            Command::Table,
        ];
        if self.sankey_quantity().is_some() && ui.ctx().content_rect().height() < 340.0 {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            self.fallback_focus = Some(self.command_button(ui, Command::New, false).id);
            for command in [Command::Open, Command::Save, Command::Undo, Command::Redo] {
                self.command_button(ui, command, false);
            }
            self.examples_menu(ui);
            self.command_button(ui, Command::Library, false);
            ui.separator();
            let name = self
                .path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy());
            ui.strong(name.as_deref().unwrap_or("Untitled balance"));
            if self.saved != self.document {
                ui.label("Unsaved");
            }
        });
        ui.horizontal_wrapped(|ui| {
            for command in views {
                self.command_button(ui, command, false);
            }
            ui.separator();
            self.command_button(ui, Command::ExportCsv, false);
            self.stages_menu(ui);
        });
    }

    fn palette(&mut self, ui: &mut Ui) {
        ui.heading("Diagram");
        for command in [Command::AddProcess, Command::AddSource, Command::AddSink] {
            self.command_button(ui, command, false);
        }
        ui.menu_button("Place on diagram", |ui| {
            for command in [
                Command::PlaceProcess,
                Command::PlaceSource,
                Command::PlaceSink,
            ] {
                self.command_button(ui, command, true);
            }
        });
        ui.separator();
        ui.strong("Connect");
        let previous = [self.start, self.end];
        endpoint(ui, "From", &self.document, &mut self.start, |role| {
            role != Role::Sink
        });
        endpoint(ui, "To", &self.document, &mut self.end, |role| {
            role != Role::Source
        });
        if self.start != previous[0] {
            self.start_port = None;
        }
        if self.end != previous[1] {
            self.end_port = None;
        }
        port_endpoint(
            ui,
            &self.document,
            self.start,
            &mut self.start_port,
            Direction::Outlet,
        );
        port_endpoint(
            ui,
            &self.document,
            self.end,
            &mut self.end_port,
            Direction::Inlet,
        );
        self.command_button(ui, Command::MaterialFlow, false);
        self.command_button(ui, Command::EnergyFlow, false);
        ui.separator();
        ui.checkbox(&mut self.document.energy_enabled, "Track energy");
        if self.document.energy_enabled {
            let label = ui.label("Material energy reference");
            ui.text_edit_singleline(&mut self.document.energy_reference)
                .labelled_by(label.id)
                .on_hover_text("Use this basis for every manual material energy value. Review those values whenever you change the reference.");
            self.command_button(ui, Command::Properties, false);
        }
    }

    fn insert_block(&mut self, role: Role, position: [f32; 2]) -> Result<Id, String> {
        let name = format!("{} {}", role.label(), self.document.blocks.len() + 1);
        self.document.add_block(role, name, position)
    }

    fn diagram_action(&mut self, action: diagram::Action) {
        let (result, label) = match action {
            diagram::Action::Place(placement, position) => {
                let result = match placement {
                    diagram::Placement::Block(role) => self.insert_block(role, position),
                    diagram::Placement::Template(template) => {
                        self.document.place_template(template, position)
                    }
                };
                (result, "Insert block")
            }
            diagram::Action::Connect(from, to, medium) => (
                self.document.connect_ports(from, to, medium),
                "Connect flow",
            ),
        };
        match result {
            Ok(id) => {
                self.selected = Some(id);
                self.record_edit(label, None);
            }
            Err(error) => self.feedback = Some(error),
        }
    }

    fn inspector(&mut self, ui: &mut Ui, evaluation: &Evaluation) {
        ui.heading("Details");
        ComboBox::from_id_salt("Item")
            .selected_text(
                self.selected
                    .and_then(|id| {
                        self.document
                            .blocks
                            .iter()
                            .find(|block| block.id == id)
                            .map(|block| block.name.as_str())
                            .or_else(|| {
                                self.document
                                    .flows
                                    .iter()
                                    .find(|flow| flow.id == id)
                                    .map(|flow| flow.name.as_str())
                            })
                            .or_else(|| self.document.stage(id).map(|stage| stage.name.as_str()))
                    })
                    .unwrap_or("Select a block, stage or flow"),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.selected, None, "None");
                for block in &self.document.blocks {
                    ui.selectable_value(
                        &mut self.selected,
                        Some(block.id),
                        format!("{} · #{}", block.name, block.id),
                    );
                }
                for flow in &self.document.flows {
                    ui.selectable_value(
                        &mut self.selected,
                        Some(flow.id),
                        format!("{} · #{}", flow.name, flow.id),
                    );
                }
                for stage in self.document.stages() {
                    ui.selectable_value(
                        &mut self.selected,
                        Some(stage.id),
                        format!("{} · Stage · #{}", stage.name, stage.id),
                    );
                }
            })
            .response
            .accessible_name("Item");
        let Some(id) = self.selected else { return };
        ui.separator();
        if self.document.stage(id).is_some() {
            self.stage_details(ui, evaluation, id);
            return;
        }
        if let Some(stage) =
            block_balance::StageLayout::new(&self.document).stage_containing_item(id)
            && ui.link(format!("Open stage · {}", stage.name)).clicked()
        {
            self.reveal_item(stage.id);
            return;
        }
        if let Some(block) = self.document.blocks.iter_mut().find(|block| block.id == id) {
            ui.horizontal_wrapped(|ui| {
                ui.strong(block.role.label());
                for quantity in [Quantity::Mass, Quantity::Energy] {
                    if let Some(balance) = evaluation.block(quantity, id) {
                        status_chip(
                            ui,
                            &format!("{} · {}", quantity.label(), balance.status.label()),
                        );
                    }
                }
            });
            let label = ui.label("Block name");
            ui.text_edit_singleline(&mut block.name)
                .labelled_by(label.id);
            for quantity in [Quantity::Mass, Quantity::Energy] {
                if let Some(balance) = evaluation.block(quantity, id) {
                    show_balance(ui, quantity, balance, None);
                }
                for (direction, port) in evaluation.missing_ports(quantity, id) {
                    ui.label(format!(
                        "{} · Connect {} {port}",
                        quantity.label(),
                        direction.label().to_lowercase()
                    ));
                }
            }
            if self.document.energy_enabled && block.role == Role::Process {
                for flow in self
                    .document
                    .flows
                    .iter()
                    .filter(|flow| flow.from == id || flow.to == id)
                {
                    if let Some(accounting) =
                        evaluation.utility_accounting_with(flow, &project_units(ui), decimal(ui))
                    {
                        ui.label(format!("{} · {accounting}", flow.name));
                    }
                }
            }
            if let Some(template) = &block.template {
                ui.separator();
                ui.strong(&template.name);
                for port in &template.ports {
                    ui.label(format!(
                        "{} · {} · {}",
                        port.direction.label(),
                        port.specification.medium().label(),
                        port.name
                    ));
                }
                let edit = ui.button("Edit template copy…");
                if edit.clicked() {
                    self.library.edit(template.clone());
                    self.library.open_from(Some(edit.id));
                }
            }
        }
        let inferred_utility = self
            .document
            .flows
            .iter()
            .find(|flow| flow.id == id)
            .and_then(|flow| evaluation.infer_utility_rate(&self.document, flow));
        let pair_options = self
            .document
            .flows
            .iter()
            .find(|flow| flow.id == id)
            .and_then(|flow| utility_pair_options(&self.document, flow));
        if let Some(flow) = self.document.flows.iter_mut().find(|flow| flow.id == id) {
            let previous = flow.spec.clone();
            let previous_kind = flow.energy_kind;
            let previous_pair = flow.utility_material_pair;
            let accounting =
                evaluation.utility_accounting_with(flow, &project_units(ui), decimal(ui));
            let mut confirm_energy = false;
            let process_outlet = self
                .document
                .blocks
                .iter()
                .any(|block| block.id == flow.from && block.role == Role::Process);
            let boundary_utility = !process_outlet
                || self
                    .document
                    .blocks
                    .iter()
                    .any(|block| block.id == flow.to && block.role == Role::Sink);
            let property_status = if self.document.energy_enabled
                && (previous.energy() == Some(EnergySpec::FromState)
                    || (boundary_utility
                        && flow.energy_kind.allows_thermal_utility()
                        && flow.utility.is_some()))
            {
                property_readout_status(self.property_worker.status(), evaluation, flow)
            } else {
                None
            };
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{} flow", flow.spec.medium().label()));
                if let Some((status, _)) = property_status {
                    status_chip(ui, status);
                }
            });
            if let Some((_, Some(notice))) = property_status {
                ui.weak(notice);
            }
            let label = ui.label("Flow name");
            ui.text_edit_singleline(&mut flow.name)
                .labelled_by(label.id);
            match &mut flow.spec {
                FlowSpec::Material { mass, energy } => {
                    mass_editor(ui, mass, process_outlet);
                    show_rate(ui, Quantity::Mass, evaluation.rate(Quantity::Mass, id));
                    if self.document.energy_enabled {
                        energy_editor(ui, energy, FlowMedium::Material, process_outlet, false);
                        confirm_energy = *energy != previous.energy();
                        if *energy == Some(EnergySpec::FromState) {
                            thermo::stream_editor(
                                ui,
                                &mut flow.state,
                                self.document.process_package.as_ref(),
                            );
                            show_property(ui, evaluation, id, &mut self.document.energy_reference);
                        }
                        let reference = self.document.energy_reference.trim();
                        if matches!(
                            energy,
                            Some(EnergySpec::Fixed(_) | EnergySpec::SpecificEnthalpy(_))
                        ) && !reference.is_empty()
                            && flow.confirmed_energy_reference.as_deref() != Some(reference)
                            && !confirm_energy
                        {
                            ui.label(format!("Current material energy reference: {reference}"));
                            if let Some(previous) = &flow.confirmed_energy_reference {
                                ui.weak(format!("Entered on {previous}"));
                            }
                            confirm_energy =
                                ui.button("Confirm material energy reference").clicked();
                        }
                        show_rate(ui, Quantity::Energy, evaluation.rate(Quantity::Energy, id));
                    }
                }
                FlowSpec::Energy { energy } => {
                    energy_kind_editor(ui, &mut flow.energy_kind);
                    let boundary_utility =
                        boundary_utility && flow.energy_kind.allows_thermal_utility();
                    energy_editor(
                        ui,
                        energy,
                        FlowMedium::Energy,
                        process_outlet,
                        boundary_utility,
                    );
                    if let Some(detail) = evaluation.linked_utility_duty(id) {
                        ui.label("Declared duty");
                        show_rate(ui, Quantity::Energy, detail.declared);
                        if let Some(material_rate) = detail.material_rate {
                            ui.label("Material enthalpy change in the duty direction");
                            show_rate(ui, Quantity::Energy, Rate::Value(material_rate));
                        } else {
                            ui.label("Material energy rates are incomplete");
                        }
                    } else {
                        show_rate(ui, Quantity::Energy, evaluation.rate(Quantity::Energy, id));
                    }
                    if let Some(accounting) = accounting {
                        ui.label(accounting);
                    }
                    if self.document.energy_enabled
                        && (boundary_utility || flow.utility_material_pair.is_some())
                        && let Some(options) = &pair_options
                    {
                        utility_pair_editor(
                            ui,
                            id,
                            &mut flow.utility_material_pair,
                            options,
                            boundary_utility,
                        );
                    }
                    if self.document.energy_enabled && boundary_utility {
                        let from_rate = *energy == Some(EnergySpec::FromUtility);
                        thermo::utility_editor(ui, &mut flow.utility, from_rate);
                        if let Some(result) = evaluation.properties().utility(id) {
                            match result {
                                Ok(result) => {
                                    ui.label(format!(
                                        "{} · {}",
                                        result.model.identifier,
                                        result.model.implementation_version
                                    ));
                                    ui.label(format!(
                                        "{} · {}",
                                        result.data.identifier, result.data.version
                                    ));
                                    let basis = if result.mass_basis == UtilityMassBasis::DryAir {
                                        "kg dry air"
                                    } else {
                                        "kg"
                                    };
                                    let units = project_units(ui);
                                    let decimal = decimal(ui);
                                    if let Some(heat) = result.heat_to_process_j_kg() {
                                        let unit = units
                                            .symbol(Measure::SpecificEnthalpy)
                                            .replace("/kg", &format!("/{basis}"));
                                        ui.label(format!(
                                            "Heat into process: {} {unit}",
                                            units.format_measure(
                                                Measure::SpecificEnthalpy,
                                                heat,
                                                decimal
                                            )
                                        ));
                                    }
                                    let condensate = if from_rate {
                                        result
                                            .condensate
                                            .zip(
                                                flow.utility
                                                    .as_ref()
                                                    .and_then(|utility| utility.mass_rate_kg_s),
                                            )
                                            .map(|(drain, rate)| {
                                                drain.mass_kg_per_kg_dry_air * rate
                                            })
                                    } else {
                                        match inferred_utility {
                                            Some(Ok(rates)) => {
                                                ui.label(format!(
                                                    "Utility flow: {}{}",
                                                    units.format_rate(
                                                        Quantity::Mass,
                                                        rates.utility.value(),
                                                        decimal
                                                    ),
                                                    if basis == "kg dry air" {
                                                        " (dry air)"
                                                    } else {
                                                        ""
                                                    }
                                                ));
                                                rates.condensate.map(|rate| rate.value())
                                            }
                                            Some(Err(error)) => {
                                                ui.label(error);
                                                None
                                            }
                                            None => None,
                                        }
                                    };
                                    if let Some(rate) = condensate {
                                        ui.label(format!(
                                            "Condensate: {}",
                                            units.format_rate(Quantity::Mass, rate, decimal)
                                        ));
                                    }
                                }
                                Err(error) => {
                                    ui.label(error);
                                }
                            }
                        }
                    }
                }
            }
            if confirm_energy {
                flow.confirm_material_energy(&self.document.energy_reference);
            }
            if flow.spec != previous
                || flow.energy_kind != previous_kind
                || flow.utility_material_pair != previous_pair
                || confirm_energy
            {
                ui.ctx().request_repaint();
            }
        }
        ui.separator();
        self.command_button(ui, Command::Delete, false);
    }

    fn table(&mut self, ui: &mut Ui, evaluation: &Evaluation) {
        let units = &self.document.display_units;
        let decimal = decimal(ui);
        let figures = self.preferences.table_figures;
        let grid_value = |quantity, value, decimals| {
            units.format_grid_value(quantity, value, decimal, decimals, figures)
        };
        let statuses = |ui: &mut Ui| {
            for quantity in [Quantity::Mass, Quantity::Energy] {
                if quantity == Quantity::Mass || self.document.energy_enabled {
                    status_chip(
                        ui,
                        &format!(
                            "Overall {} · {}",
                            quantity.label().to_lowercase(),
                            evaluation.status(quantity).label()
                        ),
                    );
                }
            }
        };
        if ui.clip_rect().width() < 360.0 {
            ui.vertical(statuses);
        } else {
            ui.horizontal_wrapped(statuses);
        }
        ui.heading("Plant boundary");
        for quantity in [Quantity::Mass, Quantity::Energy] {
            show_balance(ui, quantity, evaluation.boundary(quantity), Some(figures));
        }
        ui.separator();
        if !evaluation.energy_boundary_rates().is_empty() {
            let decimals = units.grid_decimals(
                Quantity::Energy,
                evaluation
                    .energy_boundary_rates()
                    .iter()
                    .flat_map(|row| [row.inlet, row.outlet].into_iter().flatten()),
                figures,
            );
            ui.collapsing("Boundary energy by type", |ui| {
                egui::Grid::new("boundary_energy_types")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(engineering_desktop_style::semibold(ui, "Energy type"));
                        let unit = units.rate_symbol(Quantity::Energy);
                        ui.label(engineering_desktop_style::semibold(
                            ui,
                            format!("In ({unit})"),
                        ));
                        ui.label(engineering_desktop_style::semibold(
                            ui,
                            format!("Out ({unit})"),
                        ));
                        ui.end_row();
                        for row in evaluation.energy_boundary_rates() {
                            ui.label(
                                row.kind
                                    .map_or(EnergyKind::MATERIAL_LABEL, EnergyKind::label),
                            );
                            for rate in [row.inlet, row.outlet] {
                                ui.label(rate.map_or_else(
                                    || egui::RichText::new("Incomplete"),
                                    |value| {
                                        egui::RichText::new(grid_value(
                                            Quantity::Energy,
                                            value,
                                            decimals,
                                        ))
                                        .monospace()
                                    },
                                ));
                            }
                            ui.end_row();
                        }
                    });
            });
        }
        let mut inspect = None;
        if !self.document.stages().is_empty() {
            ui.heading("Stage balances");
            for stage in self.document.stages() {
                if ui.link(format!("{} · #{}", stage.name, stage.id)).clicked() {
                    inspect = Some(stage.id);
                }
                ui.horizontal_wrapped(|ui| {
                    for quantity in [Quantity::Mass, Quantity::Energy] {
                        if let Some(balance) = evaluation.stage(quantity, stage.id) {
                            ui.vertical(|ui| show_balance(ui, quantity, balance, Some(figures)));
                        }
                    }
                });
            }
        }
        if !self.document.blocks.is_empty() {
            ui.heading("Block balances");
            egui::Grid::new("block_balances")
                .striped(true)
                .show(ui, |ui| {
                    ui.label(engineering_desktop_style::semibold(ui, "Block"));
                    ui.label(engineering_desktop_style::semibold(ui, "Mass"));
                    ui.label(engineering_desktop_style::semibold(ui, "Energy"));
                    ui.end_row();
                    for block in &self.document.blocks {
                        if ui.link(format!("{} · #{}", block.name, block.id)).clicked() {
                            inspect = Some(block.id);
                        }
                        for quantity in [Quantity::Mass, Quantity::Energy] {
                            ui.vertical(|ui| {
                                if let Some(balance) = evaluation.block(quantity, block.id) {
                                    ui.strong(balance.status.label());
                                    if let Some(residual) = balance.residual {
                                        ui.monospace(
                                            units.format_residual(quantity, residual, decimal),
                                        );
                                    }
                                    for (direction, port) in
                                        evaluation.missing_ports(quantity, block.id)
                                    {
                                        ui.label(format!(
                                            "Connect {} {port}",
                                            direction.label().to_lowercase()
                                        ));
                                    }
                                } else {
                                    ui.weak("—");
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
        }
        ui.heading("Flows");
        let flow_decimals = [Quantity::Mass, Quantity::Energy].map(|quantity| {
            let rates = self.document.flows.iter().filter_map(|flow| {
                if quantity == Quantity::Energy
                    && let Some(duty) = evaluation.linked_utility_duty(flow.id)
                {
                    duty.declared.value()
                } else {
                    evaluation.rate(quantity, flow.id).value()
                }
            });
            units.grid_decimals(quantity, rates, figures)
        });
        egui::Grid::new("balance_flows")
            .striped(true)
            .show(ui, |ui| {
                ui.label(engineering_desktop_style::semibold(ui, "Flow"));
                ui.label(engineering_desktop_style::semibold(
                    ui,
                    format!("Mass ({})", units.rate_symbol(Quantity::Mass)),
                ));
                ui.label(engineering_desktop_style::semibold(
                    ui,
                    format!("Energy ({})", units.rate_symbol(Quantity::Energy)),
                ));
                if self.document.energy_enabled {
                    ui.label(engineering_desktop_style::semibold(ui, "Energy type"));
                }
                ui.end_row();
                for flow in &self.document.flows {
                    if ui.link(format!("{} · #{}", flow.name, flow.id)).clicked() {
                        inspect = Some(flow.id);
                    }
                    for (quantity, decimals) in [Quantity::Mass, Quantity::Energy]
                        .into_iter()
                        .zip(flow_decimals)
                    {
                        if quantity == Quantity::Energy
                            && let Some(duty) = evaluation.linked_utility_duty(flow.id)
                        {
                            ui.vertical(|ui| {
                                ui.label(
                                    evaluation
                                        .utility_accounting_with(flow, units, decimal)
                                        .unwrap_or_default(),
                                );
                                if let Some(value) = duty.declared.value() {
                                    ui.label(format!(
                                        "Declared duty {}",
                                        grid_value(quantity, value, decimals)
                                    ));
                                } else {
                                    ui.label(evaluation.rate_diagnostic(quantity, flow.id));
                                }
                            });
                            continue;
                        }
                        let rate = evaluation.rate(quantity, flow.id);
                        ui.label(rate.value().map_or_else(
                            || egui::RichText::new(evaluation.rate_diagnostic(quantity, flow.id)),
                            |value| {
                                egui::RichText::new(grid_value(quantity, value, decimals))
                                    .monospace()
                            },
                        ));
                    }
                    if self.document.energy_enabled {
                        ui.label(flow.energy_label());
                    }
                    ui.end_row();
                }
            });
        if let Some(id) = inspect {
            self.reveal_item(id);
        }
    }

    fn reveal_item(&mut self, id: Id) {
        let stage = block_balance::StageLayout::new(&self.document)
            .stage_containing_item(id)
            .filter(|stage| stage.collapsed)
            .map(|stage| stage.id);
        self.diagram.reveal(stage);
        self.selected = Some(id);
        self.view = View::Diagram;
        self.layout.inspector = true;
    }

    fn confirm(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        let id = egui::Id::unique("confirm_document");
        let dialog = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .role(egui::Role::Dialog)
                    .accessible_name("Unsaved changes"),
            )
            .show(ctx, |ui| {
                ui.heading("Save changes?");
                let choice = ui
                    .horizontal(|ui| {
                        let save = ui.button("Save");
                        let discard = ui.button("Discard");
                        let cancel = ui.button("Cancel");
                        self.pending_focus.initial(ui, &cancel);
                        (save.clicked(), discard.clicked(), cancel.clicked())
                    })
                    .inner;
                if let Some(message) = &self.feedback {
                    ui.label(message);
                }
                choice
            });
        name_dialog(ctx, id, "Unsaved changes", true);
        let (save, discard, cancel) = dialog.inner;
        if cancel || dialog.should_close() {
            self.pending = None;
        } else if (discard || (save && self.save(false)))
            && let Some(action) = self.pending.take()
        {
            self.perform(action, ctx);
        }
        if self.pending.is_none() {
            self.restore_focus = Some(self.pending_focus);
            ctx.request_repaint();
        }
    }
}

type MaterialFlowOptions = Vec<(Id, String)>;

fn utility_pair_options(
    document: &Document,
    duty: &block_balance::Flow,
) -> Option<[MaterialFlowOptions; 2]> {
    duty.duty_kind()?;
    let role = |id| {
        document
            .blocks
            .iter()
            .find(|block| block.id == id)
            .map(|block| block.role)
    };
    let block = match (role(duty.from), role(duty.to)) {
        (Some(Role::Source), Some(Role::Process)) => duty.to,
        (Some(Role::Process), Some(Role::Sink)) => duty.from,
        _ if duty.utility_material_pair.is_some() => return Some([Vec::new(), Vec::new()]),
        _ => return None,
    };
    let mut supplies = Vec::new();
    let mut returns = Vec::new();
    for flow in document
        .flows
        .iter()
        .filter(|flow| flow.spec.medium() == FlowMedium::Material)
    {
        if flow.to == block && role(flow.from) == Some(Role::Source) {
            supplies.push((flow.id, format!("{} · #{}", flow.name, flow.id)));
        }
        if flow.from == block && role(flow.to) == Some(Role::Sink) {
            returns.push((flow.id, format!("{} · #{}", flow.name, flow.id)));
        }
    }
    Some([supplies, returns])
}

fn utility_pair_editor(
    ui: &mut Ui,
    duty: Id,
    association: &mut Option<UtilityMaterialPair>,
    options: &[MaterialFlowOptions; 2],
    can_link: bool,
) {
    if let Some(pair) = association {
        for ((label, value), options) in [
            ("Material supply", &mut pair.supply),
            ("Material return", &mut pair.return_flow),
        ]
        .into_iter()
        .zip(options)
        {
            let selected = match *value {
                Some(id) => options
                    .iter()
                    .find(|(candidate, _)| *candidate == id)
                    .map_or_else(
                        || format!("Unavailable flow #{id}"),
                        |(_, name)| name.clone(),
                    ),
                None => "Choose a flow".into(),
            };
            ui.horizontal(|ui| {
                let caption = ui.label(label);
                ComboBox::from_id_salt((duty, label))
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (id, name) in options {
                            ui.selectable_value(value, Some(*id), name);
                        }
                    })
                    .response
                    .labelled_by(caption.id);
            });
        }
        if ui.button("Unlink material flows").clicked() {
            *association = None;
        }
    } else if can_link && ui.button("Link material flows").clicked() {
        *association = Some(UtilityMaterialPair::default());
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.layout.save(storage);
        self.preferences.save(storage);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.scale_applied {
            self.preferences.appearance.apply_scale(&ctx);
            self.scale_applied = true;
        }
        engineering_desktop_style::numbers::install_decimal(
            &ctx,
            self.preferences.decimal.resolve(),
        );
        engineering_desktop_style::install(ui, self.preferences.theme, self.preferences.appearance);
        install_project_units(ui, &self.document.display_units);
        if ctx.input(|input| input.viewport().close_requested())
            && !self.allow_close
            && self.saved != self.document
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Action::Close);
            self.pending_focus = DialogFocus::new(ctx.memory(|mem| mem.focused()));
        }
        self.show_search(&ctx);
        self.shortcuts(&ctx);
        Panel::top("commands").show(ui, |ui| self.toolbar(ui));
        self.property_worker.update(&self.document, &ctx);
        Panel::bottom("status").show(ui, |ui| {
            self.migration_notice(ui);
            if let Some(message) = &self.feedback {
                ui.label(message);
            }
            if let Some(error) = self.property_worker.error() {
                let retry = ui
                    .horizontal_wrapped(|ui| {
                        ui.label(error);
                        ui.button("Retry properties").clicked()
                    })
                    .inner;
                if retry {
                    self.property_worker.retry(&ctx);
                }
            }
        });
        let viewing_sankey = self.sankey_quantity().is_some();
        let panel_width = ctx.content_rect().width();
        let compact_width = panel_width < 590.0;
        let (palette_fraction, inspector_fraction) = if compact_width {
            (0.26, 0.37)
        } else {
            (0.30, 0.44)
        };
        if !viewing_sankey && self.layout.palette {
            Panel::left("tools")
                .default_size(178.0)
                .max_size((panel_width * palette_fraction).max(100.0))
                .show(ui, |ui| {
                    ScrollArea::new([compact_width, true]).show(ui, |ui| self.palette(ui));
                });
        }
        let evaluation = self
            .document
            .evaluate_with_properties(self.property_worker.result());
        if !viewing_sankey && self.layout.inspector {
            Panel::right("details")
                .default_size(258.0)
                .max_size((panel_width * inspector_fraction).max(150.0))
                .show(ui, |ui| {
                    ScrollArea::new([compact_width, true])
                        .show(ui, |ui| self.inspector(ui, &evaluation));
                });
        }
        let stage = self
            .selected
            .filter(|&id| viewing_sankey && self.document.stage(id).is_some());
        let stage_on_side = panel_width >= 650.0;
        let stage_visible = stage.filter(|_| self.sankey.stage_details_visible());
        let new_pane = stage_visible.map(|id| (id, stage_on_side));
        if let Some((id, side, rect)) = self.stage_pane.take()
            && new_pane != Some((id, side))
            && viewing_sankey
            && ctx
                .memory(|mem| mem.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| rect.intersects(response.rect))
        {
            self.sankey.focus_canvas();
        }
        if let Some(id) = stage_visible.filter(|_| stage_on_side) {
            let pane = Panel::right("stage_details")
                .default_size(258.0)
                .max_size(panel_width * 0.40)
                .show(ui, |ui| {
                    ScrollArea::vertical().show(ui, |ui| self.stage_details(ui, &evaluation, id));
                });
            self.stage_pane = Some((id, true, pane.response.rect));
        }
        egui::CentralPanel::default().show(ui, |ui| match self.view {
            View::Diagram => {
                let (response, action, menu) = diagram::draw_bfd(
                    ui,
                    &mut self.document,
                    &evaluation,
                    &mut self.selected,
                    &mut self.diagram,
                );
                if let Some(action) = action {
                    self.diagram_action(action);
                    ui.request_repaint();
                }
                self.diagram_menu(&response, menu);
            }
            View::Mass | View::Energy => {
                let quantity = if self.view == View::Mass {
                    Quantity::Mass
                } else {
                    Quantity::Energy
                };
                let chart = Chart::new(&self.document, &evaluation, quantity)
                    .with_decimal(self.preferences.decimal.resolve());
                let (mut action, stage_height) = self.sankey.show_with_stage(
                    ui,
                    &chart,
                    &mut self.selected,
                    &mut self.document.sankey_appearance,
                    stage.is_some(),
                    stage_on_side,
                );
                if let Some(id) = stage.filter(|&id| self.selected == Some(id))
                    && let Some(height) = stage_height
                {
                    ui.separator();
                    let pane = ScrollArea::vertical()
                        .id_salt("stage_details_bottom")
                        .max_height(height)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.stage_details(ui, &evaluation, id);
                            ui.separator();
                            self.selected == Some(id)
                                && self.sankey.details(ui, &chart, &mut self.selected)
                        });
                    if pane.inner {
                        action = Some(sankey::Action::OpenBlockFlow);
                    }
                    self.stage_pane = Some((id, false, pane.inner_rect));
                }
                match action {
                    Some(sankey::Action::Export(opener)) => self.execute(
                        Command::ExportSvg,
                        &ctx,
                        Some(opener),
                        ui.visuals().dark_mode,
                    ),
                    Some(sankey::Action::OpenBlockFlow) => {
                        if let Some(id) = self.selected {
                            self.reveal_item(id);
                        } else {
                            self.view = View::Diagram;
                        }
                    }
                    Some(sankey::Action::OpenBalances) => self.view = View::Table,
                    None => {}
                }
            }
            View::Table => {
                ScrollArea::both().show(ui, |ui| self.table(ui, &evaluation));
            }
        });
        thermo::package_window(
            &ctx,
            &mut self.properties_open,
            &mut self.properties_focus,
            self.fallback_focus,
            &mut self.document,
        );
        match self.library.show(&ctx, self.fallback_focus) {
            Some(templates::LibraryAction::Place(template)) => {
                self.diagram.cancel_tool();
                let position = block_position(self.document.blocks.len());
                match self.document.place_template(template, position) {
                    Ok(id) => {
                        self.selected = Some(id);
                        self.view = View::Diagram;
                        self.record_edit("Insert block", None);
                    }
                    Err(error) => self.feedback = Some(error),
                }
                ctx.request_repaint();
            }
            Some(templates::LibraryAction::PlaceOnDiagram(template)) => {
                self.diagram.place(diagram::Placement::Template(template));
                self.view = View::Diagram;
                ctx.request_repaint();
            }
            Some(templates::LibraryAction::Example(template)) => {
                self.request(Action::UnitExample(template), &ctx, self.library.opener());
                ctx.request_repaint();
            }
            None => {}
        }
        self.show_stage_dialog(&ctx);
        self.record_edit("Edit document", Self::active_edit(&ctx));
        if std::mem::take(&mut self.focus_document) {
            self.restore_focus = Some(DialogFocus::default());
        }
        if let Some(focus) = self.restore_focus.take() {
            focus.restore(&ctx, self.fallback_focus);
        }
        self.confirm(&ctx);
        self.show_quick_start(&ctx);
        if let Some(mut focus) = self.preferences_focus.take() {
            let before = self.document.display_units.clone();
            let closed = self
                .preferences
                .show(&ctx, &mut focus, &mut self.document.display_units);
            if before != self.document.display_units {
                self.record_edit("Change display units", None);
                ctx.request_repaint();
            }
            if closed {
                self.restore_focus = Some(focus);
                ctx.request_repaint();
            } else {
                self.preferences_focus = Some(focus);
            }
        }
    }
}

fn block_position(count: usize) -> [f32; 2] {
    [
        30.0 + (count % 3) as f32 * 195.0,
        40.0 + (count / 3) as f32 * 105.0,
    ]
}

fn port_endpoint(
    ui: &mut Ui,
    document: &Document,
    block: Option<Id>,
    chosen: &mut Option<usize>,
    direction: Direction,
) {
    let Some(block) = document
        .blocks
        .iter()
        .find(|candidate| Some(candidate.id) == block)
    else {
        return;
    };
    let Some(template) = &block.template else {
        return;
    };
    let available: Vec<_> = template
        .ports
        .iter()
        .enumerate()
        .filter(|(index, port)| {
            port.direction == direction
                && document.port_is_free(
                    Endpoint {
                        block: block.id,
                        port: Some(*index),
                    },
                    direction,
                )
        })
        .collect();
    if let [(index, _)] = available.as_slice() {
        *chosen = Some(*index);
    } else if chosen
        .is_some_and(|index| !available.iter().any(|(candidate, _)| *candidate == index))
    {
        *chosen = None;
    }
    let label = match direction {
        Direction::Inlet => "Inlet port",
        Direction::Outlet => "Outlet port",
    };
    let current = chosen
        .and_then(|index| template.ports.get(index))
        .map_or_else(
            || {
                if available.is_empty() {
                    "All ports connected".into()
                } else {
                    "Choose a port".into()
                }
            },
            |port| format!("{} · {}", port.name, port.specification.medium().label()),
        );
    ComboBox::from_label(label)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (index, port) in available {
                ui.selectable_value(
                    chosen,
                    Some(index),
                    format!("{} · {}", port.name, port.specification.medium().label()),
                );
            }
        });
}

fn endpoint(
    ui: &mut Ui,
    label: &str,
    doc: &Document,
    value: &mut Option<Id>,
    allowed: impl Fn(Role) -> bool,
) {
    let name = value
        .and_then(|id| doc.blocks.iter().find(|block| block.id == id))
        .map_or("Select a block", |block| block.name.as_str());
    let caption = ui.label(label);
    ComboBox::from_id_salt(label)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for block in doc.blocks.iter().filter(|block| allowed(block.role)) {
                ui.selectable_value(
                    value,
                    Some(block.id),
                    format!("{} · #{}", block.name, block.id),
                );
            }
        })
        .response
        .labelled_by(caption.id);
}

pub(crate) fn mass_editor(ui: &mut Ui, mass: &mut Option<MassSpec>, process_outlet: bool) {
    let choices = [
        ("Unspecified", None),
        ("Fixed rate", Some(MassSpec::Fixed(0.0))),
        ("Share of inlet mass", Some(MassSpec::Share(0.5))),
        ("Remainder", Some(MassSpec::Remainder)),
    ];
    let kind = match mass {
        None => 0,
        Some(MassSpec::Fixed(_)) => 1,
        Some(MassSpec::Share(_)) => 2,
        Some(MassSpec::Remainder) => 3,
    };
    ComboBox::from_label("Mass")
        .selected_text(choices[kind].0)
        .show_ui(ui, |ui| {
            for (index, (label, spec)) in choices.into_iter().enumerate() {
                if spec.is_some_and(MassSpec::is_outlet_rule) && !process_outlet {
                    continue;
                }
                let choice = ui.selectable_label(kind == index, label);
                let choice = match spec {
                    Some(MassSpec::Share(_)) => choice.on_hover_text("Apply the percentage to the total material inlet rate."),
                    Some(MassSpec::Remainder) => choice.on_hover_text("Subtract the other outlets from the total inlet mass. Use one mass remainder per block."),
                    _ => choice,
                };
                if choice.clicked() && index != kind {
                    *mass = spec;
                }
            }
        });
    match mass {
        Some(MassSpec::Fixed(value)) => {
            quantity_field(
                ui,
                "Mass rate",
                value,
                Measure::MassFlow,
                0.0..=1e300 / 3600.0,
            );
        }
        Some(MassSpec::Share(value)) => {
            field_with_unit(
                ui,
                "Inlet share",
                value,
                Measure::Fraction,
                UnitOverride::ProcessMetric,
                0.0..=1.0,
            );
        }
        _ => {}
    }
}

pub(crate) fn energy_kind_editor(ui: &mut Ui, current: &mut EnergyKind) {
    ComboBox::from_label("Energy type")
        .selected_text(current.label())
        .show_ui(ui, |ui| {
            for kind in EnergyKind::ALL {
                ui.selectable_value(current, kind, kind.label());
            }
        });
}

pub(crate) fn energy_editor(
    ui: &mut Ui,
    energy: &mut Option<EnergySpec>,
    medium: FlowMedium,
    process_outlet: bool,
    boundary_utility: bool,
) {
    let material = medium == FlowMedium::Material;
    let choices = [
        ("Unspecified", None),
        ("Fixed rate", Some(EnergySpec::Fixed(0.0))),
        ("Specific enthalpy", Some(EnergySpec::SpecificEnthalpy(0.0))),
        ("From stream state", Some(EnergySpec::FromState)),
        ("From utility mass rate", Some(EnergySpec::FromUtility)),
        (
            "Share of total inlet energy",
            Some(EnergySpec::InletShare(0.5)),
        ),
        ("Follow mass split", Some(EnergySpec::FollowMassSplit)),
        ("Remainder", Some(EnergySpec::Remainder)),
    ];
    let kind = match energy {
        None => 0,
        Some(EnergySpec::Fixed(_)) => 1,
        Some(EnergySpec::SpecificEnthalpy(_)) => 2,
        Some(EnergySpec::FromState) => 3,
        Some(EnergySpec::FromUtility) => 4,
        Some(EnergySpec::InletShare(_)) => 5,
        Some(EnergySpec::FollowMassSplit) => 6,
        Some(EnergySpec::Remainder) => 7,
    };
    ComboBox::from_label("Energy")
        .selected_text(choices[kind].0)
        .show_ui(ui, |ui| {
            for (index, (label, spec)) in choices.into_iter().enumerate() {
                if spec.is_some_and(EnergySpec::is_outlet_rule) && !process_outlet {
                    continue;
                }
                let allowed = match spec {
                    Some(EnergySpec::SpecificEnthalpy(_) | EnergySpec::FromState | EnergySpec::FollowMassSplit) => material,
                    Some(EnergySpec::FromUtility) => !material && boundary_utility,
                    _ => true,
                };
                if !allowed {
                    continue;
                }
                let choice = ui.selectable_label(kind == index, label);
                let choice = match spec {
                    Some(EnergySpec::InletShare(_)) => choice.on_hover_text("Apply the percentage to inlet material energy plus incoming heat and work."),
                    Some(EnergySpec::FollowMassSplit) => choice.on_hover_text("Apply the outlet mass fraction to inlet material energy. Use for an ideal split or to carry forward the mixed inlet specific enthalpy."),
                    Some(EnergySpec::Remainder) => choice.on_hover_text("Subtract the other outlets from total inlet energy. Use one energy remainder per block."),
                    Some(EnergySpec::SpecificEnthalpy(_)) => choice.on_hover_text("Multiply mass rate by specific enthalpy on the document reference."),
                    _ => choice,
                };
                if choice.clicked() && index != kind {
                    *energy = spec;
                }
            }
        });
    match energy {
        Some(EnergySpec::Fixed(value)) => {
            quantity_field(
                ui,
                "Energy rate",
                value,
                Measure::Duty,
                (if material { -1e303 } else { 0.0 })..=1e303,
            );
        }
        Some(EnergySpec::SpecificEnthalpy(value)) => {
            quantity_field(
                ui,
                "Specific enthalpy",
                value,
                Measure::SpecificEnthalpy,
                -1e303..=1e303,
            );
        }
        Some(EnergySpec::InletShare(value)) => {
            field_with_unit(
                ui,
                "Inlet energy share",
                value,
                Measure::Fraction,
                UnitOverride::ProcessMetric,
                0.0..=1.0,
            );
        }
        _ => {}
    }
}

fn show_property(ui: &mut Ui, evaluation: &Evaluation, id: Id, reference: &mut String) {
    let results = evaluation.properties();
    if let Some(error) = &results.setup_error {
        ui.label(error);
    }
    let Some(state) = results.state(id) else {
        return;
    };
    match state {
        Ok(state) => {
            ui.label(format!(
                "{} {} · {} phase(s)",
                project_units(ui).format_measure(
                    Measure::SpecificEnthalpy,
                    state.specific_enthalpy_j_kg,
                    decimal(ui)
                ),
                project_units(ui).symbol(Measure::SpecificEnthalpy),
                state.phases
            ));
            if let Some(metadata) = &results.package {
                ui.label(format!("{} · {}", metadata.model, metadata.model_version));
                ui.label(format!("{} · {}", metadata.data, metadata.data_version));
            }
            ui.label(format!("Reference: {}", state.caloric_reference));
            if reference.trim() != state.caloric_reference
                && ui
                    .button("Use this energy reference")
                    .on_hover_text(
                        "Changing the reference requires reviewing manual material energy inputs.",
                    )
                    .clicked()
            {
                *reference = state.caloric_reference.clone();
                ui.ctx().request_repaint();
            }
            for warning in &state.diagnostics {
                ui.label(warning);
            }
        }
        Err(error) => {
            ui.label(error);
        }
    }
}

fn show_rate(ui: &mut Ui, quantity: Quantity, rate: Rate) {
    ui.label(rate.value().map_or_else(
        || rate.status().into(),
        |value| project_units(ui).format_rate(quantity, value, decimal(ui)),
    ));
}

fn status_chip(ui: &mut Ui, label: &str) {
    let style = ui.visuals().widgets.inactive;
    egui::Frame::NONE
        .fill(style.weak_bg_fill)
        .stroke(style.bg_stroke)
        .corner_radius(5)
        .inner_margin(4)
        .show(ui, |ui| ui.strong(label));
}

fn property_readout_status(
    status: PropertyStatus,
    evaluation: &Evaluation,
    flow: &block_balance::Flow,
) -> Option<(&'static str, Option<&'static str>)> {
    let properties = evaluation.properties();
    match status {
        PropertyStatus::Idle | PropertyStatus::Failed => None,
        PropertyStatus::Calculating => Some(("Calculating", None)),
        PropertyStatus::Stale => Some((
            "Stale",
            Some("Inputs changed. Waiting for new property results."),
        )),
        PropertyStatus::Current => {
            let success = match flow.spec {
                FlowSpec::Material {
                    energy: Some(EnergySpec::FromState),
                    ..
                } => properties
                    .state(flow.id)
                    .map(Result::is_ok)
                    .or_else(|| properties.setup_error.as_ref().map(|_| false)),
                FlowSpec::Energy { .. } => properties.utility(flow.id).map(Result::is_ok),
                _ => None,
            };
            success.map(|success| (if success { "Current" } else { "Failed" }, None))
        }
    }
}

fn show_balance(ui: &mut Ui, quantity: Quantity, balance: Balance, grid_figures: Option<u8>) {
    let units = project_units(ui);
    let decimal = decimal(ui);
    ui.strong(format!("{} · {}", quantity.label(), balance.status.label()));
    if balance.status == Status::Empty {
        return;
    }
    let rates = [balance.inlet, balance.outlet];
    let precision = grid_figures.map(|figures| {
        (
            units.grid_decimals(quantity, rates.into_iter().flatten(), figures),
            figures,
        )
    });
    for (label, value) in ["In", "Out"].into_iter().zip(rates) {
        if let Some(value) = value {
            let reading = if let Some((decimals, figures)) = precision {
                format!(
                    "{} {}",
                    units.format_grid_value(quantity, value, decimal, decimals, figures),
                    units.rate_symbol(quantity)
                )
            } else {
                units.format_rate(quantity, value, decimal)
            };
            ui.label(format!("{label}  {reading}"));
        }
    }
    if let Some(residual) = balance.residual {
        ui.label(format!(
            "Residual  {}",
            units.format_residual(quantity, residual, decimal)
        ));
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    use super::*;

    #[test]
    fn legacy_open_is_clean_and_saving_a_copy_keeps_the_original() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("legacy.blockflow");
        let copy = directory.path().join("copy.blockflow");
        let legacy = Document::example()
            .to_json()
            .unwrap()
            .replace("\"format_version\": 8", "\"format_version\": 7");
        std::fs::write(&original, &legacy).unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(Some(original.clone())));
        let notice = "Opened format 7. Saving updates this file to format 8.";
        h.get_by_label(notice);
        h.get_by_role_and_label(egui::Role::Button, "Save as copy…");
        assert_eq!(h.state().saved, h.state().document);
        assert!(h.query_by_label("Unsaved").is_none());
        assert!(!h.state_mut().save_migration_copy(original.clone()));
        assert!(h.state_mut().save_migration_copy(copy.clone()));
        assert_eq!(std::fs::read_to_string(&original).unwrap(), legacy);
        let (document, version) = Document::open_with_source_version(&copy).unwrap();
        assert_eq!(version, 8);
        assert_eq!(document, Document::example());
        h.run();
        assert!(h.query_by_label(notice).is_none());

        h.state_mut().open(copy);
        h.run();
        assert!(h.query_by_label("Save as copy…").is_none());
    }

    #[test]
    fn quick_start_opens_from_help_and_returns_focus_across_themes() {
        use engineering_desktop_style::theme::ThemePreset;

        for theme in std::iter::once(None).chain(ThemePreset::ALL.into_iter().map(Some)) {
            let mut h = Harness::builder()
                .with_size(egui::vec2(850.0, 600.0))
                .build_eframe(|_| {
                    let mut app = App::new(None);
                    app.preferences.theme = theme;
                    app
                });
            h.get_by_label("Help").click();
            h.run();
            h.get_by_role_and_label(egui::Role::MenuItem, "Quick start")
                .focus();
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            let guide = h.get_by_role_and_label(egui::Role::Dialog, "Quick start");
            guide.get_by_label("Open Basic balance");
            guide.get_by_label("Draw a new balance");
            assert!(guide.get_by_label("Close guide").is_focused());
            h.key_press(egui::Key::PageDown);
            h.run();
            h.key_press(egui::Key::Escape);
            h.run();
            assert!(
                h.query_by_role_and_label(egui::Role::Dialog, "Quick start")
                    .is_none()
            );
            assert!(h.get_by_label("Help").is_focused());
            assert_eq!(h.state().saved, h.state().document);
        }
    }

    #[test]
    fn quick_start_rates_close_a_new_balance() {
        fn click(h: &mut Harness<'_, App>, label: &str) {
            h.get_by_label(label).click();
            h.run();
        }

        fn select(h: &mut Harness<'_, App>, combo: &str, choice: &str) {
            h.get_by_role_and_label(egui::Role::ComboBox, combo).click();
            h.run();
            click(h, choice);
        }

        let mut h = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        for label in ["Add source", "Add process block", "Add sink"] {
            click(&mut h, label);
        }
        select(&mut h, "From", "Source 1 · #1");
        select(&mut h, "To", "Process block 2 · #2");
        click(&mut h, "Add material flow");
        select(&mut h, "Mass", "Fixed rate");
        h.get_by_role_and_label(egui::Role::SpinButton, "Mass rate")
            .set_value_accesskit(3600.0);
        h.run();
        select(&mut h, "From", "Process block 2 · #2");
        select(&mut h, "To", "Sink 3 · #3");
        click(&mut h, "Add material flow");
        select(&mut h, "Mass", "Remainder");
        click(&mut h, "Balance Table");
        h.get_by_label("Overall mass · Closed");
        click(&mut h, "Block Flow");
        click(&mut h, "Track energy");
        h.get_by_label("Material energy reference").focus();
        h.run();
        h.event(egui::Event::Text("Example basis".into()));
        h.run();
        for (index, choice) in ["Fixed rate", "Remainder"].into_iter().enumerate() {
            let flow = &h.state().document.flows[index];
            let label = format!(
                "[M] {} · 3600 kg/h · Material flow · #{}",
                flow.name, flow.id
            );
            h.get_by_role_and_label(egui::Role::Button, &label)
                .click_accesskit();
            h.run();
            select(&mut h, "Energy", choice);
            if index == 0 {
                h.get_by_role_and_label(egui::Role::SpinButton, "Energy rate")
                    .set_value_accesskit(10.0);
                h.run();
            }
        }
        click(&mut h, "Balance Table");
        h.get_by_label("Overall mass · Closed");
        h.get_by_label("Overall energy · Closed");
        assert!(
            !h.get_by_label("Export CSV…")
                .accesskit_node()
                .data()
                .is_disabled()
        );
        for view in ["Mass Sankey", "Energy Sankey"] {
            click(&mut h, view);
            let svg = h.get_by_label("Export SVG…");
            assert!(!svg.accesskit_node().data().is_disabled());
        }
    }

    #[test]
    fn diagram_context_menus_support_keyboard_and_accesskit_targets() {
        use egui::accesskit::{Action, ActionRequest, Role as AccessRole};

        let mut document = Document::example();
        let members = document
            .blocks
            .iter()
            .filter(|block| block.role == Role::Process)
            .map(|block| block.id)
            .collect();
        let stage = document.add_stage("Process".into(), members).unwrap();
        let source = document
            .blocks
            .iter()
            .find(|block| block.role == Role::Source)
            .unwrap();
        let source_label = format!("{} · Source block · #{}", source.name, source.id);
        let source = source.id;
        let feed = document
            .flows
            .iter()
            .find(|flow| flow.name == "Feed")
            .unwrap()
            .id;
        let mut h = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app
            });
        for (target, modifiers, key, menu, action) in [
            (
                None,
                egui::Modifiers::SHIFT,
                egui::Key::F10,
                "Canvas context menu",
                "Add source",
            ),
            (
                Some(source),
                egui::Modifiers::NONE,
                egui::Key::Menu,
                "Block context menu",
                "Delete selected",
            ),
            (
                Some(stage),
                egui::Modifiers::SHIFT,
                egui::Key::F10,
                "Stage context menu",
                "Expand stage",
            ),
            (
                Some(feed),
                egui::Modifiers::NONE,
                egui::Key::Menu,
                "Flow context menu",
                "Delete selected",
            ),
        ] {
            h.state_mut().selected = target;
            h.get_by_label("Block Flow canvas").focus();
            h.run();
            h.key_press_modifiers(modifiers, key);
            h.run();
            h.get_by_role_and_label(AccessRole::Menu, menu)
                .get_by_role_and_label(AccessRole::MenuItem, action);
            h.key_press(egui::Key::Escape);
            h.run();
            assert!(h.query_by_label(menu).is_none());
            assert!(h.get_by_label("Block Flow canvas").is_focused());
            assert_eq!(h.state().selected, target);
        }
        let node = h
            .get_by_role_and_label(AccessRole::Button, &source_label)
            .accesskit_node();
        assert!(node.data().supports_action(Action::ShowContextMenu));
        let (target_node, target_tree) = node.locate();
        h.event(egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::ShowContextMenu,
            target_node,
            target_tree,
            data: None,
        }));
        h.run();
        h.get_by_role_and_label(AccessRole::Menu, "Block context menu");
        assert_eq!(h.state().selected, Some(source));
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.get_by_label("Block Flow canvas").is_focused());
    }

    #[test]
    fn sankey_stage_details_keep_the_chart_and_focus_at_high_scale() {
        use engineering_desktop_style::{preferences::Density, theme::ThemePreset};
        let mut document = Document::example();
        let members = document
            .blocks
            .iter()
            .filter(|block| block.role == Role::Process)
            .map(|block| block.id)
            .collect();
        let stage = document.add_stage("Process".into(), members).unwrap();
        for theme in std::iter::once(None).chain(ThemePreset::ALL.into_iter().map(Some)) {
            let mut h = Harness::builder()
                .with_size(egui::vec2(800.0, 530.0))
                .build_eframe(|_| {
                    let mut app = App::new(None);
                    app.replace(document.clone(), None, true);
                    app.preferences.theme = theme;
                    app.preferences.appearance.scale = 200;
                    app.preferences.appearance.density = Density::Comfortable;
                    app.selected = Some(stage);
                    app.view = View::Energy;
                    app
                });
            h.run();
            assert_eq!(h.ctx.zoom_factor(), 2.0);
            let (_, side, pane) = h.state().stage_pane.unwrap();
            assert!(!side);
            let chart = h.get_by_label("Sankey canvas").rect();
            let screen = h.ctx.content_rect();
            assert!(screen.contains_rect(chart), "{chart:?} vs {screen:?}");
            assert!(screen.contains_rect(pane), "{pane:?} vs {screen:?}");
            assert!(
                chart.height() >= 48.0 && pane.height() >= 28.0,
                "{chart:?}, {pane:?}"
            );
            h.get_by_label("View").click();
            h.run();
            let appearance = Command::SankeyAppearance.label();
            h.get_by_role_and_label(egui::Role::MenuItem, appearance)
                .focus();
            h.run();
            let row = h.get_by_role_and_label(egui::Role::MenuItem, appearance);
            assert!(row.is_focused() && screen.contains_rect(row.rect()));
            h.key_press(egui::Key::Enter);
            h.run();
            h.get_by_role_and_label(egui::Role::Dialog, "Sankey appearance");
            h.key_press(egui::Key::Escape);
            h.run();
            h.get_by_label("Zoom in").focus();
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            h.get_by_label("Stage details").focus();
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            assert!(h.state().stage_pane.is_none());
            assert!(h.get_by_label("Stage details").is_focused());
            assert_eq!(h.state().selected, Some(stage));
            assert!(h.get_by_label("Sankey canvas").rect().height() > chart.height());
            h.key_press(egui::Key::Enter);
            h.run();
            assert!(h.state().stage_pane.is_some());
            assert_eq!(h.state().selected, Some(stage));
            h.set_size(egui::vec2(750.0, 500.0)).run();
            assert!(h.state().stage_pane.unwrap().1);
            h.get_by_role_and_label(egui::Role::Link, "Preheat · #3")
                .focus();
            h.run();
            assert!(
                h.get_by_role_and_label(egui::Role::Link, "Preheat · #3")
                    .is_focused()
            );
            h.set_size(screen.size()).run();
            assert!(!h.state().stage_pane.unwrap().1);
            assert!(h.get_by_label("Sankey canvas").is_focused());
        }
    }

    #[test]
    fn stage_commands_group_undo_and_switch_both_canvases() {
        let document = Document::example();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app
            });
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
        harness.run();
        harness.event(egui::Event::Text("group blocks into stage".into()));
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        harness.get_by_role_and_label(egui::Role::Dialog, "Group blocks into stage");
        assert!(harness.get_by_label("Stage name").is_focused());
        for block in document
            .blocks
            .iter()
            .filter(|block| block.role == Role::Process)
        {
            harness
                .get_by_label(&format!("{} · #{}", block.name, block.id))
                .click();
            harness.run();
        }
        harness.get_by_label("Create stage").click();
        harness.run();
        let stage = harness.state().document.stages()[0].id;
        let stage_label = format!("Stage 1 · Stage · #{stage}");
        let preheat = document
            .blocks
            .iter()
            .find(|block| block.name == "Preheat")
            .unwrap()
            .id;
        let member_label = format!("Preheat · {} block · #{preheat}", Role::Process.label());
        harness.get_by_role_and_label(egui::Role::Button, &stage_label);
        assert!(harness.query_by_label(&member_label).is_none());
        let internal = document
            .flows
            .iter()
            .find(|flow| flow.name == "Heated feed")
            .unwrap()
            .id;
        let evaluation = document.evaluate();
        let label_rate = |quantity: Quantity| {
            quantity.format_rate(evaluation.rate(quantity, internal).value().unwrap())
        };
        let bfd_internal = format!(
            "[M] Heated feed · {} · {} · Material flow · #{internal}",
            label_rate(Quantity::Mass),
            label_rate(Quantity::Energy),
        );
        assert!(harness.query_by_label(&bfd_internal).is_none());

        harness.get_by_label("Undo").click();
        harness.run();
        assert!(harness.state().document.stages().is_empty());
        harness.get_by_label(&member_label);
        harness.get_by_label(&bfd_internal);
        harness.get_by_label("Redo").click();
        harness.run();
        for view in ["Mass Sankey", "Energy Sankey"] {
            harness.get_by_label(view).click();
            harness.run();
            harness
                .get_by_role_and_label(egui::Role::Button, &stage_label)
                .click();
            harness.run();
            harness.get_by_label("Expand stage").click();
            harness.run();
            assert!(!harness.state().document.stage(stage).unwrap().collapsed);
            assert!(
                harness
                    .query_by_role_and_label(egui::Role::Button, &stage_label)
                    .is_none()
            );
            harness.get_by_label("Collapse stage").click();
            harness.run();
            harness.get_by_role_and_label(egui::Role::Button, &stage_label);
        }
        harness.get_by_label("Ungroup stage").click();
        harness.run();
        assert!(harness.state().document.stages().is_empty());
        harness.get_by_label("Undo").click();
        harness.run();
        assert!(harness.state().document.stage(stage).unwrap().collapsed);
        harness.get_by_label("Block Flow").click();
        harness.run();
        harness
            .get_by_role_and_label(egui::Role::Button, &stage_label)
            .click();
        harness.run();
        harness.get_by_label("Expand stage").click();
        harness.run();
        harness.get_by_label(&format!("{member_label} · Member of Stage 1"));
        harness.get_by_label(&bfd_internal);
    }

    #[test]
    fn a_collapsed_stage_exposes_internal_flow_diagnostics_in_each_sankey_theme() {
        for theme in block_balance::SankeyTheme::ALL {
            let mut document = Document::example();
            document.sankey_appearance.theme = theme;
            let flow = document
                .flows
                .iter_mut()
                .find(|flow| flow.name == "Heated feed")
                .unwrap();
            flow.spec = FlowMedium::Material.empty_spec();
            let internal = flow.id;
            let members = document
                .blocks
                .iter()
                .filter(|block| block.role == Role::Process)
                .map(|block| block.id)
                .collect();
            let stage = document.add_stage("Process".into(), members).unwrap();
            let mut harness = Harness::builder()
                .with_size(egui::vec2(1240.0, 770.0))
                .build_eframe(|_| {
                    let mut app = App::new(None);
                    app.replace(document.clone(), None, true);
                    app.view = View::Mass;
                    app
                });
            let stage_label = format!("Process · Stage · #{stage}");
            let flow_label = format!("Heated feed · #{internal}");
            let canvas_label = format!("[M] Heated feed · Material flow · #{internal}");
            for view in ["Mass Sankey", "Energy Sankey"] {
                harness.get_by_label(view).click();
                harness.run();
                harness
                    .get_by_role_and_label(egui::Role::Button, &stage_label)
                    .click();
                harness.run();
                harness.get_by_label("Mass · Missing input");
                harness.get_by_label("Energy · Missing input");
                harness
                    .get_by_role_and_label(egui::Role::Link, &flow_label)
                    .click();
                harness.run();
                assert_eq!(harness.state().selected, Some(internal));
                assert_eq!(harness.state().document, document);
                assert!(harness.get_by_label("Block Flow canvas").is_focused());
                harness.get_by_role_and_label(egui::Role::Button, &canvas_label);
                harness.get_by_label("Flow name");
                harness.get_by_label("Open stage · Process").click();
                harness.run();
                harness.get_by_label("Stage · Collapsed");
                assert!(harness.query_by_label(&canvas_label).is_none());
            }
        }
    }

    #[test]
    fn search_reveals_a_stage_member_and_internal_flow_in_canvas_only() {
        let mut document = Document::example();
        let members = document
            .blocks
            .iter()
            .filter(|block| block.role == Role::Process)
            .map(|block| block.id)
            .collect();
        document.add_stage("Process".into(), members).unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app.layout = Layout::CANVAS_ONLY;
                app
            });
        for (name, field, canvas_item) in [
            ("Product split", "Block name", "Member of Process"),
            ("Heated feed", "Flow name", "Material flow"),
        ] {
            harness.state_mut().layout = Layout::CANVAS_ONLY;
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
            harness.run();
            harness.event(egui::Event::Text(name.into()));
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            harness.get_by_label(field);
            let canvas = harness.get_by_label("Block Flow canvas");
            assert!(canvas.is_focused());
            let description = canvas.accesskit_node().description().unwrap();
            assert!(description.contains(name) && description.contains(canvas_item));
            assert_eq!(harness.state().document, document);
            harness.get_by_label("Open stage · Process").click();
            harness.run();
            harness.get_by_label("Stage · Collapsed");
        }
    }

    #[test]
    fn palette_placement_and_typed_port_connections_are_undoable() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        for (command, position) in [
            ("Place source", egui::vec2(30.0, 140.0)),
            ("Place process block", egui::vec2(300.0, 150.0)),
        ] {
            harness.get_by_label("Place on diagram").click();
            harness.run();
            harness.get_by_label(command).click();
            harness.run();
            let at = harness.get_by_label("Block Flow canvas").rect().min + position;
            harness.hover_at(at);
            harness.run();
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.run();
            }
            assert_eq!(
                harness.state().document.blocks.last().unwrap().position,
                [position.x, position.y]
            );
        }
        harness.get_by_label("Source 1 · material outlet").click();
        harness.run();
        assert!(
            harness
                .get_by_label("Process block 2 · energy inlet")
                .accesskit_node()
                .is_disabled()
        );
        harness
            .get_by_label("Process block 2 · material inlet")
            .click();
        harness.run();
        let flow = &harness.state().document.flows[0];
        assert_eq!(flow.spec.medium(), FlowMedium::Material);
        assert_eq!(flow.from, harness.state().document.blocks[0].id);
        assert_eq!(flow.to, harness.state().document.blocks[1].id);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert!(harness.state().document.flows.is_empty());
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert_eq!(harness.state().document.blocks.len(), 1);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
        harness.run();
        assert_eq!(harness.state().document.blocks.len(), 2);
    }

    #[test]
    fn fit_shows_distant_blocks_and_layout_presets_survive_reload() {
        let mut document = Document::default();
        document
            .add_block(Role::Source, "Local".into(), [20.0, 30.0])
            .unwrap();
        let far = document
            .add_block(Role::Sink, "Distant".into(), [3800.0, 2200.0])
            .unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app
            });
        harness.get_by_label("Fit diagram").click();
        harness.run();
        let distant = harness
            .get_by_label(&format!("Distant · Sink block · #{far}"))
            .rect();
        assert!(
            harness
                .get_by_label("Block Flow canvas")
                .rect()
                .contains_rect(distant)
        );
        for (preset, palette, inspector) in [
            ("Canvas only", false, false),
            ("Review", false, true),
            ("Draw", true, true),
        ] {
            harness.get_by_label("View").click();
            harness.run();
            harness.get_by_label("Workspace layout").click();
            harness.run();
            harness.get_by_label(preset).click();
            harness.run();
            assert_eq!(
                harness.query_by_label("Place on diagram").is_some(),
                palette
            );
            assert_eq!(harness.query_by_label("Details").is_some(), inspector);
        }
        let mut storage = LayoutStorage::default();
        harness.state_mut().layout = Layout::REVIEW;
        eframe::App::save(harness.state_mut(), &mut storage);
        assert!(
            App::new(None)
                .with_saved_workspace_layout(Some(&storage))
                .layout
                == Layout::REVIEW
        );
    }

    #[test]
    fn appearance_preferences_are_reachable_at_200_percent_and_persist() {
        use egui::accesskit::Role;
        use engineering_desktop_style::{preferences::Density, theme::ThemePreset};

        let mut harness = Harness::builder()
            .with_size(egui::vec2(800.0, 530.0))
            .build_eframe(|_| App::new(None));
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        harness.run();
        for (setting, choice) in [
            ("Theme", "High Contrast"),
            ("Interface scale", "200 %"),
            ("Density", "Comfortable"),
        ] {
            let dialog = harness.get_by_role_and_label(Role::Dialog, "Preferences");
            dialog
                .get_by_role_and_label(Role::ComboBox, setting)
                .focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            harness
                .get_by_role_and_label(Role::ListBoxOption, choice)
                .focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
        }
        let preferences = &harness.state().preferences;
        assert_eq!(preferences.theme, Some(ThemePreset::HighContrast));
        assert_eq!(preferences.appearance.density, Density::Comfortable);
        assert_eq!(preferences.appearance.scale, 200);
        assert_eq!(harness.ctx.zoom_factor(), 2.0);
        harness
            .get_by_role_and_label(Role::Dialog, "Preferences")
            .get_by_label("Close")
            .click();
        harness.run();
        assert!(
            harness
                .query_by_role_and_label(Role::Dialog, "Preferences")
                .is_none()
        );

        let mut storage = LayoutStorage::default();
        eframe::App::save(harness.state_mut(), &mut storage);
        let reopened = App::new(None).with_saved_workspace_layout(Some(&storage));
        assert_eq!(reopened.preferences.theme, Some(ThemePreset::HighContrast));
        assert_eq!(
            reopened.preferences.appearance,
            harness.state().preferences.appearance
        );
    }

    #[test]
    fn unit_preferences_and_localized_typed_rates_reach_the_inspector_table_and_sankey() {
        use egui::accesskit::Role;
        use engineering_units::{DecimalPreference, DisplayUnits, Quantity as Measure};

        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                let document = Document::example();
                let feed = document
                    .flows
                    .iter()
                    .find(|flow| flow.name == "Feed")
                    .unwrap()
                    .id;
                app.replace(document, None, true);
                app.selected = Some(feed);
                app
            });
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        harness.run();
        for (setting, choice) in [
            ("Decimal separator", "Comma (,)"),
            ("Result table significant figures", "3"),
            ("CSV format", "Match decimal preference"),
            ("Project unit set", "SI"),
            ("Mass flow", "t/h"),
        ] {
            let dialog = harness.get_by_role_and_label(Role::Dialog, "Preferences");
            dialog
                .get_by_role_and_label(Role::ComboBox, setting)
                .focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            harness
                .get_by_role_and_label(Role::ListBoxOption, choice)
                .focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
        }
        let dialog = harness.get_by_role_and_label(Role::Dialog, "Preferences");
        dialog.get_by_label("Close").click();
        harness.run();

        let units = &harness.state().document.display_units;
        assert_eq!(units.preset, DisplayUnits::Si);
        assert_eq!(units.symbol(Measure::MassFlow), "t/h");
        let field = harness.get_by_role_and_label(Role::SpinButton, "Mass rate");
        field.click();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("0,5 kg/s".into()));
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        let feed = harness
            .state()
            .document
            .flows
            .iter()
            .find(|flow| flow.name == "Feed")
            .unwrap();
        assert!(matches!(
            feed.spec,
            FlowSpec::Material {
                mass: Some(MassSpec::Fixed(0.5)),
                ..
            }
        ));
        harness.get_by_label("1,8 t/h");

        harness.get_by_label("Balance Table").click();
        harness.run();
        harness.get_by_label("Mass (t/h)");
        assert!(harness.query_all_by_label("1,80").next().is_some());
        harness.get_by_label("In  195000 W");
        harness.get_by_label("Mass Sankey").click();
        harness.run();
        harness.get_by_label("t/h · Closed");
        let mut storage = LayoutStorage::default();
        eframe::App::save(harness.state_mut(), &mut storage);
        let reopened = App::new(None).with_saved_workspace_layout(Some(&storage));
        assert_eq!(reopened.preferences.decimal, DecimalPreference::Comma);
        assert_eq!(reopened.preferences.table_figures, 3);
        assert!(reopened.preferences.localized_csv);
    }

    #[test]
    fn sankey_appearance_discloses_a_color_clash_and_resets_it() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1000.0, 650.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                let mut example = Document::example();
                example.sankey_appearance.theme = block_balance::SankeyTheme::Light;
                example
                    .sankey_appearance
                    .colors
                    .insert(block_balance::SankeyColor::Text, [255; 3]);
                app.replace(example, None, true);
                app.view = View::Mass;
                app
            });
        harness.get_by_label("Appearance…").click();
        harness.run();
        let warning = "Low contrast: Text. Adjust the colors or opacity, or reset appearance.";
        harness.get_by_label(warning);
        harness.get_by_label("Reset appearance").click();
        harness.run();
        assert!(harness.query_by_label(warning).is_none());
        assert_eq!(
            harness.state().document.sankey_appearance,
            block_balance::SankeyAppearance::default()
        );
    }

    #[derive(Default)]
    struct LayoutStorage(std::collections::BTreeMap<String, String>);

    impl eframe::Storage for LayoutStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn process_properties_sections_open_directly() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.document.energy_enabled = true;
                app.document.process_package = Some(block_balance::ProcessPackage {
                    components: vec!["methane".into(), "ethane".into()],
                    ..Default::default()
                });
                app
            });
        harness.get_by_label("Process properties…").click();
        harness.run();
        harness.get_by_role_and_label(egui::Role::Link, "Process model qualification");
        harness.get_by_label("Model");
        harness.get_by_label("Components").click();
        harness.run();
        harness.get_by_label("methane");
        harness.get_by_label("Interactions").click();
        harness.run();
        harness.get_by_label("Use zero approximation");
        harness.get_by_label("Package").click();
        harness.run();
        harness.get_by_label("Model");
    }

    #[test]
    fn balances_surface_canceling_block_residuals_and_link_to_the_inspector() {
        let mut document = Document::default();
        let mut blocks = Vec::new();
        for (role, name) in [
            (Role::Source, "Feed"),
            (Role::Process, "First"),
            (Role::Process, "Second"),
            (Role::Sink, "Product"),
        ] {
            blocks.push(document.add_block(role, name.into(), [0.0; 2]).unwrap());
        }
        for (index, rate) in [10.0, 6.0, 10.0].into_iter().enumerate() {
            document
                .add_flow(
                    blocks[index],
                    blocks[index + 1],
                    format!("Flow {index}"),
                    FlowSpec::Material {
                        mass: Some(MassSpec::Fixed(rate)),
                        energy: None,
                    },
                )
                .unwrap();
        }
        assert_eq!(
            document.evaluate().boundary(Quantity::Mass).residual,
            Some(0.0)
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app.view = View::Table;
                app
            });
        harness.get_by_label("Overall mass · Unbalanced");
        harness.get_by_label("Mass · Closed");
        harness
            .get_by_role_and_label(egui::Role::Link, &format!("First · #{}", blocks[1]))
            .click();
        harness.run();
        assert_eq!(harness.state().selected, Some(blocks[1]));
        harness.get_by_label("Block name");
    }

    #[test]
    fn keyboard_can_create_position_connect_and_inspect_blocks() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        fn activate(harness: &mut Harness<'_, App>, label: &str) {
            harness.get_by_label(label).focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
        }
        activate(&mut harness, "Add source");
        activate(&mut harness, "Add process block");
        let [source, sink] = harness.state().document.blocks.as_slice() else {
            panic!("Expected two blocks");
        };
        let (source_position, sink_position) = (source.position, sink.position);
        let (source_id, sink_id) = (source.id, sink.id);
        let (source_label, sink_label) = (
            format!("{} · #{}", source.name, source.id),
            format!("{} · #{}", sink.name, sink.id),
        );
        harness.get_by_label("Block Flow canvas").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        harness.run();
        harness.key_press(egui::Key::ArrowRight);
        harness.run();
        harness.key_press(egui::Key::Tab);
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
        harness.run();
        let blocks = &harness.state().document.blocks;
        assert_eq!(
            blocks[0].position,
            [source_position[0] + 8.0, source_position[1]]
        );
        assert_eq!(
            blocks[1].position,
            [sink_position[0], sink_position[1] + 40.0]
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert_eq!(harness.state().document.blocks[1].position, sink_position);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
        harness.run();
        assert_eq!(
            harness.state().document.blocks[1].position[1],
            sink_position[1] + 40.0
        );
        for (endpoint, label, id) in [
            ("From", source_label, source_id),
            ("To", sink_label, sink_id),
        ] {
            harness
                .get_by_role_and_label(egui::Role::ComboBox, endpoint)
                .focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            activate(&mut harness, &label);
            assert_eq!(
                if endpoint == "From" {
                    harness.state().start
                } else {
                    harness.state().end
                },
                Some(id),
                "{endpoint} picker"
            );
        }
        activate(&mut harness, "Add material flow");
        let flow = &harness.state().document.flows[0];
        let flow_label = format!("[M] {} · Material flow · #{}", flow.name, flow.id);
        harness.get_by_role_and_label(egui::Role::Button, &flow_label);
        harness.get_by_label("Flow name");
    }

    #[test]
    fn editing_manual_enthalpy_confirms_the_active_reference() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        let app = harness.state_mut();
        app.document = Document::example();
        app.document.energy_reference = "Updated reference".into();
        app.selected = Some(app.document.flows[0].id);
        harness.run();
        harness.get_by_label("Confirm material energy reference");
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Specific enthalpy")
            .set_value_accesskit(400.0);
        harness.run();
        let flow = &harness.state().document.flows[0];
        assert_eq!(
            flow.spec.energy(),
            Some(EnergySpec::SpecificEnthalpy(400_000.0))
        );
        assert_eq!(
            flow.confirmed_energy_reference.as_deref(),
            Some("Updated reference")
        );
        assert!(
            harness
                .query_by_label("Confirm material energy reference")
                .is_none()
        );
    }

    #[test]
    fn inspector_links_diagnoses_and_explicitly_unlinks_a_utility_duty() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 950.0))
            .build_eframe(|_| App::new(None));
        let app = harness.state_mut();
        app.document = Document::example();
        let process = app.document.flows[0].to;
        let supply = app.document.flows[0].id;
        let duty = app.document.flows[1].id;
        let drain = app
            .document
            .add_block(Role::Sink, "Drain".into(), [200.0, 400.0])
            .unwrap();
        let returned = app
            .document
            .add_flow(
                process,
                drain,
                "Condensate".into(),
                FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(0.1)),
                    energy: Some(EnergySpec::Fixed(40_000.0)),
                },
            )
            .unwrap();
        app.selected = Some(duty);
        harness.run();
        harness.get_by_label("Standalone duty");
        harness.get_by_label("Link material flows").click();
        harness.run();
        for (caption, choice) in [
            ("Material supply", format!("Feed · #{supply}")),
            ("Material return", format!("Condensate · #{returned}")),
        ] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, caption)
                .click();
            harness.run();
            harness.get_by_label(&choice).click();
            harness.run();
        }
        let mismatch = "Linked to material supply and return · Declared duty differs from material enthalpy change by -45 kW";
        harness.get_by_label(mismatch);
        harness.state_mut().selected = Some(process);
        harness.run();
        harness.get_by_label(&format!("Utility heat · {mismatch}"));
        harness.get_by_label("Heat loss · Standalone duty");
        harness.state_mut().selected = Some(duty);
        harness.run();
        harness.get_by_label("Unlink material flows").click();
        harness.run();
        harness.get_by_label("Standalone duty");
        let app = harness.state();
        assert!(app.document.flows[1].utility_material_pair.is_none());
        assert_eq!(
            app.document.evaluate().rate(Quantity::Energy, duty),
            Rate::Value(15_000.0)
        );
    }

    #[test]
    fn plant_examples_open_live_sankeys_from_the_menu() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        for example in ProcessExample::PLANTS {
            harness.get_by_label("Examples").click();
            harness.run();
            harness.get_by_label(example.label()).click();
            harness.run();
            if let Some(discard) = harness.query_by_label("Discard") {
                discard.click();
                harness.run();
            }
            assert_eq!(harness.state().document, example.document());
            harness.get_by_label("kW · Closed");
            harness.get_by_label("Mass Sankey").click();
            harness.run();
            harness.get_by_label("kg/h · Closed");
        }
    }

    #[test]
    fn sankey_appearance_controls_update_the_project_and_preview() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .with_max_steps(20)
            .build_eframe(|_| App::new(None));
        harness.state_mut().document = Document::example();
        harness.get_by_label("Energy Sankey").click();
        harness.run();
        let material_legend = EnergyKind::legend_entry(None);
        harness.get_by_label(&material_legend);
        harness.get_by_label("Appearance…").click();
        harness.run();
        harness.get_by_label("Show energy legend").click();
        harness.run();
        assert!(!harness.state().document.sankey_appearance.show_legend);
        assert!(harness.query_by_label(&material_legend).is_none());
        harness.get_by_label("Layout spacing").click();
        harness.run();
        harness.get_by_label("Spacious").click();
        harness.run();
        assert_eq!(
            harness.state().document.sankey_appearance.spacing,
            block_balance::SankeySpacing::Spacious,
        );
        harness.get_by_label("Colors").click();
        harness.run();
        harness.get_by_label("Mass ribbons");
        harness.get_by_label("Reset appearance").click();
        harness.run();
        assert_eq!(
            harness.state().document.sankey_appearance,
            block_balance::SankeyAppearance::default()
        );
    }

    #[test]
    fn editing_an_energy_type_preserves_the_fixed_rate() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        let app = harness.state_mut();
        app.document = Document::example();
        let id = app
            .document
            .flows
            .iter()
            .find(|flow| flow.name == "Utility heat")
            .unwrap()
            .id;
        app.selected = Some(id);
        harness.run();
        harness.get_by_label("Energy type").click();
        harness.run();
        harness.get_by_label("Electrical power").click();
        harness.run();
        let document = &harness.state().document;
        assert_eq!(
            document
                .flows
                .iter()
                .find(|flow| flow.id == id)
                .unwrap()
                .duty_kind(),
            Some(EnergyKind::ElectricalPower),
        );
        let evaluation = document.evaluate();
        assert_eq!(evaluation.rate(Quantity::Energy, id), Rate::Value(15_000.0));
        assert_eq!(evaluation.status(Quantity::Energy), Status::Closed);
        harness.get_by_label("Energy Sankey").click();
        harness.run();
        harness.get_by_label("Electrical power");
        harness.get_by_label(&EnergyKind::legend_entry(Some(EnergyKind::ElectricalPower)));
    }

    #[test]
    fn balance_options_match_the_selected_link() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        let app = harness.state_mut();
        app.document = Document::example();
        let feed = app
            .document
            .flows
            .iter()
            .find(|flow| flow.name == "Feed")
            .unwrap();
        let feed_id = feed.id;
        let heat = app
            .document
            .flows
            .iter()
            .find(|flow| flow.name == "Utility heat")
            .unwrap()
            .id;
        let preheat = feed.to;
        let split = app
            .document
            .blocks
            .iter()
            .find(|block| block.name == "Product split")
            .unwrap()
            .id;
        let internal = app
            .document
            .add_flow(
                preheat,
                split,
                "Heat recovery".into(),
                FlowSpec::Energy { energy: None },
            )
            .unwrap();
        for (flow, menu, available, unavailable) in [
            (feed_id, "Mass", "Fixed rate", "Share of inlet mass"),
            (feed_id, "Energy", "Specific enthalpy", "Follow mass split"),
            (heat, "Energy", "From utility mass rate", "Remainder"),
            (
                internal,
                "Energy",
                "Share of total inlet energy",
                "From utility mass rate",
            ),
        ] {
            harness.state_mut().selected = Some(flow);
            harness.run();
            harness.get_by_label(menu).click();
            harness.run();
            harness.get_by_role_and_label(egui::Role::Button, available);
            assert!(harness.query_by_label(unavailable).is_none());
            harness.key_press(egui::Key::Escape);
            harness.run();
        }
    }

    #[test]
    fn undo_restores_deleted_links_and_keeps_the_saved_baseline() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.balance.json");
        let before = Document::example();
        before.save(&path).unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(Some(path.clone())));
        let id = before
            .blocks
            .iter()
            .find(|block| block.name == "Product split")
            .unwrap()
            .id;
        harness.state_mut().selected = Some(id);
        harness.key_press(egui::Key::Delete);
        harness.run();
        let deleted = harness.state().document.clone();
        assert!(deleted.blocks.iter().all(|block| block.id != id));
        assert!(
            deleted
                .flows
                .iter()
                .all(|flow| flow.from != id && flow.to != id)
        );

        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert_eq!(Document::open(&path).unwrap(), deleted);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert_eq!(harness.state().document, before);
        harness.get_by_label("Unsaved");
        harness.key_press_modifiers(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::Z,
        );
        harness.run();
        assert_eq!(harness.state().document, deleted);
        assert!(harness.query_by_label("Unsaved").is_none());

        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert_eq!(harness.state().document, before);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
        harness.run();
        assert_eq!(harness.state().document, deleted);
        assert!(harness.query_by_label("Unsaved").is_none());

        harness.get_by_label("Undo").click();
        harness.run();
        harness.get_by_label("Add sink").click();
        harness.run();
        assert!(harness.state().history.redo_label().is_none());
        harness.get_by_label("New").click();
        harness.run();
        harness.get_by_label("Discard").click();
        harness.run();
        assert_eq!(harness.state().document, Document::default());
        assert!(harness.state().history.undo_label().is_none());
    }

    #[test]
    fn inspecting_an_absent_stream_state_stays_clean_through_undo() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("incomplete.balance.json");
        let mut document = Document::example();
        let feed = document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Feed")
            .unwrap();
        let FlowSpec::Material { energy, .. } = &mut feed.spec else {
            unreachable!()
        };
        *energy = Some(EnergySpec::FromState);
        let id = feed.id;
        document.save(&path).unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(Some(path.clone())));
        harness.state_mut().reveal_item(id);
        // The property worker can repaint independently while the form is open.
        harness.run_steps(4);
        assert_eq!(harness.state().document, document);
        assert!(harness.state().history.undo_label().is_none());
        assert!(harness.query_by_label("Unsaved").is_none());
        harness.get_by_label("Set temperature").click();
        harness.run_steps(4);
        let state = harness
            .state()
            .document
            .flows
            .iter()
            .find(|flow| flow.id == id)
            .unwrap();
        assert_eq!(state.state.as_ref().unwrap().temperature_k, Some(298.15));
        harness.get_by_label("Unsaved");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run_steps(4);
        assert_eq!(harness.state().document, document);
        assert!(harness.state().history.undo_label().is_none());
        assert!(harness.query_by_label("Unsaved").is_none());
        harness.get_by_label("Set temperature");
    }

    #[test]
    fn a_drag_and_a_continuous_text_edit_each_make_one_history_step() {
        let mut document = Document::default();
        let id = document
            .add_block(Role::Process, "Mixer".into(), [30.0, 40.0])
            .unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app
            });
        let canvas = harness.get_by_label("Block Flow canvas").rect();
        let start = canvas.min + egui::vec2(100.0, 64.0);
        harness.drag_at(start);
        harness.step();
        for offset in [egui::vec2(16.0, 8.0), egui::vec2(40.0, 20.0)] {
            harness.hover_at(start + offset);
            harness.step();
        }
        harness.drop_at(start + egui::vec2(40.0, 20.0));
        harness.run();
        let moved = harness.state().document.clone();
        assert_ne!(moved, document);
        assert_eq!(harness.state().selected, Some(id));

        harness.get_by_label("Block name").click();
        harness.run();
        for text in [" A", " B"] {
            harness.event(egui::Event::Text(text.into()));
            harness.run();
        }
        assert_ne!(harness.state().document, moved);
        harness.get_by_label("Undo").click();
        harness.run();
        assert_eq!(harness.state().document, moved);
        harness.get_by_label("Undo").click();
        harness.run();
        assert_eq!(harness.state().document, document);
        assert!(harness.state().history.undo_label().is_none());
    }

    #[test]
    fn tool_dialogs_name_themselves_and_return_keyboard_focus_to_their_openers() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .with_max_steps(20)
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(Document::example(), None, true);
                app
            });

        for (opener, title, first) in [
            ("Block library…", "Block library", "Process templates"),
            (
                "Process properties…",
                "Process properties",
                "Select a process package",
            ),
            ("Appearance…", "Sankey appearance", "Layout and style"),
        ] {
            if opener == "Appearance…" {
                harness.get_by_label("Mass Sankey").click();
                harness.run();
            }
            harness.get_by_label(opener).focus();
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            let dialog = harness.get_by_role_and_label(egui::Role::Dialog, title);
            assert!(dialog.get_by_label(first).is_focused());
            harness.key_press(egui::Key::Tab);
            harness.run();
            assert!(
                harness
                    .get_by_role_and_label(egui::Role::Dialog, title)
                    .children_recursive()
                    .any(|node| node.is_focused())
            );
            harness.key_press(egui::Key::Escape);
            harness.run();
            assert!(harness.get_by_label(opener).is_focused(), "{opener}");
            assert!(
                harness
                    .query_by_role_and_label(egui::Role::Dialog, title)
                    .is_none()
            );
        }
    }

    #[test]
    fn modal_dismissal_returns_focus_and_replacement_focuses_new() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .with_max_steps(20)
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Add source").click();
        harness.run();
        harness.get_by_label("Save").focus();
        harness.run();
        assert!(harness.get_by_label("Save").is_focused());
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
        harness.run();
        let search = harness.get_by_role_and_label(egui::Role::Dialog, "Command search");
        assert!(
            search
                .get_by_label("Search commands, blocks and flows")
                .is_focused()
        );
        harness.key_press(egui::Key::Escape);
        harness.run();
        assert!(harness.state().search.is_none(), "search stayed open");
        assert!(harness.get_by_label("Save").is_focused());

        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        harness.run();
        let confirm = harness.get_by_role_and_label(egui::Role::Dialog, "Unsaved changes");
        assert!(confirm.get_by_label("Cancel").is_focused());
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.get_by_label("Save").is_focused());

        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        harness.run();
        assert!(harness.get_by_label("Discard").is_focused());
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.get_by_label("New").is_focused());
        assert_eq!(harness.state().document, Document::default());
    }

    #[test]
    fn the_sankey_zoom_buttons_have_keyboard_focus_in_each_theme() {
        for theme in block_balance::SankeyTheme::ALL {
            for chrome in [egui::Theme::Light, egui::Theme::Dark] {
                let mut harness = Harness::builder()
                    .with_size(egui::vec2(1240.0, 770.0))
                    .build_eframe(|creation| {
                        creation.egui_ctx.set_theme(chrome);
                        let mut app = App::new(None);
                        let mut document = Document::example();
                        document.sankey_appearance.theme = theme;
                        app.replace(document, None, true);
                        app.view = View::Mass;
                        app
                    });
                harness
                    .get_by_role_and_label(egui::Role::Button, "Zoom out")
                    .focus();
                harness.run();
                assert!(
                    harness
                        .get_by_role_and_label(egui::Role::Button, "Zoom out")
                        .is_focused()
                );
                harness.key_press(egui::Key::Tab);
                harness.run();
                assert!(
                    harness
                        .get_by_role_and_label(egui::Role::Button, "Zoom in")
                        .is_focused()
                );
            }
        }
    }

    #[test]
    fn command_search_finds_blocks_and_flows_and_leaves_text_editing_intact() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.state_mut().document = Document::example();
        let document = harness.state().document.clone();

        for (name, id) in [
            (
                "Product split",
                document
                    .blocks
                    .iter()
                    .find(|block| block.name == "Product split")
                    .unwrap()
                    .id,
            ),
            (
                "Utility heat",
                document
                    .flows
                    .iter()
                    .find(|flow| flow.name == "Utility heat")
                    .unwrap()
                    .id,
            ),
        ] {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
            harness.run();
            assert!(
                harness
                    .get_by_label("Search commands, blocks and flows")
                    .is_focused()
            );
            harness.event(egui::Event::Text(name.to_lowercase()));
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            assert_eq!(harness.state().selected, Some(id));
        }

        harness.get_by_label("Flow name").click();
        harness.run();
        assert!(harness.get_by_label("Flow name").is_focused());
        for key in [egui::Key::K, egui::Key::N, egui::Key::O, egui::Key::S] {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, key);
            harness.run();
        }
        assert!(harness.state().search.is_none());
        assert!(harness.state().pending.is_none());
        assert_eq!(harness.state().document, document);

        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        harness.run();
        harness.get_by_label("Save changes?");
    }

    #[test]
    fn placement_and_view_commands_work_without_the_palette() {
        use egui::accesskit::Role as AccessRole;
        let mut h = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(Document::example(), None, true);
                app.layout = Layout::CANVAS_ONLY;
                app
            });
        h.get_by_label("Insert").click();
        h.run();
        h.get_by_role_and_label(AccessRole::MenuItem, "Place sink")
            .click();
        h.run();
        h.get_by_label("Click the diagram to place Sink.");

        fn search(h: &mut Harness<'_, App>, query: &str) {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
            h.run();
            h.event(egui::Event::Text(query.into()));
            h.run();
        }

        h.key_press(egui::Key::Escape);
        h.run();
        search(&mut h, "Place source");
        h.key_press(egui::Key::Enter);
        h.run();
        h.get_by_label("Click the diagram to place Source.");
        h.get_by_label("Mass Sankey").click();
        h.run();
        let feed = "Feed · Source block · #1";
        let fitted = h.get_by_label(feed).rect();
        search(&mut h, "Zoom in");
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.state().view == View::Mass);
        assert_ne!(h.get_by_label(feed).rect(), fitted);
        search(&mut h, "Fit diagram");
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.get_by_label(feed).rect(), fitted);
        search(&mut h, "Appearance");
        h.key_press(egui::Key::Enter);
        h.run();
        h.get_by_role_and_label(AccessRole::Dialog, "Sankey appearance");
        h.key_press(egui::Key::Escape);
        h.run();
        h.get_by_label("Balance Table").click();
        h.run();
        search(&mut h, "Fit diagram");
        let row = h
            .get_by_role_and_label(AccessRole::Dialog, "Command search")
            .get_by_label("Fit diagram");
        assert!(row.accesskit_node().is_disabled());
        assert_eq!(
            row.accesskit_node().description().as_deref(),
            Some("Open Block Flow or a Sankey to adjust the view.")
        );
    }

    #[test]
    fn unavailable_commands_explain_how_to_enable_them() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Insert").click();
        harness.run();
        let insert =
            harness.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Add material flow");
        assert!(insert.accesskit_node().is_disabled());
        assert_eq!(
            insert.accesskit_node().description().as_deref(),
            Some("Choose an outlet and inlet to connect.")
        );
        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.get_by_label("Mass Sankey").click();
        harness.run();
        let export = harness.get_by_label("Export SVG…");
        assert!(export.accesskit_node().is_disabled());
        assert_eq!(
            export.accesskit_node().description().as_deref(),
            Some("Add flows and set their rates in Block Flow.")
        );
    }

    #[test]
    fn examples_menu_opens_the_ptl_energy_sankey_and_can_switch_to_mass() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Examples").click();
        harness.run();
        harness.get_by_label("Methanol-to-Jet").click();
        harness.run();
        harness.get_by_label("kW · Closed");
        harness.get_by_label("Mass Sankey").click();
        harness.run();
        harness.get_by_label("kg/h · Closed");
    }

    #[test]
    fn sankey_selection_can_follow_a_block_connection_into_the_editor() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Examples").click();
        harness.run();
        harness.get_by_label("Basic balance").click();
        harness.run();
        harness.get_by_label("Mass Sankey").click();
        harness.run();

        harness.get_by_label("Find in Sankey").click();
        harness.run();
        let id = harness
            .state()
            .document
            .blocks
            .iter()
            .find(|block| block.name == "Product split")
            .unwrap()
            .id;
        harness
            .get_by_label(&format!(
                "Product split · #{id} · In 1000 kg/h · Out 1000 kg/h"
            ))
            .click();
        harness.run();
        harness.get_by_label("Connected flows").click();
        harness.run();
        harness.get_by_label("Out · Product · 950 kg/h").click();
        harness.run();
        harness.get_by_label("950 kg/h");
        harness.get_by_label("Energy Sankey").click();
        harness.run();
        harness.get_by_label("107.5 kW");
        harness.get_by_label("Open in Block Flow").click();
        harness.run();
        assert!(harness.state().view == View::Diagram);
        harness.get_by_label("Flow name");
    }

    #[test]
    fn sankey_finder_and_details_distinguish_an_unknown_outlet_from_zero() {
        let mut document = Document::example();
        let outlet = document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Heated feed")
            .unwrap();
        let (block_id, flow_id) = (outlet.from, outlet.id);
        let name = &document
            .blocks
            .iter()
            .find(|block| block.id == block_id)
            .unwrap()
            .name;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app.view = View::Mass;
                app
            });
        for theme in engineering_desktop_style::theme::ThemePreset::ALL {
            harness.state_mut().preferences.theme = Some(theme);
            for (rate, expected) in [(None, "Incomplete"), (Some(MassSpec::Fixed(0.0)), "0 kg/h")] {
                let flow = harness
                    .state_mut()
                    .document
                    .flows
                    .iter_mut()
                    .find(|flow| flow.id == flow_id)
                    .unwrap();
                let FlowSpec::Material { mass, .. } = &mut flow.spec else {
                    unreachable!()
                };
                *mass = rate;
                harness.run();
                harness.get_by_label("Find in Sankey").click();
                harness.run();
                let totals = format!("In 1000 kg/h · Out {expected}");
                harness
                    .get_by_label(&format!("{name} · #{block_id} · {totals}"))
                    .click();
                harness.run();
                harness.get_by_label(&totals);
            }
        }
    }

    #[test]
    fn block_library_opens_a_balanced_unit_example() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Block library…").click();
        harness.run();
        harness.get_by_label("Open unit example").click();
        harness.run();
        assert_eq!(harness.state().document.flows.len(), 3);
        assert!(harness.state().document.blocks.iter().any(|block| {
            block
                .template
                .as_ref()
                .is_some_and(|template| template.name == "Mixer")
        }));
        harness.get_by_label("Energy Sankey").click();
        harness.run();
        harness.get_by_label("kW · Closed");
    }

    #[test]
    fn custom_modeler_places_a_block_with_named_ports_and_outlet_rules() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Block library…").click();
        harness.run();
        harness.get_by_label("Custom Modeler").click();
        harness.run();
        harness.get_by_label("Insert custom block").click();
        harness.run();
        let app = harness.state_mut();
        let block = app.document.blocks[0].id;
        app.start = Some(block);
        app.end = Some(
            app.document
                .add_block(Role::Sink, "Sink".into(), [200.0, 40.0])
                .unwrap(),
        );
        harness.run();
        harness.get_by_label("Add material flow").click();
        harness.run();
        let flow = &harness.state().document.flows[0];
        assert_eq!(flow.name, "Product");
        assert_eq!(flow.from_port, Some(1));
        assert_eq!(
            flow.spec,
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: Some(EnergySpec::Remainder),
            }
        );
    }

    #[test]
    fn example_opens_both_closed_sankeys_and_the_balance_table() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Examples").click();
        harness.run();
        harness.get_by_label("Basic balance").click();
        harness.run();
        assert_eq!(harness.state().document.flows.len(), 6);

        harness.get_by_label("Mass Sankey").click();
        harness.run();
        harness.get_by_label("kg/h · Closed");
        harness.get_by_label("Export SVG…");

        harness.get_by_label("Energy Sankey").click();
        harness.run();
        harness.get_by_label("kW · Closed");

        harness.get_by_label("Balance Table").click();
        harness.run();
        harness.get_by_label("107.50");
    }

    #[test]
    fn editing_a_blank_diagram_has_an_unsaved_changes_prompt() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Add process block").click();
        harness.run();
        assert_eq!(harness.state().document.blocks.len(), 1);
        harness.get_by_label("New").click();
        harness.run();
        harness.get_by_label("Save changes?");
        harness.get_by_label("Discard").click();
        harness.run();
        assert!(harness.state().document.blocks.is_empty());
    }

    #[test]
    fn app_adopts_a_calculated_reference_and_updates_the_energy_sankey() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| App::new(None));
        harness.get_by_label("Examples").click();
        harness.run();
        harness.get_by_label("Basic balance").click();
        harness.run();
        harness.get_by_label("Process properties…").click();
        harness.run();
        harness.get_by_label("Select a process package").click();
        harness.run();
        let app = harness.state_mut();
        app.properties_open = false;
        app.document.energy_reference.clear();
        let package = app.document.process_package.as_mut().unwrap();
        package.components = vec!["methane".into()];
        package.use_zero_interactions();
        let feed = app
            .document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Feed")
            .unwrap();
        let FlowSpec::Material { energy, .. } = &mut feed.spec else {
            unreachable!()
        };
        *energy = Some(EnergySpec::FromState);
        feed.state = Some(block_balance::StreamState {
            temperature_k: Some(350.0),
            pressure_pa: Some(200_000.0),
            mole_fractions: [("methane".into(), 1.0)].into(),
        });
        app.selected = Some(feed.id);
        let id = feed.id;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            // The worker can request a repaint during any frame. Step until the
            // result arrives without requiring the UI to settle between polls.
            harness.step();
            let worker = &harness.state().property_worker;
            assert!(worker.error().is_none(), "{:?}", worker.error());
            if let Some(results) = worker.result() {
                assert!(results.setup_error.is_none(), "{:?}", results.setup_error);
                let result = results.state(id).expect("Missing feed property result");
                assert!(result.is_ok(), "{result:?}");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Property worker did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        harness.get_by_label("Use this energy reference").click();
        harness.run();
        assert!(!harness.state().document.energy_reference.is_empty());
        assert_eq!(
            harness.state().document.evaluate().status(Quantity::Energy),
            Status::Incomplete
        );
        let waste = harness
            .state()
            .document
            .flows
            .iter()
            .find(|flow| flow.name == "Waste")
            .unwrap()
            .id;
        harness.state_mut().selected = Some(waste);
        harness.run();
        harness
            .get_by_label("Confirm material energy reference")
            .click();
        harness.run();
        harness.get_by_label("Energy Sankey").click();
        harness.run();
        harness.get_by_label("kW · Closed");
    }

    #[test]
    fn utility_badges_use_the_selected_calculation_even_when_process_setup_fails() {
        use block_balance::{UtilityEntry, UtilityService, UtilityState};

        let mut document = Document::example();
        let feed = document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Feed")
            .unwrap();
        let FlowSpec::Material { energy, .. } = &mut feed.spec else {
            unreachable!()
        };
        *energy = Some(EnergySpec::FromState);
        let feed = feed.id;
        let steam = document
            .flows
            .iter_mut()
            .find(|flow| flow.name == "Utility heat")
            .unwrap();
        steam.spec = FlowSpec::Energy {
            energy: Some(EnergySpec::FromUtility),
        };
        let mut entry = UtilityEntry::new(UtilityService::SteamHp);
        entry.spec.supply = UtilityState::SaturatedSteam { pressure_pa: 1e6 };
        entry.spec.return_state = UtilityState::SaturatedCondensate { pressure_pa: 1e6 };
        entry.mass_rate_kg_s = Some(2.5);
        steam.utility = Some(entry);
        let steam = steam.id;
        let evaluation = document.evaluate();
        let duty = evaluation.rate(Quantity::Energy, steam).value().unwrap();
        let duty = document
            .display_units
            .format_rate(Quantity::Energy, duty, Default::default());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1240.0, 770.0))
            .build_eframe(|_| {
                let mut app = App::new(None);
                app.replace(document.clone(), None, true);
                app
            });
        let wait_for_properties = |harness: &mut Harness<'_, App>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            harness.step();
            while harness.state().property_worker.result().is_none() {
                assert!(harness.state().property_worker.error().is_none());
                assert!(
                    std::time::Instant::now() < deadline,
                    "Property worker did not finish"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
                harness.step();
            }
            harness.run();
        };
        harness.state_mut().reveal_item(feed);
        wait_for_properties(&mut harness);
        harness.get_by_label("Failed");
        harness.get_by_label("Select a process property package.");

        harness.state_mut().reveal_item(steam);
        harness.run();
        harness.get_by_label("Current");
        harness.get_by_label(&duty);
        assert!(harness.query_by_label("Failed").is_none());

        let flow = harness
            .state_mut()
            .document
            .flows
            .iter_mut()
            .find(|flow| flow.id == steam)
            .unwrap();
        flow.utility.as_mut().unwrap().spec.supply =
            UtilityState::SaturatedSteam { pressure_pa: 0.0 };
        wait_for_properties(&mut harness);
        let error = harness
            .state()
            .property_worker
            .result()
            .unwrap()
            .utility(steam)
            .unwrap()
            .as_ref()
            .unwrap_err()
            .clone();
        harness.get_by_label("Failed");
        harness.get_by_label(&error);
        assert!(harness.query_by_label("Current").is_none());
    }
}
