use eframe::egui::{CollapsingHeader, RichText, Ui};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::UnitId;
use flowsheet_project::{
    EquilibriumReactorSizingInputs, EquilibriumReactorVolumeBasis, size_equilibrium_reactor,
};

use super::{quantity_readout_with, result_warning};
use crate::panels::inspector::wrapped_note;
use crate::panels::spec::opt_field;
use crate::units::{Quantity, UnitDisplay};
use crate::{dropdown::value_dropdown, editor::Editor, ui_style::inspector_grid};

#[derive(Clone, Default)]
struct Inputs {
    basis: Option<EquilibriumReactorVolumeBasis>,
    residence_time_s: Option<f64>,
    margin_fraction: Option<f64>,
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
        let units = ed.display().absolute_pressure();
        inspector_grid(ui, id).show(ui, |ui| {
            use EquilibriumReactorVolumeBasis::{OutletEngineeringLiquid, OutletVapor};
            if let Some(basis) = value_dropdown(
                ui,
                "equilibrium_reactor_volume_basis",
                "Volumetric basis",
                inputs.basis,
                |basis| basis.map_or("Select a basis", label),
                [None, Some(OutletVapor), Some(OutletEngineeringLiquid)].map(|basis| (basis, None)),
                if inputs.basis.is_some() { ValueRole::Specified } else { ValueRole::Required },
            ) {
                inputs.basis = basis;
            }
            ui.end_row();
            opt_field(ui, "Residence time", &mut inputs.residence_time_s, Quantity::Time, units);
            // Like the duty margin, the working-volume margin can exceed 100%.
            opt_field(ui, "Working-volume margin", &mut inputs.margin_fraction, Quantity::DutyMargin, units);
        });
        ui.data_mut(|data| data.insert_temp(id, inputs.clone()));
        wrapped_note(ui, RichText::new("The sizing inputs are kept for this session only.").weak());
        wrapped_note(ui, "Single-phase fluid at outlet conditions. Working volume excludes vessel allowances and does not establish reaction time.");
        let Some(basis) = inputs.basis else {
            return;
        };
        let (Some(residence_time_s), Some(volume_margin_fraction)) = (
            inputs.residence_time_s,
            inputs.margin_fraction,
        ) else {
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
                    for (label, value, quantity) in [
                        ("Outlet temperature", result.outlet_temperature_k, Quantity::Temperature),
                        ("Outlet absolute pressure", result.outlet_pressure_pa, Quantity::Pressure),
                        ("Outlet density", result.density_kg_m3, Quantity::Density),
                        ("Outlet volumetric flow", result.outlet_volume_flow_m3_s, Quantity::VolumeFlow),
                        ("Nominal working volume", result.nominal_working_volume_m3, Quantity::Volume),
                        ("Working volume with margin", result.working_volume_with_margin_m3, Quantity::Volume),
                    ] {
                        ui.label(label);
                        quantity_readout_with(ui, units, quantity, value, false, UnitDisplay::table_scalar);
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
