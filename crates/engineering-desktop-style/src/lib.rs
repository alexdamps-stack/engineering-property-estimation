//! Shared typography and control sizing for Engineering Tools desktop apps.

use egui::{FontId, Id, Style, TextStyle, Theme, ThemePreference, Ui, vec2};

use crate::preferences::{Appearance, Density};
use crate::theme::{Theme as Palette, ThemePreset};

pub const MIN_TEXT_SIZE: u8 = 12;

const CONTROL_HEIGHT: f32 = 22.0;
const BODY_SIZE: f32 = 13.0;

fn apply_base(style: &mut Style) {
    for (role, font) in [
        (
            TextStyle::Small,
            FontId::proportional(f32::from(MIN_TEXT_SIZE)),
        ),
        (TextStyle::Body, FontId::proportional(BODY_SIZE)),
        (TextStyle::Button, FontId::proportional(BODY_SIZE)),
        (TextStyle::Monospace, FontId::monospace(BODY_SIZE)),
        (TextStyle::Heading, FontId::proportional(16.0)),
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
