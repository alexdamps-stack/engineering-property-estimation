//! Energy stream results and utility service requirements.

use eframe::egui::{self, RichText, ScrollArea, Ui, accesskit::Role};
use flowsheet_core::{StreamId, UtilityService};
use flowsheet_project::{UtilityAssignment, require_utility_evaluator, required_utility_package};

use super::stream::endpoint;
use super::{finish_row, set_cell_role, status_style, value_text};
use crate::dropdown::dropdown;
use crate::editor::{Editor, ItemStatus, Selection};
use crate::symbols::Theme;
use crate::ui_style::section_heading;
use crate::units::{Quantity, format_quantity};

fn service_label(service: Option<UtilityService>) -> &'static str {
    service.map_or("Duty only", UtilityService::label)
}

pub(super) fn utility_field(ui: &mut Ui, ed: &mut Editor, id: StreamId) {
    let mut service = ed.fs.stream(id).and_then(|stream| stream.utility);
    let assigned = ed.utilities.assignment(id);
    section_heading(ui, "Utility service");
    ui.push_id(id, |ui| {
        let selected = dropdown(
            ui,
            "utility_service",
            "Service",
            service,
            service_label,
            std::iter::once(None)
                .chain(UtilityService::ALL.map(Some))
                .map(|choice| {
                    let refusal = (matches!(assigned, UtilityAssignment::Profile(_))
                        && choice != service)
                        .then(|| {
                            "Clear the explicit utility profile before changing the service.".into()
                        });
                    (choice, refusal)
                }),
        );
        if let Some(selected) = selected {
            match ed.utilities.set_service(&mut ed.fs, id, selected) {
                Ok(()) => service = selected,
                Err(error) => ed.status = Some(error.to_string()),
            }
        }
        let Some(service) = service else { return };
        let label = |assignment| match assignment {
            UtilityAssignment::ProjectDefault => ed
                .utilities
                .default_for(service)
                .and_then(|id| ed.utilities.profile(id))
                .map_or_else(
                    || "Project default (unset)".into(),
                    |profile| format!("Project default ({})", profile.name),
                ),
            UtilityAssignment::NoProfile => "No profile".into(),
            UtilityAssignment::Profile(id) => ed.utilities.profile(id).map_or_else(
                || "Unavailable profile".into(),
                |profile| profile.name.clone(),
            ),
        };
        let choices = [
            UtilityAssignment::ProjectDefault,
            UtilityAssignment::NoProfile,
        ]
        .into_iter()
        .chain(ed.utilities.profiles().filter_map(|(id, profile)| {
            (profile.service == service).then_some(UtilityAssignment::Profile(id))
        }));
        if let Some(selected) = dropdown(
            ui,
            "utility_profile",
            "Utility profile",
            assigned,
            label,
            choices.map(|choice| (choice, None)),
        ) && let Err(error) = ed.utilities.set_assignment(&ed.fs, id, selected)
        {
            ed.status = Some(error.to_string());
        }
        ui.label(format!(
            "Required package · {}",
            required_utility_package(service)
        ));
        if require_utility_evaluator(service).is_err() {
            ui.weak("Fluid properties and utility flow are unavailable.");
        }
        ui.weak("Manage profiles in Properties → Utilities.");
    });
}

pub(super) fn package_requirements(ui: &mut Ui) {
    ui.label("Energy connections calculate duty. Utility fluid calculations require a qualified package.");
    for (service, label) in [
        (UtilityService::SteamLp, "LP, MP and HP steam"),
        (UtilityService::Water, UtilityService::Water.label()),
        (
            UtilityService::EthyleneGlycol,
            UtilityService::EthyleneGlycol.label(),
        ),
        (
            UtilityService::PropyleneGlycol,
            UtilityService::PropyleneGlycol.label(),
        ),
        (UtilityService::DryAir, "Dry air"),
        (UtilityService::HumidAir, "Humid air"),
    ] {
        ui.strong(label);
        ui.label(required_utility_package(service));
    }
}

pub(super) fn energy_streams(ui: &mut Ui, ed: &mut Editor) {
    if ed.fs.energy_streams().next().is_none() {
        ui.weak("No energy streams yet. Use Flowsheet → Connect energy stream.");
        return;
    }
    let fingerprints = ed.fingerprints();
    let theme = Theme::for_ui(ui);
    let mut selection = ed.selection;
    ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        egui::Grid::new("energy_streams")
            .striped(true)
            .min_col_width(65.0)
            .show(ui, |ui| {
                let headers = [
                    "Stream",
                    "From",
                    "To",
                    "Utility service",
                    "Utility profile",
                    "Duty (+ along stream)",
                    "Status",
                ];
                let headings = headers.map(|heading| ui.strong(heading).accessible_name(heading));
                for (column, cell) in headings.iter().enumerate() {
                    set_cell_role(cell, Role::ColumnHeader, 0, column);
                }
                let mut rows = vec![finish_row(ui, 0, &headings)];
                for (index, stream) in ed.fs.energy_streams().enumerate() {
                    let row = index + 1;
                    let (_, from) = endpoint(ed, stream.from);
                    let (_, to) = endpoint(ed, stream.to);
                    let status = if ed.unit_failed(stream.from.unit, &fingerprints)
                        || ed.unit_failed(stream.to.unit, &fingerprints)
                    {
                        ItemStatus::Failed
                    } else {
                        ed.stream_status(stream.id, &fingerprints)
                            .unwrap_or(ItemStatus::Ready)
                    };
                    let item = Selection::Stream(stream.id);
                    let tag = ui.selectable_label(selection == Some(item), &stream.name);
                    if tag.clicked() {
                        selection = Some(item);
                    }
                    let (glyph, label, color) = status_style(status, &theme);
                    let profile = ed
                        .utilities
                        .effective_profile(&ed.fs, stream.id)
                        .and_then(|id| ed.utilities.profile(id))
                        .map_or("—", |profile| profile.name.as_str());
                    let duty = ed
                        .result_values()
                        .and_then(|values| values.energy_streams.get(&stream.id))
                        .filter(|_| matches!(status, ItemStatus::Solved | ItemStatus::Stale));
                    let value = duty.map_or_else(
                        || RichText::new("—"),
                        |result| {
                            value_text(
                                format_quantity(ed.units, Quantity::Duty, result.duty_w),
                                status == ItemStatus::Stale,
                            )
                        },
                    );
                    let cells = [
                        tag,
                        ui.label(&from).accessible_name(&from),
                        ui.label(&to).accessible_name(&to),
                        ui.label(service_label(stream.utility))
                            .accessible_name(service_label(stream.utility)),
                        ui.label(profile).accessible_name(profile),
                        ui.label(value.clone()).accessible_name(value.text()),
                        ui.colored_label(color, format!("{glyph} {label}"))
                            .accessible_name(label),
                    ];
                    for (column, cell) in cells.iter().enumerate() {
                        set_cell_role(cell, Role::GridCell, row, column);
                    }
                    rows.push(finish_row(ui, row, &cells));
                }
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(Role::Table);
                    node.set_label("Energy stream results");
                    node.set_row_count(rows.len());
                    node.set_column_count(headers.len());
                    node.set_children(rows);
                });
            });
    });
    ed.selection = selection;
}
