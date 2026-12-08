//! Rate expression and temperature checks for the reaction editor.

use std::collections::BTreeMap;

use eframe::egui::{Response, RichText, Ui};
use flowsheet_core::{
    Arrhenius, BatchThermal, ConcentrationBasis, EquilibriumConstant, KineticReaction,
    KineticUnits, PlugFlowThermal, PortRef, RateLaw, ReactionDefinition, ReactionSetId,
    SeparatorThermal, UnitSpec,
};
use flowsheet_project::Currency;

use super::kinetics::unit_label;
use super::{Chemistry, ReactionTarget};
use crate::editor::Editor;
use crate::units::{Quantity, UnitDisplay, decimal_drag, format_quantity};

const ROOM_TEMPERATURE_K: f64 = 298.15;

#[derive(Default)]
pub(super) struct CheckEditor {
    overrides: BTreeMap<ReactionTarget, f64>,
}

impl CheckEditor {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        ed: &mut Editor,
        target: ReactionTarget,
        definition: &ReactionDefinition,
        chemistry: &Chemistry,
        equation_pending: bool,
    ) {
        if matches!(definition, ReactionDefinition::Conversion(_)) {
            return;
        }
        ui.add_space(4.0);
        if equation_pending {
            ui.strong("Checks for the applied equation");
        }
        if let ReactionDefinition::Kinetic(reaction) = definition {
            ui.monospace(rate_expression(reaction, chemistry, ed.display()));
        }
        let units = ed.display();
        let overridden = self.overrides.get(&target).copied();
        let (mut t, source) = match overridden {
            Some(t) => (t, None),
            None => match reactor_temperature(ed, target.0) {
                Some((t, reactor)) => (t, Some(format!("Outlet of {reactor}"))),
                None => (ROOM_TEMPERATURE_K, Some("Default".into())),
            },
        };
        ui.horizontal_wrapped(|ui| {
            let q = Quantity::Temperature;
            let label = ui.label("Check temperature");
            let mut shown = units.si_to_display(q, t);
            let response = ui
                .add(
                    decimal_drag(ui, &mut shown)
                        .speed(units.drag_speed(q))
                        .max_decimals(6)
                        .custom_parser(move |text| units.parse_quantity(q, text)),
                )
                .labelled_by(label.id);
            ui.label(units.symbol(q));
            let description = format_quantity(units, q, units.display_to_si(q, shown));
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_description(description);
            });
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
            if response.changed() && !ui.is_sizing_pass() {
                t = units.display_to_si(q, shown);
                self.overrides.insert(target, t);
            }
            if let Some(source) = source {
                ui.label(RichText::new(source).weak());
            }
            if overridden.is_some() && ui.button("Reset check temperature").clicked() {
                self.overrides.remove(&target);
                t = reactor_temperature(ed, target.0).map_or(ROOM_TEMPERATURE_K, |(t, _)| t);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            match definition {
                ReactionDefinition::Conversion(_) => (),
                ReactionDefinition::Kinetic(reaction) => kinetic_values(ui, reaction, t, units),
                ReactionDefinition::Equilibrium(reaction) => {
                    let package = ed
                        .package
                        .as_ref()
                        .expect("reaction editor requires a package");
                    let checked = ed
                        .package_cache
                        .get(package)
                        .built
                        .as_ref()
                        .map_err(Clone::clone)
                        .and_then(|prepared| reaction.check_at(prepared.package(), t));
                    match checked {
                        Ok(check) => {
                            if matches!(reaction.constant, EquilibriumConstant::Correlation(_)) {
                                readout(ui, "ln K", Ok(units.value(check.ln_k)));
                            }
                            readout(ui, "K", check.k.map(|k| units.value(k)));
                            readout(
                                ui,
                                "ΔG°",
                                check
                                    .delta_g_j_mol
                                    .map(|g| format_quantity(units, Quantity::MolarEnthalpy, g)),
                            );
                        }
                        Err(reason) => unavailable(ui, reason),
                    }
                }
            }
        });
        ui.add_space(4.0);
    }
}

fn reactor_temperature(ed: &mut Editor, set: Option<ReactionSetId>) -> Option<(f64, String)> {
    let set = set?;
    let current = ed
        .result_values()
        .is_some()
        .then(|| (ed.fingerprints(), ed.input_issues()));
    ed.fs.units().find_map(|unit| {
        if unit.spec.reaction_set()?.1 != Some(set) {
            return None;
        }
        let calculated = || {
            let (fingerprints, issues) = current.as_ref()?;
            let status = ed.unit_status(unit.id, fingerprints, issues);
            ed.unit_result_values(unit.id, status)?;
            let results = ed.result_values()?;
            let outlet = ed.fs.stream_at(PortRef::new(unit.id, 1))?;
            if results.stream_currency(&ed.fs, outlet.id, fingerprints) != Currency::Current {
                return None;
            }
            Some(
                results
                    .streams
                    .get(&outlet.id)?
                    .state
                    .as_ref()?
                    .temperature_k,
            )
        };
        let specified = || match &unit.spec {
            UnitSpec::Cstr {
                thermal: SeparatorThermal::OutletTemperature(t),
                ..
            }
            | UnitSpec::EquilibriumReactor {
                thermal: SeparatorThermal::OutletTemperature(t),
                ..
            }
            | UnitSpec::PlugFlow {
                thermal: PlugFlowThermal::Isothermal(t),
                ..
            }
            | UnitSpec::Batch {
                thermal: BatchThermal::Isothermal(t),
                ..
            } => *t,
            _ => None,
        };
        calculated()
            .or_else(specified)
            .filter(|t| t.is_finite() && *t > 0.0)
            .map(|t| (t, unit.name.clone()))
    })
}

fn kinetic_values(ui: &mut Ui, reaction: &KineticReaction, t: f64, units: UnitDisplay) {
    let check = match reaction.rate.check_at(t) {
        Ok(check) => check,
        Err(reason) => {
            unavailable(ui, reason);
            return;
        }
    };
    let (forward, reverse) = match &reaction.rate {
        RateLaw::PowerLaw { forward, reverse } => (
            forward.orders.as_slice(),
            reverse.as_ref().map(|r| r.orders.as_slice()),
        ),
        RateLaw::Lhhw {
            driving_forward,
            driving_reverse,
            ..
        } => (
            driving_forward.orders.as_slice(),
            driving_reverse.as_ref().map(|r| r.orders.as_slice()),
        ),
    };
    let total = |orders: &[(String, f64)], reverse| {
        reaction
            .effective_orders(orders, reverse)
            .map(|(_, order)| order)
            .sum::<f64>()
    };
    let forward_order = total(forward, false);
    // At a fixed temperature there is no separate kelvin power in k's units.
    let evaluated = Arrhenius::default();
    let rate_units =
        |order| KineticUnits::power_law(reaction.basis, reaction.rate_basis, order, &evaluated);
    let format = |value: Result<f64, String>, dimensions| {
        value.map(|value| {
            let value = units.value(value);
            let symbol = unit_label(dimensions, units);
            if symbol == "1" {
                value
            } else {
                format!("{value} {symbol}")
            }
        })
    };
    if let Some(value) = check.kinetic_factor {
        let dimensions = KineticUnits::lhhw_kinetic(reaction.rate_basis, &evaluated);
        readout(ui, "k_L", format(value, dimensions)).on_hover_text("Shared LHHW kinetic factor");
    }
    readout(ui, "k", format(check.forward, rate_units(forward_order)));
    if let (Some(orders), Some(reverse), Some(ratio)) = (reverse, check.reverse, check.ratio) {
        let reverse_order = total(orders, true);
        let dimensions = KineticUnits::lhhw_term(reaction.basis, forward_order - reverse_order);
        readout(ui, "k′", format(reverse, rate_units(reverse_order)));
        readout(ui, "K", format(ratio, dimensions))
            .on_hover_text("Forward rate constant divided by reverse rate constant");
    }
}

fn unavailable(ui: &mut Ui, reason: impl AsRef<str>) {
    ui.label(format!("Check unavailable ({})", reason.as_ref()));
}

fn readout(ui: &mut Ui, name: &str, value: Result<String, String>) -> Response {
    let text = match value {
        Ok(value) => format!("{name} = {value}"),
        Err(reason) => format!("{name} unavailable ({reason})"),
    };
    ui.monospace(text)
}

fn rate_expression(
    reaction: &KineticReaction,
    chemistry: &Chemistry,
    units: UnitDisplay,
) -> String {
    let symbol = match reaction.basis {
        ConcentrationBasis::MolarConcentration | ConcentrationBasis::MassConcentration => "c",
        ConcentrationBasis::MoleFraction | ConcentrationBasis::MassFraction => "x",
        ConcentrationBasis::PartialPressure => "p",
        ConcentrationBasis::Fugacity => "f",
    };
    let term = |constant: &str, orders: &[(String, f64)], reverse| {
        format_term(
            constant,
            symbol,
            chemistry,
            units,
            reaction.effective_orders(orders, reverse),
        )
    };
    match &reaction.rate {
        RateLaw::PowerLaw { forward, reverse } => {
            let mut expression = format!("r = {}", term("k", &forward.orders, false));
            if let Some(reverse) = reverse {
                expression.push_str(&format!(" − {}", term("k′", &reverse.orders, true)));
            }
            expression
        }
        RateLaw::Lhhw {
            driving_forward,
            driving_reverse,
            adsorption,
            exponent,
            ..
        } => {
            let mut driving = term("K₁", &driving_forward.orders, false);
            if let Some(reverse) = driving_reverse {
                driving.push_str(&format!(" − {}", term("K₂", &reverse.orders, true)));
            }
            if adsorption.is_empty() {
                return format!("r = k_L·({driving})");
            }
            let denominator = adsorption
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    format_term(
                        &format!("A{}", i + 1),
                        symbol,
                        chemistry,
                        units,
                        a.orders.iter().map(|(id, order)| (id.as_str(), *order)),
                    )
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let exponent = units.decimal().format(exponent.to_string());
            format!("r = k_L·({driving}) / ({denominator})^({exponent})")
        }
    }
}

fn format_term<'a>(
    constant: &str,
    symbol: &str,
    chemistry: &Chemistry,
    units: UnitDisplay,
    orders: impl Iterator<Item = (&'a str, f64)>,
) -> String {
    let mut term = constant.to_owned();
    for (id, order) in orders.filter(|(_, order)| *order != 0.0) {
        term.push_str(&format!("·{symbol}({})", chemistry.formula(id)));
        if order != 1.0 {
            term.push_str(&format!("^({})", units.decimal().format(order.to_string())));
        }
    }
    term
}
