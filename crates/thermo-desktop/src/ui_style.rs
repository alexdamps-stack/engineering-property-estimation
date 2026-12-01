//! Shared egui typography and dimensions for the desktop controls.

use eframe::egui::{
    Align, AsIdSalt, Color32, FontId, Grid, Id, Layout, RichText, Stroke, Style, TextStyle, Ui,
    vec2,
};

use crate::symbols::Theme;

const CONTROL_HEIGHT: f32 = 22.0;
const BODY_SIZE: f32 = 13.0;
pub(crate) const PANEL_TOP_SPACE: f32 = 6.0;
pub(crate) const SECTION_SPACE: f32 = 8.0;
pub(crate) const TAG_WIDTH: f32 = 110.0;
pub(crate) const NUMBER_WIDTH: f32 = 90.0;
pub(crate) const NARROW_INSPECTOR_WIDTH: f32 = 260.0;

pub(crate) fn install(ui: &mut Ui) {
    let ctx = ui.ctx();
    let installed = Id::unique("desktop_style_installed");
    if !ctx.data(|data| data.get_temp(installed).unwrap_or(false)) {
        ctx.all_styles_mut(apply);
        ctx.data_mut(|data| data.insert_temp(installed, true));
    }
    // Popups and dialogs start from the context style. Use it for the root UI
    // too, including the first pass, which may have started before installation.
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
    style.visuals.weak_text_color = Some(if style.visuals.dark_mode {
        Color32::from_rgb(157, 165, 175)
    } else {
        Color32::from_rgb(102, 109, 117)
    });
    Theme::style_controls(&mut style.visuals);
}

pub(crate) fn menu(style: &mut Style) {
    let inactive = &mut style.visuals.widgets.inactive;
    inactive.weak_bg_fill = Color32::TRANSPARENT;
    inactive.bg_stroke = Stroke::NONE;
}

pub(crate) fn section_heading(ui: &mut Ui, title: &str) {
    ui.add_space(SECTION_SPACE);
    ui.heading(RichText::new(title).strong());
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
