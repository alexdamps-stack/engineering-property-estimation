//! Unit specification forms.
//!
//! Core kinds are edited here; each A17 group owns its form in
//! `spec/<group>.rs` (`docs/a17-architecture.md`). Group forms use the
//! field helpers of this module (`choice`, `opt_field`, `value_field`,
//! `count_field`, `note_row`, `drawn_only_note`).

use eframe::egui::{
    Align, Color32, DragValue, Id, Layout, Rect, Response, RichText, Ui, UiBuilder,
    accesskit::{Action, Role},
};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_core::units::separator_sizing::{SeparatorSizingSpec, VaporVelocityBasis};
use flowsheet_core::{
    CalculationStatus, DefaultSpecField, EnergySourceDuty, ExchangerSpec, Flowsheet, MixerPressure,
    PressureSpec, SeparatorThermal, ThermalSpec, UnitKind, UnitSpec,
};
use flowsheet_project::{PackageSelection, ProjectPackageLibrary};

use super::messages::MessageTarget;
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay, starting_value};

mod column_reference_catalog;
pub(super) mod columns;
mod heat_exchanger_sizing;
mod heat_transport;
mod multiphase;
pub(super) mod particles;
pub(super) mod port_counts;
pub(super) mod quantity_edit;
mod reactors;
mod rotating;
mod simple_logical;
mod solids;
pub(super) mod spreadsheet;
pub(super) mod user_unit;
pub(super) mod vessel_sizing;
pub(super) use simple_logical::{adjustable_quantity, difference_quantity, measurement_quantity};

/// Match a diagnostic's specification name against the controls that actually
/// render for the active mode. More than one match is ambiguous.
#[derive(Clone, Default)]
pub(super) struct FieldLookup {
    target: Option<MessageTarget>,
    matches: Vec<(Id, Rect, Option<Id>)>,
    section: Option<Id>,
    probe: bool,
    pub(super) probed: bool,
    pub(super) sizing: bool,
}

impl FieldLookup {
    pub(super) fn begin(ui: &Ui, target: MessageTarget, probe: bool) {
        ui.data_mut(|data| {
            data.insert_temp(
                Id::NULL,
                Self {
                    target: Some(target),
                    probe,
                    ..Self::default()
                },
            );
        });
    }

    pub(super) fn enter_section(ui: &Ui, id: Id, collapsed: bool) -> bool {
        ui.data_mut(|data| {
            let Some(mut lookup) = data.get_temp::<Self>(Id::NULL) else {
                return false;
            };
            if collapsed && !lookup.probe {
                return false;
            }
            lookup.section = Some(id);
            lookup.probed |= collapsed;
            data.insert_temp(Id::NULL, lookup);
            true
        })
    }

    pub(super) fn leave_section(ui: &Ui) {
        ui.data_mut(|data| {
            if let Some(mut lookup) = data.get_temp::<Self>(Id::NULL) {
                lookup.section = None;
                data.insert_temp(Id::NULL, lookup);
            }
        });
    }

    pub(super) fn record(ui: &Ui, label: &str, response: &Response) {
        let name = match label {
            "Fraction to out 1" => "split fraction",
            "Hot inlet − cold outlet" => "hot-end approach",
            "Hot outlet − cold inlet" => "cold-end approach",
            "Isentropic efficiency" | "Stage isentropic efficiency" => "efficiency",
            "Intercooler outlet T" => "intercooler temperature",
            "Recovery to distillate" => "distillate recovery",
            "Recovery to distillate component" => "distillate recovery component",
            "Recovery to bottoms" => "bottoms recovery",
            "Recovery to bottoms component" => "bottoms recovery component",
            "U (wall)" => "heat-transfer coefficient",
            _ => label.split_once(" (").map_or(label, |(name, _)| name),
        };
        if let Some(product) = name.strip_prefix("Product ") {
            Self::record_names(ui, label, &format!("Draw {product}"), response);
        } else {
            Self::record_names(ui, label, name, response);
        }
    }

    pub(super) fn record_names(ui: &Ui, label: &str, name: &str, response: &Response) {
        Self::record_match(ui, response, |target| {
            matches!(target, MessageTarget::Specification(field)
                if label.eq_ignore_ascii_case(field) || name.eq_ignore_ascii_case(field))
        });
    }

    fn record_target(ui: &Ui, target: MessageTarget, response: &Response) {
        Self::record_match(ui, response, |current| current == target);
    }

    fn record_match(ui: &Ui, response: &Response, matches: impl FnOnce(MessageTarget) -> bool) {
        let sizing = ui.is_sizing_pass();
        if !response.enabled() && !sizing {
            return;
        }
        ui.data_mut(|data| {
            if let Some(mut lookup) = data.get_temp::<Self>(Id::NULL)
                && lookup.target.is_some_and(matches)
            {
                lookup
                    .matches
                    .push((response.id, response.rect, lookup.section));
                lookup.sizing |= sizing;
                data.insert_temp(Id::NULL, lookup);
            }
        });
    }

    pub(super) fn finish(ui: &Ui) -> Option<Self> {
        ui.data_mut(|data| data.remove_temp::<Self>(Id::NULL))
    }

    pub(super) fn target(&self) -> Option<(Id, Rect, Option<Id>)> {
        match self.matches.as_slice() {
            [target] => Some(*target),
            _ => None,
        }
    }
}

/// Specification form; mutually exclusive choices use radio buttons
/// (proposal section 3).
pub(super) fn spec_form(
    ui: &mut Ui,
    kind: UnitKind,
    spec: &mut UnitSpec,
    u: UnitDisplay,
    package: Option<&PackageSelection>,
    library: &ProjectPackageLibrary,
    fs: &Flowsheet,
) {
    let components = package.map_or(&[][..], |p| p.components.as_slice());
    if kind == UnitKind::Feed {
        let current = usize::from(matches!(spec, UnitSpec::ParticleFeed(_)));
        match (
            choice(ui, "Feed material", current, &["Fluid", "Particles"]),
            &*spec,
        ) {
            (
                Some(1),
                UnitSpec::Feed {
                    temperature_k,
                    pressure_pa,
                    molar_flow_mol_s,
                },
            ) => {
                *spec = UnitSpec::ParticleFeed(flowsheet_core::ParticleFeedSpec {
                    carrier_temperature_k: *temperature_k,
                    pressure_pa: *pressure_pa,
                    carrier_molar_flow_mol_s: molar_flow_mol_s.unwrap_or_default(),
                    populations: vec![particles::new_population("Particles 1".into())],
                });
            }
            (Some(0), UnitSpec::ParticleFeed(feed)) => {
                *spec = UnitSpec::Feed {
                    temperature_k: feed.carrier_temperature_k,
                    pressure_pa: feed.pressure_pa,
                    molar_flow_mol_s: Some(feed.carrier_molar_flow_mol_s),
                };
            }
            _ => {}
        }
    }
    match spec {
        UnitSpec::Product | UnitSpec::EnergySink => {}
        UnitSpec::EnergySource { duty } => {
            let current = matches!(duty, EnergySourceDuty::Specified(_)) as usize;
            match choice(ui, "Duty", current, &["Calculated", "Specified"]) {
                Some(0) => *duty = EnergySourceDuty::Calculated,
                Some(_) => *duty = EnergySourceDuty::Specified(None),
                None => {}
            }
            match duty {
                EnergySourceDuty::Calculated => note_row(
                    ui,
                    "Reports the duty the connected unit calculates from its own specification.",
                ),
                EnergySourceDuty::Specified(q) => {
                    opt_field(ui, "Duty (+ to the unit)", q, Quantity::Duty, u);
                    note_row(ui, "The connected unit must take its duty from the stream.");
                }
            }
        }
        UnitSpec::Rotating(s) => rotating::form(ui, s, u),
        UnitSpec::HeatTransport(s) => heat_transport::form(ui, s, u),
        UnitSpec::SimpleLogical(s) => simple_logical::form(ui, s, u, package, library, fs),
        UnitSpec::ConversionReactor { .. }
        | UnitSpec::YieldReactor { .. }
        | UnitSpec::EquilibriumReactor { .. }
        | UnitSpec::GibbsReactor { .. }
        | UnitSpec::Cstr { .. }
        | UnitSpec::PlugFlow { .. }
        | UnitSpec::Batch { .. } => reactors::form(ui, spec, u),
        UnitSpec::Columns(s) => columns::form(ui, s, u, components),
        UnitSpec::Multiphase(s) => multiphase::form(ui, s, u),
        UnitSpec::Solids(s) => solids::form(ui, s, u),
        UnitSpec::ParticleFeed(feed) => particles::carrier_fields(ui, feed, u),
        UnitSpec::Feed {
            temperature_k,
            pressure_pa,
            molar_flow_mol_s,
        } => {
            opt_field(ui, "Temperature", temperature_k, Quantity::Temperature, u);
            opt_field(ui, "Pressure", pressure_pa, Quantity::Pressure, u);
            opt_field(ui, "Molar flow", molar_flow_mol_s, Quantity::MolarFlow, u);
        }
        UnitSpec::Mixer { outlet_pressure } => {
            let current = matches!(outlet_pressure, MixerPressure::Specified(_)) as usize;
            match choice(ui, "Outlet p", current, &["Lowest inlet", "Specified"]) {
                Some(0) => *outlet_pressure = MixerPressure::LowestInlet,
                Some(_) => *outlet_pressure = MixerPressure::Specified(None),
                None => {}
            }
            if let MixerPressure::Specified(p) = outlet_pressure {
                opt_field(ui, "Outlet pressure", p, Quantity::Pressure, u);
            }
            note_row(ui, "Adiabatic.");
        }
        UnitSpec::HeatExchange {
            thermal,
            pressure_drop_pa,
        } => {
            // The cooler's energy port is an outlet (#171).
            let energy_note =
                (kind == UnitKind::Heater).then_some("Duty from the energy stream at port Q.");
            process_thermal_fields(ui, thermal, pressure_drop_pa, u, energy_note);
        }
        UnitSpec::Valve { pressure } => {
            let current = matches!(pressure, PressureSpec::PressureDrop(_)) as usize;
            match choice(ui, "Specify", current, &["Outlet p", "Pressure drop"]) {
                Some(0) => *pressure = PressureSpec::OutletPressure(None),
                Some(_) => *pressure = PressureSpec::PressureDrop(None),
                None => {}
            }
            match pressure {
                PressureSpec::OutletPressure(p) => {
                    opt_field(ui, "Outlet pressure", p, Quantity::Pressure, u)
                }
                PressureSpec::PressureDrop(dp) => {
                    opt_field(ui, "Pressure drop", dp, Quantity::PressureDrop, u)
                }
            }
            note_row(ui, "Isenthalpic.");
        }
        UnitSpec::Separator {
            thermal,
            pressure_drop_pa,
            sizing,
        } => {
            vessel_thermal_fields(ui, thermal, pressure_drop_pa, u);
            separator_sizing_fields(ui, sizing, u);
        }
        UnitSpec::Splitter { fraction_to_first } => {
            opt_field(
                ui,
                "Fraction to out 1",
                fraction_to_first,
                Quantity::Fraction,
                u,
            );
            note_row(ui, "Out 2 receives the rest; same state in both.");
        }
        UnitSpec::HeatExchanger {
            thermal,
            hot_pressure_drop_pa,
            cold_pressure_drop_pa,
            sizing,
        } => {
            let current = match thermal {
                ExchangerSpec::HotOutletTemperature(_) => 0,
                ExchangerSpec::ColdOutletTemperature(_) => 1,
                ExchangerSpec::Duty(_) => 2,
                ExchangerSpec::HotEndApproach(_) => 3,
                ExchangerSpec::ColdEndApproach(_) => 4,
            };
            match choice(
                ui,
                "Specify",
                current,
                &[
                    "Hot out T",
                    "Cold out T",
                    "Duty",
                    "Fixed hot-end approach",
                    "Fixed cold-end approach",
                ],
            ) {
                Some(0) => *thermal = ExchangerSpec::HotOutletTemperature(None),
                Some(1) => *thermal = ExchangerSpec::ColdOutletTemperature(None),
                Some(2) => *thermal = ExchangerSpec::Duty(None),
                Some(3) => *thermal = ExchangerSpec::HotEndApproach(None),
                Some(_) => *thermal = ExchangerSpec::ColdEndApproach(None),
                None => {}
            }
            match thermal {
                ExchangerSpec::HotOutletTemperature(t) => {
                    opt_field(ui, "Hot outlet temperature", t, Quantity::Temperature, u)
                }
                ExchangerSpec::ColdOutletTemperature(t) => {
                    opt_field(ui, "Cold outlet temperature", t, Quantity::Temperature, u)
                }
                ExchangerSpec::Duty(q) => opt_field(ui, "Duty (hot to cold)", q, Quantity::Duty, u),
                ExchangerSpec::HotEndApproach(dt) => {
                    opt_field(
                        ui,
                        "Hot inlet − cold outlet",
                        dt,
                        Quantity::TemperatureDifference,
                        u,
                    );
                    note_row(ui, "Sets the cold outlet and solves duty and hot outlet.");
                }
                ExchangerSpec::ColdEndApproach(dt) => {
                    opt_field(
                        ui,
                        "Hot outlet − cold inlet",
                        dt,
                        Quantity::TemperatureDifference,
                        u,
                    );
                    note_row(ui, "Sets the hot outlet and solves duty and cold outlet.");
                }
            }
            value_field(
                ui,
                "Hot-side pressure drop",
                hot_pressure_drop_pa,
                Quantity::PressureDrop,
                u,
            );
            value_field(
                ui,
                "Cold-side pressure drop",
                cold_pressure_drop_pa,
                Quantity::PressureDrop,
                u,
            );
            heat_exchanger_sizing::form(ui, sizing, u);
        }
        UnitSpec::Pressurize { .. } | UnitSpec::Expand { .. } => rotating::core_form(ui, spec, u),
    }
}

/// Specification controls shared by heaters and the general cooler.
fn process_thermal_fields(
    ui: &mut Ui,
    thermal: &mut ThermalSpec,
    pressure_drop_pa: &mut f64,
    u: UnitDisplay,
    energy_note: Option<&str>,
) {
    let current = match thermal {
        ThermalSpec::OutletTemperature(_) => 0,
        ThermalSpec::Duty(_) => 1,
        ThermalSpec::EnergyStream => 2,
    };
    let options: &[&str] = if energy_note.is_some() {
        &["Outlet T", "Duty", "Energy stream"]
    } else {
        &["Outlet T", "Duty"]
    };
    match choice(ui, "Specify", current, options) {
        Some(0) => *thermal = ThermalSpec::OutletTemperature(None),
        Some(1) => *thermal = ThermalSpec::Duty(None),
        Some(_) => *thermal = ThermalSpec::EnergyStream,
        None => {}
    }
    match thermal {
        ThermalSpec::OutletTemperature(t) => {
            opt_field(ui, "Outlet temperature", t, Quantity::Temperature, u)
        }
        ThermalSpec::Duty(q) => opt_field(ui, "Duty (+ into unit)", q, Quantity::Duty, u),
        ThermalSpec::EnergyStream => {
            if let Some(note) = energy_note {
                note_row(ui, note);
            }
        }
    }
    value_field(
        ui,
        "Pressure drop",
        pressure_drop_pa,
        Quantity::PressureDrop,
        u,
    );
}

/// Specification controls shared by the separator and steady-state tank.
fn vessel_thermal_fields(
    ui: &mut Ui,
    thermal: &mut SeparatorThermal,
    pressure_drop_pa: &mut f64,
    u: UnitDisplay,
) {
    let current = match thermal {
        SeparatorThermal::Adiabatic => 0,
        SeparatorThermal::OutletTemperature(_) => 1,
        SeparatorThermal::Duty(_) => 2,
    };
    match choice(ui, "Thermal", current, &["Adiabatic", "Outlet T", "Duty"]) {
        Some(0) => *thermal = SeparatorThermal::Adiabatic,
        Some(1) => *thermal = SeparatorThermal::OutletTemperature(None),
        Some(_) => *thermal = SeparatorThermal::Duty(None),
        None => {}
    }
    match thermal {
        SeparatorThermal::Adiabatic => {}
        SeparatorThermal::OutletTemperature(t) => {
            opt_field(ui, "Outlet temperature", t, Quantity::Temperature, u)
        }
        SeparatorThermal::Duty(q) => opt_field(ui, "Duty (+ into unit)", q, Quantity::Duty, u),
    }
    value_field(
        ui,
        "Pressure drop",
        pressure_drop_pa,
        Quantity::PressureDrop,
        u,
    );
}

/// A row of radio buttons; returns the newly chosen index if it changed.
pub(super) fn choice(ui: &mut Ui, label: &str, current: usize, options: &[&str]) -> Option<usize> {
    named_choice(ui, label, label, current, options, ValueRole::Specified)
}

fn named_choice(
    ui: &mut Ui,
    label: &str,
    name: &str,
    current: usize,
    options: &[&str],
    role: ValueRole,
) -> Option<usize> {
    let caption = ui.label(label);
    let mut picked = current;
    // Anchor a wrapped group at the top of its grid cell. Centering its first
    // line in the full row height would let the last line run into the next row.
    let mut bounds = ui.available_rect_before_wrap();
    bounds.set_height(ui.spacing().interact_size.y);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(bounds)
            .accessibility_role(Role::RadioGroup)
            .accessibility_label(name)
            .layout(Layout::left_to_right(Align::Center).with_main_wrap(true)),
        |ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_labelled_by(vec![caption.id.accesskit_id()]);
            });
            for (i, text) in options.iter().enumerate() {
                let radio = match (i == current, role) {
                    (true, ValueRole::Required) => {
                        fields::field(ui, role, |ui| ui.radio_value(&mut picked, i, *text))
                    }
                    (true, _) => {
                        let radio = ui.radio_value(
                            &mut picked,
                            i,
                            engineering_desktop_style::semibold(ui, *text),
                        );
                        fields::describe(ui, &radio, role, None);
                        radio
                    }
                    (false, _) => ui.radio_value(&mut picked, i, *text),
                };
                if i == current && role == ValueRole::Required {
                    FieldLookup::record_names(ui, label, name, &radio);
                }
                if radio.gained_focus() {
                    ui.scroll_to_rect_animation(
                        radio.rect.union(caption.rect),
                        None,
                        egui::style::ScrollAnimation::none(),
                    );
                }
            }
        },
    );
    ui.end_row();
    (picked != current).then_some(picked)
}

pub(super) fn note_row(ui: &mut Ui, text: &str) {
    notice_row(ui, RichText::new(text).small().weak());
}

fn notice_row(ui: &mut Ui, text: RichText) {
    ui.label("");
    super::inspector::wrapped_note(ui, text);
    ui.end_row();
}

fn section_row(ui: &mut Ui, title: &str, ink: Color32) {
    ui.label(RichText::new(title).strong().color(ink));
    ui.label("");
    ui.end_row();
}

fn spec_input(ui: &mut Ui, input: DragValue<'_>, label: Id, role: ValueRole) -> (Response, bool) {
    let id = ui.next_auto_id();
    let editing = ui.memory(|mem| mem.has_focus(id));
    let response = fields::field(ui, role, |ui| ui.add(input.clamp_existing_to_range(false)))
        .labelled_by(label);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    // The spin button parses and clamps its old display text on blur.
    // Changes typed while focused are already committed as the user types.
    let edited = response.changed()
        && (editing
            || !response.lost_focus()
            || response.dragged()
            || ui.input(|input| {
                [Action::SetValue, Action::Increment, Action::Decrement]
                    .into_iter()
                    .any(|action| input.num_accesskit_action_requests(id, action) > 0)
            }));
    (response, edited)
}

/// Edit the same SI quantity in either display set. Keep its unit outside the
/// text edit so that it stays visible while typing.
pub(super) fn quantity_input(
    ui: &mut Ui,
    label: Id,
    si: &mut f64,
    q: Quantity,
    u: UnitDisplay,
) -> Response {
    let mut value = Some(*si);
    let response = quantity_edit::input(ui, label, &mut value, q, u, *si, false).0;
    *si = value.unwrap_or(*si);
    response
}

/// An optional SI value edited in display units. Unset values are
/// shown as a required field that opens a draft when activated.
pub(super) fn opt_field(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<f64>,
    q: Quantity,
    u: UnitDisplay,
) {
    optional_field(ui, label, value, q, u, true);
}

fn separator_sizing_fields(
    ui: &mut Ui,
    sizing: &mut Option<SeparatorSizingSpec>,
    units: UnitDisplay,
) {
    let active = usize::from(sizing.is_some());
    match choice(ui, "FEL sizing", active, &["Off", "Vertical gravity"]) {
        Some(0) => *sizing = None,
        Some(_) if sizing.is_none() => *sizing = Some(SeparatorSizingSpec::default()),
        _ => {}
    }
    let Some(basis) = sizing else { return };
    let current = usize::from(matches!(
        basis.vapor_velocity,
        VaporVelocityBasis::SoudersBrownKMps(_)
    ));
    if let Some(selected) = choice(
        ui,
        "Vapor basis",
        current,
        &["Allowable velocity", "Souders–Brown K"],
    ) && selected != current
    {
        basis.vapor_velocity = if selected == 0 {
            VaporVelocityBasis::AllowableVelocityMps(None)
        } else {
            VaporVelocityBasis::SoudersBrownKMps(None)
        };
    }
    let (label, value) = match &mut basis.vapor_velocity {
        VaporVelocityBasis::AllowableVelocityMps(value) => ("Allowable vapor velocity", value),
        VaporVelocityBasis::SoudersBrownKMps(value) => ("Design K", value),
    };
    optional_field_from(ui, label, value, Quantity::Velocity, units, true, Some(0.0));
    optional_field_from(
        ui,
        "Liquid holdup time",
        &mut basis.liquid_holdup_s,
        Quantity::Time,
        units,
        true,
        Some(0.0),
    );
    optional_field_from(
        ui,
        "Liquid operating fraction",
        &mut basis.liquid_operating_fraction,
        Quantity::Fraction,
        units,
        true,
        Some(0.0),
    );
}

pub(super) fn optional_field(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<f64>,
    q: Quantity,
    u: UnitDisplay,
    required: bool,
) {
    optional_field_from(ui, label, value, q, u, required, None);
}

fn optional_field_from(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<f64>,
    q: Quantity,
    u: UnitDisplay,
    required: bool,
    initial_si: Option<f64>,
) {
    optional_field_impl(ui, label, value, q, u, (required, initial_si), None);
}

fn optional_field_impl(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<f64>,
    q: Quantity,
    u: UnitDisplay,
    (required, initial_si): (bool, Option<f64>),
    scope: Option<&str>,
) {
    use engineering_desktop_style::{fields, theme::ValueRole};
    let caption = quantity_edit::caption(ui, label);
    let name = scope.unwrap_or(label);
    let record = |ui: &Ui, response: Response| {
        FieldLookup::record(ui, name, &response);
        if scope.is_some() {
            response.clone().accessible_name(name);
        }
        response
    };
    let draft_id = caption.id.with(("open quantity draft", label, q as u8));
    let return_id = draft_id.with("activation focus");
    let opening = ui.data_mut(|data| data.remove_temp::<bool>(draft_id));
    let empty_role = if required {
        ValueRole::Required
    } else {
        ValueRole::Plain
    };
    ui.horizontal(|ui| match value {
        Some(si) => {
            let response = quantity_input(ui, caption.id, si, q, u);
            record(ui, response);
            if ui
                .small_button("×")
                .accessible_name(field_action_name("Clear", name))
                .on_hover_text("Clear")
                .clicked()
            {
                *value = None;
            }
        }
        None if let Some(focus) = opening => {
            let placeholder = initial_si.unwrap_or_else(|| starting_value(q));
            let (response, active) = quantity_edit::input_role(
                ui,
                caption.id,
                value,
                q,
                u,
                placeholder,
                (focus, empty_role),
            );
            let response = record(ui, response);
            if active {
                ui.data_mut(|data| data.insert_temp(draft_id, false));
            } else {
                if value.is_none() && response.has_focus() {
                    ui.data_mut(|data| data.insert_temp(return_id, true));
                }
                ui.request_repaint();
            }
        }
        None => {
            let hint = |ui: &mut Ui| {
                ui.label(RichText::new(u.symbol(q)).small().weak());
            };
            let button = |ui: &mut Ui| {
                let enter = fields::empty_field(
                    ui,
                    empty_role,
                    crate::ui_style::NUMBER_WIDTH,
                    "Enter value",
                )
                .on_hover_text("Enter a value");
                let enter = record(ui, enter).accessible_name(field_action_name("Enter", name));
                let returning = !ui.is_sizing_pass()
                    && ui.data_mut(|data| data.remove_temp::<bool>(return_id)) == Some(true);
                if returning {
                    enter.request_focus();
                }
                if returning || enter.gained_focus() {
                    ui.scroll_to_rect_animation(
                        enter.rect.union(caption.rect),
                        None,
                        egui::style::ScrollAnimation::none(),
                    );
                }
                Theme::for_ui(ui).focus_outline(ui, &enter, -1.0);
                enter.clicked()
            };
            let clicked = if crate::ui_style::short_workspace(ui) {
                ui.vertical(|ui| {
                    let clicked = button(ui);
                    ui.horizontal(hint);
                    clicked
                })
                .inner
            } else {
                let clicked = button(ui);
                hint(ui);
                clicked
            };
            if clicked {
                ui.data_mut(|data| data.insert_temp(draft_id, true));
                ui.request_repaint();
            }
        }
    });
    ui.end_row();
}

fn field_action_name(action: &str, label: &str) -> String {
    let first_word = label.split_whitespace().next().unwrap_or("");
    if first_word.chars().all(|ch| !ch.is_lowercase()) {
        format!("{action} {label}")
    } else {
        format!(
            "{action} {}{}",
            first_word.to_lowercase(),
            &label[first_word.len()..]
        )
    }
}

/// Track seeded values while the inspector renders the unit's fields.
pub(super) struct DefaultFields;

impl DefaultFields {
    fn key() -> Id {
        Id::unique("unit default specification fields")
    }

    pub(super) fn begin(ui: &Ui, unit: &flowsheet_core::Unit) {
        ui.data_mut(|data| data.insert_temp(Self::key(), unit.default_spec_fields.clone()));
    }

    pub(super) fn finish(ui: &Ui) -> Vec<flowsheet_core::DefaultSpecField> {
        ui.data_mut(|data| data.remove_temp(Self::key()))
            .unwrap_or_default()
    }

    fn role(ui: &Ui, field: Option<DefaultSpecField>) -> ValueRole {
        if field.is_some_and(|field| {
            ui.data(|data| data.get_temp::<Vec<DefaultSpecField>>(Self::key()))
                .is_some_and(|fields| fields.contains(&field))
        }) {
            ValueRole::Default
        } else {
            ValueRole::Specified
        }
    }

    fn seed(ui: &Ui, field: DefaultSpecField) {
        if !ui.is_sizing_pass() {
            ui.data_mut(|data| {
                let fields = data.get_temp_mut_or_default::<Vec<DefaultSpecField>>(Self::key());
                if !fields.contains(&field) {
                    fields.push(field);
                }
            });
        }
    }

    fn specified(ui: &Ui, field: Option<DefaultSpecField>) {
        if let Some(field) = field
            && !ui.is_sizing_pass()
        {
            ui.data_mut(|data| {
                data.get_temp_mut_or_default::<Vec<DefaultSpecField>>(Self::key())
                    .retain(|candidate| *candidate != field);
            });
            ui.request_repaint();
        }
    }
}

/// A value that always has a numeric specification.
pub(super) fn value_field(ui: &mut Ui, label: &str, si: &mut f64, q: Quantity, u: UnitDisplay) {
    let field = match label {
        "Pressure drop" => Some(DefaultSpecField::PressureDrop),
        "Hot-side pressure drop" => Some(DefaultSpecField::HotPressureDrop),
        "Cold-side pressure drop" => Some(DefaultSpecField::ColdPressureDrop),
        "Isentropic efficiency" | "Stage isentropic efficiency" => {
            Some(DefaultSpecField::Efficiency)
        }
        "Temperature approach" => Some(DefaultSpecField::TemperatureApproach),
        "Condenser pressure drop" => Some(DefaultSpecField::CondenserPressureDrop),
        "Drop per stage" | "Drop first tray to reboiler" => {
            Some(DefaultSpecField::StagePressureDrop)
        }
        "Minimum approach" => Some(DefaultSpecField::MinimumApproach),
        "Fan power (≥ 0)" => Some(DefaultSpecField::FanPower),
        "Elevation change (+ uphill)" => Some(DefaultSpecField::ElevationChange),
        "Carbonator temperature" => Some(DefaultSpecField::CarbonatorTemperature),
        "Calciner temperature" => Some(DefaultSpecField::CalcinerTemperature),
        "Calciner pressure" => Some(DefaultSpecField::CalcinerPressure),
        "Circulating Ca / feed CO₂" => Some(DefaultSpecField::CalciumToCo2Ratio),
        "Available CaO utilization" => Some(DefaultSpecField::OxideUtilization),
        "Target SO₂ removal" => Some(DefaultSpecField::SulfateRemoval),
        "Carbonate calcination" => Some(DefaultSpecField::Calcination),
        "Solids purge fraction" => Some(DefaultSpecField::PurgeFraction),
        "Feed N₂ carried into calciner" => Some(DefaultSpecField::NitrogenCarryover),
        "Inlet capacity margin" => Some(DefaultSpecField::CompressorCapacityMargin),
        "Driver shaft margin" => Some(DefaultSpecField::CompressorDriverMargin),
        "Intercooler duty margin" => Some(DefaultSpecField::CompressorIntercoolerMargin),
        "Interfacial area factor" => Some(DefaultSpecField::InterfacialAreaFactor),
        _ => None,
    };
    tracked_value_field(ui, label, label, si, q, u, field);
}

fn named_value_field(
    ui: &mut Ui,
    label: &str,
    name: &str,
    si: &mut f64,
    q: Quantity,
    u: UnitDisplay,
) {
    tracked_value_field(ui, label, name, si, q, u, None);
}

fn tracked_value_field(
    ui: &mut Ui,
    label: &str,
    name: &str,
    si: &mut f64,
    q: Quantity,
    u: UnitDisplay,
    field: Option<DefaultSpecField>,
) {
    let role = DefaultFields::role(ui, field);
    let caption = quantity_edit::caption(ui, label);
    ui.horizontal(|ui| {
        let mut value = Some(*si);
        let response =
            quantity_edit::input_role(ui, caption.id, &mut value, q, u, *si, (false, role)).0;
        *si = value.unwrap_or(*si);
        if role == ValueRole::Default && response.changed() {
            DefaultFields::specified(ui, field);
        }
        FieldLookup::record(ui, name, &response);
        if label != name {
            response.accessible_name(name);
        }
    });
    ui.end_row();
}

/// A count (number of feeds, passes, …) edited as an integer in `range`.
/// Returns whether it changed.
fn count_field(
    ui: &mut Ui,
    label: &str,
    n: &mut u16,
    range: std::ops::RangeInclusive<u16>,
) -> bool {
    count_input(ui, label, n, range).1
}

fn count_input(
    ui: &mut Ui,
    label: &str,
    n: &mut u16,
    range: std::ops::RangeInclusive<u16>,
) -> (Response, bool) {
    let caption = ui.label(label);
    let field = count_default_field(label);
    let role = DefaultFields::role(ui, field);
    let mut shown = *n;
    let draw = |ui: &mut Ui| {
        let result = spec_input(
            ui,
            DragValue::new(&mut shown).range(range).speed(0.05),
            caption.id,
            role,
        );
        if role == ValueRole::Default {
            fields::default_tag(ui);
        }
        result
    };
    let (response, edited) = if field.is_some() {
        ui.horizontal(draw).inner
    } else {
        draw(ui)
    };
    FieldLookup::record(ui, label, &response);
    ui.end_row();
    if edited {
        *n = shown;
        if role == ValueRole::Default {
            DefaultFields::specified(ui, field);
        }
    }
    (response, edited)
}

fn count_default_field(label: &str) -> Option<DefaultSpecField> {
    Some(match label {
        "Internal trays" => DefaultSpecField::InternalTrays,
        "Feed stage" => DefaultSpecField::FeedStage,
        "Stages" => DefaultSpecField::CompressorStages,
        "Inlets" => DefaultSpecField::Inlets,
        "Segments" | "Sieve trays" => DefaultSpecField::RateSegments,
        "Feeds" => DefaultSpecField::Feeds,
        "Liquid side draws" => DefaultSpecField::LiquidDraws,
        "Vapor side draws" => DefaultSpecField::VaporDraws,
        "Side products" => DefaultSpecField::SideProducts,
        "Pump-arounds" => DefaultSpecField::PumpArounds,
        "Side strippers" => DefaultSpecField::SideStrippers,
        "Passes" => DefaultSpecField::Passes,
        "Outlets" => DefaultSpecField::Outlets,
        _ => return None,
    })
}

fn stage_input(
    ui: &mut Ui,
    label: &str,
    stage: &mut u16,
    range: std::ops::RangeInclusive<u16>,
) -> (bool, bool) {
    stage_input_role(ui, label, stage, range, None)
}

fn stage_input_role(
    ui: &mut Ui,
    label: &str,
    stage: &mut u16,
    range: std::ops::RangeInclusive<u16>,
    tracked_role: Option<ValueRole>,
) -> (bool, bool) {
    let caption = ui.label(label);
    let previous = *stage;
    let role = tracked_role.unwrap_or(ValueRole::Specified);
    let mut draw = |ui: &mut Ui| {
        let result =
            quantity_edit::stage(ui, caption.id, stage, *range.start(), *range.end(), role);
        if role == ValueRole::Default {
            fields::default_tag(ui);
        }
        result
    };
    let (response, error) = if tracked_role.is_some() {
        ui.horizontal(draw).inner
    } else {
        draw(ui)
    };
    FieldLookup::record(ui, label, &response);
    ui.end_row();
    let invalid_draft = error.is_some();
    if let Some(error) = error {
        ui.label("");
        let notice = ui.colored_label(Theme::for_ui(ui).error, error);
        ui.ctx().accesskit_node_builder(notice.id, |node| {
            node.set_live(eframe::egui::accesskit::Live::Polite);
        });
        ui.end_row();
    }
    (
        *stage != previous || (role == ValueRole::Default && response.changed()),
        invalid_draft,
    )
}

/// Note shown in the form of a kind that is drawn only.
fn drawn_only_note(ui: &mut Ui, kind: UnitKind) {
    if let CalculationStatus::DrawnOnly(reason) = kind.calculation_status() {
        let issue = kind
            .issue()
            .map_or_else(String::new, |n| format!(" (#{n})"));
        let warning = Theme::for_ui(ui).warning;
        notice_row(
            ui,
            RichText::new(format!("Not calculated: {kind} {reason}{issue}."))
                .small()
                .color(warning),
        );
    }
}
