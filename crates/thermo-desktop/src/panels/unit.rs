//! Unit properties view: tag, specification, feed composition, connections
//! and results.

use eframe::egui::{self, RichText, Ui, accesskit::Live, style::ScrollAnimation};
use flowsheet_core::units::heat_transport::{
    AirCoolerThermal, ExchangerPassDirection, ExchangerPassThermal,
};
use flowsheet_core::units::simple_logical::{AdjustSpec, BalanceSpec, CalculatorSpec, SetSpec};
use flowsheet_core::units::{HeatTransportSpec, SimpleLogicalSpec};
use flowsheet_core::{
    ExchangerSpec, PortDirection, PortMedium, PortRef, SpecProblem, Unit, UnitId, UnitKind,
    UnitSpec,
};
use flowsheet_project::{Currency, Fingerprints, ReactionResult};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use super::inspector::{Section, Sections};
use super::messages::Message;
use super::presentation::{ReactorTable, ReactorTables, StreamProperty};
use super::reaction::chemistry_form;
use super::spec::{
    FieldLookup, adjustable_quantity, columns, difference_quantity, measurement_quantity,
    spec_form, spreadsheet, user_unit,
};
use super::{
    ProjectAction, numeric_readout, result_value, result_warning, stale_notice, status_style,
};
use crate::editor::{Editor, ItemStatus, Selection, edit_field};
use crate::symbols::Theme;
use crate::ui_style::{self, inspector_grid, section_heading};
use crate::units::{Quantity, UnitDisplay, format_quantity, format_residual};

const SPECIFICATIONS: Section = Section::new("specifications", "Specifications");
const CONNECTIONS: Section = Section::new("connections", "Connections");
const RESULTS: Section = Section::new("results", "Results");
const REACTIONS: Section = Section::new("reactions", "Reactions");
const KINETICS: Section = Section::new("kinetics", "Kinetics");
const YIELDS: Section = Section::new("yields", "Mass yields");
const INERTS: Section = Section::new("inerts", "Inert components");

fn chemistry_section(spec: &UnitSpec) -> Option<Section> {
    match spec {
        UnitSpec::ConversionReactor { .. } | UnitSpec::EquilibriumReactor { .. } => Some(REACTIONS),
        UnitSpec::Cstr { .. } | UnitSpec::PlugFlow { .. } | UnitSpec::Batch { .. } => {
            Some(KINETICS)
        }
        UnitSpec::YieldReactor { .. } => Some(YIELDS),
        UnitSpec::GibbsReactor { .. } => Some(INERTS),
        _ => None,
    }
}

pub(super) fn section_list(spec: &UnitSpec) -> Vec<Section> {
    let extra: Vec<_> = match spec {
        UnitSpec::Columns(spec) => columns::section_list(spec).to_vec(),
        _ => chemistry_section(spec).into_iter().collect(),
    };
    if extra.is_empty() && !matches!(spec, UnitSpec::Columns(_)) {
        return extra;
    }
    let mut sections = vec![SPECIFICATIONS];
    sections.extend(extra);
    sections.extend([CONNECTIONS, RESULTS]);
    sections
}

pub(super) struct UnitInspector {
    pub(super) unit: Unit,
    pub(super) status: ItemStatus,
    pub(super) fingerprints: Fingerprints,
    pub(super) sections: Sections,
}

pub(super) fn unit_properties(
    ui: &mut Ui,
    ed: &mut Editor,
    inspector: &UnitInspector,
    activated: Option<&Message>,
    notice: &mut Option<Message>,
) -> Option<ProjectAction> {
    let UnitInspector {
        unit,
        status,
        fingerprints,
        sections,
    } = inspector;
    let id = unit.id;
    let theme = Theme::for_ui(ui);

    if unit.kind == UnitKind::Spreadsheet {
        section_heading(ui, "Worksheet");
        diagnostic_notice(ui, activated, notice);
        ui.push_id(("spreadsheet", id), |ui| spreadsheet::panel(ui, ed, id));
        return None;
    }
    let mut spec = unit.spec.clone();
    let mut selected_link = None;
    let u = ed.display();
    let components = ed
        .package
        .as_ref()
        .map_or(&[][..], |p| p.components.as_slice());
    let pending = ui.make_persistent_id(("inspector_diagnostic_field", id));
    let follow_up = ui.data_mut(|data| data.remove_temp::<&'static str>(pending));
    let field = follow_up.or_else(|| activated.and_then(|message| message.field));
    if let Some(field) = field
        && !ed.fs.units().any(|writer| {
            SetSpec::writes(writer)
                .any(|(_, target)| target.unit == id && target.field.label() == field)
        })
    {
        FieldLookup::begin(ui, field, follow_up.is_none());
    }
    if !matches!(spec, UnitSpec::Product | UnitSpec::EnergySink) {
        sections.show(ui, SPECIFICATIONS, true, |ui| {
            if let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(spec)) = &mut spec {
                ui.push_id(("user_unit", id), |ui| user_unit::form(ui, spec, &ed.fs));
            } else {
                let grid = if ui.clip_rect().width() < ui_style::NARROW_INSPECTOR_WIDTH {
                    inspector_grid(ui, ("spec", id))
                } else {
                    egui::Grid::new(("spec", id)).num_columns(2)
                };
                grid.show(ui, |ui| {
                    spec_form(ui, unit.kind, &mut spec, u, ed.package.as_ref(), &ed.fs);
                    for writer in ed.fs.units() {
                        for (_, target) in
                            SetSpec::writes(writer).filter(|(_, target)| target.unit == id)
                        {
                            ui.label(format!("Linked {}", target.field.label()));
                            if ui.link(&writer.name).clicked() {
                                selected_link = Some(Selection::Unit(writer.id));
                            }
                            ui.end_row();
                        }
                    }
                });
                if let UnitSpec::ParticleFeed(feed) = &mut spec {
                    super::spec::particles::populations(ui, feed, u, components);
                }
            }
        });
    }
    if let Some(section) = chemistry_section(&spec) {
        let catalog_supported = ed.package.as_ref().is_some_and(|p| {
            p.variant.uses_kij() || p.variant == flowsheet_project::PackageChoice::NrtlIdealGas
        });
        sections.show(ui, section, true, |ui| {
            chemistry_form(ui, &mut spec, components, u, catalog_supported);
        });
    }
    if let UnitSpec::Columns(spec) = &mut spec {
        columns::extra_form(ui, sections, spec, u, components);
    }
    let lookup = FieldLookup::finish(ui);
    let target = lookup.as_ref().and_then(FieldLookup::target);
    if lookup.is_some_and(|lookup| lookup.probed) {
        // The probe visited closed sections to find the matching control. Lay
        // the form out again with only the target section opened before focusing.
        if let Some((_, _, section)) = target {
            if let Some(section) = section {
                Section::open(ui, section);
            }
            if let Some(field) = field {
                ui.data_mut(|data| data.insert_temp(pending, field));
            }
        } else {
            diagnostic_notice(ui, activated, notice);
        }
        ui.ctx()
            .request_discard("Lay out inspector after finding diagnostic field");
        ui.request_repaint();
    } else if let Some((field, rect, _)) = target {
        ui.scroll_to_rect_animation(rect, None, ScrollAnimation::none());
        // The key that activated the message must never reach the new editor.
        ui.memory_mut(|mem| mem.request_focus(field));
        ui.request_repaint();
    } else {
        diagnostic_notice(ui, activated, notice);
    }
    let issues = spec.issues();
    if let Some(s) = BalanceSpec::of(&spec).filter(|s| !matches!(s, BalanceSpec::Legacy))
        && let Some(message) = s.reference_error(&ed.fs)
    {
        ui.colored_label(theme.error, message);
    }
    if let Err(e) = ed.set_spec(id, spec, edit_field(ui.ctx())) {
        // For example fewer column feeds while the last one is connected.
        ed.status = Some(format!("Specification not changed: {e}."));
    }
    for issue in issues {
        if issue.problem != SpecProblem::Missing {
            ui.colored_label(
                theme.warning,
                format!("! {} {}", issue.field, issue.problem),
            );
        }
    }
    if ed
        .fs
        .unit(id)
        .is_some_and(|unit| unit.spec.requires_carrier_composition())
    {
        feed_composition(ui, ed, id);
    }

    let mut action = None;
    let updated = ed.fs.unit(id).unwrap_or(unit);
    let ports = updated.ports();
    if !ports.is_empty() && !matches!(unit.kind, UnitKind::Set | UnitKind::Adjust) {
        sections.show(ui, CONNECTIONS, false, |ui| {
            inspector_grid(ui, ("ports", id)).show(ui, |ui| {
                for (i, port) in ports.iter().enumerate() {
                    let label = match port.medium {
                        PortMedium::Material => port.label(),
                        PortMedium::Energy => format!("{port} (energy)"),
                    };
                    ui.label(label);
                    let endpoint = PortRef::new(id, i);
                    match ed.fs.stream_at(endpoint) {
                        Some(s) => {
                            let sid = s.id;
                            if ui.link(s.name.clone()).clicked() {
                                selected_link = Some(Selection::Stream(sid));
                            }
                        }
                        None if port.medium == PortMedium::Energy => {
                            let label = if updated.spec.requires_connection(port) {
                                "Required · connect energy…"
                            } else {
                                "Optional · connect energy…"
                            };
                            let response =
                                ui.link(label).accessible_name(format!("{port}: {label}"));
                            theme.focus_outline(ui, &response, -1.0);
                            if response.clicked() {
                                action = Some(ProjectAction::ConnectEnergy(
                                    response.id,
                                    endpoint,
                                    port.direction,
                                ));
                            }
                        }
                        None if port.optional => {
                            ui.label(RichText::new("optional, not connected").weak());
                        }
                        None => {
                            ui.label(RichText::new("not connected").color(theme.warning));
                        }
                    }
                    ui.end_row();
                }
            });
        });
    }

    if let Some(calculator) = CalculatorSpec::of(&unit.spec) {
        spreadsheet::show_values(ui, ed, id, &calculator.sheet);
    } else {
        sections.show(ui, RESULTS, false, |ui| {
            unit_results(ui, ed, id, *status, fingerprints);
            if unit.kind == UnitKind::Product
                && let Some(inlet) = ed.fs.stream_at(PortRef::new(id, 0))
                && let Some((status, result)) =
                    super::presentation::stream_result(ed, inlet.id, fingerprints)
                && !result.particle_populations.is_empty()
            {
                let stale = status == ItemStatus::Stale;
                let u = ed.display();
                ui.label("Product mass flow");
                result_value(
                    ui,
                    format_quantity(u, Quantity::MassFlow, result.mass_flow_kg_s),
                    stale,
                );
                super::stream::particle_results(ui, result, u, stale);
            }
        });
    }
    ui.add_space(12.0);
    if let Some(item) = selected_link {
        ed.select(Some(item));
    }
    action
}

fn diagnostic_notice(ui: &mut Ui, activated: Option<&Message>, notice: &mut Option<Message>) {
    if let Some(message) = activated {
        *notice = Some(message.clone());
    }
    if let Some(message) = notice {
        let (_, _, color) = status_style(message.status, &Theme::for_ui(ui));
        let response = ui.add(egui::Label::new(RichText::new(&message.text).color(color)).wrap());
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
        if activated.is_some() {
            response.scroll_to_me_animation(None, ScrollAnimation::none());
        }
    }
}

fn feed_composition(ui: &mut Ui, ed: &mut Editor, id: UnitId) {
    section_heading(ui, "Composition (mole fractions)");
    let Some(package) = ed.package.clone() else {
        ui.label(
            RichText::new("Create a project to choose components first (File > New project).")
                .small()
                .weak(),
        );
        return;
    };
    let theme = Theme::for_ui(ui);
    let n = package.components.len();
    if n == 0 {
        ui.colored_label(
            theme.warning,
            "! The property package has no components; create a project with at least one component.",
        );
        return;
    }
    let Some(mut x) = ed.feeds.get(&id).cloned() else {
        ui.horizontal(|ui| {
            ui.label(RichText::new("required").italics().color(theme.warning));
            if ui
                .small_button("Enter composition")
                .on_hover_text("Start from equal mole fractions")
                .clicked()
            {
                ed.set_feed(id, equal_fractions(n), None);
            }
        });
        return;
    };
    egui::Grid::new(("composition", id))
        .num_columns(2)
        .show(ui, |ui| {
            for (name, value) in package.components.iter().zip(x.iter_mut()) {
                let label = ui.label(name);
                ui.add(
                    crate::units::decimal_drag(ui, value)
                        .range(0.0..=1.0)
                        .clamp_existing_to_range(false)
                        .speed(0.001)
                        .max_decimals(10),
                )
                .labelled_by(label.id);
                ui.end_row();
            }
        });
    let sum: f64 = x.iter().sum();
    ui.horizontal(|ui| {
        let off = (sum - 1.0).abs() > COMPOSITION_SUM_TOLERANCE;
        let text = format!(
            "Sum {}",
            ed.display().decimal().format(format!("{sum:.10}"))
        );
        if off {
            ui.colored_label(theme.warning, format!("! {text}"));
            if sum > 0.0 && ui.small_button("Normalize").clicked() {
                for v in x.iter_mut() {
                    *v /= sum;
                }
            }
        } else {
            ui.label(RichText::new(text).weak());
        }
    });
    ed.set_feed(id, x, edit_field(ui.ctx()));
}

fn quantity_readout(ui: &mut Ui, units: UnitDisplay, q: Quantity, si: f64, stale: bool) {
    let value = units.si_to_display(q, si);
    let symbol = units.symbol(q);
    let response = numeric_readout(ui, units.value(value), symbol, stale);
    if value.is_finite() {
        let full = format!("{} {symbol}", units.decimal().format(format!("{value:?}")));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            if stale {
                node.set_description(format!("Stale. {full}"));
            } else {
                node.set_description(&full);
            }
        });
        response.on_hover_text(full);
    }
}

fn unit_results(ui: &mut Ui, ed: &mut Editor, id: UnitId, status: ItemStatus, fps: &Fingerprints) {
    let theme = Theme::for_ui(ui);
    let u = ed.display();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if status == ItemStatus::Failed
            && let Some(f) = &ed.failure
        {
            ui.colored_label(theme.error, format!("✖ {}", f.message));
            ui.label(
                RichText::new("No values are shown for a failed calculation.")
                    .small()
                    .weak(),
            );
            return;
        }
        let stale = status == ItemStatus::Stale;
        if stale
            || ed.results.as_ref().is_some_and(|results| {
                results.unit_currency(id, fps) == Currency::Stale
                    || (matches!(status, ItemStatus::Solved | ItemStatus::Warning)
                        && ed.fs.unit(id).is_some_and(|unit| {
                            unit.ports().iter().enumerate().any(|(i, port)| {
                                (port.medium == PortMedium::Energy || port.direction == PortDirection::Outlet)
                                    && ed.fs.stream_at(PortRef::new(id, i)).is_some_and(|stream| {
                                        ed.stream_status(stream.id, fps) == Some(ItemStatus::Stale)
                                    })
                            })
                        }))
            })
        {
            stale_notice(ui, ed);
        }
        let unit = ed.fs.unit(id);
        let kind = unit.map(|x| x.kind);
        let result = ed.result_values().and_then(|r| r.units.get(&id));
        let Some(r) = result.filter(|_| {
            matches!(
                status,
                ItemStatus::Solved | ItemStatus::Warning | ItemStatus::Stale
            )
        }) else {
            if status == ItemStatus::Stale {
                ui.label("Solve again to calculate values for the updated components.");
            } else {
                ui.label(RichText::new("Not solved — no values.").weak());
            }
            return;
        };
        if let Some(p) = &r.provenance {
            result_value(ui, format!("Model {} ({})", p.model, p.model_version), stale);
        }
        if let Some(looping) = r.calcium_looping {
            inspector_grid(ui, ("calcium_looping_results", id)).show(ui, |ui| {
                for (label, value, quantity) in [
                    ("Carbonation extent", looping.carbonation_mol_s, Quantity::MolarFlow),
                    ("Calcination extent", looping.regeneration_mol_s, Quantity::MolarFlow),
                    ("Sulfation extent", looping.sulfation_mol_s, Quantity::MolarFlow),
                    ("Fresh CaO", looping.makeup_cao_mol_s, Quantity::MolarFlow),
                    ("Recycle CaO", looping.recycle_mol_s[0], Quantity::MolarFlow),
                    ("Recycle CaCO₃", looping.recycle_mol_s[1], Quantity::MolarFlow),
                    ("Recycle CaSO₄", looping.recycle_mol_s[2], Quantity::MolarFlow),
                    ("Purge CaO", looping.purge_mol_s[0], Quantity::MolarFlow),
                    ("Purge CaCO₃", looping.purge_mol_s[1], Quantity::MolarFlow),
                    ("Purge CaSO₄", looping.purge_mol_s[2], Quantity::MolarFlow),
                    ("Carbonator duty", looping.carbonator_duty_w, Quantity::Duty),
                    ("Calciner duty", looping.calciner_duty_w, Quantity::Duty),
                    ("Gas cooling duty", looping.gas_cooling_duty_w, Quantity::Duty),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, quantity, value, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(separation) = &r.solids_separation {
            let wet = separation.wet_collection.as_ref();
            if let Some(collection) = wet.map(|r| &r.gas).or(separation.dry_collection.as_ref()) {
                ui.strong(if wet.is_some() { "Wet gas collection" } else { "Dry gas collection" });
                inspector_grid(ui, ("dry_collection", id)).show(ui, |ui| {
                    for (label, value, quantity) in [
                        ("Gas pressure drop", Some(collection.pressure_drop_pa), Quantity::PressureDrop),
                        ("Inlet gas velocity", collection.inlet_velocity_m_s, Quantity::Velocity),
                        ("Inlet dust concentration", Some(collection.inlet_dust_kg_m3), Quantity::DustConcentration),
                        ("Outlet fines flow", Some(collection.outlet_fines_kg_s), Quantity::MassFlow),
                        ("Outlet fines concentration", Some(collection.outlet_fines_kg_m3), Quantity::DustConcentration),
                    ] {
                        if let Some(value) = value {
                            ui.label(label);
                            quantity_readout(ui, u, quantity, value, stale);
                            ui.end_row();
                        }
                    }
                    if let Some(wet) = wet {
                        for (label, flow) in [
                            ("Water evaporated", wet.water_evaporated_kg_s),
                            ("Stack liquor mist", wet.liquor_mist_kg_s),
                            ("Slurry liquor", wet.slurry_liquor_kg_s),
                        ] {
                            ui.label(label);
                            quantity_readout(ui, u, Quantity::MassFlow, flow, stale);
                            ui.end_row();
                        }
                    }
                    for (population, by_constituent) in &collection.capture_by_bin {
                        for (constituent, grades) in by_constituent {
                            for (bin, &fraction) in grades.iter().enumerate() {
                                ui.label(format!("{population} · {constituent} · bin {} capture", bin + 1));
                                quantity_readout(ui, u, Quantity::Fraction, fraction, stale);
                                ui.end_row();
                            }
                        }
                    }
                });
            }
            let recovered = match kind {
                Some(UnitKind::Screen) => "oversize",
                Some(UnitKind::Hydrocyclone) => "underflow",
                Some(UnitKind::RotaryFilter) => "cake",
                Some(UnitKind::VenturiScrubber) => "slurry",
                _ => "solids outlet",
            };
            ui.label(format!("Dry mass recovery to {recovered}"));
            inspector_grid(ui, ("solids_recovery", id)).show(ui, |ui| {
                for (label, fraction) in [("Overall", separation.dry_recovery_fraction)]
                    .into_iter()
                    .chain(
                        separation
                            .constituent_recovery_fractions
                            .iter()
                            .map(|(name, fraction)| (name.as_str(), *fraction)),
                    )
                {
                    ui.label(label);
                    if let Some(fraction) = fraction {
                        quantity_readout(ui, u, Quantity::Fraction, fraction, stale);
                    } else {
                        result_value(ui, "Undefined at zero feed dry mass", stale);
                    }
                    ui.end_row();
                }
            });
            let labels: &[(usize, &str)] = match kind {
                Some(UnitKind::Screen) => &[(0, "Feed"), (1, "Oversize"), (2, "Undersize")],
                Some(UnitKind::Hydrocyclone) => &[(0, "Feed"), (1, "Overflow"), (2, "Underflow")],
                Some(UnitKind::RotaryFilter) => &[(0, "Feed"), (1, "Filtrate"), (2, "Cake")],
                Some(UnitKind::Centrifuge) => &[(0, "Feed"), (1, "Centrate"), (2, "Solids outlet")],
                Some(UnitKind::VenturiScrubber) => &[(0, "Gas inlet"), (2, "Gas outlet"), (3, "Slurry")],
                _ if separation.dry_collection.is_some() => &[(0, "Feed"), (1, "Gas outlet"), (2, "Solids outlet")],
                _ => &[(0, "Feed"), (1, "Fluid outlet"), (2, "Solids outlet")],
            };
            for &(port, label) in labels {
                if let Some(stream) = ed.fs.stream_at(PortRef::new(id, port))
                    && let Some(result) = ed.result_values().and_then(|r| r.streams.get(&stream.id))
                {
                    ui.push_id(("solids_distribution", port), |ui| {
                        ui.strong(label);
                        if result.particle_populations.is_empty() {
                            result_value(ui, "No particle populations", stale);
                        } else {
                            super::stream::particle_results(ui, result, u, stale);
                        }
                    });
                }
            }
        }
        if let Some(stage) = r.calcium_stage {
            inspector_grid(ui, ("calcium_stage_results", id)).show(ui, |ui| {
                if kind == Some(UnitKind::Carbonator) {
                    for (label, value) in [
                        ("Carbonation extent", stage.carbonation_mol_s),
                        ("Sulfation extent", stage.sulfation_mol_s),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::MolarFlow, value, stale);
                        ui.end_row();
                    }
                } else {
                    ui.label("Calcination extent");
                    quantity_readout(ui, u, Quantity::MolarFlow, stage.regeneration_mol_s, stale);
                    ui.end_row();
                }
                for (label, value) in [
                    ("Vessel duty", stage.vessel_duty_w),
                    ("Gas conditioning duty", stage.gas_conditioning_duty_w),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, Quantity::Duty, value, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(solution) = r.balance_solve {
            inspector_grid(ui, ("balance_solve_results", id)).show(ui, |ui| {
                for (label, value) in [
                    ("Solved feed molar flow", solution.input_mol_s),
                    ("Total molar flow residual", solution.residual_mol_s),
                ] {
                    ui.label(label);
                    quantity_readout(ui, u, Quantity::MolarFlow, value, stale);
                    ui.end_row();
                }
                ui.label("Flowsheet trials");
                numeric_readout(ui, solution.evaluations.to_string(), "", stale);
                ui.end_row();
            });
            return;
        }
        if let Some(adjust) = r.adjust {
            let spec = unit.and_then(|unit| AdjustSpec::of(&unit.spec)).filter(|_| !stale);
            let input = spec.and_then(|s| s.adjustable).map(|t| adjustable_quantity(t.field));
            let measurement = spec.and_then(|s| s.measurement).and_then(measurement_quantity);
            inspector_grid(ui, ("adjust_results", id)).show(ui, |ui| {
                for (label, value, q) in [
                    ("Adjusted input", adjust.input, input),
                    ("Measured value", adjust.measured, measurement),
                    ("Setpoint residual", adjust.residual, measurement.map(difference_quantity)),
                ] {
                    ui.label(label);
                    if let Some(q) = q {
                        quantity_readout(ui, u, q, value, stale);
                    } else {
                        numeric_readout(ui, format!("{value:.8e}"), "SI", stale);
                    }
                    ui.end_row();
                }
                ui.label("Flowsheet trials");
                numeric_readout(ui, adjust.evaluations.to_string(), "", stale);
                ui.end_row();
            });
            return;
        }
        inspector_grid(ui, ("unit_results", id)).show(ui, |ui| {
                let stream = |port| {
                    let connected = ed.fs.stream_at(PortRef::new(id, port))?;
                    ed.result_values()?.streams.get(&connected.id)
                };
                let temperature = |port| Some(stream(port)?.state.as_ref()?.temperature_k);
                if kind == Some(UnitKind::PipeSegment)
                    && let (Some(inlet), Some(outlet)) = (stream(0), stream(1))
                    && let (Some(inlet), Some(outlet)) = (&inlet.state, &outlet.state)
                {
                    ui.label("Net pressure drop (inlet − outlet)");
                    quantity_readout(ui, u, Quantity::PressureDrop, inlet.pressure_pa - outlet.pressure_pa, stale);
                    ui.end_row();
                }
                if matches!(
                    kind,
                    Some(
                        UnitKind::Heater
                            | UnitKind::Cooler
                            | UnitKind::Separator
                            | UnitKind::ConversionReactor
                            | UnitKind::YieldReactor
                            | UnitKind::EquilibriumReactor
                            | UnitKind::GibbsReactor
                            | UnitKind::Cstr
                            | UnitKind::PlugFlowReactor
                            | UnitKind::BatchReactor
                            | UnitKind::Tank
                            | UnitKind::AirCooler
                            | UnitKind::FiredHeater
                            | UnitKind::CalciumLooping
                            | UnitKind::Carbonator
                            | UnitKind::Calciner
                            | UnitKind::Dryer
                    )
                ) {
                    ui.label(if kind == Some(UnitKind::AirCooler) {
                        "Process duty (+ into fluid)"
                    } else {
                        "Duty (+ into unit)"
                    });
                    quantity_readout(ui, u, Quantity::Duty, r.duty_w, stale);
                    ui.end_row();
                }
                if let Some(reaction) = &r.reaction {
                    // Formation basis at 298.15 K: negative when exothermic.
                    ui.label("Standard heat of reaction")
                        .on_hover_text("Sum of generation × ideal-gas formation enthalpy at 298.15 K; negative when exothermic");
                    quantity_readout(ui, u, Quantity::Duty, reaction.standard_reaction_enthalpy_w, stale);
                    ui.end_row();
                }
                if let Some(m) = &r.rotating {
                    rotating_rows(ui, u, stale, m);
                }
                if let Some(relief) = &r.relief_valve {
                    ui.label(if relief.subcritical {
                        "Ideal subcritical throat area"
                    } else {
                        "Ideal sonic throat area"
                    });
                    numeric_readout(ui, format!("{:.6e}", relief.ideal_throat_area_m2), "m²", stale);
                    ui.end_row();
                    ui.label("Ideal choking limit (back pressure)");
                    quantity_readout(ui, u, Quantity::Pressure, relief.critical_back_pressure_pa, stale);
                    ui.end_row();
                }
                // These quantities combine the solved duty with the current specification.
                if !stale
                    && let Some(UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(s))) =
                        unit.map(|x| &x.spec)
                    && let Ok(air) = s.air_operating_point()
                    && let Some(t) = air.air_outlet_temperature_k(r.duty_w)
                {
                    ui.label("Air discharge temperature");
                    quantity_readout(ui, u, Quantity::Temperature, t, false);
                    ui.end_row();
                    if matches!(
                        s.thermal,
                        AirCoolerThermal::HotEndApproach(_)
                            | AirCoolerThermal::ColdEndApproach(_)
                            | AirCoolerThermal::Ua(_)
                    )
                        && let Some(pre_fan) = air.pre_fan_air_outlet_temperature_k(r.duty_w)
                    {
                        ui.label("Pre-fan air outlet temperature");
                        quantity_readout(ui, u, Quantity::Temperature, pre_fan, false);
                        ui.end_row();
                        if matches!(s.thermal, AirCoolerThermal::Ua(_)) {
                            let hot_gap = temperature(0).map(|t| t - pre_fan);
                            let cold_gap = temperature(1)
                                .zip(s.ambient_temperature_k)
                                .map(|(hot, cold)| hot - cold);
                            for (label, delta) in [
                                ("Achieved hot-end approach", hot_gap),
                                ("Achieved cold-end approach", cold_gap),
                            ] {
                                if let Some(delta) = delta {
                                    ui.label(label);
                                    quantity_readout(ui, u, Quantity::TemperatureDifference, delta, false);
                                    ui.end_row();
                                }
                            }
                        }
                    }
                    if let (Some(volume_flow), Some(total_pressure)) =
                        (air.volume_flow_m3_s, air.fan_total_pressure_pa)
                    {
                        for (label, quantity, value) in [
                            ("Rated air volume flow", Quantity::VolumeFlow, volume_flow),
                            ("Rated dry-air mass flow", Quantity::MassFlow, air.air_mass_flow_kg_s),
                            ("Fan total pressure rise", Quantity::PressureDrop, total_pressure),
                            ("Fan shaft power", Quantity::Duty, air.fan_power_w),
                        ] {
                            ui.label(label);
                            quantity_readout(ui, u, quantity, value, false);
                            ui.end_row();
                        }
                    } else {
                    ui.label("Fan power");
                    quantity_readout(ui, u, Quantity::Duty, air.fan_power_w, false);
                    ui.end_row();
                    }
                }
                if matches!(kind, Some(UnitKind::HeatExchanger | UnitKind::MultiStreamExchanger)) {
                    // An exchanger reports internal transfer and has zero external duty.
                    ui.label("Transferred duty (hot to cold)");
                    if let Some(q) = r.transferred_duty_w {
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                    } else {
                        ui.label(RichText::new("not stored — recalculate").weak());
                    }
                    ui.end_row();
                }
                if !stale {
                    let approach = match unit.map(|x| &x.spec) {
                        Some(UnitSpec::HeatExchanger { thermal: ExchangerSpec::HotEndApproach(_), .. }) => {
                            temperature(0).zip(temperature(3)).map(|(hot, cold)| ("Achieved hot-end approach", hot - cold))
                        }
                        Some(UnitSpec::HeatExchanger { thermal: ExchangerSpec::ColdEndApproach(_), .. }) => {
                            temperature(2).zip(temperature(1)).map(|(hot, cold)| ("Achieved cold-end approach", hot - cold))
                        }
                        Some(UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(s))) => match s.thermal {
                            AirCoolerThermal::HotEndApproach(_) => temperature(0)
                                .zip(s.pre_fan_air_outlet_temperature_k(r.duty_w))
                                .map(|(hot, cold)| ("Achieved hot-end approach", hot - cold)),
                            AirCoolerThermal::ColdEndApproach(_) => temperature(1)
                                .zip(s.ambient_temperature_k)
                                .map(|(hot, cold)| ("Achieved cold-end approach", hot - cold)),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some((label, delta)) = approach {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::TemperatureDifference, delta, false);
                        ui.end_row();
                    }
                }
                if !stale
                    && let Some(UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(s))) =
                        unit.map(|x| &x.spec)
                {
                    if s.uses_internal_zones() {
                        ui.label("Minimum zone approach");
                        if let Some(pinch) = r.exchanger_zone_pinch {
                            quantity_readout(ui, u,
                                    Quantity::TemperatureDifference,
                                    pinch.temperature_difference_k, false);
                            ui.end_row();
                            ui.label("Zone pinch location");
                            ui.label(format!(
                                "Hot pass {}, cold pass {} at {:.2}% duty from the cold end",
                                pinch.hot_pass,
                                pinch.cold_pass,
                                100.0 * pinch.duty_fraction,
                            ));
                        } else {
                            ui.label(RichText::new("No flowing hot/cold pair").weak());
                        }
                        ui.end_row();
                    }
                    for (i, pass) in s.passes.iter().enumerate() {
                        let (Some(inlet), Some(outlet)) = (stream(i * 2), stream(i * 2 + 1)) else {
                            continue;
                        };
                        let q = match (&inlet.state, &outlet.state) {
                            (Some(a), Some(b)) => {
                                inlet.molar_flow_mol_s * (b.enthalpy_j_mol - a.enthalpy_j_mol)
                            }
                            _ => 0.0,
                        };
                        ui.label(format!("Pass {} duty (+ into fluid)", i + 1));
                        quantity_readout(ui, u, Quantity::Duty, q, false);
                        ui.end_row();
                        if let ExchangerPassThermal::TerminalApproach { reference_pass, .. } =
                            pass.thermal
                            && let Some(index) = reference_pass.checked_sub(1)
                            && let Some(reference) =
                                stream(usize::from(index) * 2).and_then(|s| s.state.as_ref())
                            && let Some(out) = &outlet.state
                        {
                            let approach = match pass.direction {
                                ExchangerPassDirection::Hot => out.temperature_k - reference.temperature_k,
                                ExchangerPassDirection::Cold => reference.temperature_k - out.temperature_k,
                            };
                            ui.label(format!("Pass {} terminal approach", i + 1));
                            quantity_readout(ui, u, Quantity::TemperatureDifference, approach, false);
                            ui.end_row();
                        }
                    }
                }
                if let Some(c) = &r.shortcut_column {
                    for (label, value, digits) in [
                        ("Minimum stages (Fenske)", c.minimum_stages, 2),
                        ("Minimum reflux ratio (Underwood)", c.minimum_reflux_ratio, 4),
                        ("Reflux ratio L/D", c.reflux_ratio, 4),
                        ("Theoretical stages (Gilliland)", c.theoretical_stages, 2),
                        ("Feed stage from top (Kirkbride)", c.rectifying_stages + 1.0, 2),
                        ("Key relative volatility", c.relative_volatility, 4),
                        ("Feed condition q", c.feed_condition_q, 4),
                        ("Gilliland X", c.gilliland_x, 4),
                    ] {
                        ui.label(label);
                        numeric_readout(ui, format!("{value:.digits$}"), "", stale);
                        ui.end_row();
                    }
                    for (label, q, value) in [
                        ("Condenser duty (+ removed)", Quantity::Duty, c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", Quantity::Duty, c.reboiler_duty_w),
                        ("Overhead vapour dew point", Quantity::Temperature, c.top_vapor_temperature_k),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, q, value, stale);
                        ui.end_row();
                    }
                    // Key and non-key distribution (Fenske, total reflux).
                    if let Some(package) = &ed.package {
                        for (name, recovery) in package.components.iter().zip(&c.distillate_recoveries) {
                            if let Some(recovery) = recovery {
                                ui.label(format!("{name} to distillate"));
                                quantity_readout(ui, u, Quantity::Fraction, *recovery, stale);
                                ui.end_row();
                            }
                        }
                    }
                }
                if let Some(c) = &r.distillation_column {
                    for (label, q) in [
                        ("Condenser duty (+ removed)", c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", c.reboiler_duty_w),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                        ui.end_row();
                    }
                    for (label, q) in [
                        ("Distillate", c.distillate_mol_s),
                        ("Reflux", c.reflux_mol_s),
                        ("Bottoms", c.bottoms_mol_s),
                        ("Boilup", c.boilup_mol_s),
                    ] {
                        if let Some(q) = q {
                            ui.label(label);
                            quantity_readout(ui, u, Quantity::MolarFlow, q, stale);
                            ui.end_row();
                        }
                    }
                    if let (Some(top), Some(bottom)) =
                        (c.stage_pressures_pa.first(), c.stage_pressures_pa.last())
                        && top != bottom
                    {
                        ui.label("Condenser / reboiler pressure");
                        result_value(ui,
                            format!(
                                "{} / {}",
                                format_quantity(u, Quantity::Pressure, *top),
                                format_quantity(u, Quantity::Pressure, *bottom)
                            ),
                            stale,
                        );
                        ui.end_row();
                    }
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    product_curve_rows(ui, u, stale, &c.product_curves);
                }
                if let Some(c) = &r.absorber {
                    match &c.rate_based {
                        None => {
                            stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m)
                        }
                        Some(rate) => rate_based_rows(ui, u, stale, c.packed_height_m, rate),
                    }
                }
                if let Some(c) = &r.liquid_extractor {
                    ui.label("Feed enters");
                    result_value(ui,
                        if c.feed_is_heavy { "top (heavy feed)" } else { "bottom (light feed)" }
                            .to_owned(),
                        stale,
                    );
                    ui.end_row();
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    for (j, (e, f)) in c
                        .extract_flows_mol_s
                        .iter()
                        .zip(&c.raffinate_flows_mol_s)
                        .enumerate()
                    {
                        ui.label(format!("Stage {} extract / raffinate", j + 1));
                        result_value(ui,
                            format!(
                                "{} / {}",
                                format_quantity(u, Quantity::MolarFlow, *e),
                                format_quantity(u, Quantity::MolarFlow, *f)
                            ),
                            stale,
                        );
                        ui.end_row();
                    }
                }
                if let Some(c) = &r.three_phase_column {
                    for (label, q) in [
                        ("Condenser duty (+ removed)", c.condenser_duty_w),
                        ("Reboiler duty (+ supplied)", c.reboiler_duty_w),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::Duty, q, stale);
                        ui.end_row();
                    }
                    for (label, q) in [
                        ("Decanter light liquid", c.light_liquid_mol_s),
                        ("Decanter heavy liquid", c.heavy_liquid_mol_s),
                        ("Reflux", c.liquid_flows_mol_s.first().copied().unwrap_or(0.0)),
                    ] {
                        ui.label(label);
                        quantity_readout(ui, u, Quantity::MolarFlow, q, stale);
                        ui.end_row();
                    }
                    ui.label("Reflux liquid");
                    result_value(ui,
                        if c.light_refluxed { "light" } else { "heavy" }.to_owned(),
                        stale,
                    );
                    ui.end_row();
                    stage_profile(ui, u, stale, &c.stage_temperatures_k, c.packed_height_m);
                    three_phase_stage_rows(ui, u, stale, c);
                }
                if let Some(x) = &r.material_exchange {
                    ui.label("External material (+ into unit)");
                    quantity_readout(ui, u, Quantity::MolarFlow, x.molar_flow_mol_s, stale);
                    ui.end_row();
                    if !stale && let Some(package) = &ed.package {
                        for (id, &flow) in package.components.iter().zip(&x.component_flows_mol_s) {
                            ui.label(id);
                            quantity_readout(ui, u, Quantity::MolarFlow, flow, false);
                            ui.end_row();
                        }
                    }
                    ui.label("Enthalpy carried by material");
                    quantity_readout(ui, u, Quantity::Duty, x.enthalpy_flow_w, stale);
                    ui.end_row();
                }
                // Energy streams at the unit (#171), positive in the stream
                // direction.
                let ports = ed.fs.unit(id).map(|x| x.ports()).unwrap_or_default();
                for (i, port) in ports.iter().enumerate() {
                    if port.medium != PortMedium::Energy {
                        continue;
                    }
                    let Some(s) = ed.fs.stream_at(PortRef::new(id, i)) else {
                        continue;
                    };
                    let Some(e) = ed
                        .results
                        .as_ref()
                        .and_then(|r| r.energy_streams.get(&s.id))
                    else {
                        continue;
                    };
                    let st = ed.stream_status(s.id, fps) == Some(ItemStatus::Stale) || stale;
                    let arrow = match port.direction {
                        PortDirection::Inlet => "in",
                        PortDirection::Outlet => "out",
                    };
                    ui.label(format!("{port} ({}, {arrow})", s.name));
                    quantity_readout(ui, u, Quantity::Duty, e.duty_w, st);
                    ui.end_row();
                }
                // Outlet summary of every connected material outlet.
                if kind.is_some() {
                    for (i, port) in ports.iter().enumerate() {
                        if port.direction != PortDirection::Outlet
                            || port.medium != PortMedium::Material
                        {
                            continue;
                        }
                        let Some(s) = ed.fs.stream_at(PortRef::new(id, i)) else {
                            continue;
                        };
                        let Some(sr) = ed.result_values().and_then(|r| r.streams.get(&s.id))
                        else {
                            continue;
                        };
                        let current = ed.stream_status(s.id, fps);
                        let st = current == Some(ItemStatus::Stale) || stale;
                        result_value(ui, format!("{} ({})", port.label(), s.name), st);
                        if sr.state.is_some() {
                            ui.vertical(|ui| {
                                for property in [
                                    StreamProperty::Temperature,
                                    StreamProperty::Pressure,
                                    StreamProperty::MolarFlow,
                                ] {
                                    if let (Some(q), Some(value)) =
                                        (property.quantity(), property.si_value(sr))
                                    {
                                        quantity_readout(ui, u, q, value, st);
                                    }
                                }
                            });
                        } else {
                            ui.label(RichText::new("no flow (absent phase)").weak());
                        }
                        ui.end_row();
                    }
                }
                if let Some(audit) = &r.audit_residuals {
                    ui.label("Audit residuals");
                    ui.label("Out minus In");
                    ui.end_row();
                    if !stale && let Some(package) = &ed.package {
                        for (id, flow) in package.components.iter().zip(&audit.component_flows_mol_s) {
                            ui.label(format!("{id} residual"));
                            quantity_readout(ui, u, Quantity::MolarFlow, *flow, false);
                            ui.end_row();
                        }
                    }
                    ui.label("Energy residual");
                    quantity_readout(ui, u, Quantity::Duty, audit.energy_w, stale);
                    ui.end_row();
                }
                if let (Some(c), Some(e)) =
                    (r.max_scaled_component_residual, r.scaled_energy_residual)
                {
                    ui.label("Balance residuals");
                    result_value(
                        ui,
                        RichText::new(format!(
                            "components {}, energy {}",
                            u.decimal().format(format_residual(c)),
                            u.decimal().format(format_residual(e))
                        ))
                        .small(),
                        stale,
                    );
                    ui.end_row();
                }
                if let Some(balance) = &r.particle_balance {
                    ui.label("Scaled particle balance residual");
                    result_value(
                        ui,
                        RichText::new(u.decimal().format(format_residual(balance.max_scaled_residual))).small(),
                        stale,
                    );
                    ui.end_row();
                    if r.audit_residuals.is_some() && !stale {
                        for population in &balance.populations {
                            ui.label(&population.name);
                            ui.label("Mass residuals (out minus in)");
                            ui.end_row();
                            for (id, masses) in &population.dry_kg_s {
                                for (index, &mass) in masses.iter().enumerate() {
                                    let label = if population.mesh_edges_m.is_empty() {
                                        format!("{id} dry bulk")
                                    } else {
                                        format!("{id} dry class {}", index + 1)
                                    };
                                    ui.label(label);
                                    quantity_readout(ui, u, Quantity::MassFlow, mass, false);
                                    ui.end_row();
                                }
                            }
                            for (id, &mass) in &population.retained_liquid_kg_s {
                                ui.label(format!("{id} retained liquid"));
                                quantity_readout(ui, u, Quantity::MassFlow, mass, false);
                                ui.end_row();
                            }
                        }
                    }
                }
            });
        if let Some(c) = r.crystallization {
            egui::Grid::new("crystallization_performance").show(ui, |ui| {
                ui.label("New dry KCl crystals");
                quantity_readout(ui, u, Quantity::MassFlow, c.new_crystals_kg_s, stale);
                ui.end_row();
                ui.label("Dry KCl seed feed");
                quantity_readout(ui, u, Quantity::MassFlow, c.dry_seed_feed_kg_s, stale);
                ui.end_row();
                if let Some(w) = c.mother_liquor_kcl_mass_fraction {
                    ui.label("Mother liquor KCl mass fraction");
                    quantity_readout(ui, u, Quantity::Fraction, w, stale);
                    ui.end_row();
                }
                if let Some(d) = c.seed_diameter_growth_m {
                    ui.label("Seed diameter increase");
                    quantity_readout(ui, u, Quantity::ParticleDiameter, d, stale);
                    ui.end_row();
                }
            });
        }
        if let Some(granulation) = r.granulation {
            egui::Grid::new("granulation_performance").show(ui, |ui| {
                ui.label("Rated granulation residence time");
                quantity_readout(ui, u, Quantity::Time, granulation.residence_s, stale);
                ui.end_row();
                ui.label("Outlet/inlet particle count");
                quantity_readout(ui, u, Quantity::Fraction, granulation.count_ratio, stale);
                ui.end_row();
            });
        }
        if let Some(reaction) = &r.reaction {
            reactor_tables(ui, reaction, u, status);
        }
        for w in &r.warnings {
            result_warning(ui, w, stale);
        }
    });
}

fn reactor_tables(ui: &mut Ui, reaction: &ReactionResult, u: UnitDisplay, status: ItemStatus) {
    let tables = ReactorTables::new(reaction, u);
    let stale = status == ItemStatus::Stale;
    let theme = Theme::for_ui(ui);
    if !tables.reactions.names.is_empty() || !tables.components.names.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let copy = ui.button("Copy reactor results");
            theme.focus_outline(ui, &copy, -1.0);
            if copy.clicked() {
                ui.ctx()
                    .copy_text(tables.tsv(status_style(status, &theme).1));
            }
        });
    }
    for table in [&tables.reactions, &tables.components] {
        if !table.names.is_empty() {
            section_heading(ui, table.title);
            reactor_table(ui, table, stale);
        }
    }
    if let Some(residual) = &tables.element_residual {
        ui.horizontal_wrapped(|ui| {
            ui.label("Element balance residual")
                .on_hover_text("Largest relative difference between inlet and outlet atom flows");
            result_value(ui, RichText::new(residual).monospace(), stale);
        });
    } else {
        ui.label("Solve again to calculate the full reactor results.");
    }
}

fn reactor_table(ui: &mut Ui, table: &ReactorTable, stale: bool) {
    let text_width = |text| {
        let job = egui::WidgetText::from(text).into_layout_job(
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        ui.fonts_mut(|fonts| {
            fonts
                .layout_job(std::sync::Arc::unwrap_or_clone(job))
                .size()
                .x
                .ceil()
        })
    };
    let heading = |text| RichText::new(text).small().strong();
    let unit_text = |text| RichText::new(text).small().weak();
    let number_text = |value: &str| {
        let text = RichText::new(value).monospace();
        if stale { text.italics() } else { text }
    };
    let name_width = table
        .names
        .iter()
        .map(|name| text_width(RichText::new(name)))
        .fold(text_width(heading(table.name_header)), f32::max)
        .min(106.0);
    let widths = table
        .columns
        .iter()
        .map(|column| {
            let width = text_width(heading(column.heading)).max(text_width(unit_text(column.unit)));
            let width = if column.keys.is_some() {
                width.max(56.0)
            } else {
                width
            };
            column
                .values
                .iter()
                .map(|v| text_width(number_text(v)))
                .fold(width, f32::max)
        })
        .collect::<Vec<_>>();
    ui.push_id(table.title, |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let header_height = ui.text_style_height(&egui::TextStyle::Small) * 2.0
                + ui.spacing().item_spacing.y;
            let line_height = ui.text_style_height(&egui::TextStyle::Body);
            egui::Grid::new("table")
                .num_columns(widths.len() + 1)
                .min_col_width(0.0)
                .spacing([5.0, 3.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(name_width, header_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(name_width);
                            ui.add(egui::Label::new(heading(table.name_header)).extend());
                        },
                    );
                    for (column, &width) in table.columns.iter().zip(&widths) {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, header_height),
                            egui::Layout::top_down(egui::Align::Max),
                            |ui| {
                                ui.set_min_width(width);
                                let help = match column.export_heading {
                                    "ΔH° per extent" => "Standard heat per mole of extent at 298.15 K and 1 bar",
                                    "ΔH° total" => "Standard heat of reaction multiplied by the extent",
                                    "Key conversion" => "Conversion based on the named reactant entering the step (conversion reactor) or the reactor (kinetic reactors)",
                                    _ => column.heading,
                                };
                                ui.add(egui::Label::new(heading(column.heading)).extend())
                                    .accessible_name(column.export_heading)
                                    .on_hover_text(help);
                                ui.add(egui::Label::new(unit_text(column.unit)).extend());
                            },
                        );
                    }
                    ui.end_row();
                    for (i, name) in table.names.iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(name_width, line_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_width(name_width);
                                ui.add(egui::Label::new(name).wrap());
                            },
                        );
                        for (column, &width) in table.columns.iter().zip(&widths) {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, line_height),
                                egui::Layout::top_down(egui::Align::Max),
                                |ui| {
                                    ui.set_min_width(width);
                                    let value = &column.values[i];
                                    let response = ui.add(egui::Label::new(number_text(value)).extend()).accessible_name(format!(
                                        "{name}, {}, {value} {}",
                                        column.export_heading, column.unit,
                                    ));
                                    if stale {
                                        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description("Stale"));
                                    }
                                    if let Some(key) = column.keys.as_ref().map(|keys| &keys[i]).filter(|key| !key.is_empty()) {
                                        ui.add(egui::Label::new(RichText::new(key).small()).wrap())
                                            .accessible_name(format!("Key reactant, {key}"));
                                    }
                                },
                            );
                        }
                        ui.end_row();
                    }
                });
        });
    });
}

/// TBP and ASTM D86 points of petroleum fractionator products (#190), one
/// row per product and curve: "T5 / T10 / T30 / T50 / T70 / T90 / T95".
fn product_curve_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    curves: &[flowsheet_project::ProductCurveEstimate],
) {
    for curve in curves {
        let tbp = if curve.light_end_liquid_equivalent {
            "TBP (light-end liquid equivalent)"
        } else {
            "TBP"
        };
        for (name, points) in [(tbp, &curve.tbp_k), ("D86", &curve.d86_k)] {
            if points.is_empty() {
                continue;
            }
            let percents: Vec<String> = points.iter().map(|p| format!("{}", p[0])).collect();
            ui.label(format!(
                "{} {name} {} vol%",
                curve.product,
                percents.join("/")
            ));
            let values: Vec<String> = points
                .iter()
                .map(|p| format_quantity(units, Quantity::Temperature, p[1]))
                .collect();
            result_value(ui, values.join(" / "), stale);
            ui.end_row();
        }
        if curve.light_end_liquid_equivalent {
            ui.label(format!("{} D86", curve.product));
            result_value(ui, "Unavailable on the light-end basis".to_owned(), stale);
            ui.end_row();
        }
        if curve.excluded_mole_fraction > 0.0 {
            ui.label(format!("{} left out of the curves", curve.product));
            result_value(
                ui,
                format!(
                    "{} (non-pseudo-components)",
                    format_quantity(units, Quantity::Fraction, curve.excluded_mole_fraction)
                ),
                stale,
            );
            ui.end_row();
        }
    }
}

fn stage_profile(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    stages: &[f64],
    height: Option<f64>,
) {
    if let Some(height) = height {
        ui.label("Packed height");
        quantity_readout(ui, units, Quantity::Length, height, stale);
        ui.end_row();
    }
    for (j, &t) in stages.iter().enumerate() {
        ui.label(format!("Stage {} temperature", j + 1));
        quantity_readout(ui, units, Quantity::Temperature, t, stale);
        ui.end_row();
    }
}

/// Hydraulics and segment profiles of a rate-based packed section (#241),
/// segments from the top.
fn rate_based_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    height: Option<f64>,
    rate: &flowsheet_project::RateBasedSegmentsProfile,
) {
    let mut row = |label: String, text: String| {
        ui.label(label);
        result_value(ui, text, stale);
        ui.end_row();
    };
    if let Some(height) = height {
        row(
            "Packed height".into(),
            format_quantity(units, Quantity::Length, height),
        );
    }
    let (contact, column) = if rate.sieve_trays {
        ("Tray", "Column")
    } else {
        ("Segment", "Bed")
    };
    let internals_label = if rate.sieve_trays {
        "Internals"
    } else {
        "Packing"
    };
    row(internals_label.into(), rate.packing.clone());
    row(
        "Column diameter".into(),
        format_quantity(units, Quantity::Length, rate.diameter_m),
    );
    let (drop_label, pressure_label) = if rate.pressure_drop_coupled {
        ("Pressure drop (coupled)", "pressure")
    } else {
        ("Pressure drop (reported)", "estimated pressure")
    };
    row(
        drop_label.into(),
        format_quantity(units, Quantity::PressureDrop, rate.pressure_drop_pa),
    );
    row(
        "Max. fraction of flood".into(),
        format_quantity(units, Quantity::Fraction, rate.max_flooding_fraction),
    );
    for (label, values, margin, quantity) in [
        (
            "Pressure-drop margin",
            &rate.pressure_drops_pa_m,
            rate.pressure_drop_margin_pa_m,
            Quantity::PressureGradient,
        ),
        (
            "Flood fraction margin",
            &rate.flooding_fractions,
            rate.flooding_margin,
            Quantity::Fraction,
        ),
    ] {
        if let Some(margin) = margin
            && let Some((j, _)) = values.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
        {
            row(
                format!("{label} ({} {})", contact.to_lowercase(), j + 1),
                format_quantity(units, quantity, margin),
            );
        }
    }
    if rate.max_neglected_transport_fraction > 0.0 {
        row(
            "Largest neglected transport fraction".into(),
            format!("{:.2e}", rate.max_neglected_transport_fraction),
        );
    }
    let boundary_pressures = &rate.estimated_boundary_pressures_pa;
    if let Some(&top) = boundary_pressures.first() {
        row(
            format!("{column} top {pressure_label}"),
            format_quantity(units, Quantity::Pressure, top),
        );
        row(
            format!("{column} drop / top pressure"),
            format_quantity(units, Quantity::Fraction, rate.pressure_drop_pa / top),
        );
    }
    for (j, t) in rate.liquid_temperatures_k.iter().enumerate() {
        let temperature = |t: f64| format_quantity(units, Quantity::Temperature, t);
        row(
            format!("{contact} {} T vapor / interface / liquid", j + 1),
            format!(
                "{} / {} / {}",
                temperature(rate.vapor_temperatures_k[j]),
                temperature(rate.interface_temperatures_k[j]),
                temperature(*t)
            ),
        );
        if let Some(&pressure) = boundary_pressures.get(j + 1) {
            row(
                format!("{contact} {} bottom {pressure_label}", j + 1),
                format_quantity(units, Quantity::Pressure, pressure),
            );
        }
        if rate.sieve_trays {
            let tray_volume =
                std::f64::consts::PI * rate.diameter_m.powi(2) / 4.0 * rate.segment_height_m;
            row(
                format!("Tray {} flood / pressure drop / effective area", j + 1),
                format!(
                    "{} / {} / {}",
                    format_quantity(units, Quantity::Fraction, rate.flooding_fractions[j]),
                    format_quantity(
                        units,
                        Quantity::PressureDrop,
                        rate.pressure_drops_pa_m[j] * rate.segment_height_m
                    ),
                    format_quantity(
                        units,
                        Quantity::Area,
                        rate.interfacial_area_m2_m3[j] * tray_volume
                    ),
                ),
            );
        } else {
            row(
                format!("Segment {} flood / ΔP per m / a_e", j + 1),
                format!(
                    "{} / {} / {:.1} m²/m³",
                    format_quantity(units, Quantity::Fraction, rate.flooding_fractions[j]),
                    format_quantity(
                        units,
                        Quantity::PressureGradient,
                        rate.pressure_drops_pa_m[j]
                    ),
                    rate.interfacial_area_m2_m3[j]
                ),
            );
        }
        if let Some(&holdup) = rate.liquid_holdup_fractions.get(j) {
            row(
                format!("{contact} {} liquid holdup", j + 1),
                format_quantity(units, Quantity::Fraction, holdup),
            );
        }
        row(
            format!("{contact} {} transfer to liquid", j + 1),
            rate.fluxes_mol_s[j]
                .iter()
                .map(|n| format_quantity(units, Quantity::MolarFlow, *n))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
}

/// Phase counts and both liquids of every two-liquid stage of a three-phase
/// column (#188); stage 1 is the decanter.
fn three_phase_stage_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    c: &flowsheet_project::ThreePhaseColumnProfile,
) {
    if !c.stage_phase_counts.is_empty() {
        ui.label("Phases per stage");
        result_value(
            ui,
            c.stage_phase_counts
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            stale,
        );
        ui.end_row();
    }
    let fractions = |x: &[f64]| {
        x.iter()
            .map(|v| {
                if *v != 0.0 && v.abs() < 1e-3 {
                    format!("{v:.3e}")
                } else {
                    format!("{v:.4}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    for (j, split) in c.stage_liquid_splits.iter().enumerate().skip(1) {
        let Some(s) = split else { continue };
        ui.label(format!("Stage {} light / heavy liquid", j + 1));
        result_value(
            ui,
            format!(
                "{} / {}",
                format_quantity(units, Quantity::MolarFlow, s.light_mol_s),
                format_quantity(units, Quantity::MolarFlow, s.heavy_mol_s)
            ),
            stale,
        );
        ui.end_row();
        ui.label(format!("Stage {} light liquid x", j + 1));
        result_value(ui, fractions(&s.light_composition), stale);
        ui.end_row();
        ui.label(format!("Stage {} heavy liquid x", j + 1));
        result_value(ui, fractions(&s.heavy_composition), stale);
        ui.end_row();
    }
}

/// Shaft power, isentropic states and intercooling of a rotating machine.
fn rotating_rows(
    ui: &mut Ui,
    units: UnitDisplay,
    stale: bool,
    m: &flowsheet_project::RotatingPerformance,
) {
    let row = |ui: &mut Ui, label: String, q: Quantity, v: f64| {
        ui.label(label);
        quantity_readout(ui, units, q, v, stale);
        ui.end_row();
    };
    row(
        ui,
        "Shaft power (+ into fluid)".into(),
        Quantity::Duty,
        m.power_w(),
    );
    let multistage = m.stages.len() > 1;
    for (k, s) in m.stages.iter().enumerate() {
        let prefix = if multistage {
            format!("Stage {} ", k + 1)
        } else {
            String::new()
        };
        if multistage {
            row(
                ui,
                format!("{prefix}discharge pressure"),
                Quantity::Pressure,
                s.outlet_pressure_pa,
            );
            row(ui, format!("{prefix}power"), Quantity::Duty, s.power_w);
        }
        row(
            ui,
            format!("{prefix}isentropic power"),
            Quantity::Duty,
            s.isentropic_power_w,
        );
        row(
            ui,
            format!("{prefix}isentropic outlet T"),
            Quantity::Temperature,
            s.isentropic_outlet_temperature_k,
        );
        if multistage {
            row(
                ui,
                format!("{prefix}discharge T"),
                Quantity::Temperature,
                s.outlet_temperature_k,
            );
        }
    }
    if multistage {
        row(
            ui,
            "Intercooler duty (+ removed)".into(),
            Quantity::Duty,
            m.intercooler_duty_w,
        );
    }
}

/// Equal mole fractions for `n > 0` components, summing to exactly one.
fn equal_fractions(n: usize) -> Vec<f64> {
    let mut equal = vec![1.0 / n as f64; n];
    if let Some((last, rest)) = equal.split_last_mut() {
        *last = 1.0 - rest.iter().sum::<f64>();
    }
    equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_fractions_sum_to_one_and_handle_zero_components() {
        assert!(equal_fractions(0).is_empty());
        assert_eq!(equal_fractions(1), vec![1.0]);
        let x = equal_fractions(3);
        assert_eq!(x.len(), 3);
        assert_eq!(x.iter().sum::<f64>(), 1.0);
    }
}
