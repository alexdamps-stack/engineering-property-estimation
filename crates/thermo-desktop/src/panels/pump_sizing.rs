use eframe::egui::{self, Ui};
use flowsheet_core::UnitId;
use flowsheet_project::{Fingerprints, PumpSizingBasis};

use super::inspector::wrapped_note;
use super::{draft_value, numeric_readout, result_warning};
use crate::editor::{Editor, ItemStatus};
use crate::ui_style::inspector_grid;
use crate::units::DecimalSeparator;

#[derive(Clone, Default)]
struct Inputs {
    efficiency: String,
    margin: String,
    npsh: String,
}

impl Inputs {
    fn basis(&self, decimal: DecimalSeparator) -> Result<PumpSizingBasis, &'static str> {
        let pump_efficiency = decimal
            .parse(&self.efficiency)
            .ok_or("Enter a finite pump efficiency as a fraction.")?;
        let driver_service_margin = decimal
            .parse(&self.margin)
            .ok_or("Enter a finite driver service margin as a fraction.")?;
        let npsh = self.npsh.trim();
        let vendor_npsh_required_m = if npsh.is_empty() {
            None
        } else {
            Some(
                decimal
                    .parse(npsh)
                    .ok_or("Enter a finite vendor NPSH required in metres.")?,
            )
        };
        Ok(PumpSizingBasis {
            pump_efficiency,
            driver_service_margin,
            vendor_npsh_required_m,
        })
    }
}

pub(super) fn panel(ui: &mut Ui, ed: &Editor, id: UnitId, status: ItemStatus, fps: &Fingerprints) {
    ui.collapsing("FEL pump sizing", |ui| {
        if !matches!(status, ItemStatus::Solved | ItemStatus::Warning) {
            ui.label("Solve the current flowsheet to size this pump.");
            return;
        }
        let Some(results) = ed.result_values() else {
            return;
        };
        let decimal = ed.display().decimal();
        wrapped_note(ui, "Preliminary liquid duty point and direct-coupled driver output. Inputs are temporary.");
        let key = ui.make_persistent_id(("pump_sizing_inputs", ed.project_generation, id));
        let mut inputs = ui.data(|data| data.get_temp::<Inputs>(key)).unwrap_or_default();
        inspector_grid(ui, ("pump_sizing_basis", id)).show(ui, |ui| {
            for (label, input, required) in [
                ("Pump efficiency (fraction)", &mut inputs.efficiency, true),
                ("Driver service margin (fraction)", &mut inputs.margin, true),
                ("Vendor NPSH required (m, optional)", &mut inputs.npsh, false),
            ] {
                let label = ui.label(label);
                let blank = input.trim().is_empty();
                draft_value(ui, egui::TextEdit::singleline(input).desired_width(85.0), blank, required)
                    .labelled_by(label.id);
                ui.end_row();
            }
        });
        let estimate = inputs
            .basis(decimal)
            .map_err(str::to_owned)
            .and_then(|basis| results.size_pump(&ed.fs, fps, id, basis));
        ui.data_mut(|data| data.insert_temp(key, inputs));
        let estimate = match estimate {
            Ok(estimate) => estimate,
            Err(message) => {
                wrapped_note(ui, message);
                return;
            }
        };
        inspector_grid(ui, ("pump_sizing_results", id)).show(ui, |ui| {
            let mut rows = vec![
                ("Design inlet flow", estimate.flow_m3_s, "m³/s"),
                ("Design differential head", estimate.head_m, "m"),
                ("Design hydraulic power", estimate.hydraulic_power_w, "W"),
                ("Estimated pump shaft power", estimate.shaft_power_w, "W"),
                ("Preliminary driver output rating", estimate.driver_rating_w, "W"),
            ];
            if let Ok(available) = estimate.npsh_available_m {
                rows.push(("Inlet NPSH estimate", available, "m"));
            }
            if let Some(margin) = estimate.npsh_margin_m {
                rows.push(("NPSH margin", margin, "m"));
            }
            for (label, value, unit) in rows {
                ui.label(label);
                let value = decimal.format(format!("{value:.6e}"));
                numeric_readout(ui, value, unit, false);
                ui.end_row();
            }
        });
        ui.label(format!("Inlet density basis: {}", estimate.inlet_density_basis));
        wrapped_note(ui, "The NPSH estimate uses inlet and bubble pressures. Use a vendor value at the same duty and suction datum.");
        if let Err(reason) = estimate.npsh_available_m {
            result_warning(ui, &format!("Inlet NPSH: {reason}"), false);
        }
        if let Some(note) = estimate.npsh_margin_note {
            wrapped_note(ui, note);
        }
    });
}
