//! Specification forms of the solids group; owned by the solids work
//! package.

use eframe::egui::{self, Ui};
use flowsheet_core::units::{SolidsSpec, solids::SpecifiedDryCollectorSpec};

use super::{FieldLookup, note_row, opt_field, value_field};
use crate::units::{Quantity, UnitDisplay};

mod crusher;

/// Form of a [`SolidsSpec`].
pub(super) fn form(ui: &mut Ui, spec: &mut SolidsSpec, u: UnitDisplay) {
    let is_esp = matches!(spec, SolidsSpec::ElectrostaticPrecipitator(_));
    let is_centrifuge = matches!(spec, SolidsSpec::Centrifuge(_));
    let s = match spec {
        SolidsSpec::Cyclone(s) => {
            for (label, value) in [
                ("Body diameter", &mut s.body_diameter_m),
                ("Gas outlet diameter", &mut s.gas_outlet_diameter_m),
                ("Inlet height", &mut s.inlet_height_m),
                ("Inlet width", &mut s.inlet_width_m),
                ("Vortex finder immersion", &mut s.vortex_finder_immersion_m),
                ("Total height", &mut s.total_height_m),
                ("Cylinder height", &mut s.cylinder_height_m),
                ("Dust outlet diameter", &mut s.dust_outlet_diameter_m),
            ] {
                opt_field(ui, label, value, Quantity::Length, u);
            }
            opt_field(
                ui,
                "Inlet gas viscosity",
                &mut s.gas_viscosity_pa_s,
                Quantity::GasViscosity,
                u,
            );
            note_row(
                ui,
                "Screening rating using Leith–Licht grade and Shepherd–Lapple pressure drop for a tangential, reverse-flow cyclone without inlet vanes. Use a dry size mesh and inlet-condition viscosity.",
            );
            return;
        }
        SolidsSpec::Baghouse(s) | SolidsSpec::ElectrostaticPrecipitator(s) => {
            note_row(
                ui,
                "Enter grade and gas pressure loss for the intended operating point. Match the size edges to the feed mesh.",
            );
            if is_esp {
                note_row(
                    ui,
                    "Leave the power port unconnected for specified collection.",
                );
            }
            collector_fields(ui, s, u);
            return;
        }
        SolidsSpec::VenturiScrubber(s) => {
            note_row(
                ui,
                "Enter net dust capture by size and the gas pressure loss for the intended operating point. Match the size edges to the dusty gas feed mesh.",
            );
            note_row(
                ui,
                "Droplet recovery is the fraction of liquor remaining after evaporation that drains to slurry. Unrecovered liquor leaves as stack mist.",
            );
            opt_field(
                ui,
                "Droplet recovery",
                &mut s.droplet_recovery,
                Quantity::Fraction,
                u,
            );
            opt_field(
                ui,
                "Water evaporation fraction",
                &mut s.water_evaporation_fraction,
                Quantity::Fraction,
                u,
            );
            opt_field(
                ui,
                "Outlet temperature",
                &mut s.outlet_temperature_k,
                Quantity::Temperature,
                u,
            );
            collector_fields(ui, &mut s.collection, u);
            return;
        }
        SolidsSpec::SolidsSeparator(s) => {
            opt_field(
                ui,
                "Solids recovery",
                &mut s.solids_recovery,
                Quantity::Fraction,
                u,
            );
            note_row(
                ui,
                "Applies to all dry mass, including bulk solids of unknown size. Free carrier flows to the fluid outlet.",
            );
            return;
        }
        SolidsSpec::Hydrocyclone(s) => {
            note_row(
                ui,
                "Specified split to underflow. Enter separate dry solids and liquor recoveries.",
            );
            opt_field(
                ui,
                "Solids recovery",
                &mut s.solids_recovery,
                Quantity::Fraction,
                u,
            );
            opt_field(
                ui,
                "Liquor recovery",
                &mut s.liquor_recovery,
                Quantity::Fraction,
                u,
            );
            return;
        }
        SolidsSpec::RotaryFilter(s) | SolidsSpec::Centrifuge(s) => {
            note_row(
                ui,
                "Specified capture and cake composition. Cake liquor fraction is based on total wet cake mass.",
            );
            if is_centrifuge {
                note_row(ui, "Leave the power port open for specified separation.");
            }
            opt_field(
                ui,
                "Solids recovery",
                &mut s.solids_recovery,
                Quantity::Fraction,
                u,
            );
            opt_field(
                ui,
                "Cake liquor fraction",
                &mut s.cake_liquor_fraction,
                Quantity::Fraction,
                u,
            );
            return;
        }
        SolidsSpec::SolidsWasher(s) => {
            note_row(
                ui,
                "One perfectly mixed wash stage. Enter retained liquor as a fraction of total wet cake mass.",
            );
            opt_field(
                ui,
                "Cake liquor fraction",
                &mut s.cake_liquor_fraction,
                Quantity::Fraction,
                u,
            );
            return;
        }
        SolidsSpec::Dryer(s) => {
            note_row(
                ui,
                "Specified removal of retained water and common outlet temperature. The result gives the required heat duty.",
            );
            opt_field(
                ui,
                "Water evaporation fraction",
                &mut s.water_evaporation_fraction,
                Quantity::Fraction,
                u,
            );
            opt_field(
                ui,
                "Outlet temperature",
                &mut s.outlet_temperature_k,
                Quantity::Temperature,
                u,
            );
            return;
        }
        SolidsSpec::Crusher(s) => {
            crusher::form(ui, s, u);
            return;
        }
        SolidsSpec::Granulator(s) => {
            note_row(
                ui,
                "Constant-kernel agglomeration of one dry seed size. Use observed particle count and residence time at the operating seed concentration. Enter either residence time or a target count ratio.",
            );
            note_row(
                ui,
                "Physical granulator performance remains unqualified. The constant-kernel model failed held-out mean size and spread comparisons for the published glass-bead batch.",
            );
            for (label, value, quantity) in [
                (
                    "Seed diameter",
                    &mut s.seed_diameter_m,
                    Quantity::ParticleDiameter,
                ),
                (
                    "Calibration residence time",
                    &mut s.calibration_residence_s,
                    Quantity::Time,
                ),
                (
                    "Calibration count ratio",
                    &mut s.calibration_count_ratio,
                    Quantity::Fraction,
                ),
                ("Residence time", &mut s.residence_s, Quantity::Time),
                (
                    "Target count ratio",
                    &mut s.target_count_ratio,
                    Quantity::Fraction,
                ),
            ] {
                opt_field(ui, label, value, quantity, u);
            }
            mesh_fields(
                ui,
                &mut s.product_mesh_edges_m,
                "granulator product mesh",
                u,
            );
            return;
        }
        SolidsSpec::Screen(s) => {
            note_row(
                ui,
                "Enter one oversize recovery for each inlet size bin, in increasing size order. Free carrier flows to undersize.",
            );
            for (i, recovery) in s.oversize_recovery_by_bin.iter_mut().enumerate() {
                value_field(
                    ui,
                    &format!("Oversize recovery by bin ({})", i + 1),
                    recovery,
                    Quantity::Fraction,
                    u,
                );
            }
            ui.label("Grade bins");
            ui.horizontal(|ui| {
                let add = ui.small_button("Add bin");
                if s.oversize_recovery_by_bin.is_empty() {
                    FieldLookup::record(ui, "oversize recovery by bin", &add);
                }
                if add.clicked() {
                    s.oversize_recovery_by_bin.push(0.0);
                }
                if ui
                    .add_enabled(
                        !s.oversize_recovery_by_bin.is_empty(),
                        egui::Button::new("Remove last").small(),
                    )
                    .clicked()
                {
                    s.oversize_recovery_by_bin.pop();
                }
            });
            ui.end_row();
            return;
        }
        SolidsSpec::CalciumLooping(s) => s,
        SolidsSpec::Carbonator(s) => {
            for (label, value, quantity) in [
                (
                    "Carbonator temperature",
                    &mut s.temperature_k,
                    Quantity::Temperature,
                ),
                (
                    "Available CaO utilization",
                    &mut s.oxide_utilization,
                    Quantity::Fraction,
                ),
                (
                    "Target SO₂ removal",
                    &mut s.sulfate_removal,
                    Quantity::Fraction,
                ),
                (
                    "Feed N₂ carried into calciner",
                    &mut s.nitrogen_carryover,
                    Quantity::Fraction,
                ),
            ] {
                value_field(ui, label, value, quantity, u);
            }
            note_row(
                ui,
                "Connect dry bulk CaO makeup and a solids return with the same population name. Nitrogen crossover travels with the carbonated solids.",
            );
            return;
        }
        SolidsSpec::Calciner(s) => {
            for (label, value, quantity) in [
                (
                    "Calciner temperature",
                    &mut s.temperature_k,
                    Quantity::Temperature,
                ),
                ("Calciner pressure", &mut s.pressure_pa, Quantity::Pressure),
                (
                    "Carbonate calcination",
                    &mut s.calcination,
                    Quantity::Fraction,
                ),
            ] {
                value_field(ui, label, value, quantity, u);
            }
            note_row(
                ui,
                "Set the absolute calciner pressure to match the incoming nitrogen crossover.",
            );
            return;
        }
        SolidsSpec::Crystallizer(s) => {
            opt_field(
                ui,
                "Outlet temperature",
                &mut s.outlet_temperature_k,
                Quantity::Temperature,
                u,
            );
            ui.label("Allocation");
            ui.checkbox(&mut s.grow_sized_seeds, "Grow sized KCl seeds");
            ui.end_row();
            note_row(
                ui,
                "Use KCl-Brine at 298.15 K and 100 kPa. Dry seeds are optional. Without seed growth, new crystals leave as a separate bulk population in the slurry.",
            );
            return;
        }
    };
    for (label, value, quantity) in [
        (
            "Carbonator temperature",
            &mut s.carbonator_temperature_k,
            Quantity::Temperature,
        ),
        (
            "Calciner temperature",
            &mut s.calciner_temperature_k,
            Quantity::Temperature,
        ),
        (
            "Circulating Ca / feed CO₂",
            &mut s.calcium_to_co2_ratio,
            Quantity::Factor,
        ),
        (
            "Available CaO utilization",
            &mut s.oxide_utilization,
            Quantity::Fraction,
        ),
        (
            "Target SO₂ removal",
            &mut s.sulfate_removal,
            Quantity::Fraction,
        ),
        (
            "Carbonate calcination",
            &mut s.calcination,
            Quantity::Fraction,
        ),
        (
            "Solids purge fraction",
            &mut s.purge_fraction,
            Quantity::Fraction,
        ),
        (
            "Feed N₂ carried into calciner",
            &mut s.nitrogen_carryover,
            Quantity::Fraction,
        ),
    ] {
        value_field(ui, label, value, quantity, u);
    }
    note_row(
        ui,
        "CaO, CaCO₃ and CaSO₄ circulate inside the unit. View their solved recycle and purge in Results.",
    );
}

fn mesh_fields(ui: &mut Ui, edges: &mut Vec<f64>, field: &str, u: UnitDisplay) {
    for (index, edge) in edges.iter_mut().enumerate() {
        value_field(
            ui,
            &format!("Size edge {}", index + 1),
            edge,
            Quantity::ParticleDiameter,
            u,
        );
    }
    ui.label("Size mesh");
    ui.horizontal(|ui| {
        let add = ui.small_button("Add size bin");
        FieldLookup::record(ui, field, &add);
        if add.clicked() {
            if edges.is_empty() {
                edges.push(0.0);
            }
            let upper = edges.last().copied().unwrap_or_default();
            edges.push(upper + 10e-6);
        }
        if ui
            .add_enabled(!edges.is_empty(), egui::Button::new("Remove last").small())
            .clicked()
        {
            edges.pop();
            if edges.len() == 1 {
                edges.clear();
            }
        }
    });
    ui.end_row();
}

fn collector_fields(ui: &mut Ui, s: &mut SpecifiedDryCollectorSpec, u: UnitDisplay) {
    opt_field(
        ui,
        "Gas pressure drop",
        &mut s.pressure_drop_pa,
        Quantity::PressureDrop,
        u,
    );
    for (index, edge) in s.mesh_edges_m.iter_mut().enumerate() {
        value_field(
            ui,
            &format!("Size edge {}", index + 1),
            edge,
            Quantity::ParticleDiameter,
            u,
        );
    }
    for (index, grade) in s.capture_by_bin.iter_mut().enumerate() {
        value_field(
            ui,
            &format!("Capture by bin ({})", index + 1),
            grade,
            Quantity::Fraction,
            u,
        );
    }
    ui.label("Grade mesh");
    ui.horizontal(|ui| {
        let add = ui.small_button("Add capture bin");
        FieldLookup::record(ui, "grade mesh", &add);
        if s.capture_by_bin.is_empty() {
            FieldLookup::record(ui, "capture by bin", &add);
        }
        if add.clicked() {
            if s.mesh_edges_m.is_empty() {
                s.mesh_edges_m.push(0.0);
            }
            let upper = s.mesh_edges_m.last().copied().unwrap_or_default();
            s.mesh_edges_m.push(upper + 10e-6);
            s.capture_by_bin.push(0.0);
        }
        if ui
            .add_enabled(
                !s.mesh_edges_m.is_empty(),
                egui::Button::new("Remove last").small(),
            )
            .clicked()
        {
            s.mesh_edges_m.pop();
            s.capture_by_bin.pop();
            if s.mesh_edges_m.len() == 1 {
                s.mesh_edges_m.clear();
            }
        }
    });
    ui.end_row();
}
