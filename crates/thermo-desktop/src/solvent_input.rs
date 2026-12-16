use eframe::egui::{self, Label, TextEdit, Ui, accesskit::Live};
use engineering_desktop_style::{fields, theme::ValueRole};
use property_packages::reactive_analysis::SolventBasis;

use crate::symbols::Theme;
use crate::ui_style::{NUMBER_WIDTH, inspector_grid};
use crate::units::{Measurement, Quantity, UnitDisplay};

#[derive(Clone)]
struct Draft {
    seed: [Option<f64>; 3],
    units: UnitDisplay,
    text: [String; 3],
    attempted: bool,
    carriers: Vec<f64>,
    replace: bool,
}

pub(crate) fn show(
    ui: &mut Ui,
    units: UnitDisplay,
    basis: SolventBasis,
    fractions: Option<&[f64]>,
    flow: Option<f64>,
    amounts: impl Iterator<Item = f64>,
) -> Option<(Vec<f64>, f64)> {
    let carriers: Vec<_> = amounts
        .enumerate()
        .filter_map(|(i, x)| basis.is_carrier(i).then_some(x))
        .collect();
    let source = fractions.and_then(|fractions| basis.unloaded_inputs(fractions));
    let seed = [source.map(|x| x[0]), source.map(|x| x[1]), flow];
    let format = |value: f64| units.decimal().format(value.to_string());
    let id = ui.make_persistent_id("solvent_input");
    let mut draft = ui
        .data_mut(|data| data.get_temp::<Draft>(id))
        .filter(|draft| draft.seed == seed && draft.units == units && draft.carriers == carriers)
        .unwrap_or_else(|| Draft {
            seed,
            units,
            text: [
                seed[0].map(format).unwrap_or_default(),
                seed[1].map(format).unwrap_or_default(),
                Measurement::from_si(flow, units, Quantity::MolarFlow).text,
            ],
            attempted: false,
            carriers,
            replace: false,
        });
    let mut edit = None;
    egui::CollapsingHeader::new("Solvent composition helper").show(ui, |ui| {
        let [min_amine, max_amine] = basis.wt_percent_range();
        let [min_loading, max_loading] = basis.loading_range();
        let amine_range = if min_amine == 0.0 {
            format!("Above 0, up to {} wt%", format(max_amine))
        } else {
            format!(
                "{}–{} wt%",
                units.decimal().format(format!("{min_amine:.4}")),
                units.decimal().format(format!("{max_amine:.4}"))
            )
        };
        let specs = [
            ("Unloaded MEA (wt%)".into(), amine_range),
            (
                "CO₂ loading (mol CO₂/mol MEA)".into(),
                format!("{}–{} mol/mol", format(min_loading), format(max_loading)),
            ),
            (
                format!("Total molar flow ({})", units.symbol(Quantity::MolarFlow)),
                "Finite, above 0".into(),
            ),
        ];
        let grid = inspector_grid(ui, id).show(ui, |ui| {
            let mut values = [None; 3];
            for (index, ((name, range), text)) in specs.into_iter().zip(&mut draft.text).enumerate()
            {
                let label = ui.add(Label::new(name.as_str()).wrap());
                let role = if text.trim().is_empty() {
                    ValueRole::Required
                } else {
                    ValueRole::Specified
                };
                let field = fields::number_edit(
                    ui,
                    role,
                    TextEdit::singleline(text)
                        .id_salt(index)
                        .desired_width(NUMBER_WIDTH),
                )
                .labelled_by(label.id)
                .accessible_name(name);
                if field.gained_focus() {
                    field.scroll_to_me(None);
                }
                ui.end_row();
                ui.label("");
                let value = if index == 2 {
                    let mut measurement = Measurement {
                        text: text.clone(),
                        si: None,
                    };
                    measurement.parse(units, Quantity::MolarFlow);
                    measurement.si.filter(|&si| si > 0.0)
                } else {
                    units.decimal().parse(text).filter(|&value| {
                        if index == 0 {
                            basis.valid_wt_percent(value)
                        } else {
                            (min_loading..=max_loading).contains(&value)
                        }
                    })
                };
                if value.is_none() && (draft.attempted || !text.is_empty()) {
                    let error = format!("Enter a value in range. {range}.");
                    let response = ui.add(
                        Label::new(egui::RichText::new(&error).color(Theme::for_ui(ui).error))
                            .wrap(),
                    );
                    ui.ctx()
                        .accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
                    fields::describe(ui, &field, role, Some(&error));
                } else {
                    ui.add(Label::new(egui::RichText::new(&range).weak()).wrap());
                    fields::describe(ui, &field, role, Some(&range));
                }
                ui.end_row();
                values[index] = value;
            }
            values
        });
        let has_carriers = draft.carriers.iter().any(|&x| x != 0.0);
        if has_carriers {
            ui.checkbox(
                &mut draft.replace,
                "Replace existing nitrogen and oxygen with zero",
            );
        }
        let apply = ui.add_enabled(
            !has_carriers || draft.replace,
            egui::Button::new("Apply solvent composition"),
        );
        if apply.gained_focus() {
            apply.scroll_to_me(None);
        }
        Theme::for_ui(ui).focus_outline(ui, &apply, -1.0);
        if apply.clicked() {
            draft.attempted = true;
            if let [Some(wt_percent), Some(loading), Some(flow)] = grid.inner
                && let Ok(fractions) = basis.mole_fractions(wt_percent, loading)
            {
                edit = Some((fractions, flow));
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, draft));
    edit
}
