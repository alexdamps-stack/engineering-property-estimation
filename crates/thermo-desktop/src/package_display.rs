use eframe::egui::{self, RichText, Ui};
use property_packages::{PackageDescriptor, PackageEnvelope, PackageMaturity};

use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};

const BADGE_MARGIN: i8 = 4;

pub(crate) fn maturity_badge(ui: &mut Ui, maturity: PackageMaturity) {
    let theme = Theme::for_ui(ui);
    let ink = maturity_ink(&theme, maturity);
    egui::Frame::new()
        .fill(ui.visuals().window_fill())
        .stroke(egui::Stroke::new(1.0, ink))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(BADGE_MARGIN, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(maturity.label()).small().color(ink));
        });
}

fn maturity_ink(theme: &Theme, maturity: PackageMaturity) -> egui::Color32 {
    match maturity {
        PackageMaturity::Qualified => theme.ok,
        PackageMaturity::Experimental => theme.warning,
    }
}

pub(crate) fn name_details(ui: &mut Ui, descriptor: &PackageDescriptor) {
    if let Some(code) = descriptor.secondary_code() {
        ui.label(RichText::new(code).small().weak());
    }
    maturity_badge(ui, descriptor.maturity);
}

pub(crate) fn operating_range(envelope: PackageEnvelope, units: UnitDisplay) -> String {
    let units = units.absolute_pressure();
    let range = |quantity, [low, high]: [f64; 2]| {
        let show = |si| {
            let shown = units.si_to_display(quantity, si);
            let compact = units.compact_value(shown);
            if compact.contains('e') {
                // Use the display formatter's six-place resolution without scientific notation.
                let fixed = format!("{shown:.6}");
                let fixed = fixed.trim_end_matches('0').trim_end_matches('.');
                units
                    .decimal()
                    .format(if fixed == "-0" { "0" } else { fixed }.into())
            } else {
                compact
            }
        };
        format!("{}–{} {}", show(low), show(high), units.symbol(quantity))
    };
    let temperature = range(Quantity::Temperature, envelope.temperature_k);
    match envelope.pressure_pa {
        Some(pressure) => format!("{temperature} · {}", range(Quantity::Pressure, pressure)),
        None => temperature,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::DisplayUnits;
    use engineering_desktop_style::theme::{TEXT_CONTRAST, ThemePreset, contrast_ratio};

    #[test]
    fn operating_ranges_show_fixed_display_precision() {
        let envelope = property_packages::PackageChoice::PengRobinson
            .descriptor()
            .envelope;
        assert_eq!(
            operating_range(envelope, DisplayUnits::ProcessMetric.into()),
            "-73.15–326.85 °C · 0–1000 bar(a)"
        );
        assert_eq!(
            operating_range(envelope, DisplayUnits::Si.into()),
            "200–600 K · 0.01–100000000 Pa(a)"
        );
        let low_pressure = PackageEnvelope {
            pressure_pa: Some([10.0, 100_000.0]),
            ..envelope
        };
        assert_eq!(
            operating_range(low_pressure, DisplayUnits::ProcessMetric.into()),
            "-73.15–326.85 °C · 0.0001–1 bar(a)"
        );
    }

    #[test]
    fn maturity_badges_have_readable_text_in_every_theme() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            for maturity in [PackageMaturity::Qualified, PackageMaturity::Experimental] {
                let ratio = contrast_ratio(maturity_ink(&theme, maturity), visuals.window_fill());
                assert!(
                    ratio >= TEXT_CONTRAST,
                    "{preset:?}, {maturity:?}: {ratio:.2}:1"
                );
            }
        }
    }
}
