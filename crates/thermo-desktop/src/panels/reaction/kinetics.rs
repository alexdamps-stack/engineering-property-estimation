//! Kinetic inputs and the temporary values of inactive editor variants.

use eframe::egui::{self, ComboBox, RichText, Ui};
use engineering_desktop_style::{fields, semibold, theme::ValueRole};
use flowsheet_core::{
    Arrhenius, ConcentrationBasis, KineticReaction, KineticUnits, LhhwTerm, RateBasis, RateLaw,
    RateTerm, ReactingPhase, ReactionExtent,
};

use super::{correlation_row, entry_rows, scientific};
use crate::panels::spec::{choice, opt_field, quantity_input, value_field};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay, starting_value};

#[derive(Default)]
pub(super) struct Draft {
    inactive_law: Option<RateLaw>,
}

impl Draft {
    fn switch_law(&mut self, r: &mut KineticReaction, lhhw: bool) {
        let next = self
            .inactive_law
            .take()
            .filter(|law| matches!(law, RateLaw::Lhhw { .. }) == lhhw)
            .unwrap_or_else(|| new_law(lhhw));
        self.inactive_law = Some(std::mem::replace(&mut r.rate, next));
    }

    fn edit_orders(&mut self, r: &mut KineticReaction) {
        if let Some(inactive) = &mut self.inactive_law {
            std::mem::swap(&mut r.rate, inactive);
            r.make_orders_explicit();
            std::mem::swap(&mut r.rate, inactive);
            r.orders_from_stoichiometry = true;
        }
        r.make_orders_explicit();
    }
}

fn new_law(lhhw: bool) -> RateLaw {
    if lhhw {
        RateLaw::Lhhw {
            kinetic: Arrhenius::default(),
            driving_forward: LhhwTerm::default(),
            driving_reverse: None,
            adsorption: Vec::new(),
            exponent: 1.0,
        }
    } else {
        RateLaw::PowerLaw {
            forward: RateTerm::default(),
            reverse: None,
        }
    }
}

pub(super) fn new_reaction(coefficients: Vec<(String, f64)>) -> KineticReaction {
    KineticReaction {
        coefficients,
        phase: ReactingPhase::Vapor,
        basis: ConcentrationBasis::MolarConcentration,
        rate_basis: RateBasis::ReactorVolume,
        orders_from_stoichiometry: true,
        rate: new_law(false),
    }
}

pub(in crate::panels) fn extent_form(
    ui: &mut Ui,
    extent: &mut ReactionExtent,
    state_id: egui::Id,
    coefficients: &[(String, f64)],
    u: UnitDisplay,
) {
    let current = matches!(extent, ReactionExtent::MolarExtent(_)) as usize;
    if let Some(next) = choice(ui, "Extent", current, &["Conversion", "Molar extent"]) {
        let cached = ui.data_mut(|data| data.remove_temp::<ReactionExtent>(state_id));
        let restored = cached
            .filter(|value| matches!(value, ReactionExtent::MolarExtent(_)) == (next == 1))
            .unwrap_or_else(|| {
                if next == 0 {
                    ReactionExtent::default()
                } else {
                    ReactionExtent::MolarExtent(None)
                }
            });
        let previous = std::mem::replace(extent, restored);
        ui.data_mut(|data| data.insert_temp(state_id, previous));
    }
    match extent {
        ReactionExtent::Conversion { key, fraction } => {
            let label = ui.label("Key reactant");
            let reactants: Vec<&String> = coefficients
                .iter()
                .filter(|(_, v)| *v < 0.0)
                .map(|(c, _)| c)
                .collect();
            // The id is scoped by the enclosing per-reaction grid.
            let role = if key.is_some() {
                ValueRole::Specified
            } else {
                ValueRole::Required
            };
            fields::field(ui, role, |ui| {
                ComboBox::from_id_salt("key")
                    .selected_text(
                        key.as_deref()
                            .map_or_else(|| fields::required_text(ui), |key| semibold(ui, key)),
                    )
                    .show_ui(ui, |ui| {
                        for id in reactants {
                            ui.selectable_value(key, Some(id.clone()), id.as_str());
                        }
                    })
                    .response
            })
            .labelled_by(label.id);
            ui.end_row();
            opt_field(ui, "Conversion", fraction, Quantity::Fraction, u);
        }
        ReactionExtent::MolarExtent(e) => opt_field(ui, "Extent", e, Quantity::MolarFlow, u),
    }
}

pub(super) fn unit_label(dimensions: KineticUnits, units: UnitDisplay) -> String {
    let mut numerator = Vec::new();
    let mut denominator = Vec::new();
    for (symbol, power) in [
        ("mol", dimensions.mole),
        ("m", dimensions.metre),
        ("kg", dimensions.kilogram),
        ("s", dimensions.second),
        ("Pa", dimensions.pascal),
        ("K", dimensions.kelvin),
    ] {
        if !power.is_finite() {
            return "—".into();
        }
        let target = if power > 0.0 {
            &mut numerator
        } else if power < 0.0 {
            &mut denominator
        } else {
            continue;
        };
        let power = power.abs();
        target.push(match power {
            1.0 => symbol.to_owned(),
            2.0 => format!("{symbol}²"),
            3.0 => format!("{symbol}³"),
            _ => format!("{symbol}^{}", units.decimal().format(power.to_string())),
        });
    }
    let numerator = if numerator.is_empty() {
        "1".into()
    } else {
        numerator.join("·")
    };
    match denominator.as_slice() {
        [] => numerator,
        [unit] => format!("{numerator}/{unit}"),
        _ => format!("{numerator}/({})", denominator.join("·")),
    }
}

/// Opening a required constant must never supply a rate to the solver.
fn missing_k0(ui: &mut Ui, id: egui::Id, units: UnitDisplay, name: &str) -> Option<f64> {
    let draft_id = id.with(name);
    let Some((mut text, opening)) = ui.data_mut(|d| d.remove_temp::<(String, bool)>(draft_id))
    else {
        let button = fields::empty_field(
            ui,
            ValueRole::Required,
            crate::ui_style::NUMBER_WIDTH,
            "Enter value",
        )
        .accessible_name(format!("Enter {name}"));
        Theme::for_ui(ui).focus_outline(ui, &button, -1.0);
        if button.clicked() {
            ui.data_mut(|d| d.insert_temp(draft_id, (String::new(), true)));
            ui.request_repaint();
        }
        return None;
    };
    let role = if text.is_empty() {
        ValueRole::Required
    } else {
        ValueRole::Specified
    };
    let response = fields::number_edit(
        ui,
        role,
        egui::TextEdit::singleline(&mut text)
            .id(draft_id.with("input"))
            .desired_width(crate::ui_style::NUMBER_WIDTH),
    )
    .accessible_name(name);
    if opening {
        response.request_focus();
    }
    let parsed = units.decimal().parse(&text).filter(|&v| v >= 0.0);
    let error = !text.is_empty() && parsed.is_none();
    let hint = if error {
        "Enter a finite, nonnegative number."
    } else {
        "Press Enter to accept."
    };
    fields::describe(ui, &response, role, Some(hint));
    ui.label(RichText::new(hint).small());
    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        return parsed;
    }
    if response.has_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.data_mut(|d| d.insert_temp(draft_id, (text, false)));
    } else {
        ui.request_repaint();
    }
    None
}

/// Arrhenius parameters as grid rows.
fn arrhenius_rows(
    ui: &mut Ui,
    k: &mut Arrhenius,
    dimensions: KineticUnits,
    units: UnitDisplay,
    name: &str,
) {
    let k0 = ui.label("k0").on_hover_text("Pre-exponential factor");
    let symbol = unit_label(dimensions, units);
    ui.horizontal_wrapped(|ui| {
        match &mut k.pre_exponential {
            Some(v) => {
                let response = ui.add(scientific(ui, v)).labelled_by(k0.id);
                ui.ctx()
                    .accesskit_node_builder(response.id, |node| node.set_description(&symbol));
                if ui.small_button("×").accessible_name("Clear k0").clicked() {
                    k.pre_exponential = None;
                }
            }
            None => {
                k.pre_exponential = missing_k0(ui, k0.id, units, name);
            }
        }
        ui.label(RichText::new(symbol).weak());
    });
    ui.end_row();
    value_field(
        ui,
        "E",
        &mut k.activation_energy_j_mol,
        Quantity::ActivationEnergy,
        units,
    );
    let n = ui.label("n").on_hover_text("Temperature exponent");
    ui.add(crate::units::decimal_drag(ui, &mut k.temperature_exponent).speed(0.01))
        .labelled_by(n.id);
    ui.end_row();
    let mut referenced = k.reference_temperature_k.is_some();
    let t_ref = ui.label("T ref");
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut referenced, "")
            .accessible_name("Use reference temperature")
            .on_hover_text(
                "k0 at a reference temperature: k = k0 (T/Tref)^n exp(-E/R (1/T - 1/Tref))",
            )
            .changed()
        {
            k.reference_temperature_k = referenced.then(|| starting_value(Quantity::Temperature));
        }
        if let Some(t) = &mut k.reference_temperature_k {
            quantity_input(ui, t_ref.id, t, Quantity::Temperature, units);
        } else {
            ui.label(RichText::new("k = k0 T^n exp(-E/RT)").small().weak());
        }
    });
    ui.end_row();
}

fn lhhw_term(
    ui: &mut Ui,
    label: &str,
    term: &mut LhhwTerm,
    total_order: Option<f64>,
    basis: ConcentrationBasis,
    components: &[String],
    units: UnitDisplay,
) {
    let order = total_order.unwrap_or_else(|| term.orders.iter().map(|(_, order)| order).sum());
    let symbol = unit_label(KineticUnits::lhhw_term(basis, order), units);
    correlation_row(ui, &format!("{label} ({symbol})"), &mut term.constant);
    if total_order.is_none() {
        entry_rows(
            ui,
            &mut term.orders,
            components,
            &Theme::for_ui(ui),
            "Order; 0 = not in this term",
        );
    }
}

const BASES: [(ConcentrationBasis, &str); 6] = [
    (
        ConcentrationBasis::MolarConcentration,
        "Molar concentration (mol/m³)",
    ),
    (
        ConcentrationBasis::MassConcentration,
        "Mass concentration (kg/m³)",
    ),
    (ConcentrationBasis::MoleFraction, "Mole fraction"),
    (ConcentrationBasis::MassFraction, "Mass fraction"),
    (ConcentrationBasis::PartialPressure, "Partial pressure (Pa)"),
    (ConcentrationBasis::Fugacity, "Fugacity (Pa)"),
];

pub(super) fn show(
    ui: &mut Ui,
    r: &mut KineticReaction,
    components: &[String],
    units: UnitDisplay,
    draft: &mut Draft,
) {
    let theme = Theme::for_ui(ui);
    let phase = matches!(r.phase, ReactingPhase::Liquid) as usize;
    match choice(ui, "Phase", phase, &["Vapor", "Liquid"]) {
        Some(0) => r.phase = ReactingPhase::Vapor,
        Some(_) => r.phase = ReactingPhase::Liquid,
        None => {}
    }
    let label = ui.label("Basis");
    ComboBox::from_id_salt("basis")
        .selected_text(
            BASES
                .iter()
                .find(|(b, _)| *b == r.basis)
                .map_or("", |(_, l)| l),
        )
        .show_ui(ui, |ui| {
            for (b, l) in BASES {
                ui.selectable_value(&mut r.basis, b, l);
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
    let per = matches!(r.rate_basis, RateBasis::CatalystMass) as usize;
    match choice(ui, "Rate per", per, &["Reactor volume", "Catalyst mass"]) {
        Some(0) => r.rate_basis = RateBasis::ReactorVolume,
        Some(_) => r.rate_basis = RateBasis::CatalystMass,
        None => {}
    }
    let law = matches!(r.rate, RateLaw::Lhhw { .. }) as usize;
    if let Some(next) = choice(ui, "Rate law", law, &["Power law", "LHHW"]) {
        draft.switch_law(r, next == 1);
    }
    if r.orders_from_stoichiometry {
        ui.label("Orders");
        ui.horizontal(|ui| {
            ui.label("From stoichiometry");
            if ui
                .small_button("Edit")
                .accessible_name("Edit orders")
                .clicked()
            {
                draft.edit_orders(r);
            }
        });
        ui.end_row();
    }
    let from_stoichiometry = r.orders_from_stoichiometry;
    let stoichiometric_order = |reverse| {
        from_stoichiometry.then(|| {
            r.effective_orders(&[], reverse)
                .map(|(_, order)| order)
                .sum()
        })
    };
    let (forward_order, reverse_order) = (stoichiometric_order(false), stoichiometric_order(true));
    let power_units = |term: &RateTerm, order: Option<f64>| {
        let order = order.unwrap_or_else(|| term.orders.iter().map(|(_, order)| order).sum());
        KineticUnits::power_law(r.basis, r.rate_basis, order, &term.constant)
    };
    match &mut r.rate {
        RateLaw::PowerLaw { forward, reverse } => {
            ui.label(RichText::new("Forward").strong());
            ui.end_row();
            let dimensions = power_units(forward, forward_order);
            arrhenius_rows(ui, &mut forward.constant, dimensions, units, "forward k0");
            if !from_stoichiometry {
                entry_rows(
                    ui,
                    &mut forward.orders,
                    components,
                    &theme,
                    "Order; 0 = not in the rate",
                );
            }
            let mut reversible = reverse.is_some();
            ui.label("");
            if ui.checkbox(&mut reversible, "Reversible").changed() {
                *reverse = reversible.then(RateTerm::default);
            }
            ui.end_row();
            if let Some(rev) = reverse {
                ui.label(RichText::new("Reverse").strong());
                ui.end_row();
                let dimensions = power_units(rev, reverse_order);
                arrhenius_rows(ui, &mut rev.constant, dimensions, units, "reverse k0");
                if !from_stoichiometry {
                    entry_rows(
                        ui,
                        &mut rev.orders,
                        components,
                        &theme,
                        "Order; 0 = not in the rate",
                    );
                }
            }
        }
        RateLaw::Lhhw {
            kinetic,
            driving_forward,
            driving_reverse,
            adsorption,
            exponent,
        } => {
            ui.label(RichText::new("Kinetic factor").strong())
                .on_hover_text("Each driving and adsorption term is dimensionless after multiplying by the basis powers.");
            ui.end_row();
            let dimensions = KineticUnits::lhhw_kinetic(r.rate_basis, kinetic);
            arrhenius_rows(ui, kinetic, dimensions, units, "k0");
            ui.label(RichText::new("Driving force").strong());
            ui.end_row();
            lhhw_term(
                ui,
                "Forward K",
                driving_forward,
                forward_order,
                r.basis,
                components,
                units,
            );
            let mut reversible = driving_reverse.is_some();
            ui.label("");
            if ui.checkbox(&mut reversible, "Reverse term").changed() {
                *driving_reverse = reversible.then(LhhwTerm::default);
            }
            ui.end_row();
            if let Some(rev) = driving_reverse {
                lhhw_term(
                    ui,
                    "Reverse K",
                    rev,
                    reverse_order,
                    r.basis,
                    components,
                    units,
                );
            }
            ui.label(RichText::new("Adsorption").strong());
            ui.end_row();
            let mut remove = None;
            for (i, term) in adsorption.iter_mut().enumerate() {
                ui.label(format!("Term {}", i + 1));
                if ui.small_button("Remove term").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
                lhhw_term(ui, "K", term, None, r.basis, components, units);
            }
            if let Some(i) = remove {
                adsorption.remove(i);
            }
            ui.label("");
            if ui.small_button("Add adsorption term").clicked() {
                adsorption.push(LhhwTerm::default());
            }
            ui.end_row();
            let label = ui.label("Exponent m");
            ui.add(
                crate::units::decimal_drag(ui, exponent)
                    .speed(0.1)
                    .range(0.0..=f64::MAX)
                    .clamp_existing_to_range(false),
            )
            .labelled_by(label.id);
            ui.end_row();
        }
    }
}
