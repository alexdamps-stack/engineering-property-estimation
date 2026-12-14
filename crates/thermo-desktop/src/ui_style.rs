//! Shared egui typography and dimensions for the desktop controls.

use eframe::egui::{
    Align, AsIdSalt, Color32, FontFamily, Grid, Layout, Response, RichText, Stroke, Style,
    TextStyle, Ui, WidgetText,
    text::{LayoutJob, TextFormat},
    vec2,
};
use engineering_desktop_style::{theme::ValueRole, value_text};

pub(crate) const PANEL_TOP_SPACE: f32 = 6.0;
pub(crate) const SECTION_SPACE: f32 = 8.0;
pub(crate) const NUMBER_WIDTH: f32 = 90.0;
pub(crate) const NARROW_INSPECTOR_WIDTH: f32 = 260.0;

pub(crate) use engineering_desktop_style::{density, install, short_workspace};

pub(crate) fn tool_window<'a>(
    ctx: &egui::Context,
    title: impl egui::IntoAtoms<'a>,
    open: &'a mut bool,
) -> egui::Window<'a> {
    egui::Window::new(title)
        .open(open)
        .collapsible(false)
        .max_size(ctx.content_rect().size())
}

/// Numeric results use the value-role ink and weight without field borders.
pub(crate) fn result_cell_text(ui: &Ui, value: &str, role: ValueRole) -> RichText {
    let text = if role == ValueRole::Specified {
        format!("▸{value}")
    } else {
        value.to_owned()
    };
    value_text(ui, text, role)
}

pub(crate) fn describe_specified_cell(ui: &Ui, response: &Response, value: &str) {
    engineering_desktop_style::fields::describe(ui, response, ValueRole::Specified, None);
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_value(value));
}

pub(crate) fn calculated_cell_text(ui: &Ui, value: &str, stale: bool) -> RichText {
    if stale {
        RichText::new(value).monospace().italics()
    } else {
        result_cell_text(ui, value, ValueRole::Calculated)
    }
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
