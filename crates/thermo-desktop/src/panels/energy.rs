//! Energy stream results and utility service requirements.

pub(super) mod cooler_sizing;

use eframe::egui::{self, Response, RichText, ScrollArea, Ui, accesskit::Role};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::{EnergySourceDuty, Stream, StreamId, ThermalSpec, UnitSpec, UtilityService};
use flowsheet_project::{
    EnergyStreamResult, Fingerprints, UtilityAssignment, UtilityMassBasis, UtilityPhase,
    UtilityState, evaluate_utility, required_utility_package,
};

use super::stream::endpoint;
use super::{ProjectAction, finish_row, set_cell_role, status_style};
use crate::app::commands::{CommandId, Workbench};
use crate::dropdown::{dropdown, value_dropdown};
use crate::editor::{Editor, FeedbackAction, ItemStatus, Selection};
use crate::symbols::Theme;
use crate::ui_style::{describe_specified_cell, result_cell_text, section_heading};
use crate::units::{Quantity, UnitDisplay};

fn service_label(service: Option<UtilityService>) -> &'static str {
    service.map_or("Duty only", UtilityService::label)
}

pub(super) fn utility_field(ui: &mut Ui, ed: &mut Editor, id: StreamId) -> Option<ProjectAction> {
    let mut service = ed.fs.stream(id).and_then(|stream| stream.utility);
    let assigned = ed.utilities.assignment(id);
    section_heading(
        ui,
        RichText::new("Utility service").color(Theme::for_ui(ui).operating_ink),
    );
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
            let result = ed.edit(None, |inputs| {
                inputs
                    .utilities
                    .set_service(&mut inputs.flowsheet, id, selected)?;
                Ok::<_, flowsheet_project::ProjectError>(((), format!("edit {id} utility service")))
            });
            if result.is_ok() {
                service = selected;
            }
            ed.report_action(
                FeedbackAction::UtilityService(id),
                result
                    .map(|()| "Utility service updated.".into())
                    .map_err(|error| error.to_string()),
            );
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
        if let Some(selected) = value_dropdown(
            ui,
            "utility_profile",
            "Utility profile",
            assigned,
            label,
            choices.map(|choice| (choice, None)),
            if assigned == UtilityAssignment::ProjectDefault {
                ValueRole::Default
            } else {
                ValueRole::Specified
            },
        ) {
            let result = ed.edit(None, |inputs| {
                inputs
                    .utilities
                    .set_assignment(&inputs.flowsheet, id, selected)?;
                Ok::<_, flowsheet_project::ProjectError>(((), format!("edit {id} utility profile")))
            });
            ed.report_action(
                FeedbackAction::UtilityProfile(id),
                result
                    .map(|()| "Utility profile updated.".into())
                    .map_err(|error| error.to_string()),
            );
        }
        ui.label(format!(
            "Required package · {}",
            required_utility_package(service)
        ));
        if ed.utilities.effective_profile(&ed.fs, id).is_none() {
            ui.weak("Assign a profile to evaluate its utility states.");
        }
    });
    let command = CommandId::Workbench(Workbench::Utilities);
    let button = super::inspector::handoff_button(
        ui,
        "Open utilities",
        ed.package
            .is_none()
            .then_some("Create or open a project first."),
    );
    button
        .clicked()
        .then_some(ProjectAction::SelectionCommand(command, button))
}

pub(super) fn utility_results(
    ui: &mut Ui,
    ed: &Editor,
    id: StreamId,
    fingerprints: &Fingerprints,
    current_duty: Option<&EnergyStreamResult>,
) {
    let Some(profile) = ed
        .utilities
        .effective_profile(&ed.fs, id)
        .and_then(|id| ed.utilities.profile(id))
    else {
        return;
    };
    let theme = Theme::for_ui(ui);
    section_heading(ui, RichText::new("Utility results").color(theme.method_ink));
    let result = match evaluate_utility(profile) {
        Ok(result) => result,
        Err(error) => {
            ui.colored_label(
                Theme::for_ui(ui).warning,
                format!("Utility states unavailable · {error}"),
            );
            return;
        }
    };
    let units = ed.display().absolute_pressure();
    let mass = match result.mass_basis {
        UtilityMassBasis::TotalFluid => "kg",
        UtilityMassBasis::DryAir => "kg dry air",
    };
    ui.weak(format!(
        "{} {} · {} {} · {}",
        result.model.identifier,
        result.model.implementation_version,
        result.data.identifier,
        result.data.version,
        result.caloric_reference.identifier,
    ));
    egui::Grid::new(("utility_state_results", id))
        .num_columns(3)
        .show(ui, |ui| {
            ui.label("Property");
            ui.strong("Supply");
            ui.strong("Return");
            ui.end_row();
            let endpoints = [result.supply, result.return_state];
            let conditions = [profile.supply, profile.return_state];
            ui.label("Phase");
            for state in endpoints {
                ui.label(match state.phase {
                    UtilityPhase::Liquid => "Liquid",
                    UtilityPhase::WetSteam => "Wet steam",
                    UtilityPhase::Vapor => "Vapor",
                });
            }
            ui.end_row();
            let mut state_row = |label: &str, values: [Option<f64>; 2], specified: [bool; 2]| {
                let decimals = units.table_decimals(values.into_iter().flatten());
                ui.label(label);
                for (value, specified) in values.into_iter().zip(specified) {
                    if let Some(value) = value {
                        energy_value(ui, &units.table_value(value, decimals), specified);
                    } else {
                        ui.label("—");
                    }
                }
                ui.end_row();
            };
            use UtilityState::*;
            for (label, quantity, si) in [
                (
                    "Temperature",
                    Quantity::Temperature,
                    endpoints.map(|state| state.temperature.value()),
                ),
                (
                    units.pressure_label(),
                    Quantity::Pressure,
                    endpoints.map(|state| state.pressure.value()),
                ),
            ] {
                state_row(
                    &format!("{label} ({})", units.symbol(quantity)),
                    si.map(|value| Some(units.si_to_display(quantity, value))),
                    conditions.map(|condition| match quantity {
                        Quantity::Temperature => matches!(
                            condition,
                            TemperaturePressure { .. }
                                | SuperheatedSteam { .. }
                                | HumidAir { .. }
                                | HumidAirCoolingReturn { .. }
                        ),
                        Quantity::Pressure => !matches!(condition, HumidAirCoolingReturn { .. }),
                        _ => false,
                    }),
                );
            }
            state_row(
                &format!("Enthalpy (J/{mass})"),
                endpoints.map(|state| Some(state.enthalpy.value())),
                [false; 2],
            );
            state_row(
                "Density (kg/m³)",
                endpoints.map(|state| Some(state.density_kg_m3)),
                [false; 2],
            );
            if endpoints.iter().any(|state| state.cp_j_kg_k.is_some()) {
                state_row(
                    &format!("Heat capacity (J/({mass}·K))"),
                    endpoints.map(|state| state.cp_j_kg_k),
                    [false; 2],
                );
            }
            if endpoints
                .iter()
                .any(|state| state.quality_mass_fraction.is_some())
            {
                state_row(
                    "Quality (kg vapor/kg fluid)",
                    endpoints.map(|state| state.quality_mass_fraction),
                    conditions.map(|condition| matches!(condition, WetSteam { .. })),
                );
            }
            if result.supply.humidity_ratio_kg_kg_dry_air.is_some() {
                state_row(
                    "Humidity ratio (kg water/kg dry air)",
                    endpoints.map(|state| state.humidity_ratio_kg_kg_dry_air),
                    conditions.map(|condition| matches!(condition, HumidAir { .. })),
                );
            }
        });
    if let Some(drain) = result.condensate {
        ui.label(format!(
            "Condensate at return conditions · {} kg water/kg dry air · {} J/kg water",
            units.table_scalar(drain.mass_kg_per_kg_dry_air),
            units.table_scalar(drain.enthalpy_j_per_kg_water),
        ));
    }
    let Some(duty) = current_duty else {
        ui.weak("Utility mass rate requires a current solved duty.");
        return;
    };
    match result.infer_mass_rate(&ed.fs, id, duty, fingerprints) {
        Ok(rates) => {
            ui.label(format!(
                "Utility mass rate · {} {mass}/s",
                units.table_scalar(rates.utility.value())
            ));
            if let Some(drain) = rates.condensate {
                ui.label(format!(
                    "Condensate mass rate · {} kg water/s",
                    units.table_scalar(drain.value())
                ));
            }
        }
        Err(error) => {
            ui.colored_label(
                Theme::for_ui(ui).warning,
                format!("Utility mass rate unavailable · {error}"),
            );
        }
    }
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

fn duty_heading(units: UnitDisplay) -> String {
    format!("Duty ({}, + along stream)", units.symbol(Quantity::Duty))
}

fn result_headings(duty: &str) -> [&str; 7] {
    [
        "Stream",
        "From",
        "To",
        "Utility service",
        "Utility profile",
        duty,
        "Status",
    ]
}

struct EnergyRow {
    id: StreamId,
    labels: [String; 5],
    duty: Option<f64>,
    specified_duty: bool,
    status: ItemStatus,
    diagnostic: Option<String>,
}

pub(super) fn energy_value(ui: &mut Ui, value: &str, specified: bool) -> Response {
    let role = if specified {
        ValueRole::Specified
    } else {
        ValueRole::Calculated
    };
    let response = ui
        .label(result_cell_text(ui, value, role))
        .accessible_name(value);
    if specified {
        describe_specified_cell(ui, &response, value);
    }
    response
}

pub(super) fn duty_is_specified(ed: &Editor, stream: &Stream) -> bool {
    [stream.from, stream.to].into_iter().any(|port| {
        ed.fs.unit(port.unit).is_some_and(|unit| {
            matches!(
                unit.spec,
                UnitSpec::EnergySource {
                    duty: EnergySourceDuty::Specified(Some(_))
                } | UnitSpec::HeatExchange {
                    thermal: ThermalSpec::Duty(Some(_)),
                    ..
                }
            )
        })
    })
}

fn energy_rows(ed: &mut Editor) -> Vec<EnergyRow> {
    let fingerprints = ed.fingerprints();
    ed.fs
        .energy_streams()
        .map(|stream| {
            let (_, from) = endpoint(ed, stream.from);
            let (_, to) = endpoint(ed, stream.to);
            let result = ed.stream_presentation(stream.id, &fingerprints);
            let profile = ed
                .utilities
                .effective_profile(&ed.fs, stream.id)
                .and_then(|id| ed.utilities.profile(id))
                .map_or("—", |profile| profile.name.as_str());
            EnergyRow {
                id: stream.id,
                labels: [
                    crate::canvas::stream_full_label(&ed.fs, stream),
                    from,
                    to,
                    service_label(stream.utility).to_owned(),
                    profile.to_owned(),
                ],
                duty: result.energy.map(|energy| energy.duty_w),
                specified_duty: duty_is_specified(ed, stream),
                status: result.status.unwrap_or(ItemStatus::Ready),
                diagnostic: result.diagnostic.map(str::to_owned),
            }
        })
        .collect()
}

pub(crate) fn energy_streams_tsv(ed: &mut Editor) -> String {
    use super::stream_table::write_delimited_row;

    let mut out = String::new();
    let duty_heading = duty_heading(ed.display());
    let headings = result_headings(&duty_heading);
    let rows = energy_rows(ed);
    let has_diagnostics = rows.iter().any(|row| row.diagnostic.is_some());
    write_delimited_row(
        &mut out,
        '\t',
        headings
            .into_iter()
            .chain(has_diagnostics.then_some("Diagnostic")),
    );
    for row in rows {
        let duty = row
            .duty
            .map(|duty| ed.display().si_to_display(Quantity::Duty, duty))
            .filter(|duty| duty.is_finite())
            .map_or_else(String::new, |duty| {
                ed.display().decimal().format(duty.to_string())
            });
        write_delimited_row(
            &mut out,
            '\t',
            row.labels
                .iter()
                .map(String::as_str)
                .chain([duty.as_str(), super::status_mark(row.status).1])
                .chain(has_diagnostics.then_some(row.diagnostic.as_deref().unwrap_or(""))),
        );
    }
    out
}

pub(super) fn energy_streams(ui: &mut Ui, ed: &mut Editor, reveal_selection: bool) {
    if ed.fs.energy_streams().next().is_none() {
        ui.weak("No energy streams yet. Use Insert → Connect energy stream…");
        return;
    }
    let data = energy_rows(ed);
    let units = ed.display();
    let duty_decimals = units.table_decimals(
        data.iter()
            .filter_map(|row| row.duty)
            .map(|duty| units.si_to_display(Quantity::Duty, duty)),
    );
    let duty_heading = duty_heading(units);
    let theme = Theme::for_ui(ui);
    let mut activated = None;
    ScrollArea::both()
        .min_scrolled_height(0.0)
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Grid::new("energy_streams")
                .striped(true)
                .min_col_width(65.0)
                .show(ui, |ui| {
                    let headers = result_headings(&duty_heading);
                    let headings =
                        headers.map(|heading| ui.strong(heading).accessible_name(heading));
                    ui.ctx().accesskit_node_builder(headings[5].id, |node| {
                        node.set_description(format!(
                            "Duty in {}. Positive in the stream direction, from source to destination.",
                            units.symbol(Quantity::Duty)
                        ));
                    });
                    for (column, cell) in headings.iter().enumerate() {
                        set_cell_role(cell, Role::ColumnHeader, 0, column);
                    }
                    let mut rows = vec![finish_row(ui, 0, &headings)];
                    for (index, stream) in data.iter().enumerate() {
                        let row = index + 1;
                        let status = stream.status;
                        let item = Selection::Stream(stream.id);
                        let [name, from, to, service, profile] = &stream.labels;
                        let selected = ed.selected(item);
                        let tag = ui.selectable_label(selected, name);
                        if tag.gained_focus() || reveal_selection && ed.selection == Some(item) {
                            tag.scroll_to_me(None);
                        }
                        if tag.clicked() {
                            activated = Some(item);
                        }
                        let (glyph, label, color) = status_style(status, &theme);
                        let source = ui.label(from).accessible_name(from);
                        let destination = ui.label(to).accessible_name(to);
                        let service = ui.label(service).accessible_name(service);
                        let profile = ui.label(profile).accessible_name(profile);
                        let duty = if let Some(duty) = stream.duty {
                            let shown = units.si_to_display(Quantity::Duty, duty);
                            let text = units.table_value(shown, duty_decimals);
                            match status {
                                ItemStatus::Stale => {
                                    let text = format!("{text} (stale)");
                                    ui.label(RichText::new(&text).italics()).accessible_name(text)
                                }
                                ItemStatus::Solved | ItemStatus::Warning => {
                                    energy_value(ui, &text, stream.specified_duty)
                                }
                                _ => ui.label(&text).accessible_name(text),
                            }
                        } else {
                            ui.label("—").accessible_name("—")
                        };
                        let status_cell = ui.colored_label(color, format!("{glyph} {label}"));
                        let status_cell = if let Some(reason) = &stream.diagnostic {
                            let text = format!("{label}. {reason}");
                            status_cell.accessible_name(&text).on_hover_text(text)
                        } else {
                            status_cell.accessible_name(label)
                        };
                        let cells = [
                            tag,
                            source,
                            destination,
                            service,
                            profile,
                            duty,
                            status_cell,
                        ];
                        set_cell_role(&cells[0], Role::RowHeader, row, 0);
                        ui.ctx().accesskit_node_builder(cells[0].id, |node| {
                            node.set_selected(selected)
                        });
                        for (column, cell) in cells.iter().enumerate().skip(1) {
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
    if let Some(item) = activated {
        ed.select(Some(item));
        ui.request_repaint();
    }
}
