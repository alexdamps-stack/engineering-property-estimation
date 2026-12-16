//! Properties panel (specifications, feed composition, results), message
//! list, and stream table (proposal sections 3, 4.2 and 4.6).
//!
//! One submodule per view; `presentation` is the shared result model that
//! the stream views and the stream table export read results through.

use eframe::egui::{
    Align, Color32, Label, Layout, Response, RichText, ScrollArea, Ui, UiBuilder, accesskit::Role,
    style::ScrollAnimation,
};
use engineering_desktop_style::{fields, theme::ValueRole, value_text};
use flowsheet_core::StreamId;

use crate::app::commands::{Check, Command, CommandId, CsvSeparator, solve_disabled_reason};
use crate::editor::{Editor, ItemStatus, Selection, SolveBlocker};
use crate::symbols::Theme;
use crate::ui_style;

mod energy;
mod inspector;
mod liquid_speciation;
mod messages;
pub(crate) mod presentation;
mod project;
mod pump_sizing;
mod reaction;
pub(crate) mod solids_method;
mod spec;
mod stream;
mod stream_rows;
mod stream_table;
mod subflowsheet;
mod unit;
mod utilities;

pub(crate) use energy::energy_streams_tsv;
pub(crate) use inspector::tag_error;
use messages::messages;
pub(crate) use messages::messages_tsv;
pub(crate) use messages::{Message, MessageCounts, MessageFilter, MessageSeverity, messages_of};
use project::project_shortcuts;
pub(crate) use project::{
    PropertiesSection, interaction_source, project_properties, project_section,
    property_section_picker, property_sections, show_project_section, units_dropdown,
};
pub(crate) use reaction::ReactionEditor;
pub(crate) use spec::columns::{
    catalog_reason as column_catalog_reason, open_catalog as open_column_catalog,
};
pub(crate) use spec::quantity_edit::{
    BoundedInput, QuantityText, bounded_input, committed_quantity_focused, composition_fraction,
};
pub(crate) use spec::spreadsheet::{
    command_reason as worksheet_command_reason, execute_command as execute_worksheet_command,
    preview_csv as preview_worksheet_csv,
};
use stream::stream_properties;
pub(crate) use stream_rows::StreamTableRows;
pub(crate) use stream_rows::open_stream_rows;
use stream_table::stream_table;
pub(crate) use stream_table::stream_table_export;
pub use stream_table::stream_table_tsv;
pub(crate) use stream_table::{
    accessibility_bounds, finish_row, set_cell_role, write_delimited_row,
};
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
    Tear(StreamId),
    Command(CommandId),
}

/// Glyph, label and colour of a status.
pub fn status_style(status: ItemStatus, theme: &Theme) -> (&'static str, &'static str, Color32) {
    let (glyph, label) = status_mark(status);
    (glyph, label, crate::symbols::status_color(theme, status))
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
    let mut text = text.into();
    if text.color_override().is_none() {
        text = text.color(Theme::for_ui(ui).value_colors(ValueRole::Calculated).ink);
    }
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
    let text = crate::units::decimal_for_context(ui.ctx()).format(text);
    let unavailable = text == "—";
    let name = if symbol.is_empty() {
        text.clone()
    } else {
        format!("{text} {symbol}")
    };
    let value = if unavailable {
        RichText::new(text).monospace().weak()
    } else {
        let value = value_text(ui, text, ValueRole::Calculated);
        if stale { value.italics() } else { value }
    };
    let width = if ui.clip_rect().width() < ui_style::NARROW_INSPECTOR_WIDTH {
        76.0
    } else {
        ui_style::NUMBER_WIDTH
    };
    ui.horizontal(|ui| {
        let response = ui_style::right_aligned(ui, width, |ui| ui.add(Label::new(value).extend()));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_value(name);
            if !unavailable {
                node.set_description(if stale { "Stale" } else { "Calculated" });
            }
        });
        if !symbol.is_empty() {
            ui.add(Label::new(RichText::new(symbol).small().weak()).extend());
        }
        response
    })
    .inner
}

/// Edit inspector-only drafts that already have their own validation and storage.
fn draft_value(ui: &mut Ui, edit: egui::TextEdit<'_>, blank: bool, required: bool) -> Response {
    let role = match (blank, required) {
        (false, _) => ValueRole::Specified,
        (true, true) => ValueRole::Required,
        (true, false) => ValueRole::Plain,
    };
    fields::number_edit(ui, role, edit)
}

fn result_warning(ui: &mut Ui, warning: &str, stale: bool) {
    let (glyph, label, color) = status_style(ItemStatus::Warning, &Theme::for_ui(ui));
    let warning = crate::component_display::diagnostic_component_names(warning);
    result_value(
        ui,
        RichText::new(format!("{glyph} {label} · {warning}")).color(color),
        stale,
    );
}

pub(crate) enum ProjectAction {
    SelectionCommand(crate::app::commands::CommandId, Response),
    SetupPackage(egui::Id),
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
    // The short-workspace layout gives the panel a different parent UI.
    // Keep draft widget IDs stable across layouts and out of the copy inspector.
    let inspector_id = if ui.is_enabled() {
        ui.ctx().viewport_id().root_ui_id().with("properties")
    } else {
        ui.make_persistent_id("read-only properties")
    };
    let header_id = inspector_id.with("selection header");
    let header_height_id = header_id.with(ed.selection);
    let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let available_height = ui.available_height();
    let header_height = ui
        .data(|data| data.get_temp::<f32>(header_height_id))
        .unwrap_or(4.0 * row_height);
    // Keep room for several body rows and their captions before pinning the
    // header. The Results panel and feedback can both reduce this space.
    let header_in_scroll = available_height < header_height + 5.0 * row_height;
    let body_id = inspector_id.with("selection body");
    let roster_focus_id = inspector_id.with("selection_roster_focus");
    let roster_focus = if ui.is_sizing_pass() {
        None
    } else {
        ui.data_mut(|data| data.remove_temp::<Option<Selection>>(roster_focus_id))
            .flatten()
    };
    let focus_inspector =
        focus_inspector || roster_focus.is_some_and(|item| ed.selection == Some(item));
    let return_id = crate::canvas::inspector_return_id();
    let return_to_canvas = |ui: &mut Ui| {
        let canvas_id = ui.data(|data| data.get_temp::<egui::Id>(return_id));
        if let Some(canvas_id) = canvas_id
            && inspector::handoff_button(ui, "Back to canvas", None).clicked()
        {
            ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            });
            ui.memory_mut(|mem| mem.request_focus(canvas_id));
            ui.data_mut(|data| data.remove::<egui::Id>(return_id));
            ui.request_repaint();
        }
    };
    let selection_header = |ui: &mut Ui, ed: &mut Editor| {
        let mut action = None;
        let mut selected_unit = None;
        if ed.selection.is_some() {
            return_to_canvas(ui);
        }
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
                            (focus_inspector, header_in_scroll),
                        );
                        let list = unit::section_list(&unit.spec);
                        let sections =
                            inspector::Sections::navigation(ui, unit.kind, &list, header_in_scroll);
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
                            (focus_inspector, header_in_scroll),
                        );
                        ui.separator();
                    }
                }
            }
        }
        (action, selected_unit)
    };
    let selected_header = |ui: &mut Ui, ed: &mut Editor| {
        if ed.selection.is_none()
            || (ed.selection_count() != 1
                && ui
                    .data(|data| data.get_temp::<egui::Id>(return_id))
                    .is_none())
        {
            return (None, None);
        }
        let header = ui.scope_builder(UiBuilder::new().scope_id(header_id), |ui| {
            selection_header(ui, ed)
        });
        let height = header.response.rect.height();
        if !ui.is_sizing_pass() && ed.selection_count() == 1 {
            ui.data_mut(|data| data.insert_temp(header_height_id, height));
            if header_in_scroll != (available_height < height + 5.0 * row_height) {
                ui.request_repaint();
            }
        }
        header.inner
    };
    if !header_in_scroll {
        (action, selected_unit) = selected_header(ui, ed);
    }
    // Let the inspector grow to fit a wide form up to the panel's limit.
    // Forms that exceed the limit can still scroll horizontally.
    ScrollArea::new([width_limited, true])
        .min_scrolled_height(0.0)
        .auto_shrink([!width_limited, true])
        .animated(false)
        .show(ui, |ui| {
            if header_in_scroll {
                (action, selected_unit) = selected_header(ui, ed);
            }
            ui.scope_builder(UiBuilder::new().scope_id(body_id), |ui| {
                if ed.selection_count() != 1 {
                    ui.add_space(ui_style::PANEL_TOP_SPACE);
                }
                let count = ed.selection_count();
                if let Some(index) = ed.window_for_selection() {
                    subflowsheet::show(ui, ed, index, focus_inspector);
                    action = group_actions(ui, items);
                    ui.separator();
                    ui_style::section_heading(ui, "Members");
                    selection_roster(ui, ed, roster_focus_id, roster_focus, false);
                } else if count > 1 {
                    ui.heading(format!("{count} items selected"));
                    for (kind, count) in ed.selection_kinds() {
                        ui.label(format!("{kind} ({count})"));
                    }
                    action = group_actions(ui, items);
                    ui.separator();
                    selection_roster(ui, ed, roster_focus_id, roster_focus, focus_inspector);
                } else if let Some(inspector) = selected_unit {
                    let unit_action = unit_properties(ui, ed, &inspector, activated, notice);
                    action = action.take().or(unit_action);
                } else {
                    match ed.selection {
                        Some(Selection::Stream(id)) if ed.fs.stream(id).is_some() => {
                            action = action.take().or(stream_properties(ui, ed, id));
                        }
                        _ => action = action.take().or_else(|| project_shortcuts(ui, ed)),
                    }
                }
            });
            let clip = ui.clip_rect();
            let previous = ui.data_mut(|data| {
                let previous = data.get_temp(body_id);
                data.insert_temp(body_id, clip);
                previous
            });
            if previous != Some(clip)
                && let Some(id) = ui.memory(|mem| mem.focused())
                && let Some(response) = ui.ctx().read_response(id)
                && ui.min_rect().contains_rect(response.rect)
                && !clip.contains_rect(response.rect)
            {
                ui.scroll_to_rect_animation(response.rect, None, ScrollAnimation::none());
            }
        });
    action
}

fn selection_roster(
    ui: &mut Ui,
    ed: &mut Editor,
    focus_id: egui::Id,
    focus_target: Option<Selection>,
    focus_first: bool,
) {
    let mut roster: Vec<_> = ed
        .selected_items()
        .filter_map(|item| {
            let tag = match item {
                Selection::Unit(id) => ed.fs.unit(id)?.name.clone(),
                Selection::Stream(id) => {
                    let stream = ed.fs.stream(id)?;
                    crate::canvas::stream_full_label(&ed.fs, stream)
                }
            };
            Some((item, tag))
        })
        .collect();
    roster.sort_unstable_by_key(|&(item, _)| item);

    let mut removal = None;
    for (index, (item, tag)) in roster.iter().enumerate() {
        let item = *item;
        let button = ui
            .push_id(item, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tag);
                    ui.small_button("Remove")
                        .accessible_name(format!("Remove {tag} from selection"))
                })
                .inner
            })
            .inner;
        if focus_target == Some(item) || focus_target.is_none() && focus_first && index == 0 {
            button.request_focus();
        }
        if button.has_focus() {
            button.scroll_to_me(None);
        }
        if button.clicked() {
            let next = if index + 1 < roster.len() {
                index + 1
            } else {
                index - 1
            };
            removal = Some((item, roster[next].0));
        }
    }
    if let Some((item, next)) = removal {
        ed.toggle_selection(item);
        ui.data_mut(|data| data.insert_temp(focus_id, Some(next)));
        ui.request_repaint();
    }
}

fn group_actions(ui: &mut Ui, items: &[(Command, Option<String>)]) -> Option<ProjectAction> {
    let (edits, arrangements) = items.split_at(
        items.partition_point(|(command, _)| !matches!(command.id, CommandId::Arrange(_))),
    );
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        for (command, disabled) in edits {
            let name = if command.id == CommandId::SaveSubflowsheetTemplate {
                command.label.to_owned()
            } else {
                format!("{} selection", command.label)
            };
            let button = ui
                .add_enabled(disabled.is_none(), egui::Button::new(command.label))
                .accessible_name(name);
            if let Some(reason) = disabled {
                ui.ctx()
                    .accesskit_node_builder(button.id, |node| node.set_description(reason));
                button.on_disabled_hover_text(reason);
            } else if button.clicked() {
                action = Some(ProjectAction::SelectionCommand(command.id, button));
            }
        }
        let trigger = ui.button("Arrange");
        let mut enter = trigger.clicked() && !trigger.clicked_by(egui::PointerButton::Primary);
        let popup = egui::Popup::menu(&trigger)
            .accessible_name("Arrange selection menu")
            .style(ui_style::menu)
            .show(|ui| {
                if !ui.is_sizing_pass() && std::mem::take(&mut enter) {
                    ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::Down));
                }
                for (command, disabled) in arrangements {
                    if crate::menu_bar::command(
                        ui,
                        command,
                        command.label,
                        disabled.as_deref(),
                        Check::None,
                    ) {
                        action = Some(ProjectAction::SelectionCommand(command.id, trigger.clone()));
                    }
                }
            });
        ui.ctx().accesskit_node_builder(trigger.id, |node| {
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
            node.set_expanded(popup.is_some());
        });
        if popup.is_some_and(|popup| popup.response.should_close())
            && !ui.input(|input| input.pointer.any_click())
        {
            trigger.request_focus();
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
    status: Option<&str>,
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
            if let Some(status) = status {
                ui.weak(status);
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
    if *tab != BottomTab::Messages
        && let Some(SolveBlocker::Prerequisite(reason)) = ed.solve_blocker()
    {
        let warning =
            RichText::new(format!("Solve unavailable. {reason}")).color(Theme::for_ui(ui).warning);
        let show_messages = if ui_style::short_workspace(ui) {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = ui.link("Show messages").clicked();
                    ui.add(Label::new(warning).truncate());
                    clicked
                })
                .inner
            })
            .inner
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label(warning);
                ui.link("Show messages").clicked()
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
    command.map(BottomPanelAction::Command).or(message)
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
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                let mut use_ids = csv_component_ids(ui.ctx());
                if ui
                    .checkbox(&mut use_ids, "Use component IDs in CSV")
                    .changed()
                {
                    ui.data_mut(|data| data.insert_temp(csv_component_ids_key(), use_ids));
                }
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

fn csv_component_ids_key() -> egui::Id {
    egui::Id::unique("csv_component_ids")
}

pub(crate) fn csv_component_ids(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.get_temp(csv_component_ids_key()).unwrap_or_default())
}
