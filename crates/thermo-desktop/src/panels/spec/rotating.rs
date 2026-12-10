//! Specification forms of the rotating group (pump, compressor, expander,
//! multistage compressor); owned by the rotating work package.

use eframe::egui::Ui;
use flowsheet_core::units::RotatingSpec;
use flowsheet_core::units::rotating::{
    CompressorSizingBasis, ExpanderSizingSpec, MAX_COMPRESSOR_STAGES,
};
use flowsheet_core::{PressureRise, PressureSpec, UnitSpec};

use super::{choice, count_field, note_row, opt_field, value_field};
use crate::units::{Quantity, UnitDisplay};

const COMPRESSION_NOTE: &str = "Isentropic efficiency: Δh = Δh_is / η (PS then PH flash).";
const EXPANSION_NOTE: &str = "Isentropic efficiency: Δh = η · Δh_is (PS then PH flash).";

/// Form of the core pump/compressor ([`UnitSpec::Pressurize`]) and
/// expander ([`UnitSpec::Expand`]) specifications.
pub(super) fn core_form(ui: &mut Ui, spec: &mut UnitSpec, u: UnitDisplay) {
    match spec {
        UnitSpec::Pressurize {
            pressure,
            efficiency,
        } => {
            let current = matches!(pressure, PressureRise::PressureIncrease(_)) as usize;
            match choice(ui, "Specify", current, &["Outlet p", "Pressure increase"]) {
                Some(0) => *pressure = PressureRise::OutletPressure(None),
                Some(_) => *pressure = PressureRise::PressureIncrease(None),
                None => {}
            }
            match pressure {
                PressureRise::OutletPressure(p) => {
                    opt_field(ui, "Outlet pressure", p, Quantity::Pressure, u)
                }
                PressureRise::PressureIncrease(dp) => {
                    opt_field(ui, "Pressure increase", dp, Quantity::PressureDrop, u)
                }
            }
            value_field(
                ui,
                "Isentropic efficiency",
                efficiency,
                Quantity::Fraction,
                u,
            );
            note_row(ui, COMPRESSION_NOTE);
        }
        UnitSpec::Expand {
            pressure,
            efficiency,
            sizing,
        } => {
            let current = matches!(pressure, PressureSpec::PressureDrop(_)) as usize;
            match choice(ui, "Specify", current, &["Outlet p", "Pressure drop"]) {
                Some(0) => *pressure = PressureSpec::OutletPressure(None),
                Some(_) => *pressure = PressureSpec::PressureDrop(None),
                None => {}
            }
            match pressure {
                PressureSpec::OutletPressure(p) => {
                    opt_field(ui, "Outlet pressure", p, Quantity::Pressure, u)
                }
                PressureSpec::PressureDrop(dp) => {
                    opt_field(ui, "Pressure drop", dp, Quantity::PressureDrop, u)
                }
            }
            value_field(
                ui,
                "Isentropic efficiency",
                efficiency,
                Quantity::Fraction,
                u,
            );
            note_row(ui, EXPANSION_NOTE);
            match choice(
                ui,
                "FEL sizing",
                usize::from(sizing.is_some()),
                &["Off", "Design point"],
            ) {
                Some(0) => *sizing = None,
                Some(_) => *sizing = Some(ExpanderSizingSpec::default()),
                None => {}
            }
            if let Some(sizing) = sizing {
                opt_field(
                    ui,
                    "Design inlet flow",
                    &mut sizing.design_molar_flow_mol_s,
                    Quantity::MolarFlow,
                    u,
                );
                opt_field(
                    ui,
                    "Flow margin factor",
                    &mut sizing.flow_margin_factor,
                    Quantity::Factor,
                    u,
                );
                opt_field(
                    ui,
                    "Shaft rating margin factor",
                    &mut sizing.shaft_margin_factor,
                    Quantity::Factor,
                    u,
                );
                opt_field(
                    ui,
                    "Generator efficiency",
                    &mut sizing.generator_efficiency,
                    Quantity::Fraction,
                    u,
                );
                note_row(
                    ui,
                    "Uses the solved inlet state and specific shaft work at the design flow.",
                );
            }
        }
        _ => unreachable!("not a pump, compressor or expander specification"),
    }
}

/// Form of a [`RotatingSpec`].
pub(super) fn form(ui: &mut Ui, spec: &mut RotatingSpec, u: UnitDisplay) {
    match spec {
        RotatingSpec::MultistageCompressor(s) => {
            count_field(ui, "Stages", &mut s.stages, 1..=MAX_COMPRESSOR_STAGES);
            opt_field(
                ui,
                "Outlet pressure",
                &mut s.outlet_pressure_pa,
                Quantity::Pressure,
                u,
            );
            value_field(
                ui,
                "Stage isentropic efficiency",
                &mut s.efficiency,
                Quantity::Fraction,
                u,
            );
            if s.stages > 1 {
                opt_field(
                    ui,
                    "Intercooler outlet T",
                    &mut s.intercooler_temperature_k,
                    Quantity::Temperature,
                    u,
                );
            }
            note_row(
                ui,
                "Equal stage pressure ratio; intercoolers between stages, no aftercooler.",
            );
            match choice(
                ui,
                "FEL sizing",
                usize::from(s.sizing.is_some()),
                &["Off", "Design point"],
            ) {
                Some(0) => s.sizing = None,
                Some(_) => {
                    use flowsheet_core::DefaultSpecField;
                    s.sizing = Some(CompressorSizingBasis::default());
                    for field in [
                        DefaultSpecField::CompressorCapacityMargin,
                        DefaultSpecField::CompressorDriverMargin,
                        DefaultSpecField::CompressorIntercoolerMargin,
                    ] {
                        super::DefaultFields::seed(ui, field);
                    }
                }
                None => {}
            }
            if let Some(basis) = &mut s.sizing {
                opt_field(
                    ui,
                    "Design train molar flow",
                    &mut basis.design_molar_flow_mol_s,
                    Quantity::MolarFlow,
                    u,
                );
                for (label, margin) in [
                    ("Inlet capacity margin", &mut basis.capacity_margin_fraction),
                    ("Driver shaft margin", &mut basis.driver_margin_fraction),
                    (
                        "Intercooler duty margin",
                        &mut basis.intercooler_margin_fraction,
                    ),
                ] {
                    value_field(ui, label, margin, Quantity::Factor, u);
                }
                note_row(
                    ui,
                    "Uses the solved stage conditions. A margin of 0.10 adds 10%.",
                );
            }
        }
    }
}
