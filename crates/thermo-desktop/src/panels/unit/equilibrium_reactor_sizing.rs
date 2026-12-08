use eframe::egui::{CollapsingHeader, TextEdit, Ui};
use flowsheet_core::UnitId;
use flowsheet_project::{
    EquilibriumReactorSizingInputs, EquilibriumReactorVolumeBasis, size_equilibrium_reactor,
};

use super::{numeric_readout, result_warning};
use crate::{
    dropdown::dropdown, editor::Editor, ui_style::inspector_grid, units::DecimalSeparator,
};

#[derive(Clone, Default)]
struct Inputs {
    basis: Option<EquilibriumReactorVolumeBasis>,
    residence_time_s: String,
    margin_fraction: String,
}

fn label(basis: EquilibriumReactorVolumeBasis) -> &'static str {
    match basis {
        EquilibriumReactorVolumeBasis::OutletVapor => "Outlet vapor",
        EquilibriumReactorVolumeBasis::OutletEngineeringLiquid => "Outlet engineering liquid",
    }
}

pub(super) fn show(ui: &mut Ui, ed: &mut Editor, reactor: UnitId) {
    let id = ui.make_persistent_id(("equilibrium_reactor_sizing", ed.project_generation, reactor));
    CollapsingHeader::new("FEL working-volume estimate").id_salt(id).show(ui, |ui| {
        let mut inputs = ui.data(|data| data.get_temp::<Inputs>(id).unwrap_or_default());
        let decimal = DecimalSeparator::for_context(ui.ctx());
        inspector_grid(ui, id).show(ui, |ui| {
            use EquilibriumReactorVolumeBasis::{OutletEngineeringLiquid, OutletVapor};
            if let Some(basis) = dropdown(
                ui,
                "equilibrium_reactor_volume_basis",
                "Volumetric basis",
                inputs.basis,
                |basis| basis.map_or("Select a basis", label),
                [None, Some(OutletVapor), Some(OutletEngineeringLiquid)].map(|basis| (basis, None)),
            ) {
                inputs.basis = basis;
            }
            ui.end_row();
            let time = ui.label("Residence time (s)");
            ui.add(TextEdit::singleline(&mut inputs.residence_time_s).desired_width(80.0))
                .labelled_by(time.id);
            ui.end_row();
            let margin = ui.label("Working-volume margin (fraction)");
            ui.add(
                TextEdit::singleline(&mut inputs.margin_fraction)
                    .desired_width(80.0)
                    .hint_text(decimal.format("0.20 for 20%".into())),
            )
            .labelled_by(margin.id);
            ui.end_row();
        });
        ui.data_mut(|data| data.insert_temp(id, inputs.clone()));
        ui.label("Single-phase fluid at outlet conditions. Working volume excludes vessel allowances and does not establish reaction time.");
        let Some(basis) = inputs.basis else {
            return;
        };
        if inputs.residence_time_s.trim().is_empty() || inputs.margin_fraction.trim().is_empty() {
            return;
        }
        let (Some(residence_time_s), Some(volume_margin_fraction)) = (
            decimal.parse(&inputs.residence_time_s),
            decimal.parse(&inputs.margin_fraction),
        ) else {
            result_warning(ui, "Enter a numeric residence time and margin.", false);
            return;
        };
        let current = ed.fingerprints();
        if ed.unit_failure(reactor, &current).is_some() {
            result_warning(ui, "Solve the reactor successfully to calculate a working volume.", false);
            return;
        }
        let result = size_equilibrium_reactor(
            &ed.fs,
            ed.result_values(),
            &current,
            reactor,
            EquilibriumReactorSizingInputs { basis, residence_time_s, volume_margin_fraction },
        );
        match result {
            Ok(result) => {
                inspector_grid(ui, id.with("values")).show(ui, |ui| {
                    for (label, value, units) in [
                        ("Outlet temperature", result.outlet_temperature_k, "K"),
                        ("Outlet absolute pressure", result.outlet_pressure_pa, "Pa"),
                        ("Outlet density", result.density_kg_m3, "kg/m³"),
                        ("Outlet volumetric flow", result.outlet_volume_flow_m3_s, "m³/s"),
                        ("Nominal working volume", result.nominal_working_volume_m3, "m³"),
                        ("Working volume with margin", result.working_volume_with_margin_m3, "m³"),
                    ] {
                        ui.label(label);
                        numeric_readout(ui, format!("{value:.6e}"), units, false);
                        ui.end_row();
                    }
                });
                ui.label(format!("{} ({})", result.density_basis, result.density_validity));
                for warning in result.warnings {
                    result_warning(ui, &warning, false);
                }
            }
            Err(error) => result_warning(ui, &error.to_string(), false),
        }
    });
}
