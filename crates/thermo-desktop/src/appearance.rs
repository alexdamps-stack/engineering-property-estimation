//! Application appearance shared by both workspace tabs.

use eframe::egui::{self, Color32, Stroke, Visuals};
use serde::{Deserialize, Serialize};

use crate::symbols::Theme;

const STORAGE_KEY: &str = "desktop_theme_v1";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum ThemePreset {
    LightClassic,
    DarkClassic,
    Blueprint,
    DraftingPaper,
    HighContrast,
}

impl ThemePreset {
    pub(crate) const ALL: [Self; 5] = [
        Self::LightClassic,
        Self::DarkClassic,
        Self::Blueprint,
        Self::DraftingPaper,
        Self::HighContrast,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LightClassic => "Light Classic",
            Self::DarkClassic => "Dark Classic",
            Self::Blueprint => "Blueprint",
            Self::DraftingPaper => "Drafting Paper",
            Self::HighContrast => "High Contrast",
        }
    }

    pub(crate) fn classic(mode: egui::Theme) -> Self {
        match mode {
            egui::Theme::Light => Self::LightClassic,
            egui::Theme::Dark => Self::DarkClassic,
        }
    }

    pub(crate) fn base(self) -> egui::Theme {
        match self {
            Self::LightClassic | Self::DraftingPaper => egui::Theme::Light,
            Self::DarkClassic | Self::Blueprint | Self::HighContrast => egui::Theme::Dark,
        }
    }

    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Option<Self> {
        storage.and_then(|storage| eframe::get_value(storage, STORAGE_KEY))
    }

    pub(crate) fn save(self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self);
    }

    pub(crate) fn style(self, visuals: &mut Visuals) -> Theme {
        let mut theme = Theme::from_visuals(visuals);
        if let Some(colors) = self.colors() {
            colors.apply(visuals, &mut theme);
        } else {
            visuals.weak_text_color = Some(match self.base() {
                egui::Theme::Light => rgb(0x666d75),
                egui::Theme::Dark => rgb(0x9da5af),
            });
        }
        theme.style_controls(visuals);
        theme
    }

    fn colors(self) -> Option<Colors> {
        match self {
            Self::LightClassic | Self::DarkClassic => None,
            Self::Blueprint => Some(Colors {
                panel: rgb(0x142433),
                control: rgb(0x1d3245),
                field: rgb(0x0c1824),
                border: rgb(0x64849a),
                canvas: rgb(0x101f2f),
                grid_minor: rgb(0x20364b),
                grid_major: rgb(0x304a62),
                text: rgb(0xdeeff8),
                muted: rgb(0xaec4d3),
                highlight: rgb(0x78d5ff),
                selected: rgb(0x22445d),
                hovered: rgb(0x2f4d66),
                focus: rgb(0xb9ebff),
            }),
            Self::DraftingPaper => Some(Colors {
                panel: rgb(0xf5efe1),
                control: rgb(0xeae0cd),
                field: rgb(0xfffaee),
                border: rgb(0x857865),
                canvas: rgb(0xfcf7ea),
                grid_minor: rgb(0xeee4cf),
                grid_major: rgb(0xd4c8af),
                text: rgb(0x302c27),
                muted: rgb(0x574f42),
                highlight: rgb(0x005d66),
                selected: rgb(0xd1e5df),
                hovered: rgb(0xe0d3bb),
                focus: rgb(0x004552),
            }),
            Self::HighContrast => Some(Colors {
                panel: rgb(0x0a0b0d),
                control: rgb(0x16191d),
                field: Color32::BLACK,
                border: rgb(0x86929f),
                canvas: rgb(0x080a0c),
                grid_minor: rgb(0x242b31),
                grid_major: rgb(0x41494f),
                text: Color32::WHITE,
                muted: rgb(0xced5dc),
                highlight: rgb(0x8dddff),
                selected: rgb(0x263645),
                hovered: rgb(0x343b42),
                focus: rgb(0xf4fcff),
            }),
        }
    }
}

struct Colors {
    panel: Color32,
    control: Color32,
    field: Color32,
    border: Color32,
    canvas: Color32,
    grid_minor: Color32,
    grid_major: Color32,
    text: Color32,
    muted: Color32,
    highlight: Color32,
    selected: Color32,
    hovered: Color32,
    focus: Color32,
}

impl Colors {
    fn apply(self, visuals: &mut Visuals, theme: &mut Theme) {
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.panel;
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.extreme_bg_color = self.field;
        visuals.faint_bg_color = self.control;
        visuals.code_bg_color = self.control;
        visuals.weak_text_color = Some(self.muted);
        visuals.warn_fg_color = theme.warning;
        visuals.error_fg_color = theme.error;

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = self.panel;
        widgets.noninteractive.weak_bg_fill = self.panel;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        widgets.inactive.bg_fill = self.control;
        widgets.inactive.weak_bg_fill = self.control;
        widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        widgets.hovered.bg_stroke = Stroke::new(1.0, self.border);
        for widget in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            widget.fg_stroke.color = self.text;
        }

        theme.background = self.canvas;
        theme.grid_minor = self.grid_minor;
        theme.grid_major = self.grid_major;
        theme.line = self.text;
        theme.muted = self.muted;
        theme.select = self.highlight;
        theme.select_fill = self.selected;
        theme.hover_fill = self.hovered;
        theme.focus = self.focus;
    }
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
