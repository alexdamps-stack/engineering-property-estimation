//! Suite theme presets, semantic colours and contrast.

use egui::{self, Color32, Response, Stroke, StrokeKind, Ui, Visuals};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "desktop_theme_v1";

/// Origin or completion state of a displayed value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueRole {
    Plain,
    Specified,
    Calculated,
    Default,
    Required,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldOutline {
    None,
    Solid,
    Dotted,
    Dashed,
}

impl ValueRole {
    pub fn outline(self) -> FieldOutline {
        match self {
            Self::Plain | Self::Specified => FieldOutline::Solid,
            Self::Calculated => FieldOutline::None,
            Self::Default => FieldOutline::Dotted,
            Self::Required => FieldOutline::Dashed,
        }
    }

    pub fn semibold(self) -> bool {
        matches!(self, Self::Specified | Self::Required)
    }

    pub fn italic(self) -> bool {
        matches!(self, Self::Default | Self::Required)
    }

    /// Visible default tag or placeholder for a required value.
    pub fn cue(self) -> Option<&'static str> {
        match self {
            Self::Default => Some("default"),
            Self::Required => Some("Required"),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Plain => "Optional",
            Self::Specified => "Specified",
            Self::Calculated => "Calculated",
            Self::Default => "Default",
            Self::Required => "Required",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ValueColors {
    pub ink: Color32,
    pub fill: Color32,
    pub border: Color32,
}

#[derive(Clone, Copy, Debug)]
struct ValuePalette {
    specified: Color32,
    specified_fill: Color32,
    calculated: Color32,
    default: Color32,
    required: Color32,
    required_fill: Color32,
    field_border: Color32,
    field_fill: Color32,
}

impl ValuePalette {
    fn new(
        [
            specified,
            specified_fill,
            calculated,
            default,
            required,
            required_fill,
            field_border,
            field_fill,
        ]: [u32; 8],
    ) -> Self {
        Self {
            specified: rgb(specified),
            specified_fill: rgb(specified_fill),
            calculated: rgb(calculated),
            default: rgb(default),
            required: rgb(required),
            required_fill: rgb(required_fill),
            field_border: rgb(field_border),
            field_fill: rgb(field_fill),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ThemePreset {
    LightClassic,
    DarkClassic,
    Blueprint,
    DraftingPaper,
    HighContrast,
}

impl ThemePreset {
    pub const ALL: [Self; 5] = [
        Self::LightClassic,
        Self::DarkClassic,
        Self::Blueprint,
        Self::DraftingPaper,
        Self::HighContrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LightClassic => "Light Classic",
            Self::DarkClassic => "Dark Classic",
            Self::Blueprint => "Blueprint",
            Self::DraftingPaper => "Drafting Paper",
            Self::HighContrast => "High Contrast",
        }
    }

    pub fn classic(mode: egui::Theme) -> Self {
        match mode {
            egui::Theme::Light => Self::LightClassic,
            egui::Theme::Dark => Self::DarkClassic,
        }
    }

    pub fn base(self) -> egui::Theme {
        match self {
            Self::LightClassic | Self::DraftingPaper => egui::Theme::Light,
            Self::DarkClassic | Self::Blueprint | Self::HighContrast => egui::Theme::Dark,
        }
    }

    pub fn load(storage: Option<&dyn eframe::Storage>) -> Option<Self> {
        storage.and_then(|storage| eframe::get_value(storage, STORAGE_KEY))
    }

    pub fn save(preset: Option<Self>, storage: &mut dyn eframe::Storage) {
        if let Some(preset) = preset {
            eframe::set_value(storage, STORAGE_KEY, &preset);
        } else {
            storage.remove_string(STORAGE_KEY);
        }
    }

    pub fn style(self, visuals: &mut Visuals) -> Theme {
        let mut theme = Theme::from_visuals(visuals);
        theme.values = self.values();
        if self == Self::HighContrast {
            theme.read_only_banner = (rgb(0xd5f2ff), rgb(0x102e4c));
            theme.editable_banner = (rgb(0xffe6aa), rgb(0x352500));
        }
        if let Some(colors) = self.colors() {
            colors.apply(visuals, &mut theme);
        } else {
            visuals.weak_text_color = Some(match self.base() {
                egui::Theme::Light => rgb(0x666d75),
                egui::Theme::Dark => rgb(0x9da5af),
            });
            if self == Self::DarkClassic {
                for widget in [
                    &mut visuals.widgets.noninteractive,
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    widget.fg_stroke.color = rgb(0xc8ccd2);
                }
            }
        }
        theme.style_controls(visuals);
        theme
    }

    fn values(self) -> ValuePalette {
        ValuePalette::new(match self {
            Self::LightClassic => [
                0x0b4fa3, 0xeef4fc, 0x111417, 0x5b636c, 0x9a5b00, 0xfff4e0, 0x7c8590, 0xffffff,
            ],
            Self::DarkClassic => [
                0x7cb8ff, 0x14263b, 0xf2f4f6, 0x9aa2ad, 0xf2bd67, 0x2e2516, 0x6b7480, 0x111316,
            ],
            Self::Blueprint => [
                0x8fe0ff, 0x0f3249, 0xffffff, 0xa3bccd, 0xffcc66, 0x33301e, 0x7d9cb3, 0x0c1824,
            ],
            Self::DraftingPaper => [
                0x0d4f8b, 0xe3ecf5, 0x1f1b16, 0x655a4a, 0x8a5200, 0xfbe9cc, 0x857865, 0xfffaee,
            ],
            Self::HighContrast => [
                0x9fdcff, 0x0b2233, 0xffffff, 0xcfd6dd, 0xffd166, 0x2b230d, 0xb8c2cc, 0x000000,
            ],
        })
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
                numeric_ink: rgb(0x93ddff),
                method_ink: rgb(0xe3c5ff),
                operating_ink: rgb(0x9ff0d5),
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
                numeric_ink: rgb(0x005d66),
                method_ink: rgb(0x643781),
                operating_ink: rgb(0x256346),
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
                numeric_ink: rgb(0xa2e3ff),
                method_ink: rgb(0xf0ccff),
                operating_ink: rgb(0xadf8ca),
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
    numeric_ink: Color32,
    method_ink: Color32,
    operating_ink: Color32,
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
        theme.numeric_ink = self.numeric_ink;
        theme.method_ink = self.method_ink;
        theme.operating_ink = self.operating_ink;
    }
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Drafting and semantic colours for the active desktop theme.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    values: ValuePalette,
    /// Drawing background (model space or paper).
    pub background: Color32,
    /// Minor grid lines.
    pub grid_minor: Color32,
    /// Major grid lines (every fifth minor line).
    pub grid_major: Color32,
    /// Line work and lettering.
    pub line: Color32,
    /// De-emphasised line work (underspecified units, hints).
    pub muted: Color32,
    /// Selection highlight and grips.
    pub select: Color32,
    /// Selection background for panel controls.
    pub select_fill: Color32,
    /// Hover background for panel controls.
    pub hover_fill: Color32,
    /// Continuous outline for keyboard focus.
    pub focus: Color32,
    /// Snap marker on free nozzles.
    pub snap: Color32,
    /// Warnings (amber), on the canvas and in the surrounding panels.
    pub warning: Color32,
    /// Text and fill for a read-only copy banner.
    pub read_only_banner: (Color32, Color32),
    /// Text and fill for an editable copy banner.
    pub editable_banner: (Color32, Color32),
    /// Failures (red).
    pub error: Color32,
    /// Current, solved results (green check badges).
    pub ok: Color32,
    /// Stale results (neutral dashed badges and labels).
    pub stale: Color32,
    /// Geometry headings and selection accents.
    pub numeric_ink: Color32,
    /// Calculation headings and worksheet formulas.
    pub method_ink: Color32,
    /// Operating headings and worksheet bindings.
    pub operating_ink: Color32,
    /// Low and high temperature inks, in increasing order of luminance.
    pub temperature_ink: [Color32; 2],
    /// Low and high absolute-pressure inks, in increasing order of luminance.
    pub pressure_ink: [Color32; 2],
    /// Vapor, liquid, mixed, and supercritical phase inks.
    pub phase_ink: [Color32; 4],
}

impl Theme {
    const PALETTE_ID: &str = "desktop_palette";

    pub fn for_ui(ui: &Ui) -> Self {
        ui.data(|data| data.get_temp(egui::Id::unique(Self::PALETTE_ID)))
            .unwrap_or_else(|| Self::from_visuals(ui.visuals()))
    }

    pub fn set_for_context(ctx: &egui::Context, palette: Option<Self>) {
        ctx.data_mut(|data| {
            let id = egui::Id::unique(Self::PALETTE_ID);
            if let Some(palette) = palette {
                data.insert_temp(id, palette);
            } else {
                data.remove::<Self>(id);
            }
        });
    }

    /// Theme for the given egui visuals.
    pub fn from_visuals(visuals: &Visuals) -> Self {
        if visuals.dark_mode {
            Self {
                values: ThemePreset::DarkClassic.values(),
                background: Color32::from_rgb(33, 40, 48),
                grid_minor: Color32::from_rgb(40, 48, 57),
                grid_major: Color32::from_rgb(54, 64, 76),
                line: Color32::from_rgb(240, 240, 240),
                muted: Color32::from_rgb(128, 138, 150),
                select: Color32::from_rgb(118, 183, 255),
                select_fill: Color32::from_rgb(35, 56, 78),
                hover_fill: Color32::from_rgb(62, 69, 78),
                focus: Color32::from_rgb(182, 216, 255),
                snap: Color32::from_rgb(255, 200, 0),
                warning: Color32::from_rgb(242, 189, 103),
                read_only_banner: (rgb(0xd0e8ff), rgb(0x203f60)),
                editable_banner: (rgb(0xffdfa0), rgb(0x493514)),
                error: Color32::from_rgb(255, 141, 141),
                ok: Color32::from_rgb(107, 203, 157),
                stale: Color32::from_rgb(173, 184, 199),
                numeric_ink: Color32::from_rgb(139, 213, 255),
                method_ink: Color32::from_rgb(224, 176, 255),
                operating_ink: Color32::from_rgb(139, 222, 181),
                temperature_ink: [
                    Color32::from_rgb(76, 141, 196),
                    Color32::from_rgb(255, 221, 128),
                ],
                pressure_ink: [
                    Color32::from_rgb(177, 141, 226),
                    Color32::from_rgb(245, 233, 255),
                ],
                phase_ink: [
                    Color32::from_rgb(99, 194, 238),
                    Color32::from_rgb(113, 207, 176),
                    Color32::from_rgb(225, 175, 247),
                    Color32::from_rgb(236, 201, 111),
                ],
            }
        } else {
            Self {
                values: ThemePreset::LightClassic.values(),
                background: Color32::WHITE,
                grid_minor: Color32::from_rgb(240, 242, 245),
                grid_major: Color32::from_rgb(222, 226, 232),
                line: Color32::BLACK,
                muted: Color32::from_rgb(140, 140, 140),
                select: Color32::from_rgb(0, 88, 173),
                select_fill: Color32::from_rgb(217, 234, 251),
                hover_fill: Color32::from_rgb(221, 226, 232),
                focus: Color32::from_rgb(0, 62, 128),
                snap: Color32::from_rgb(214, 130, 0),
                warning: Color32::from_rgb(131, 84, 0),
                read_only_banner: (rgb(0x123e69), rgb(0xdbeeff)),
                editable_banner: (rgb(0x5d3800), rgb(0xffe8bc)),
                error: Color32::from_rgb(174, 37, 53),
                ok: Color32::from_rgb(23, 110, 69),
                stale: Color32::from_rgb(88, 101, 121),
                numeric_ink: Color32::from_rgb(0, 91, 134),
                method_ink: Color32::from_rgb(105, 47, 134),
                operating_ink: Color32::from_rgb(23, 99, 70),
                temperature_ink: [
                    Color32::from_rgb(10, 42, 80),
                    Color32::from_rgb(176, 111, 30),
                ],
                pressure_ink: [
                    Color32::from_rgb(50, 23, 77),
                    Color32::from_rgb(126, 70, 156),
                ],
                phase_ink: [
                    Color32::from_rgb(0, 100, 145),
                    Color32::from_rgb(0, 112, 82),
                    Color32::from_rgb(130, 63, 154),
                    Color32::from_rgb(136, 95, 0),
                ],
            }
        }
    }

    /// Colours for a value and its editable field, if any.
    pub fn value_colors(&self, role: ValueRole) -> ValueColors {
        let p = self.values;
        let (ink, fill, border) = match role {
            ValueRole::Plain => (p.calculated, p.field_fill, p.field_border),
            ValueRole::Specified => (p.specified, p.specified_fill, p.specified),
            ValueRole::Calculated => (p.calculated, Color32::TRANSPARENT, Color32::TRANSPARENT),
            ValueRole::Default => (p.default, p.field_fill, p.field_border),
            ValueRole::Required => (p.required, p.required_fill, p.required),
        };
        ValueColors { ink, fill, border }
    }

    pub fn on_accent(&self) -> Color32 {
        if self.select.intensity() > 0.5 {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    }

    fn focus_stroke(&self) -> Stroke {
        Stroke::new(2.0, self.focus)
    }

    pub fn style_controls(&self, visuals: &mut Visuals) {
        visuals.selection.bg_fill = self.select_fill;
        // Egui uses this stroke for focused text inputs and selected text.
        visuals.selection.stroke = Stroke::new(2.0, self.select);
        let widgets = &mut visuals.widgets;
        widgets.hovered.weak_bg_fill = self.hover_fill;
        widgets.hovered.bg_fill = self.hover_fill;
        widgets.hovered.expansion = 0.0;
        widgets.active.weak_bg_fill = self.select_fill;
        widgets.active.bg_fill = self.select_fill;
        widgets.active.bg_stroke = self.focus_stroke();
        widgets.active.expansion = 0.0;
        widgets.open.weak_bg_fill = self.select_fill;
        widgets.open.bg_fill = self.select_fill;
        widgets.open.bg_stroke = Stroke::new(1.0, self.select);
        widgets.open.expansion = 0.0;
        visuals.hyperlink_color = self.select;
    }

    /// Draw focus for controls whose egui widgets have no full focus border.
    pub fn focus_outline(&self, ui: &Ui, response: &Response, inset: f32) {
        if response.has_focus() {
            ui.painter().rect_stroke(
                response.rect.shrink(inset),
                2,
                self.focus_stroke(),
                StrokeKind::Inside,
            );
        }
    }
}

pub const TEXT_CONTRAST: f64 = 4.5;
pub const MARK_CONTRAST: f64 = 3.0;

/// Contrast of an opaque foreground against an opaque background.
pub fn contrast_ratio(foreground: Color32, background: Color32) -> f64 {
    let light = luminance(foreground);
    let dark = luminance(background);
    (light.max(dark) + 0.05) / (light.min(dark) + 0.05)
}

/// Composite a solid SVG fill or stroke over a solid surface in sRGB.
pub fn composite(foreground: Color32, background: Color32, opacity: f32) -> Color32 {
    let mix = |fg, bg| (f32::from(fg) * opacity + f32::from(bg) * (1.0 - opacity)).round() as u8;
    Color32::from_rgb(
        mix(foreground.r(), background.r()),
        mix(foreground.g(), background.g()),
        mix(foreground.b(), background.b()),
    )
}

fn luminance(color: Color32) -> f64 {
    [color.r(), color.g(), color.b()]
        .into_iter()
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(channel, weight)| {
            let srgb = f64::from(channel) / 255.0;
            let linear = if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            };
            linear * weight
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_roles_have_contrasting_text_and_borders() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            for role in [
                ValueRole::Plain,
                ValueRole::Specified,
                ValueRole::Calculated,
                ValueRole::Default,
                ValueRole::Required,
            ] {
                let colors = theme.value_colors(role);
                let has_field = role.outline() != FieldOutline::None;
                let surface = if has_field {
                    colors.fill
                } else {
                    visuals.panel_fill
                };
                let ratio = contrast_ratio(colors.ink, surface);
                assert!(
                    ratio >= TEXT_CONTRAST,
                    "{preset:?} {role:?} text: {ratio:.2}:1"
                );
                if has_field {
                    for surface in [visuals.panel_fill, colors.fill] {
                        let ratio = contrast_ratio(colors.border, surface);
                        assert!(
                            ratio >= MARK_CONTRAST,
                            "{preset:?} {role:?} border: {ratio:.2}:1"
                        );
                    }
                }
            }
            assert!(contrast_ratio(theme.values.default, visuals.panel_fill) >= TEXT_CONTRAST);
        }
    }

    #[test]
    fn value_roles_have_non_colour_cues() {
        use ValueRole::*;
        assert_eq!(Specified.outline(), FieldOutline::Solid);
        assert!(Specified.semibold());
        assert_eq!(Calculated.outline(), FieldOutline::None);
        assert_eq!(Default.outline(), FieldOutline::Dotted);
        assert!(Default.italic());
        assert_eq!(Default.cue(), Some("default"));
        assert_eq!(Required.outline(), FieldOutline::Dashed);
        assert_eq!(Required.cue(), Some("Required"));
    }

    #[test]
    fn semantic_inks_have_text_contrast_in_every_preset() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            let surfaces = [
                visuals.panel_fill,
                visuals.extreme_bg_color,
                visuals.selection.bg_fill,
            ];
            let semantic_pairs = [theme.numeric_ink, theme.method_ink, theme.operating_ink]
                .into_iter()
                .flat_map(|ink| surfaces.map(|surface| (ink, surface)));
            let minimum = if preset == ThemePreset::HighContrast {
                7.0
            } else {
                TEXT_CONTRAST
            };
            for (ink, surface) in semantic_pairs.chain([
                (theme.on_accent(), theme.select),
                theme.read_only_banner,
                theme.editable_banner,
            ]) {
                let ratio = contrast_ratio(ink, surface);
                assert!(
                    ratio >= minimum,
                    "{preset:?}: {ink:?} on {surface:?} has {ratio:.2}:1 contrast"
                );
            }
        }
    }

    #[test]
    fn chrome_text_and_essential_marks_are_readable_in_every_preset() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            for (foreground, background, minimum) in [
                (visuals.text_color(), visuals.panel_fill, 7.0),
                (visuals.weak_text_color(), visuals.panel_fill, TEXT_CONTRAST),
                (
                    visuals.widgets.inactive.fg_stroke.color,
                    visuals.widgets.inactive.bg_fill,
                    TEXT_CONTRAST,
                ),
                (theme.focus, visuals.panel_fill, MARK_CONTRAST),
                (theme.select, visuals.panel_fill, MARK_CONTRAST),
                (theme.select, visuals.selection.bg_fill, MARK_CONTRAST),
                (theme.focus, theme.read_only_banner.1, MARK_CONTRAST),
                (theme.focus, theme.editable_banner.1, MARK_CONTRAST),
            ] {
                let ratio = contrast_ratio(foreground, background);
                assert!(
                    ratio >= minimum,
                    "{preset:?}: {foreground:?} on {background:?} has {ratio:.2}:1 contrast"
                );
            }
        }
    }
}
