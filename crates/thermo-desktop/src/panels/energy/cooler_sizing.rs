use eframe::egui::{self, Ui};
use flowsheet_core::StreamId;
use flowsheet_project::{
    CoolerProcessRegime, CoolerSizingBasis, Fingerprints, cooler_on_utility_stream, size_cooler,
};

use crate::panels::{draft_value, result_value};
use crate::{editor::Editor, symbols::Theme};

pub(in crate::panels) fn show(ui: &mut Ui, ed: &Editor, id: StreamId, fingerprints: &Fingerprints) {
    if cooler_on_utility_stream(&ed.fs, id).is_none() {
        return;
    }
    egui::CollapsingHeader::new("Cooler sizing · FEL-1/2")
        .id_salt(id)
        .show(ui, |ui| {
            let key = ui
                .scope_id()
                .with(("cooler_sizing", ed.project_generation, id));
            let mut draft =
                ui.data_mut(|data| data.get_temp::<[String; 3]>(key).unwrap_or_default());
            egui::Grid::new(("cooler_sizing_basis", id))
                .num_columns(2)
                .show(ui, |ui| {
                    for (field, label) in draft.iter_mut().zip([
                        "Effective U (W/(m² K))",
                        "Minimum approach (K)",
                        "Duty margin fraction",
                    ]) {
                        let label = ui.label(label);
                        let blank = field.trim().is_empty();
                        draft_value(
                            ui,
                            egui::TextEdit::singleline(field).desired_width(90.0),
                            blank,
                            true,
                        )
                        .labelled_by(label.id);
                        ui.end_row();
                    }
                });
            ui.data_mut(|data| data.insert_temp(key, draft.clone()));
            ui.weak("Enter a fraction, such as 0.15 for 15%. Sizing inputs are session-only.");
            ui.weak("Counterflow, constant effective U and linear sensible temperature profiles.");
            let theme = Theme::for_ui(ui);
            if draft.iter().any(|field| field.trim().is_empty()) {
                return;
            }
            let [Ok(u), Ok(approach), Ok(margin)] = draft.map(|field| field.trim().parse()) else {
                ui.colored_label(theme.warning, "Enter a number in each design basis field.");
                return;
            };
            let Some(results) = &ed.results else {
                ui.weak("Solve the Cooler and its streams to calculate sizing.");
                return;
            };
            let result = size_cooler(
                &ed.fs,
                &ed.utilities,
                results,
                fingerprints,
                id,
                CoolerSizingBasis {
                    effective_u_w_m2_k: u,
                    minimum_approach_k: approach,
                    duty_margin_fraction: margin,
                },
            );
            let sizing = match result {
                Ok(sizing) => sizing,
                Err(error) => {
                    ui.colored_label(theme.warning, error.to_string());
                    return;
                }
            };
            let value = |number| ed.display().value(number);
            result_value(
                ui,
                format!(
                    "Design heat removal {} W · process duty {} W",
                    value(sizing.design_heat_removal_w),
                    value(sizing.process_duty_w),
                ),
                false,
            );
            result_value(
                ui,
                format!(
                    "Terminal approaches {} K hot end · {} K cold end",
                    value(sizing.hot_end_approach_k),
                    value(sizing.cold_end_approach_k),
                ),
                false,
            );
            match sizing.surface {
                Ok(surface) => {
                    let regime = match surface.process_regime {
                        CoolerProcessRegime::Sensible => "Sensible process cooling",
                        CoolerProcessRegime::IsothermalCondensation => {
                            "Isothermal process condensation"
                        }
                    };
                    result_value(
                        ui,
                        format!(
                            "{regime} · LMTD {} K · design UA {} W/K",
                            value(surface.lmtd_k),
                            value(surface.design_ua_w_k),
                        ),
                        false,
                    );
                    result_value(
                        ui,
                        egui::RichText::new(format!(
                            "Design area {} m²",
                            value(surface.design_area_m2)
                        ))
                        .strong(),
                        false,
                    );
                }
                Err(error) => {
                    ui.colored_label(theme.warning, format!("Area unavailable · {error}"));
                }
            }
        });
}
