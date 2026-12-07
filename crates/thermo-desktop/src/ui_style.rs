//! Shared egui typography and dimensions for the desktop controls.

use eframe::egui::{
    Align, AsIdSalt, Color32, FontFamily, Grid, Id, Layout, RichText, Stroke, Style, TextStyle,
    Theme, ThemePreference, Ui, WidgetText,
    text::{LayoutJob, TextFormat},
    vec2,
};

use crate::appearance::ThemePreset;
use crate::preferences::{Appearance, Density};
use crate::symbols::Theme as Palette;

pub(crate) const PANEL_TOP_SPACE: f32 = 6.0;
pub(crate) const SECTION_SPACE: f32 = 8.0;
pub(crate) const NUMBER_WIDTH: f32 = 90.0;
pub(crate) const NARROW_INSPECTOR_WIDTH: f32 = 260.0;

fn dimensions_id() -> Id {
    Id::unique("desktop_style_dimensions")
}

pub(crate) fn density(ui: &Ui) -> Density {
    ui.data(|data| data.get_temp::<(Density, u8)>(dimensions_id()))
        .map_or(Density::default(), |(density, _)| density)
}

pub(crate) fn short_workspace(ui: &Ui) -> bool {
    ui.ctx().content_rect().height() <= 410.0 && density(ui) == Density::Comfortable
}

/// Give a catalog a scrollable body while reserving space for its footer.
pub(crate) fn catalog_dialog_body(ui: &mut Ui, title: &str) -> eframe::egui::ScrollArea {
    let viewport = ui.ctx().content_rect().size();
    let frame = eframe::egui::Frame::popup(ui.style()).total_margin().sum();
    let width = (viewport.x - frame.x - 16.0).clamp(1.0, 460.0);
    ui.set_width(width);
    ui.heading(title);
    let spacing = ui.spacing();
    let footer = spacing.interact_size.y + 2.0 * spacing.item_spacing.y;
    let body_height = viewport.y - frame.y - 16.0 - ui.min_rect().height() - footer;
    eframe::egui::ScrollArea::vertical()
        .max_height(body_height.max(1.0))
        .auto_shrink([false, true])
}

pub(crate) fn install(ui: &mut Ui, preset: Option<ThemePreset>, appearance: Appearance) {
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
    engineering_desktop_style::apply(style);
    let smallest_text = f32::from(smallest_text);
    for font in style.text_styles.values_mut() {
        font.size = font.size.max(smallest_text);
    }
    if density == Density::Comfortable {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        style.spacing.interact_size.y = 28.0;
    }
}

pub(crate) fn menu(style: &mut Style) {
    let inactive = &mut style.visuals.widgets.inactive;
    inactive.weak_bg_fill = Color32::TRANSPARENT;
    inactive.bg_stroke = Stroke::NONE;
}

pub(crate) fn button_text(ui: &Ui, label: &str) -> WidgetText {
    if !label.contains('→') {
        return label.into();
    }
    // The bundled proportional font lacks this glyph. Keep the surrounding text proportional.
    let font = TextStyle::Button.resolve(ui.style());
    let format = TextFormat::simple(font, Color32::PLACEHOLDER);
    let mut arrow = format.clone();
    arrow.font_id.family = FontFamily::Monospace;
    let mut job = LayoutJob::default();
    let mut start = 0;
    for (index, glyph) in label.match_indices('→') {
        job.append(&label[start..index], 0.0, format.clone());
        job.append(glyph, 0.0, arrow.clone());
        start = index + glyph.len();
    }
    job.append(&label[start..], 0.0, format);
    job.into()
}

pub(crate) fn section_heading(ui: &mut Ui, title: impl Into<RichText>) {
    ui.add_space(SECTION_SPACE);
    ui.heading(title.into().strong());
}

/// Keep long labels from taking the space needed by values and controls.
pub(crate) fn inspector_grid(ui: &Ui, id: impl AsIdSalt) -> Grid {
    let width = ui.clip_rect().right() - ui.min_rect().left();
    let columns = if short_workspace(ui) && width < 200.0 {
        (width - 92.0).clamp(38.0, 84.0)
    } else {
        (width - 140.0).clamp(84.0, 200.0)
    };
    Grid::new(id).num_columns(2).max_col_width(columns)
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
