use eframe::egui::Ui;
use flowsheet_core::units::reactors::conversion_sizing::{
    ConversionReactorSizing, SCOPE, VolumeReference,
};
use flowsheet_core::{BatchThermal, FugacityBasis, PlugFlowThermal, UnitSpec};

use super::{choice, note_row, opt_field, optional_field_from, value_field, vessel_thermal_fields};
use crate::units::{Quantity, UnitDisplay};

pub(super) fn form(ui: &mut Ui, spec: &mut UnitSpec, u: UnitDisplay) {
    if let UnitSpec::Cstr { volume_m3, .. } = spec {
        opt_field(ui, "Volume", volume_m3, Quantity::Volume, u);
    }
    if let UnitSpec::EquilibriumReactor { equilibrium, .. }
    | UnitSpec::GibbsReactor { equilibrium, .. } = spec
    {
        let current = (equilibrium.fugacity == FugacityBasis::IdealGas) as usize;
        match choice(ui, "Fugacity", current, &["Package", "Ideal gas"]) {
            Some(0) => equilibrium.fugacity = FugacityBasis::Package,
            Some(_) => equilibrium.fugacity = FugacityBasis::IdealGas,
            None => {}
        }
        value_field(
            ui,
            "Temperature approach",
            &mut equilibrium.temperature_approach_k,
            Quantity::TemperatureDifference,
            u,
        );
    }
    if let UnitSpec::YieldReactor { sizing, .. } = spec {
        match choice(
            ui,
            "FEL sizing",
            usize::from(sizing.is_some()),
            &["Off", "Continuous volume"],
        ) {
            Some(0) => *sizing = None,
            Some(_) => *sizing = Some(sizing.unwrap_or_default()),
            None => {}
        }
        if let Some(basis) = sizing {
            optional_field_starting_at(
                ui,
                "Inlet-based residence time",
                &mut basis.residence_time_s,
                Quantity::Time,
                u,
                true,
                0.0,
            );
            optional_field_starting_at(
                ui,
                "Liquid fill fraction",
                &mut basis.fill_fraction,
                Quantity::Fraction,
                u,
                false,
                0.0,
            );
        }
    }
    match spec {
        UnitSpec::ConversionReactor {
            thermal,
            pressure_drop_pa,
            sizing,
            ..
        } => {
            vessel_thermal_fields(ui, thermal, pressure_drop_pa, u);
            conversion_sizing_form(ui, sizing, u);
        }
        UnitSpec::YieldReactor {
            thermal,
            pressure_drop_pa,
            ..
        }
        | UnitSpec::EquilibriumReactor {
            thermal,
            pressure_drop_pa,
            ..
        }
        | UnitSpec::GibbsReactor {
            thermal,
            pressure_drop_pa,
            ..
        }
        | UnitSpec::Cstr {
            thermal,
            pressure_drop_pa,
            ..
        } => vessel_thermal_fields(ui, thermal, pressure_drop_pa, u),
        UnitSpec::PlugFlow {
            length_m,
            diameter_m,
            thermal,
            pressure_drop_pa,
            ..
        } => {
            opt_field(ui, "Length", length_m, Quantity::Length, u);
            opt_field(ui, "Diameter", diameter_m, Quantity::Length, u);
            let current = match thermal {
                PlugFlowThermal::Isothermal(_) => 0,
                PlugFlowThermal::Adiabatic => 1,
                PlugFlowThermal::Coolant { .. } => 2,
            };
            match choice(
                ui,
                "Thermal",
                current,
                &["Isothermal", "Adiabatic", "Coolant"],
            ) {
                Some(0) => *thermal = PlugFlowThermal::Isothermal(None),
                Some(1) => *thermal = PlugFlowThermal::Adiabatic,
                Some(_) => {
                    *thermal = PlugFlowThermal::Coolant {
                        temperature_k: None,
                        u_w_m2_k: None,
                    }
                }
                None => {}
            }
            match thermal {
                PlugFlowThermal::Isothermal(t) => {
                    opt_field(ui, "Temperature", t, Quantity::Temperature, u)
                }
                PlugFlowThermal::Adiabatic => {}
                PlugFlowThermal::Coolant {
                    temperature_k,
                    u_w_m2_k,
                } => {
                    opt_field(
                        ui,
                        "Coolant temperature",
                        temperature_k,
                        Quantity::Temperature,
                        u,
                    );
                    opt_field(
                        ui,
                        "U (wall)",
                        u_w_m2_k,
                        Quantity::HeatTransferCoefficient,
                        u,
                    );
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
        UnitSpec::Batch {
            reaction_time_s,
            thermal,
            ..
        } => {
            opt_field(ui, "Reaction time", reaction_time_s, Quantity::Time, u);
            let current = matches!(thermal, BatchThermal::Adiabatic) as usize;
            match choice(ui, "Thermal", current, &["Isothermal", "Adiabatic"]) {
                Some(0) => *thermal = BatchThermal::Isothermal(None),
                Some(_) => *thermal = BatchThermal::Adiabatic,
                None => {}
            }
            if let BatchThermal::Isothermal(t) = thermal {
                opt_field(ui, "Temperature", t, Quantity::Temperature, u);
            }
            note_row(
                ui,
                "Constant pressure; outlet is the time-averaged product.",
            );
        }
        _ => unreachable!("expected a reactor specification"),
    }
}

fn conversion_sizing_form(
    ui: &mut Ui,
    sizing: &mut Option<ConversionReactorSizing>,
    units: UnitDisplay,
) {
    let inlet = VolumeReference::InletActual;
    let outlet = VolumeReference::OutletActual;
    let current = match sizing.map(|s| s.reference) {
        None => 0,
        Some(VolumeReference::InletActual) => 1,
        Some(VolumeReference::OutletActual) => 2,
    };
    match choice(
        ui,
        "FEL vessel sizing",
        current,
        &["Off", inlet.label(), outlet.label()],
    ) {
        Some(0) => *sizing = None,
        Some(selection) => {
            let reference = if selection == 1 { inlet } else { outlet };
            sizing
                .get_or_insert(ConversionReactorSizing {
                    reference,
                    residence_time_s: None,
                    fill_fraction: None,
                })
                .reference = reference;
        }
        None => {}
    }
    if let Some(sizing) = sizing {
        optional_field_from(
            ui,
            "Nominal residence time",
            &mut sizing.residence_time_s,
            Quantity::Time,
            units,
            true,
            Some(0.0),
        );
        optional_field_from(
            ui,
            "Fill fraction (optional)",
            &mut sizing.fill_fraction,
            Quantity::Fraction,
            units,
            false,
            Some(0.0),
        );
        note_row(ui, SCOPE);
    }
}
