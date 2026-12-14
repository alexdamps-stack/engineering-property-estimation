use eframe::egui::{TextEdit, Ui};
use flowsheet_core::UnitId;
use flowsheet_project::{Fingerprints, HeaterSizingBasis, HeaterUtilityMode};

use crate::editor::Editor;
use crate::panels::inspector::wrapped_note;
use crate::panels::{draft_value, numeric_readout, result_warning};
use crate::ui_style::inspector_grid;

pub(super) fn show(ui: &mut Ui, ed: &Editor, id: UnitId, fingerprints: &Fingerprints) {
    let Some(results) = ed.result_values() else {
        return;
    };
    ui.collapsing("FEL heater sizing", |ui| {
        wrapped_note(ui, "Use the profile assigned to the heater's Q stream. This screen assumes sensible process heating with liquid water or condensing steam.");
        let draft_id = ui.make_persistent_id(("heater_sizing", ed.project_generation, id));
        let mut fields = ui.data_mut(|data| data.get_temp::<[String; 3]>(draft_id).unwrap_or_default());
        inspector_grid(ui, ("heater_sizing_inputs", id)).show(ui, |ui| {
            for (label, field) in [
                "Effective U [W/(m² K)]",
                "Minimum approach (K)",
                "Duty margin fraction",
            ].into_iter().zip(&mut fields) {
                let label = ui.label(label);
                let blank = field.trim().is_empty();
                draft_value(ui, TextEdit::singleline(field).desired_width(84.0), blank, true)
                    .labelled_by(label.id);
                ui.end_row();
            }
        });
        if fields.iter().any(|field| field.trim().is_empty()) {
            wrapped_note(ui, "Enter all three sizing inputs. Use 0.10 for a 10% duty margin.");
        } else if let [Ok(u), Ok(approach), Ok(margin)] = fields.each_ref().map(|field| field.trim().parse()) {
            let basis = HeaterSizingBasis {
                effective_u_w_m2_k: u,
                minimum_approach_k: approach,
                duty_margin_fraction: margin,
            };
            match results.size_heater(&ed.fs, &ed.utilities, fingerprints, id, basis) {
                Ok(estimate) => {
                    if let Some(profile) = ed.utilities.profile(estimate.utility_profile) {
                        let mode = match estimate.mode {
                            HeaterUtilityMode::CountercurrentLiquidWater => "Countercurrent liquid water",
                            HeaterUtilityMode::IsothermalSteamCondensation => "Isothermal steam condensation",
                        };
                        ui.label(format!("{mode} ({})", profile.name));
                    }
                    inspector_grid(ui, ("heater_sizing_results", id)).show(ui, |ui| {
                        for (label, value, unit) in [
                            ("Design surface", estimate.design_surface_m2, "m²"),
                            ("Design heat duty", estimate.design_duty_w, "W"),
                            ("Design utility flow", estimate.design_utility_mass_flow_kg_s, "kg/s"),
                            ("Hot-end approach", estimate.hot_end_approach_k, "K"),
                            ("Cold-end approach", estimate.cold_end_approach_k, "K"),
                            ("Log mean temperature difference", estimate.lmtd_k, "K"),
                        ] {
                            ui.label(label);
                            numeric_readout(ui, format!("{value:.6e}"), unit, false);
                            ui.end_row();
                        }
                    });
                }
                Err(error) => result_warning(ui, &error.to_string(), false),
            }
        } else {
            result_warning(ui, "Enter a number in each sizing field.", false);
        }
        wrapped_note(ui, "Thermal surface only. Sizing inputs are kept for this editing session.");
        ui.data_mut(|data| data.insert_temp(draft_id, fields));
    });
}
