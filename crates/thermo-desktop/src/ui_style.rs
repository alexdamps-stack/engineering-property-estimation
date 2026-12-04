//! Shared egui typography and dimensions for the desktop controls.

use eframe::egui::{
    Align, AsIdSalt, Color32, FontId, Grid, Id, Layout, RichText, Stroke, Style, TextStyle, Theme,
    ThemePreference, Ui, vec2,
};

use crate::appearance::ThemePreset;
use crate::symbols::Theme as Palette;

const CONTROL_HEIGHT: f32 = 22.0;
const BODY_SIZE: f32 = 13.0;
pub(crate) const PANEL_TOP_SPACE: f32 = 6.0;
pub(crate) const SECTION_SPACE: f32 = 8.0;
pub(crate) const TAG_WIDTH: f32 = 110.0;
pub(crate) const NUMBER_WIDTH: f32 = 90.0;
pub(crate) const NARROW_INSPECTOR_WIDTH: f32 = 260.0;

pub(crate) fn install(ui: &mut Ui, preset: Option<ThemePreset>) {
    let ctx = ui.ctx();
    let installed = Id::unique("desktop_style_installed");
    let previous = ctx.data(|data| data.get_temp::<Option<ThemePreset>>(installed));
    if previous != Some(preset) {
        if previous.is_none() {
            ctx.all_styles_mut(apply);
        }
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

fn apply(style: &mut Style) {
    for (role, font) in [
        (TextStyle::Small, FontId::proportional(11.0)),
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

pub(crate) fn menu(style: &mut Style) {
    let inactive = &mut style.visuals.widgets.inactive;
    inactive.weak_bg_fill = Color32::TRANSPARENT;
    inactive.bg_stroke = Stroke::NONE;
}

pub(crate) fn section_heading(ui: &mut Ui, title: impl Into<RichText>) {
    ui.add_space(SECTION_SPACE);
    ui.heading(title.into().strong());
}

/// Keep long labels from taking the space needed by values and controls.
pub(crate) fn inspector_grid(ui: &Ui, id: impl AsIdSalt) -> Grid {
    let width = ui.clip_rect().right() - ui.min_rect().left();
    Grid::new(id)
        .num_columns(2)
        .max_col_width((width - 140.0).clamp(84.0, 200.0))
}

pub(crate) fn right_aligned<R>(ui: &mut Ui, width: f32, contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        vec2(width, ui.spacing().interact_size.y),
        Layout::left_to_right(Align::Center)
            .with_main_align(Align::RIGHT)
            .with_main_justify(true),
        contents,
    )
    .inner
}
