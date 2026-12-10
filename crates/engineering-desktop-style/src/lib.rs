//! Shared typography and control sizing for Engineering Tools desktop apps.

use std::sync::Arc;

use egui::{
    FontData, FontDefinitions, FontFamily, FontId, Id, RichText, Style, TextStyle, Theme,
    ThemePreference, Ui, vec2,
};

use crate::preferences::{Appearance, Density};
use crate::theme::{Theme as Palette, ThemePreset};

pub const MIN_TEXT_SIZE: u8 = 12;

const CONTROL_HEIGHT: f32 = 22.0;
const BODY_SIZE: f32 = 14.0;
const NUMBER_SIZE: f32 = 13.5;
const INTER_SEMIBOLD: &str = "Inter Semibold";
const MONO_SEMIBOLD: &str = "JetBrains Mono Semibold";
const MONO_ITALIC: &str = "JetBrains Mono Italic";

fn family(name: &str) -> FontFamily {
    FontFamily::Name(Arc::from(name))
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (name, bytes, base, face) in [
        (
            "Inter",
            include_bytes!("../fonts/Inter-Regular.ttf").as_slice(),
            FontFamily::Proportional,
            FontFamily::Proportional,
        ),
        (
            INTER_SEMIBOLD,
            include_bytes!("../fonts/Inter-SemiBold.ttf").as_slice(),
            FontFamily::Proportional,
            family(INTER_SEMIBOLD),
        ),
        (
            "JetBrains Mono",
            include_bytes!("../fonts/JetBrainsMono-Regular.ttf").as_slice(),
            FontFamily::Monospace,
            FontFamily::Monospace,
        ),
        (
            MONO_SEMIBOLD,
            include_bytes!("../fonts/JetBrainsMono-SemiBold.ttf").as_slice(),
            FontFamily::Monospace,
            family(MONO_SEMIBOLD),
        ),
        (
            MONO_ITALIC,
            include_bytes!("../fonts/JetBrainsMono-Italic.ttf").as_slice(),
            FontFamily::Monospace,
            family(MONO_ITALIC),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let mut faces = fonts.families[&base].clone();
        faces.insert(0, name.into());
        fonts.families.insert(face, faces);
    }
    fonts
}

fn number_style(role: theme::ValueRole) -> TextStyle {
    use theme::ValueRole;
    match role {
        ValueRole::Specified => TextStyle::Name(Arc::from(MONO_SEMIBOLD)),
        ValueRole::Default => TextStyle::Name(Arc::from(MONO_ITALIC)),
        _ => TextStyle::Monospace,
    }
}

/// Default-sized semibold UI text, including table headers.
pub fn semibold(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).font(FontId::new(
        TextStyle::Body.resolve(ui.style()).size,
        family(INTER_SEMIBOLD),
    ))
}

/// Numeric text in the shared monospaced family, with weight set by its role.
pub fn value_text(ui: &Ui, text: impl Into<String>, role: theme::ValueRole) -> RichText {
    RichText::new(text)
        .text_style(number_style(role))
        .color(Palette::for_ui(ui).value_colors(role).ink)
}

fn apply_base(style: &mut Style) {
    for (role, font) in [
        (
            TextStyle::Small,
            FontId::proportional(f32::from(MIN_TEXT_SIZE)),
        ),
        (TextStyle::Body, FontId::proportional(BODY_SIZE)),
        (TextStyle::Button, FontId::proportional(BODY_SIZE)),
        (TextStyle::Monospace, FontId::monospace(NUMBER_SIZE)),
        (
            TextStyle::Heading,
            FontId::new(17.5, family(INTER_SEMIBOLD)),
        ),
        (
            number_style(theme::ValueRole::Specified),
            FontId::new(NUMBER_SIZE, family(MONO_SEMIBOLD)),
        ),
        (
            number_style(theme::ValueRole::Default),
            FontId::new(NUMBER_SIZE, family(MONO_ITALIC)),
        ),
    ] {
        style.text_styles.insert(role, font);
    }
    style.drag_value_text_style = TextStyle::Monospace;
    style.spacing.item_spacing = vec2(6.0, 4.0);
    style.spacing.button_padding = vec2(6.0, 2.0);
    style.spacing.interact_size = vec2(64.0, CONTROL_HEIGHT);
}

pub mod commands;
pub mod dialog;
pub mod dropdown;
pub mod fields;
pub mod numbers;
pub mod preferences;
pub mod theme;

fn dimensions_id() -> Id {
    Id::unique("desktop_style_dimensions")
}

pub fn density(ui: &Ui) -> Density {
    ui.data(|data| data.get_temp::<(Density, u8)>(dimensions_id()))
        .map_or(Density::default(), |(density, _)| density)
}

pub fn short_workspace(ui: &Ui) -> bool {
    ui.ctx().content_rect().height() <= 410.0 && density(ui) == Density::Comfortable
}

pub fn install(ui: &mut Ui, preset: Option<ThemePreset>, appearance: Appearance) {
    let ctx = ui.ctx();
    let dimensions = dimensions_id();
    let typography = (appearance.density, appearance.smallest_text);
    if ctx.data(|data| data.get_temp(dimensions)) != Some(typography) {
        ctx.all_styles_mut(|style| apply(style, typography.0, typography.1));
        ctx.data_mut(|data| data.insert_temp(dimensions, typography));
    }
    let installed = Id::unique("desktop_style_installed");
    let previous = ctx.data(|data| data.get_temp::<Option<ThemePreset>>(installed));
    if previous.is_none() {
        ctx.set_fonts(fonts());
    }
    if previous != Some(preset) {
        let mut palette = None;
        for base in [Theme::Light, Theme::Dark] {
            let selected = preset.filter(|preset| preset.base() == base);
            let resolved = selected.unwrap_or_else(|| ThemePreset::classic(base));
            ctx.style_mut_of(base, |style| {
                if previous.is_some() || selected.is_some() {
                    style.visuals = base.default_visuals();
                }
                let styled = resolved.style(&mut style.visuals);
                if selected.is_some() {
                    palette = Some(styled);
                }
            });
        }
        if let Some(preset) = preset {
            ctx.set_theme(preset.base());
        } else if previous.flatten().is_some() {
            ctx.set_theme(ThemePreference::System);
        }
        Palette::set_for_context(ctx, palette);
        ctx.data_mut(|data| data.insert_temp(installed, preset));
    }
    // Both the root UI and context-owned popups use the selected style.
    ui.set_style(ctx.global_style());
}

fn apply(style: &mut Style, density: Density, smallest_text: u8) {
    apply_base(style);
    let smallest_text = f32::from(smallest_text.max(MIN_TEXT_SIZE));
    for font in style.text_styles.values_mut() {
        font.size = font.size.max(smallest_text);
    }
    if density == Density::Comfortable {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        style.spacing.interact_size.y = 28.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_families_cover_engineering_text_and_mono_digits_are_tabular() {
        let ctx = egui::Context::default();
        let bundled = fonts();
        assert_eq!(bundled.families[&FontFamily::Proportional][0], "Inter");
        assert_eq!(
            bundled.families[&FontFamily::Monospace][0],
            "JetBrains Mono"
        );
        ctx.set_fonts(bundled);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for family in [
                    FontFamily::Proportional,
                    family(INTER_SEMIBOLD),
                    FontFamily::Monospace,
                    family(MONO_SEMIBOLD),
                    family(MONO_ITALIC),
                ] {
                    let font = FontId::new(BODY_SIZE, family);
                    assert!(fonts.has_glyphs(&font, "CO₂ H₂O ΔH° ≥ µm · −"), "{font:?}");
                    if font.family != FontFamily::Proportional
                        && font.family != super::family(INTER_SEMIBOLD)
                    {
                        let width = fonts.glyph_width(&font, '0');
                        assert!(('1'..='9').all(|digit| fonts.glyph_width(&font, digit) == width));
                    }
                }
            });
        });
        output.textures_delta.clear();
    }
}
