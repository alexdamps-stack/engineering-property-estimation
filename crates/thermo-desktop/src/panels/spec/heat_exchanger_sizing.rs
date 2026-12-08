//! Optional FEL sizing basis for the two-stream heat exchanger.

use eframe::egui::Ui;
use flowsheet_core::units::heat_transport::HeatExchangerSizingBasis;

use super::{field_action_name, note_row, quantity_input};
use crate::units::{Quantity, UnitDisplay};

pub(super) fn form(ui: &mut Ui, sizing: &mut Option<HeatExchangerSizingBasis>, units: UnitDisplay) {
    let mut enabled = sizing.is_some();
    if ui.checkbox(&mut enabled, "FEL sizing").changed() {
        *sizing = enabled.then(HeatExchangerSizingBasis::default);
    }
    ui.label("");
    ui.end_row();
    let Some(basis) = sizing else { return };
    for (label, value, quantity) in [
        (
            "Design U",
            &mut basis.overall_u_w_m2_k,
            Quantity::HeatTransferCoefficient,
        ),
        (
            "LMTD correction factor",
            &mut basis.correction_factor,
            Quantity::Factor,
        ),
        (
            "Minimum local approach",
            &mut basis.minimum_approach_k,
            Quantity::TemperatureDifference,
        ),
        (
            "Maximum profile deviation",
            &mut basis.maximum_profile_deviation_k,
            Quantity::TemperatureDifference,
        ),
        (
            "Additional area fraction",
            &mut basis.area_margin_fraction,
            Quantity::Factor,
        ),
    ] {
        let caption = ui.label(label);
        ui.horizontal(|ui| {
            if let Some(si) = value {
                quantity_input(ui, caption.id, si, quantity, units);
                if ui
                    .small_button("×")
                    .accessible_name(field_action_name("Clear", label))
                    .on_hover_text("Clear")
                    .clicked()
                {
                    *value = None;
                }
            } else {
                let mut si = 0.0;
                quantity_input(ui, caption.id, &mut si, quantity, units);
                if si != 0.0
                    || ui
                        .small_button("Set")
                        .accessible_name(field_action_name("Set", label))
                        .on_hover_text("Use the displayed value")
                        .clicked()
                {
                    *value = Some(si);
                }
            }
        });
        ui.end_row();
    }
    note_row(
        ui,
        "Sensible heat only. Enter design U on the area basis, the arrangement factor F, and allowable profile deviation in K.",
    );
}
