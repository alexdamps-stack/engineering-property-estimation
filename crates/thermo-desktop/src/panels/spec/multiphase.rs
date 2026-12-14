//! Specification forms of the multiphase group; owned by the multiphase
//! work package.

use eframe::egui::Ui;
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::units::MultiphaseSpec;
use flowsheet_core::units::columns::packing::{
    PackedSectionBasis, PackedSectionSpec, StageRounding,
};
use flowsheet_core::units::columns::{ColumnInternals, MAX_COLUMN_STAGES};
use flowsheet_core::units::multiphase::{
    DecanterLiquid, DecanterReflux, DecanterSizingBasis, ExtractorInternals, ExtractorThermal,
    FeedPhase, LiquidExtractorSpec, MAX_EXTRACTOR_STAGES, PhaseReflux, ThreePhaseColumnSpec,
};

use super::{
    FieldLookup, choice, count_field, named_choice, note_row, opt_field, optional_field,
    quantity_input, vessel_thermal_fields,
};
use crate::units::{Quantity, UnitDisplay};

/// Form of a [`MultiphaseSpec`].
pub(super) fn form(ui: &mut Ui, spec: &mut MultiphaseSpec, u: UnitDisplay) {
    match spec {
        MultiphaseSpec::ThreePhaseSeparator(s) => {
            vessel_thermal_fields(ui, &mut s.thermal, &mut s.pressure_drop_pa, u);
            note_row(
                ui,
                "A single liquid leaves through the light liquid outlet.",
            );
        }
        MultiphaseSpec::Decanter(s) => {
            vessel_thermal_fields(ui, &mut s.vessel.thermal, &mut s.vessel.pressure_drop_pa, u);
            note_row(
                ui,
                "A single liquid leaves through the light liquid outlet. Select conditions that keep the feed liquid.",
            );
            decanter_sizing_form(ui, &mut s.sizing, u);
        }
        MultiphaseSpec::LiquidExtractor(s) => extractor_form(ui, s, u),
        MultiphaseSpec::ThreePhaseColumn(s) => three_phase_column_form(ui, s, u),
    }
}

fn decanter_sizing_form(ui: &mut Ui, sizing: &mut Option<DecanterSizingBasis>, u: UnitDisplay) {
    let enabled = usize::from(sizing.is_some());
    match choice(
        ui,
        "FEL sizing",
        enabled,
        &["Off", "Horizontal gravity settling"],
    ) {
        Some(0) => *sizing = None,
        Some(_) if sizing.is_none() => *sizing = Some(DecanterSizingBasis::default()),
        _ => {}
    }
    let Some(s) = sizing else { return };
    let selected = match s.continuous_phase {
        None => 0,
        Some(DecanterLiquid::Light) => 1,
        Some(DecanterLiquid::Heavy) => 2,
    };
    let (placeholder, role) = if selected == 0 {
        ("Required", ValueRole::Required)
    } else {
        ("Select phase", ValueRole::Specified)
    };
    if let Some(selected) = named_choice(
        ui,
        "Continuous liquid",
        "Continuous liquid",
        selected,
        &[placeholder, "Light liquid", "Heavy liquid"],
        role,
    ) {
        s.continuous_phase = [
            None,
            Some(DecanterLiquid::Light),
            Some(DecanterLiquid::Heavy),
        ][selected];
    }
    if let Some(continuous) = s.continuous_phase {
        ui.label("Dispersed liquid");
        ui.label(continuous.other().label());
        ui.end_row();
    }
    for (label, value, quantity) in [
        (
            "Design settling or rising speed",
            &mut s.settling_velocity_m_s,
            Quantity::Velocity,
        ),
        (
            "Light liquid holdup time",
            &mut s.light_holdup_s,
            Quantity::Time,
        ),
        (
            "Heavy liquid holdup time",
            &mut s.heavy_holdup_s,
            Quantity::Time,
        ),
        ("Design load factor", &mut s.load_factor, Quantity::Factor),
        (
            "Interface area factor",
            &mut s.area_factor,
            Quantity::Factor,
        ),
    ] {
        opt_field(ui, label, value, quantity, u);
    }
    optional_field(
        ui,
        "Light liquid density override",
        &mut s.light_density_kg_m3,
        Quantity::Density,
        u,
        false,
    );
    optional_field(
        ui,
        "Heavy liquid density override",
        &mut s.heavy_density_kg_m3,
        Quantity::Density,
        u,
        false,
    );
    note_row(
        ui,
        "Use a design speed qualified at the expected conditions and liquid loads. Blank density overrides use package engineering density.",
    );
}

fn three_phase_column_form(ui: &mut Ui, s: &mut ThreePhaseColumnSpec, u: UnitDisplay) {
    let packed = matches!(s.internals, ColumnInternals::Packed(_)) as usize;
    match choice(
        ui,
        "Internals",
        packed,
        &["Ideal trays", "Packed bed (HETP)"],
    ) {
        Some(0) => {
            s.internals = ColumnInternals::Trays(5);
            super::DefaultFields::seed(ui, flowsheet_core::DefaultSpecField::InternalTrays);
        }
        Some(_) => s.internals = ColumnInternals::Packed(PackedSectionSpec::default()),
        None => {}
    }
    match &mut s.internals {
        ColumnInternals::Trays(count) => {
            count_field(ui, "Internal trays", count, 1..=MAX_COLUMN_STAGES);
        }
        ColumnInternals::Packed(spec) => packed_form(ui, spec, u),
    }
    let last = s.stage_count().map_or(MAX_COLUMN_STAGES + 2, |n| n as u16);
    count_field(ui, "Feed stage", &mut s.feed_stage, 2..=last);
    opt_field(
        ui,
        "Column pressure",
        &mut s.pressure_pa,
        Quantity::Pressure,
        u,
    );
    opt_field(
        ui,
        "Decanter temperature",
        &mut s.decanter_temperature_k,
        Quantity::Temperature,
        u,
    );
    let current = match s.reflux {
        DecanterReflux::Light(_) => 0,
        DecanterReflux::Heavy(_) => 1,
        DecanterReflux::Fractions { .. } => 2,
    };
    match choice(
        ui,
        "Reflux liquid",
        current,
        &["Light liquid", "Heavy liquid", "Fractions of both"],
    ) {
        Some(0) => s.reflux = DecanterReflux::Light(PhaseReflux::Total),
        Some(1) => s.reflux = DecanterReflux::Heavy(PhaseReflux::Total),
        Some(_) => {
            s.reflux = DecanterReflux::Fractions {
                light: None,
                heavy: None,
            }
        }
        None => {}
    }
    match &mut s.reflux {
        DecanterReflux::Light(amount) | DecanterReflux::Heavy(amount) => {
            let ratio = matches!(amount, PhaseReflux::Ratio(_)) as usize;
            match choice(
                ui,
                "Reflux amount",
                ratio,
                &["Whole liquid (no distillate)", "Reflux ratio"],
            ) {
                Some(0) => *amount = PhaseReflux::Total,
                Some(_) => *amount = PhaseReflux::Ratio(None),
                None => {}
            }
            if let PhaseReflux::Ratio(r) = amount {
                opt_field(ui, "Reflux ratio L/D", r, Quantity::Factor, u);
            }
        }
        DecanterReflux::Fractions { light, heavy } => {
            opt_field(ui, "Light liquid refluxed", light, Quantity::Fraction, u);
            opt_field(ui, "Heavy liquid refluxed", heavy, Quantity::Fraction, u);
        }
    }
    opt_field(
        ui,
        "Feed to bottoms",
        &mut s.bottoms_fraction,
        Quantity::Fraction,
        u,
    );
    note_row(
        ui,
        "Stage 1 is the total condenser with a decanter. The last stage is the partial reboiler. Distillate is the unrefluxed part of the selected liquid (light liquid for fractions). Decant is the unrefluxed part of the other liquid. Use a VLLE/LLE package (PR, PR-BM, NRTL-IG).",
    );
    if let Some(selected) = choice(
        ui,
        "FEL shell sizing",
        usize::from(s.sizing.is_some()),
        &["Off", "Vapor load"],
    ) {
        s.sizing = (selected == 1).then(Default::default);
    }
    if let Some(basis) = &mut s.sizing {
        sizing_field(
            ui,
            "Gross-area vapor velocity limit",
            &mut basis.vapor_velocity_limit_m_s,
            Quantity::Velocity,
            u,
        );
        sizing_field(
            ui,
            "Velocity fraction",
            &mut basis.velocity_fraction,
            Quantity::Fraction,
            u,
        );
        sizing_field(
            ui,
            "Vapor load factor",
            &mut basis.vapor_load_factor,
            Quantity::Factor,
            u,
        );
        note_row(
            ui,
            "Supply a shell-area velocity limit for the selected internals and all stage phase loads, including stages with two liquids. The decanter results give liquid throughput.",
        );
    }
}

fn sizing_field(ui: &mut Ui, label: &str, value: &mut Option<f64>, q: Quantity, u: UnitDisplay) {
    let caption = ui.label(label);
    ui.horizontal(|ui| {
        // Every sizing input excludes zero. Use it as an editing placeholder.
        let original = value.unwrap_or_default();
        let mut entered = original;
        let response = quantity_input(ui, caption.id, &mut entered, q, u);
        FieldLookup::record(ui, label, &response);
        if entered != original {
            *value = Some(entered);
        }
        if ui
            .add_enabled(value.is_some(), eframe::egui::Button::new("×").small())
            .on_hover_text("Clear")
            .clicked()
        {
            *value = None;
        }
    });
    ui.end_row();
}

fn extractor_form(ui: &mut Ui, s: &mut LiquidExtractorSpec, u: UnitDisplay) {
    let packed = matches!(s.internals, ExtractorInternals::Packed(_)) as usize;
    match choice(
        ui,
        "Internals",
        packed,
        &["Ideal stages", "Packed section (HETP)"],
    ) {
        Some(0) => s.internals = ExtractorInternals::Stages(5),
        Some(_) => s.internals = ExtractorInternals::Packed(PackedSectionSpec::default()),
        None => {}
    }
    match &mut s.internals {
        ExtractorInternals::Stages(count) => {
            count_field(ui, "Ideal stages", count, 1..=MAX_EXTRACTOR_STAGES);
        }
        ExtractorInternals::Packed(spec) => packed_form(ui, spec, u),
    }
    opt_field(
        ui,
        "Column pressure",
        &mut s.pressure_pa,
        Quantity::Pressure,
        u,
    );
    let adiabatic = matches!(s.thermal, ExtractorThermal::Adiabatic) as usize;
    match choice(ui, "Thermal mode", adiabatic, &["Isothermal", "Adiabatic"]) {
        Some(0) => {
            s.thermal = ExtractorThermal::Isothermal {
                temperature_k: None,
            }
        }
        Some(_) => s.thermal = ExtractorThermal::Adiabatic,
        None => {}
    }
    if let ExtractorThermal::Isothermal { temperature_k } = &mut s.thermal {
        opt_field(ui, "Temperature", temperature_k, Quantity::Temperature, u);
    }
    let phases = [FeedPhase::Detect, FeedPhase::Heavy, FeedPhase::Light];
    let current = phases
        .iter()
        .position(|p| *p == s.feed_phase)
        .expect("known feed phase");
    if let Some(index) = choice(ui, "Feed phase", current, &["Detect", "Heavy", "Light"]) {
        s.feed_phase = phases[index];
    }
    if let Some(index) = choice(
        ui,
        "Preliminary sizing",
        usize::from(s.sizing.is_some()),
        &["Off", "Combined liquid loading"],
    ) {
        s.sizing = (index == 1).then(Default::default);
    }
    if let Some(basis) = &mut s.sizing {
        opt_field(
            ui,
            "Permissible combined velocity",
            &mut basis.permissible_combined_velocity_m_s,
            Quantity::Velocity,
            u,
        );
        opt_field(
            ui,
            "Liquid load factor",
            &mut basis.liquid_load_factor,
            Quantity::Factor,
            u,
        );
        note_row(
            ui,
            "Enter a limit for the sum of extract and raffinate superficial velocities on the full internal area. Use a liquid load factor of 1 or greater.",
        );
    }
    note_row(
        ui,
        "Countercurrent LLE stages from the feed end: the feed enters stage 1, the solvent the last stage. Needs a VLLE/LLE package (PR, PR-BM, NRTL-IG).",
    );
}

fn packed_form(ui: &mut Ui, spec: &mut PackedSectionSpec, u: UnitDisplay) {
    opt_field(ui, "HETP", &mut spec.hetp_m, Quantity::Length, u);
    let stages = matches!(spec.basis, PackedSectionBasis::TheoreticalStages(_)) as usize;
    match choice(
        ui,
        "Packing basis",
        stages,
        &["Height", "Theoretical stages"],
    ) {
        Some(0) => spec.basis = PackedSectionBasis::default(),
        Some(_) => spec.basis = PackedSectionBasis::TheoreticalStages(5),
        None => {}
    }
    match &mut spec.basis {
        PackedSectionBasis::TheoreticalStages(count) => {
            count_field(ui, "Packed stages", count, 1..=MAX_EXTRACTOR_STAGES);
        }
        PackedSectionBasis::PackedHeight { height_m, rounding } => {
            opt_field(ui, "Packed height", height_m, Quantity::Length, u);
            let choices = [
                StageRounding::Nearest,
                StageRounding::Down,
                StageRounding::Up,
            ];
            let current = choices
                .iter()
                .position(|value| value == rounding)
                .expect("known rounding rule");
            if let Some(index) = choice(ui, "Stage rounding", current, &["Nearest", "Down", "Up"]) {
                *rounding = choices[index];
            }
        }
    }
}
