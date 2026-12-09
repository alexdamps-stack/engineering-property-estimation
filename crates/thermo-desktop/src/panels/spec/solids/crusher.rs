use eframe::egui::Ui;
use flowsheet_core::units::solids::{CrusherSpec, JawCrusherRatingSpec};

use super::{FieldLookup, mesh_fields, note_row, opt_field, value_field};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};

pub(super) fn form(ui: &mut Ui, spec: &mut CrusherSpec, units: UnitDisplay) {
    let mut use_rating = spec.jaw_rating.is_some();
    ui.label("Method");
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut use_rating, false, "Specified pass matrix");
        ui.radio_value(&mut use_rating, true, "Calibrated jaw gradation");
    });
    ui.end_row();
    if use_rating {
        rating_fields(ui, spec.jaw_rating.get_or_insert_default(), units);
        return;
    }
    spec.jaw_rating = None;
    note_row(
        ui,
        "Enter one daughter mass fraction row per parent bin. Leave the power port open.",
    );
    let old_bins = spec.mesh_edges_m.len().saturating_sub(1);
    mesh_fields(ui, &mut spec.mesh_edges_m, "crusher mesh", units);
    let bins = spec.mesh_edges_m.len().saturating_sub(1);
    if old_bins != bins {
        spec.daughter_mass_fractions.resize_with(bins, Vec::new);
        for (parent, row) in spec.daughter_mass_fractions.iter_mut().enumerate() {
            if row.is_empty() {
                row.resize(bins, 0.0);
                row[parent] = 1.0;
            } else {
                row.resize(bins, 0.0);
            }
        }
    }
    for (parent, row) in spec.daughter_mass_fractions.iter_mut().enumerate() {
        for (daughter, fraction) in row.iter_mut().take(parent + 1).enumerate() {
            value_field(
                ui,
                &format!("Parent {} to daughter {}", parent + 1, daughter + 1),
                fraction,
                Quantity::Fraction,
                units,
            );
        }
        let show_fraction = |value| {
            let shown = units.compact_value(units.si_to_display(Quantity::Fraction, value));
            if units.symbol(Quantity::Fraction) == "%" {
                format!("{shown}%")
            } else {
                shown
            }
        };
        let sum: f64 = row.iter().sum();
        let total = if sum.is_finite() {
            show_fraction(sum)
        } else {
            "—".into()
        };
        ui.label(format!("Parent {} row total", parent + 1));
        if CrusherSpec::valid_matrix_row(parent, row, bins) {
            ui.label(total);
        } else {
            ui.colored_label(
                Theme::for_ui(ui).error,
                format!("{total} · Invalid row (target {})", show_fraction(1.0)),
            );
        }
        ui.end_row();
    }
}

fn rating_fields(ui: &mut Ui, rating: &mut JawCrusherRatingSpec, units: UnitDisplay) {
    opt_field(
        ui,
        JawCrusherRatingSpec::CSS_FIELD,
        &mut rating.closed_side_setting_m,
        Quantity::Length,
        units,
    );
    ui.label(JawCrusherRatingSpec::APPARATUS_FIELD);
    let response = ui.checkbox(
        &mut rating.reference_apparatus_confirmed,
        "Confirm reference jaw",
    );
    FieldLookup::record(ui, JawCrusherRatingSpec::APPARATUS_FIELD, &response);
    ui.end_row();
    ui.label(JawCrusherRatingSpec::FEED_PREPARATION_FIELD);
    let response = ui.checkbox(
        &mut rating.reference_feed_preparation_confirmed,
        "Confirm impact-precrushed and screened feed",
    );
    FieldLookup::record(ui, JawCrusherRatingSpec::FEED_PREPARATION_FIELD, &response);
    ui.end_row();
    note_row(
        ui,
        "Use the Ciężkowski et al. (2026) straight-motion double-toggle lab jaw. Its inlet is 60 × 130 mm, the chamber is 175 mm high, and the stroke and speed are 5 mm and 375 rpm. The fixed set of C45 plates has a 6.5 mm pitch, 4.5 mm tooth height, and 90° apex. Closed-side setting range is 5.9–8.5 mm.",
    );
    note_row(
        ui,
        "Use one dry Jaźwica dolomite population with constituent ID jazwica_dolomite, a single 16–25 mm sieve class, and no free carrier. Supply your own solid property data for stream calorics.",
    );
    note_row(
        ui,
        "The calibration predicts product gradation only. Capacity, power, and equipment sizing are unavailable. Leave the power port open.",
    );
}
