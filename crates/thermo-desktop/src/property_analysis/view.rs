use eframe::egui::{
    self, Align, Label, Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui,
    accesskit::{Live, Role},
    pos2, vec2,
};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_project::{PackageChoice, PreparedPackage};
use property_packages::{AminePackage, EquilibriumState};
use thermo_types::{COMPOSITION_SUM_TOLERANCE, Phase, ValidityStatus};

use super::{Condition, Draft, MAX_SAMPLES, PropertyAnalysis, Report};
use crate::app::commands::{AnalysisAction, CommandId};
use crate::component_display::ComponentDisplay;
use crate::dropdown::dropdown;
use crate::panels::{
    accessibility_bounds, composition_fraction, finish_row, interaction_source, project_section,
    set_cell_role,
};
use crate::symbols::Theme;
use crate::ui_style::{
    NUMBER_WIDTH, SECTION_SPACE, calculated_cell_text, inspector_grid, section_heading,
};
use crate::units::{Quantity, UnitDisplay, format_quantity};

impl PropertyAnalysis {
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        units: UnitDisplay,
        package: &Result<PreparedPackage, String>,
    ) {
        let theme = Theme::for_ui(ui);
        let mut submitted = false;
        let run_reason = self.command_reason(AnalysisAction::Run, Some(package));
        match package {
            Ok(package)
                if package
                    .package()
                    .supports_equilibrium_co2_partial_pressure() =>
            {
                self.show_amine(ui, units, package);
                return;
            }
            Ok(package) if package.selection().variant == PackageChoice::EosCg2021 => {
                if let Some(reason) = &run_reason {
                    ui.label(reason);
                }
            }
            Ok(package) => {
                ui.label("Calculate at fixed absolute pressure with the project's default property model. Inputs and results stay in this session.");
                if self.draft.show(
                    ui,
                    units,
                    &package.selection().components,
                    self.project_generation,
                ) {
                    self.inputs_changed();
                }
                let command = CommandId::Analysis(AnalysisAction::Run).command();
                if command
                    .button(ui, command.label, run_reason.as_deref())
                    .clicked()
                {
                    self.execute(AnalysisAction::Run, package, ui.ctx());
                    submitted = true;
                }
            }
            Err(_) => {
                if let Some(reason) = &run_reason {
                    ui.colored_label(theme.error, reason);
                }
            }
        }
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Calculating property analysis…");
            });
        }
        if let Some(error) = &self.error {
            let response = ui.colored_label(theme.error, error);
            if submitted {
                response.scroll_to_me(Some(Align::Max));
            }
        }
        if let Some(report) = &self.result {
            report.show(ui, units, self.is_current(report), &mut self.plot_quantity);
        }
    }

    fn show_amine(&mut self, ui: &mut Ui, units: UnitDisplay, prepared: &PreparedPackage) {
        let theme = Theme::for_ui(ui);
        ui.colored_label(theme.warning, "Experimental CO₂ partial-pressure screening");
        ui.label("Use apparent liquid mole fractions at nominal 30 wt% MEA on a CO₂-free water/MEA basis.");
        let roster = &prepared.selection().components;
        self.draft.set_units(units);
        let mut changed = false;
        inspector_grid(ui, ("amine_conditions", self.project_generation)).show(ui, |ui| {
            changed |= measurement_row(
                ui,
                "Temperature",
                &mut self.draft.first_temperature,
                units,
                Quantity::Temperature,
                self.draft.attempted,
            );
        });
        changed |= self.draft.composition(ui, roster, self.project_generation);
        if changed {
            self.inputs_changed();
        }
        let command = CommandId::Analysis(AnalysisAction::Estimate).command();
        if command.button(ui, command.label, None).clicked() {
            self.execute(AnalysisAction::Estimate, prepared, ui.ctx());
        }
        if let Some(error) = &self.error {
            ui.colored_label(theme.error, error);
        }
        if let Some((revision, result)) = &self.amine_result {
            let current = *revision == self.revision;
            section_heading(
                ui,
                if current {
                    "Analysis results"
                } else {
                    "Previous analysis results"
                },
            );
            ui.colored_label(theme.warning, "Experimental result");
            let estimate = result.estimate;
            let factor = units
                .decimal()
                .format(AminePackage::SCREENING_FACTOR.to_string());
            let pressure_units = units.absolute_pressure();
            let pressure = |value| {
                pressure_units.value(pressure_units.si_to_display(Quantity::Pressure, value))
            };
            let symbol = pressure_units.symbol(Quantity::Pressure);
            let mea = units.fraction_symbol("kg/kg");
            let mea = if mea == "%" { "wt%" } else { mea };
            let readings = [
                format!(
                    "Equilibrium CO₂ partial pressure · {} {symbol}",
                    pressure(estimate.pressure_pa)
                ),
                format!(
                    "{factor}× engineering screening bounds · {}–{} {symbol}",
                    pressure(estimate.screening_lower_pa),
                    pressure(estimate.screening_upper_pa)
                ),
                format!(
                    "Unloaded MEA · {} {mea} · Apparent loading · {} mol CO₂/mol MEA",
                    units.value(
                        units.si_to_display(Quantity::Fraction, result.unloaded_mea_mass_fraction)
                    ),
                    units.value(result.co2_loading_mol_per_mol)
                ),
            ];
            for reading in readings {
                let response = ui.add(
                    Label::new(calculated_text(ui, &reading, current))
                        .sense(Sense::focusable_noninteractive()),
                );
                if response.gained_focus() {
                    response.scroll_to_me(None);
                }
                theme.focus_outline(ui, &response, -2.0);
                fields::describe(
                    ui,
                    &response,
                    ValueRole::Calculated,
                    (!current).then_some(PREVIOUS_RUN),
                );
            }
        }
    }
}

impl Draft {
    fn show(
        &mut self,
        ui: &mut Ui,
        units: UnitDisplay,
        roster: &[String],
        generation: u64,
    ) -> bool {
        self.set_units(units);
        let mut changed = ui
            .horizontal_wrapped(|ui| {
                let point = ui.radio_value(&mut self.sweep, false, "Single point");
                let sweep = ui.radio_value(&mut self.sweep, true, "Temperature sweep");
                point.changed() || sweep.changed()
            })
            .inner;
        inspector_grid(ui, ("analysis_conditions", generation)).show(ui, |ui| {
            changed |= measurement_row(
                ui,
                units.pressure_label(),
                &mut self.pressure,
                units,
                Quantity::Pressure,
                self.attempted,
            );
            changed |= measurement_row(
                ui,
                if self.sweep {
                    "Start temperature"
                } else {
                    "Temperature"
                },
                &mut self.first_temperature,
                units,
                Quantity::Temperature,
                self.attempted,
            );
            if self.sweep {
                changed |= measurement_row(
                    ui,
                    "End temperature",
                    &mut self.last_temperature,
                    units,
                    Quantity::Temperature,
                    self.attempted,
                );
                let role = if self.samples_edited {
                    required_input_role(&self.samples)
                } else {
                    ValueRole::Default
                };
                let response = text_row(
                    ui,
                    &format!("Samples (2–{MAX_SAMPLES})"),
                    &mut self.samples,
                    role,
                );
                self.samples_edited |= response.changed();
                if (self.attempted || self.samples_edited)
                    && let Err(error) = self.sample_count()
                {
                    field_error(ui, &response, role, &error);
                }
                changed |= response.changed();
            }
        });
        ui.add_space(SECTION_SPACE);
        changed | self.composition(ui, roster, generation)
    }

    fn composition(&mut self, ui: &mut Ui, roster: &[String], generation: u64) -> bool {
        let units = self.units;
        let symbol = units.mole_fraction_symbol();
        let before = self.composition_snapshot();
        let mut invalid = None;
        ui.strong(format!("Mole fractions ({symbol})"));
        ui.label("Enter a value for every component, including 0 for absent components.");
        inspector_grid(ui, ("analysis_composition", generation, roster)).show(ui, |ui| {
            for (index, (id, value)) in roster.iter().zip(&mut self.fractions).enumerate() {
                let component = ComponentDisplay::new(id);
                let name = format!("{} mole fraction ({symbol})", component.name);
                let label = ui.add(Label::new(component.label()).wrap());
                let focus = !ui.is_sizing_pass() && self.reveal_fraction == Some(index);
                let show_missing_error = self.attempted || self.edited_fractions.contains(id);
                let (response, field_invalid) =
                    composition_fraction(ui, label.id, value, units, focus, show_missing_error);
                if response.changed() && self.edited_fractions.insert(id.clone()) {
                    ui.request_repaint();
                }
                response.accessible_name(name);
                if focus {
                    self.reveal_fraction = None;
                }
                if field_invalid {
                    invalid.get_or_insert(index);
                }
                if value.is_some() {
                    self.new_fractions.remove(id);
                }
                ui.end_row();
                if self.new_fractions.contains(id) {
                    ui.label("");
                    ui.weak(format!(
                        "New component. Enter a mole fraction for {}.",
                        component.name
                    ));
                    ui.end_row();
                }
            }
        });
        self.invalid_draft = invalid;
        let sum: Option<f64> = self.fractions.iter().copied().sum();
        let mut undo = false;
        ui.horizontal_wrapped(|ui| {
            let label = format!("Sum {}", units.mole_fraction_value(sum));
            let off = sum.filter(|sum| (sum - 1.0).abs() > COMPOSITION_SUM_TOLERANCE);
            if let Some(sum) = off {
                ui.colored_label(Theme::for_ui(ui).warning, format!("! {label}"));
                if invalid.is_none()
                    && sum > 0.0
                    && ui
                        .small_button("Normalize")
                        .accessible_name(format!(
                            "Normalize composition to {}",
                            units.mole_fraction_value(Some(1.0))
                        ))
                        .on_hover_text(format!(
                            "Normalize to {}",
                            units.mole_fraction_value(Some(1.0))
                        ))
                        .clicked()
                {
                    for value in &mut self.fractions {
                        *value = value.map(|si| si / sum);
                    }
                    self.review_sum = false;
                }
            } else {
                ui.label(label);
            }
            if !self.composition_history.is_empty() {
                let button = ui.small_button("Undo composition edit");
                if button.gained_focus() {
                    button.scroll_to_me(None);
                }
                Theme::for_ui(ui).focus_outline(ui, &button, -1.0);
                undo = button.clicked();
            }
        });
        if self.fractions != before.fractions
            && sum.is_some_and(|sum| (sum - 1.0).abs() <= COMPOSITION_SUM_TOLERANCE)
        {
            self.review_sum = false;
        }
        let mut changed = self.fractions != before.fractions
            || self.new_fractions != before.new_fractions
            || self.review_sum != before.review_sum;
        if changed {
            self.composition_history.push(before);
        }
        if undo {
            changed |= self.undo_composition();
        }
        if self.review_sum {
            ui.colored_label(
                Theme::for_ui(ui).warning,
                "A removed component had a nonzero mole fraction. Review the composition sum.",
            );
        }
        changed
    }
}

fn measurement_row(
    ui: &mut Ui,
    name: &str,
    condition: &mut Condition,
    units: UnitDisplay,
    quantity: Quantity,
    attempted: bool,
) -> bool {
    let role = required_input_role(&condition.measurement.text);
    let response = text_row(
        ui,
        &format!("{name} ({})", units.symbol(quantity)),
        &mut condition.measurement.text,
        role,
    );
    if response.changed() {
        condition.edited = true;
        condition.measurement.parse(units, quantity);
    }
    let (field, unit) = if quantity == Quantity::Pressure {
        ("Absolute pressure", "Pa(a)")
    } else {
        (name, "K")
    };
    if (attempted || condition.edited)
        && let Err(error) = condition.positive(field, unit)
    {
        field_error(ui, &response, role, &error);
    }
    response.changed()
}

fn required_input_role(value: &str) -> ValueRole {
    if value.trim().is_empty() {
        ValueRole::Required
    } else {
        ValueRole::Specified
    }
}

fn text_row(ui: &mut Ui, name: &str, value: &mut String, role: ValueRole) -> Response {
    let label = ui.add(Label::new(name).wrap());
    let response = ui
        .horizontal(|ui| {
            let response = fields::number_edit(
                ui,
                role,
                TextEdit::singleline(value)
                    .id_salt(name)
                    .desired_width(NUMBER_WIDTH),
            );
            if role == ValueRole::Default {
                fields::default_tag(ui);
            }
            response
        })
        .inner
        .labelled_by(label.id)
        .accessible_name(name);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    ui.end_row();
    response
}

fn field_error(ui: &mut Ui, field: &Response, role: ValueRole, error: &str) {
    ui.label("");
    let notice = ui.colored_label(Theme::for_ui(ui).error, error);
    ui.ctx()
        .accesskit_node_builder(notice.id, |node| node.set_live(Live::Polite));
    fields::describe(ui, field, role, Some(error));
    ui.end_row();
}

impl Report {
    fn show(
        &self,
        ui: &mut Ui,
        units: UnitDisplay,
        current: bool,
        plot_quantity: &mut PlotQuantity,
    ) {
        let theme = Theme::for_ui(ui);
        section_heading(
            ui,
            if current {
                "Analysis results"
            } else {
                "Previous analysis results"
            },
        );
        if !current {
            ui.colored_label(
                theme.warning,
                "These values belong to an earlier run. Run analysis again for the current inputs.",
            );
        }
        let package = self.package.selection();
        let prov = self.package.provenance();
        let temperatures = &self.input.temperatures_k;
        let requested = temperatures.len();
        let completed = self.points.len();
        let first = format_quantity(units, Quantity::Temperature, temperatures[0]);
        let range = if requested == 1 {
            first
        } else {
            let last = format_quantity(units, Quantity::Temperature, temperatures[requested - 1]);
            format!("{first} to {last}")
        };
        let pressure = format_quantity(units, Quantity::Pressure, self.input.pressure_pa);
        ui.label(format!(
            "TP flash · {} · {pressure} · {range}",
            package.variant.label()
        ));
        ui.label(format!(
            "Completed {completed} of {requested} requested points."
        ));
        if let Some(failure) = &self.failure {
            let temperature = format_quantity(units, Quantity::Temperature, failure.temperature_k);
            ui.colored_label(
                theme.error,
                format!("Stopped at point {} of {requested} ({temperature}). {} Check the package scope, composition and conditions before retrying.", completed + 1, failure.error),
            );
        }
        if self.failure.is_some() && requested > completed + 1 {
            ui.label(format!(
                "{} later points were omitted.",
                requested - completed - 1
            ));
        }
        project_section(ui, "Run inputs and provenance", |ui| {
            ui.label(format!("Model · {} ({})", prov.model, prov.model_version));
            ui.label(format!("Data · {} ({})", prov.data, prov.data_version));
            ui.label(format!("Engine · {}", prov.engine));
            ui.label(format!(
                "Interaction data · {}",
                interaction_source(package)
            ));
            let mut references = Vec::new();
            for phase in self.points.iter().flat_map(|point| &point.phases) {
                let reference = &phase.state.caloric_reference;
                if !references.contains(&reference) {
                    references.push(reference);
                    ui.label(format!(
                        "Caloric reference · {}. {}",
                        reference.identifier, reference.definition
                    ));
                }
            }
            ui.strong(format!(
                "Input mole fractions ({})",
                units.mole_fraction_symbol()
            ));
            for (id, fraction) in package.components.iter().zip(&self.input.fractions) {
                ui.label(format!(
                    "{} · {}",
                    ComponentDisplay::new(id).label(),
                    units.value(units.si_to_display(Quantity::Fraction, *fraction))
                ));
            }
        });
        if self.points.is_empty() {
            return;
        }
        self.diagnostics(ui, &theme);
        if self.points.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                if let Some(selected) = dropdown(
                    ui,
                    "analysis_plot_quantity",
                    "Plot quantity",
                    *plot_quantity,
                    PlotQuantity::label,
                    [PlotQuantity::Enthalpy, PlotQuantity::VaporFraction]
                        .into_iter()
                        .map(|quantity| (quantity, None)),
                ) {
                    *plot_quantity = selected;
                }
            });
            chart(ui, &self.points, *plot_quantity, units, &theme, current);
        }
        if self
            .points
            .iter()
            .any(|point| point.vapor_fraction().is_none())
        {
            ui.label("Vapor mole fraction is unavailable for supercritical states.");
        }
        results_table(ui, &self.points, units, &theme, current);
    }

    fn diagnostics(&self, ui: &mut Ui, theme: &Theme) {
        let mut extrapolated = 0;
        let mut unassessed = 0;
        let mut diagnostics = Vec::new();
        for point in &self.points {
            let has_validity = |validity| {
                point
                    .phases
                    .iter()
                    .any(|phase| phase.state.validity == validity)
            };
            extrapolated += usize::from(has_validity(ValidityStatus::Extrapolated));
            unassessed += usize::from(has_validity(ValidityStatus::Unassessed));
            for diagnostic in &point.diagnostics {
                if !diagnostics.contains(&diagnostic) {
                    diagnostics.push(diagnostic);
                }
            }
        }
        if extrapolated > 0 {
            ui.colored_label(
                theme.warning,
                format!("{extrapolated} point(s) include extrapolated properties."),
            );
        }
        if unassessed > 0 {
            ui.colored_label(
                theme.warning,
                format!("{unassessed} point(s) include properties with unassessed validity."),
            );
        }
        if !diagnostics.is_empty() {
            let title = format!("Package diagnostics ({})", diagnostics.len());
            project_section(ui, &title, |ui| {
                for diagnostic in diagnostics {
                    ui.label(format!("{} · {}", diagnostic.code, diagnostic.message));
                }
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum PlotQuantity {
    #[default]
    Enthalpy,
    VaporFraction,
}

impl PlotQuantity {
    fn label(self) -> &'static str {
        match self {
            Self::Enthalpy => "Molar enthalpy",
            Self::VaporFraction => "Vapor mole fraction",
        }
    }

    fn symbol(self, units: UnitDisplay) -> &'static str {
        match self {
            Self::Enthalpy => units.symbol(Quantity::MolarEnthalpy),
            Self::VaporFraction => units.mole_fraction_symbol(),
        }
    }

    fn displayed(self, point: &EquilibriumState, units: UnitDisplay) -> Option<f64> {
        match self {
            Self::Enthalpy => Some(units.si_to_display(Quantity::MolarEnthalpy, point.enthalpy())),
            Self::VaporFraction => point
                .vapor_fraction()
                .map(|value| units.si_to_display(Quantity::Fraction, value)),
        }
    }
}

fn chart(
    ui: &mut Ui,
    points: &[EquilibriumState],
    quantity: PlotQuantity,
    units: UnitDisplay,
    theme: &Theme,
    current: bool,
) {
    if !current {
        ui.strong("Previous-run chart");
    }
    let values: Vec<_> = points
        .iter()
        .map(|point| quantity.displayed(point, units))
        .collect();
    let mut available = values.iter().flatten().copied();
    let Some(first) = available.next() else {
        ui.label(
            "No vapor mole fractions are available to plot. See the table for phase and enthalpy.",
        );
        return;
    };
    let (low, high) = available.fold((first, first), |(lo, hi), value| {
        (lo.min(value), hi.max(value))
    });
    let x =
        |point: &EquilibriumState| units.si_to_display(Quantity::Temperature, point.temperature_k);
    let x0 = x(&points[0]);
    let x1 = x(&points[points.len() - 1]);
    let unit = quantity.symbol(units);
    let y_range = format!(
        "{} · {} to {} {unit}",
        quantity.label(),
        units.value(low),
        units.value(high)
    );
    let x_range = format!(
        "Temperature · {} to {} {}",
        units.value(x0),
        units.value(x1),
        units.symbol(Quantity::Temperature)
    );
    ui.label(calculated_text(ui, &y_range, current));
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width().min(560.0), 120.0), Sense::hover());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(Role::Image);
        node.set_label(format!(
            "{}{y_range} vs {x_range}. Values are in the analysis results table.",
            result_status(current)
        ));
    });
    let painter = ui.painter_at(rect);
    let ink = if current { theme.select } else { theme.muted };
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme.muted), StrokeKind::Inside);
    let interior = rect.shrink(5.0);
    let proportion = |value, min, max| {
        if min == max {
            0.5
        } else {
            ((value - min) / (max - min)) as f32
        }
    };
    let mut previous = None;
    for (point, value) in points.iter().zip(values) {
        let position = value.map(|value| {
            pos2(
                interior.left() + proportion(x(point), x0, x1) * interior.width(),
                interior.bottom() - proportion(value, low, high) * interior.height(),
            )
        });
        if let Some(position) = position {
            if let Some(last) = previous {
                painter.line_segment([last, position], Stroke::new(1.5, ink));
            }
            painter.circle_filled(position, 2.5, ink);
        }
        // Missing fractions break the line rather than interpolating a gap.
        previous = position;
    }
    ui.label(calculated_text(ui, &x_range, current));
}

const PREVIOUS_RUN: &str = "Previous run. Recalculation needed.";

fn result_status(current: bool) -> &'static str {
    if current {
        ""
    } else {
        "Previous run. Recalculation needed. "
    }
}

fn result_text(text: &str, current: bool) -> RichText {
    let text = RichText::new(text);
    if current { text } else { text.italics() }
}

fn calculated_text(ui: &Ui, text: &str, current: bool) -> RichText {
    result_text(text, current).color(Theme::for_ui(ui).value_colors(ValueRole::Calculated).ink)
}

fn results_table(
    ui: &mut Ui,
    points: &[EquilibriumState],
    units: UnitDisplay,
    theme: &Theme,
    current: bool,
) {
    if !current {
        ui.strong("Previous-run table");
    }
    let temperature_unit = units.symbol(Quantity::Temperature);
    let vapor = PlotQuantity::VaporFraction;
    let enthalpy = PlotQuantity::Enthalpy;
    let t =
        |point: &EquilibriumState| units.si_to_display(Quantity::Temperature, point.temperature_k);
    let t_decimals = units.table_decimals(points.iter().map(t));
    let v_decimals = units.table_decimals(
        points
            .iter()
            .filter_map(|point| vapor.displayed(point, units)),
    );
    let h_decimals = units.table_decimals(
        points
            .iter()
            .filter_map(|point| enthalpy.displayed(point, units)),
    );
    let grid = egui::Grid::new("analysis_results")
        .striped(true)
        .max_col_width((ui.available_width() / 4.0 - 8.0).max(64.0));
    grid.show(ui, |ui| {
        let headers = [
            format!("Temperature ({temperature_unit})"),
            "Phase".into(),
            format!("Vapor mole fraction ({})", vapor.symbol(units)),
            format!("Molar enthalpy ({})", enthalpy.symbol(units)),
        ]
        .map(|title| {
            ui.add(Label::new(RichText::new(&title).strong()).wrap())
                .accessible_name(title)
        });
        for (col, header) in headers.iter().enumerate() {
            set_cell_role(header, Role::ColumnHeader, 0, col);
        }
        let mut rows = vec![finish_row(ui, 0, &headers)];
        for (index, point) in points.iter().enumerate() {
            let temperature = units.table_value(t(point), t_decimals);
            let phase = point
                .phases
                .iter()
                .map(|p| match p.phase {
                    Phase::Vapor => "Vapor",
                    Phase::Liquid => "Liquid",
                    Phase::Supercritical => "Supercritical",
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let fraction = vapor
                .displayed(point, units)
                .map_or_else(|| "Unavailable".into(), |value| units.table_value(value, v_decimals));
            let h = units.table_value(units.si_to_display(Quantity::MolarEnthalpy, point.enthalpy()), h_decimals);
            let heading = ui
                .add(
                    Label::new(calculated_cell_text(ui, &temperature, !current))
                        .sense(Sense::focusable_noninteractive()),
                )
                .accessible_name(format!("Temperature {temperature} {temperature_unit}"));
            if heading.gained_focus() {
                heading.scroll_to_me(None);
            }
            theme.focus_outline(ui, &heading, -2.0);
            let fraction_readout = if point.vapor_fraction().is_some() {
                format!("{fraction} {}", vapor.symbol(units))
            } else {
                fraction.clone()
            };
            ui.ctx().accesskit_node_builder(heading.id, |node| {
                node.set_description(format!(
                    "{}Phase {phase}. Vapor mole fraction {fraction_readout}. Molar enthalpy {h} {}.",
                    result_status(current),
                    enthalpy.symbol(units)
                ));
            });
            let cells = [
                heading,
                ui.label(phase),
                ui.label(calculated_cell_text(ui, &fraction, !current)).accessible_name(fraction_readout),
                ui.label(calculated_cell_text(ui, &h, !current))
                    .accessible_name(format!("{h} {}", enthalpy.symbol(units))),
            ];
            let row = index + 1;
            for (column, cell) in cells.iter().enumerate() {
                set_cell_role(
                    cell,
                    if column == 0 {
                        Role::RowHeader
                    } else {
                        Role::Cell
                    },
                    row,
                    column,
                );
                ui.ctx().accesskit_node_builder(cell.id, |node| {
                    node.set_labelled_by(vec![headers[column].id.accesskit_id()]);
                    if !current && column != 0 { node.set_description(PREVIOUS_RUN); }
                });
            }
            rows.push(finish_row(ui, row, &cells));
        }
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::Table);
            node.set_label(if current { "Property analysis results" } else { "Previous property analysis results" });
            node.set_bounds(accessibility_bounds(ui.min_rect()));
            node.set_row_count(rows.len());
            node.set_column_count(headers.len());
            node.set_children(rows);
        });
    });
}
