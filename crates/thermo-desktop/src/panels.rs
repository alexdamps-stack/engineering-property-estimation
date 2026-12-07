//! Properties panel (specifications, feed composition, results), message
//! list, and stream table (proposal sections 3, 4.2 and 4.6).
//!
//! One submodule per view; `presentation` is the shared result model that
//! the stream views and the stream table export read results through.

use eframe::egui::{
    Align, Color32, Label, Layout, Response, RichText, ScrollArea, Ui, accesskit::Role,
};

use crate::app::commands::{Command, CommandId, CsvSeparator, solve_disabled_reason};
use crate::editor::{Editor, ItemStatus, Selection, SolveBlocker};
use crate::symbols::Theme;
use crate::ui_style;

mod energy;
mod inspector;
mod messages;
pub(crate) mod presentation;
mod project;
mod pump_sizing;
mod reaction;
mod spec;
mod stream;
mod stream_rows;
mod stream_table;
mod unit;
mod utilities;

pub(crate) use energy::energy_streams_tsv;
use messages::messages;
pub(crate) use messages::messages_tsv;
pub(crate) use messages::{Message, MessageCounts, MessageFilter, MessageSeverity, messages_of};
use project::project_shortcuts;
pub(crate) use project::{
    PropertiesSection, interaction_source, project_properties, project_section, property_sections,
    units_dropdown,
};
pub(crate) use reaction::ReactionEditor;
pub(crate) use spec::columns::{
    catalog_reason as column_catalog_reason, open_catalog as open_column_catalog,
};
pub(crate) use spec::spreadsheet::{
    command_reason as worksheet_command_reason, execute_command as execute_worksheet_command,
};
use stream::stream_properties;
pub(crate) use stream_rows::StreamTableRows;
pub(crate) use stream_rows::open_stream_rows;
use stream_table::stream_table;
pub(crate) use stream_table::stream_table_export;
pub use stream_table::stream_table_tsv;
pub(crate) use stream_table::{accessibility_bounds, finish_row, set_cell_role};
use unit::unit_properties;
pub(crate) use utilities::UtilityManager;

/// Tabs of the bottom panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BottomTab {
    #[default]
    Messages,
    StreamTable,
    EnergyStreams,
}

pub(crate) enum BottomPanelAction {
    Message(Message),
    Command(CommandId),
}

/// Glyph, label and colour of a status.
pub fn status_style(status: ItemStatus, theme: &Theme) -> (&'static str, &'static str, Color32) {
    let (glyph, label) = status_mark(status);
    (glyph, label, theme.status_color(status))
}

fn status_mark(status: ItemStatus) -> (&'static str, &'static str) {
    match status {
        ItemStatus::Underspecified => ("!", "Underspecified"),
        ItemStatus::Ready => ("-", "Ready (not solved)"),
        ItemStatus::Solved => ("✔", "Solved"),
        ItemStatus::Warning => ("⚠", "Warning"),
        ItemStatus::Failed => ("✖", "Failed"),
        ItemStatus::Stale => ("--", "Stale (recalculate)"),
    }
}

/// A result value; stale values stay at normal text contrast and are marked.
pub(crate) fn result_value(ui: &mut Ui, text: impl Into<RichText>, stale: bool) -> Response {
    let text = text.into();
    let response = ui.label(if stale { text.italics() } else { text });
    if stale {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description("Stale"));
    }
    response
}

fn stale_notice(ui: &mut Ui, ed: &mut Editor) {
    let disabled = solve_disabled_reason(ed);
    ui.horizontal_wrapped(|ui| {
        ui.label("Inputs changed since the last solve");
        let solve = ui
            .add_enabled(
                disabled.is_none(),
                egui::Button::new(CommandId::Solve.command().label),
            )
            .accessible_name("Solve stale results");
        Theme::for_ui(ui).focus_outline(ui, &solve, -1.0);
        if let Some(reason) = disabled {
            ui.ctx()
                .accesskit_node_builder(solve.id, |node| node.set_description(&reason));
            solve.on_disabled_hover_text(reason);
        } else if solve.clicked() {
            ed.start_solve(Some(ui.ctx().clone()));
        }
    });
}

fn numeric_readout(ui: &mut Ui, text: String, symbol: &str, stale: bool) -> Response {
    let text = crate::units::DecimalSeparator::for_context(ui.ctx()).format(text);
    let unavailable = text == "—";
    let name = if symbol.is_empty() {
        text.clone()
    } else {
        format!("{text} {symbol}")
    };
    let mut value = RichText::new(text).monospace();
    if unavailable {
        value = value.weak();
    } else if stale {
        value = value.italics();
    }
    let width = if ui.clip_rect().width() < ui_style::NARROW_INSPECTOR_WIDTH {
        82.0
    } else {
        ui_style::NUMBER_WIDTH
    };
    ui.horizontal(|ui| {
        let response = ui_style::right_aligned(ui, width, |ui| ui.add(Label::new(value).extend()));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_value(name);
            if stale && !unavailable {
                node.set_description("Stale");
            }
        });
        if !symbol.is_empty() {
            ui.add(Label::new(RichText::new(symbol).weak()).extend());
        }
        response
    })
    .inner
}

fn result_warning(ui: &mut Ui, warning: &str, stale: bool) {
    let (glyph, label, color) = status_style(ItemStatus::Warning, &Theme::for_ui(ui));
    result_value(
        ui,
        RichText::new(format!("{glyph} {label} · {warning}")).color(color),
        stale,
    );
}

pub(crate) enum ProjectAction {
    SelectionCommand(crate::app::commands::CommandId, Response),
    New(egui::Id),
    EditComponents(egui::Id),
    OpenReaction(flowsheet_core::ReactionSetId, flowsheet_core::ReactionId),
    ChangeModel(egui::Id),
    ShowCutter(flowsheet_core::UnitId),
    OpenModelBuilder(
        flowsheet_core::UnitId,
        egui::Id,
        Option<flowsheet_core::units::simple_logical::module_assembly::ModuleTarget>,
    ),
    ConnectEnergy(
        egui::Id,
        flowsheet_core::PortRef,
        flowsheet_core::PortDirection,
    ),
}

/// Inspector panel. Returns actions that open a dialog or change the workspace.
pub(crate) fn properties(
    ui: &mut Ui,
    ed: &mut Editor,
    width_limited: bool,
    activated: Option<&Message>,
    notice: &mut Option<Message>,
    items: &[(Command, Option<String>)],
    focus_inspector: bool,
) -> Option<ProjectAction> {
    use flowsheet_core::PortMedium;

    let mut action = None;
    let mut selected_unit = None;
    let header_in_scroll = ui_style::short_workspace(ui);
    let selected_header = |ui: &mut Ui, ed: &mut Editor| {
        let mut action = None;
        let mut selected_unit = None;
        if ed.selection_count() == 1
            && let Some(selection) = ed.selection
        {
            ui.add_space(ui_style::PANEL_TOP_SPACE);
            match selection {
                Selection::Unit(id) => {
                    if let Some(unit) = ed.fs.unit(id).cloned() {
                        let fps = ed.fingerprints();
                        let status = ed.unit_status(id, &fps, &ed.input_issues());
                        action = inspector::header(
                            ui,
                            ed,
                            unit.name.clone(),
                            unit.kind.label(),
                            status,
                            items,
                            focus_inspector,
                        );
                        let list = unit::section_list(&unit.spec);
                        let sections = inspector::Sections::navigation(ui, unit.kind, &list);
                        selected_unit = Some(unit::UnitInspector {
                            unit,
                            status,
                            fingerprints: fps,
                            sections,
                        });
                        ui.separator();
                    }
                }
                Selection::Stream(id) => {
                    if let Some(stream) = ed.fs.stream(id).cloned() {
                        let energy = ed.fs.stream_medium(id) == Some(PortMedium::Energy);
                        let kind = if energy {
                            "Energy stream"
                        } else {
                            "Material stream"
                        };
                        let fps = ed.fingerprints();
                        let status = ed.stream_status(id, &fps).unwrap_or(ItemStatus::Ready);
                        action = inspector::header(
                            ui,
                            ed,
                            stream.name,
                            kind,
                            status,
                            items,
                            focus_inspector,
                        );
                        ui.separator();
                    }
                }
            }
        }
        (action, selected_unit)
    };
    if !header_in_scroll {
        (action, selected_unit) = selected_header(ui, ed);
    }
    // Let the inspector grow to fit a wide form up to the panel's limit.
    // Forms that exceed the limit can still scroll horizontally.
    ScrollArea::new([width_limited, true])
        .min_scrolled_height(0.0)
        .auto_shrink([!width_limited, true])
        .show(ui, |ui| {
            if header_in_scroll {
                (action, selected_unit) = selected_header(ui, ed);
            }
            if ed.selection_count() != 1 {
                ui.add_space(ui_style::PANEL_TOP_SPACE);
            }
            let count = ed.selection_count();
            if count > 1 {
                use crate::app::commands::CommandId::{Copy, Cut, Delete, Duplicate};
                ui.heading(format!("{count} items selected"));
                for (kind, count) in ed.selection_kinds() {
                    ui.label(format!("{kind} ({count})"));
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for command in [Cut, Copy, Duplicate, Delete] {
                        let enabled = command == Delete || ed.can_copy();
                        let label = command.command().label;
                        let button = ui
                            .add_enabled(enabled, egui::Button::new(label))
                            .accessible_name(format!("{label} selection"));
                        if button.clicked() {
                            action = Some(ProjectAction::SelectionCommand(command, button));
                        }
                    }
                });
                return;
            }
            if let Some(inspector) = selected_unit {
                let unit_action = unit_properties(ui, ed, &inspector, activated, notice);
                action = action.take().or(unit_action);
                return;
            }
            match ed.selection {
                Some(Selection::Stream(id)) if ed.fs.stream(id).is_some() => {
                    stream_properties(ui, ed, id)
                }
                _ => action = action.take().or_else(|| project_shortcuts(ui, ed)),
            }
        });
    action
}

/// Bottom panel with messages and the stream table.
pub(crate) fn bottom_panel(
    ui: &mut Ui,
    ed: &mut Editor,
    tab: &mut BottomTab,
    items: &[Message],
    filter: &mut MessageFilter,
    focus_results: Option<BottomTab>,
) -> Option<BottomPanelAction> {
    let counts = MessageCounts::of(items);
    let (messages_tab, command) = ui
        .horizontal(|ui| {
            let caption = if ui_style::short_workspace(ui) {
                egui::WidgetText::from("Messages")
            } else {
                counts.tab_text(ui).into()
            };
            let messages_tab = ui
                .selectable_value(tab, BottomTab::Messages, caption)
                .accessible_name(counts.tab_name());
            ui.ctx().accesskit_node_builder(messages_tab.id, |node| {
                node.set_role(Role::Tab);
                node.set_selected(*tab == BottomTab::Messages);
            });
            let show_energy =
                *tab == BottomTab::EnergyStreams || ed.fs.energy_streams().next().is_some();
            for (target, label) in [
                (BottomTab::StreamTable, "Stream table"),
                (BottomTab::EnergyStreams, "Energy streams"),
            ] {
                if target == BottomTab::EnergyStreams && !show_energy {
                    continue;
                }
                let response = ui.selectable_value(tab, target, label);
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_role(Role::Tab);
                    node.set_selected(*tab == target);
                });
                if focus_results == Some(target) {
                    response.request_focus();
                }
            }
            let command = ui
                .with_layout(Layout::right_to_left(Align::Center), |ui| {
                    table_tools(ui, ed, *tab)
                })
                .inner;
            (messages_tab, command)
        })
        .inner;
    if focus_results == Some(BottomTab::Messages) {
        messages_tab.request_focus();
    }
    if let Some(status) = &ed.status
        && ui
            .horizontal(|ui| {
                let dismiss = ui
                    .small_button("×")
                    .accessible_name("Dismiss status")
                    .clicked();
                let text = RichText::new(status).color(Theme::for_ui(ui).warning);
                ui.add(Label::new(text).truncate());
                dismiss
            })
            .inner
    {
        ed.status = None;
    }
    if *tab != BottomTab::Messages
        && let Some(SolveBlocker::Prerequisite(reason)) = ed.solve_blocker()
    {
        let warning =
            RichText::new(format!("Solve unavailable. {reason}")).color(Theme::for_ui(ui).warning);
        let show_messages = if ui_style::short_workspace(ui) {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = ui.link("Show Messages").clicked();
                    ui.add(Label::new(warning).truncate());
                    clicked
                })
                .inner
            })
            .inner
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label(warning);
                ui.link("Show Messages").clicked()
            })
            .inner
        };
        if show_messages {
            *tab = BottomTab::Messages;
            *filter = MessageFilter::default();
            messages_tab.request_focus();
        }
    }
    ui.separator();
    let message = match tab {
        BottomTab::Messages => messages(ui, items, filter),
        BottomTab::StreamTable => {
            stream_table(ui, ed, focus_results == Some(BottomTab::StreamTable));
            None
        }
        BottomTab::EnergyStreams => {
            energy::energy_streams(ui, ed, focus_results == Some(BottomTab::EnergyStreams));
            None
        }
    };
    command
        .map(BottomPanelAction::Command)
        .or_else(|| message.map(BottomPanelAction::Message))
}

fn table_tools(ui: &mut Ui, ed: &mut Editor, tab: BottomTab) -> Option<CommandId> {
    let mut command = None;
    let copy = match tab {
        BottomTab::Messages => CommandId::CopyMessages,
        BottomTab::StreamTable => CommandId::CopyTable,
        BottomTab::EnergyStreams => CommandId::CopyEnergyStreams,
    };
    if copy
        .command()
        .button(ui, "Copy", copy.result_reason(ed))
        .on_hover_text("Copy the table as tab-separated text for spreadsheets")
        .clicked()
    {
        command = Some(copy);
    }
    if tab == BottomTab::StreamTable {
        egui::ComboBox::from_id_salt("stream_csv_separator")
            .selected_text("CSV")
            .width(43.0)
            .show_ui(ui, |ui| {
                for id in CsvSeparator::ALL.map(CommandId::ExportTable) {
                    if ui.button(id.command().label).clicked() {
                        ui.close();
                        command = Some(id);
                    }
                }
            })
            .response
            .accessible_name("Export CSV");
        stream_rows::rows_menu(ui, ed);
    }
    command
}
