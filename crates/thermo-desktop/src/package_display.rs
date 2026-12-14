use eframe::egui::{self, RichText, Ui};
use property_packages::{PackageDescriptor, PackageEnvelope, PackageMaturity};

use crate::symbols::Theme;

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

/// Width of a setup option, so the radio, short code and badge wrap together.
pub(crate) fn picker_width(ui: &Ui, descriptor: &PackageDescriptor) -> f32 {
    let text_width = |text: RichText, fallback: egui::TextStyle| {
        egui::WidgetText::from(text)
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                fallback,
            )
            .size()
            .x
    };
    let spacing = ui.spacing();
    let radio = text_width(
        RichText::new(descriptor.display_name),
        egui::TextStyle::Button,
    ) + spacing.icon_width
        + spacing.icon_spacing
        + 2.0 * spacing.button_padding.x;
    let badge = text_width(
        RichText::new(descriptor.maturity.label()).small(),
        egui::TextStyle::Body,
    ) + 2.0 * (f32::from(BADGE_MARGIN) + 1.0);
    let code = descriptor.secondary_code().map_or(0.0, |code| {
        text_width(RichText::new(code).small(), egui::TextStyle::Body) + spacing.item_spacing.x
    });
    radio + badge + code + spacing.item_spacing.x
}

pub(crate) fn operating_range(envelope: PackageEnvelope) -> String {
    let [t_lo, t_hi] = envelope.temperature_k;
    let temperature = format!("{t_lo}–{t_hi} K");
    match envelope.pressure_pa {
        Some([lo, hi]) if lo >= 100_000.0 => {
            format!("{temperature}, {}–{} MPa", lo / 1e6, hi / 1e6)
        }
        Some([lo, hi]) if lo >= 1_000.0 => {
            format!("{temperature}, {}–{} kPa", lo / 1e3, hi / 1e3)
        }
        Some([lo, hi]) if hi >= 1e6 => {
            format!("{temperature}, {lo} Pa to {} MPa", hi / 1e6)
        }
        Some([lo, hi]) => format!("{temperature}, {lo}–{hi} Pa"),
        None => temperature,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engineering_desktop_style::theme::{TEXT_CONTRAST, ThemePreset, contrast_ratio};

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
