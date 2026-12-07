//! Appearance settings and Preferences controls shared by both apps.

use egui::{self, Context, Id, ModalResponse, Ui, accesskit::Role};
use serde::{Deserialize, Serialize};

use crate::{MIN_TEXT_SIZE, dialog, dropdown::dropdown, theme::ThemePreset};

const APPEARANCE_KEY: &str = "desktop_appearance_v1";

pub const SCALES: [u16; 5] = [90, 100, 125, 150, 200];
const TEXT_SIZES: [u8; 3] = [MIN_TEXT_SIZE, 14, 16];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Density {
    #[default]
    Compact,
    Comfortable,
}

impl Density {
    fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Comfortable => "Comfortable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    pub scale: u16,
    pub density: Density,
    pub smallest_text: u8,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scale: 100,
            density: Density::Compact,
            smallest_text: MIN_TEXT_SIZE,
        }
    }
}

impl Appearance {
    pub fn load(storage: &dyn eframe::Storage) -> Self {
        let mut settings: Self = eframe::get_value(storage, APPEARANCE_KEY).unwrap_or_default();
        if !SCALES.contains(&settings.scale) {
            settings.scale = Self::default().scale;
        }
        if !TEXT_SIZES.contains(&settings.smallest_text) {
            settings.smallest_text = Self::default().smallest_text;
        }
        settings
    }

    pub fn save(self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, APPEARANCE_KEY, &self);
    }

    pub fn apply_scale(self, ctx: &Context) {
        ctx.set_zoom_factor(f32::from(self.scale) / 100.0);
    }
}

pub fn preferences_dialog<T, R>(
    ctx: &Context,
    id: Id,
    body: impl FnOnce(&mut Ui) -> T,
    footer: impl FnOnce(&mut Ui, T) -> R,
) -> ModalResponse<R> {
    let area = egui::Modal::default_area(id)
        .role(Role::Dialog)
        .accessible_name("Preferences");
    let response = egui::Modal::new(id).area(area).show(ctx, |ui| {
        let size = ctx.content_rect().size();
        let width = (size.x - 36.0).clamp(240.0, 490.0);
        ui.set_width(width);
        ui.set_max_width(width);
        ui.heading("Preferences");
        let contents = egui::ScrollArea::vertical()
            .max_height((size.y - 100.0).max(80.0))
            .auto_shrink([false, true])
            .show(ui, body)
            .inner;
        ui.separator();
        footer(ui, contents)
    });
    dialog::name_dialog(ctx, id, "Preferences", true);
    response
}

pub fn scale_label(scale: u16) -> &'static str {
    match scale {
        90 => "90 %",
        100 => "100 %",
        125 => "125 %",
        150 => "150 %",
        200 => "200 %",
        _ => unreachable!("unsupported interface scale"),
    }
}

pub fn theme_options() -> impl Iterator<Item = Option<ThemePreset>> {
    std::iter::once(None).chain(ThemePreset::ALL.into_iter().map(Some))
}

pub fn theme_label(theme: Option<ThemePreset>) -> &'static str {
    theme.map_or("Follow system", ThemePreset::label)
}

pub fn show_appearance(ui: &mut Ui, theme: &mut Option<ThemePreset>, appearance: &mut Appearance) {
    egui::Grid::new("appearance_settings")
        .num_columns(2)
        .show(ui, |ui| {
            if let Some(selected) = dropdown(
                ui,
                "theme",
                "Theme",
                *theme,
                theme_label,
                theme_options().map(|value| (value, None)),
            ) {
                *theme = selected;
            }
            ui.end_row();
            if let Some(scale) = dropdown(
                ui,
                "scale",
                "Interface scale",
                appearance.scale,
                scale_label,
                SCALES.map(|value| (value, None)),
            ) {
                appearance.scale = scale;
            }
            ui.end_row();
            if let Some(density) = dropdown(
                ui,
                "density",
                "Density",
                appearance.density,
                Density::label,
                [Density::Compact, Density::Comfortable].map(|value| (value, None)),
            ) {
                appearance.density = density;
            }
            ui.end_row();
            if let Some(size) = dropdown(
                ui,
                "smallest_text",
                "Smallest text size",
                appearance.smallest_text,
                |value| format!("{value} px"),
                TEXT_SIZES.map(|value| (value, None)),
            ) {
                appearance.smallest_text = size;
            }
            ui.end_row();
        });
}
