use block_balance::{SankeyAppearance, SankeyColor, SankeySpacing, SankeyTheme};
use eframe::egui::{self, Color32, ComboBox, Slider, Ui};
use engineering_desktop_style::dialog::{DialogFocus, escape_window, name_dialog};
use engineering_desktop_style::theme::{MARK_CONTRAST, TEXT_CONTRAST, composite, contrast_ratio};

#[derive(Default)]
pub struct Editor {
    pub open: bool,
    focus: DialogFocus,
    colors_tab: bool,
}

impl Editor {
    pub fn open_from(&mut self, opener: Option<egui::Id>) {
        self.open = true;
        self.focus = DialogFocus::new(opener);
    }

    pub fn show(&mut self, ui: &Ui, appearance: &mut SankeyAppearance) -> bool {
        if !self.open {
            return false;
        }
        let title = "Sankey appearance";
        let id = egui::Id::unique(title);
        if escape_window(ui.ctx(), id) {
            self.open = false;
            self.focus.restore(ui.ctx(), None);
            return false;
        }
        let before = appearance.clone();
        let system_dark = ui.visuals().dark_mode;
        egui::Window::new(title)
            .id(id)
            .collapsible(false)
            .open(&mut self.open)
            .default_width(330.0)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    let layout =
                        ui.selectable_value(&mut self.colors_tab, false, "Layout and style");
                    let colors = ui.selectable_value(&mut self.colors_tab, true, "Colors");
                    self.focus
                        .initial(ui, if self.colors_tab { &colors } else { &layout });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().content_rect().height() - 112.0).max(64.0))
                    .show(ui, |ui| {
                        if self.colors_tab {
                            colors(ui, appearance, system_dark);
                        } else {
                            settings(ui, appearance);
                        }
                        if let Some(message) = contrast_warning(appearance, system_dark) {
                            ui.colored_label(ui.visuals().warn_fg_color, message);
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Reset appearance").clicked() {
                        *appearance = SankeyAppearance::default();
                    }
                    if ui.button("Close").clicked() {
                        ui.close();
                    }
                });
            });
        name_dialog(ui.ctx(), id, title, false);
        if !self.open {
            self.focus.restore(ui.ctx(), None);
        }
        *appearance != before
    }
}

fn settings(ui: &mut Ui, appearance: &mut SankeyAppearance) {
    ComboBox::from_label("Theme")
        .selected_text(appearance.theme.label())
        .show_ui(ui, |ui| {
            for theme in SankeyTheme::ALL {
                ui.selectable_value(&mut appearance.theme, theme, theme.label());
            }
        });
    ComboBox::from_label("Layout spacing")
        .selected_text(appearance.spacing.label())
        .show_ui(ui, |ui| {
            for spacing in SankeySpacing::ALL {
                ui.selectable_value(&mut appearance.spacing, spacing, spacing.label());
            }
        });
    let mut label_size = appearance.effective_label_size();
    if ui
        .add(
            Slider::new(&mut label_size, SankeyAppearance::LABEL_SIZE_RANGE)
                .text("Block label size"),
        )
        .changed()
    {
        appearance.label_size = label_size;
    }
    ui.add(
        Slider::new(
            &mut appearance.ribbon_opacity_percent,
            SankeyAppearance::OPACITY_RANGE,
        )
        .suffix("%")
        .text("Ribbon opacity"),
    );
    ui.checkbox(&mut appearance.show_labels, "Show block names");
    ui.checkbox(&mut appearance.show_legend, "Show energy legend");
    ui.checkbox(&mut appearance.rounded_blocks, "Round block corners");
}

fn colors(ui: &mut Ui, appearance: &mut SankeyAppearance, system_dark: bool) {
    egui::Grid::new("sankey_colors")
        .striped(true)
        .show(ui, |ui| {
            for target in SankeyColor::ALL {
                ui.push_id(target, |ui| {
                    let label = ui.label(target.label());
                    let mut rgb = appearance.color(target, system_dark);
                    if ui
                        .color_edit_button_srgb(&mut rgb)
                        .labelled_by(label.id)
                        .changed()
                    {
                        appearance.colors.insert(target, rgb);
                    }
                    if appearance.colors.contains_key(&target)
                        && ui.small_button("Use theme").labelled_by(label.id).clicked()
                    {
                        appearance.colors.remove(&target);
                    }
                });
                ui.end_row();
            }
        });
}

fn contrast_warning(appearance: &SankeyAppearance, system_dark: bool) -> Option<String> {
    let background = color(appearance, SankeyColor::Background, system_dark);
    let clashes: Vec<_> = SankeyColor::ALL
        .into_iter()
        .filter(|&target| {
            let ink = color(appearance, target, system_dark);
            match target {
                SankeyColor::Background => false,
                SankeyColor::Text => contrast_ratio(ink, background) < TEXT_CONTRAST,
                SankeyColor::Blocks => contrast_ratio(ink, background) < MARK_CONTRAST,
                _ => {
                    contrast_ratio(
                        composite(ink, background, appearance.ribbon_opacity()),
                        background,
                    ) < MARK_CONTRAST
                }
            }
        })
        .map(SankeyColor::label)
        .collect();
    (!clashes.is_empty()).then(|| {
        format!(
            "Low contrast: {}. Adjust the colors or opacity, or reset appearance.",
            clashes.join(", ")
        )
    })
}

pub fn color(appearance: &SankeyAppearance, target: SankeyColor, system_dark: bool) -> Color32 {
    let [red, green, blue] = appearance.color(target, system_dark);
    Color32::from_rgb(red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_chart_colors_have_text_and_composited_mark_contrast() {
        for theme in SankeyTheme::ALL {
            let appearance = SankeyAppearance {
                theme,
                ..SankeyAppearance::default()
            };
            for dark in [false, true] {
                assert_eq!(
                    contrast_warning(&appearance, dark),
                    None,
                    "{theme:?}, dark={dark}"
                );
            }
        }
    }

    #[test]
    fn blended_ribbons_and_custom_text_can_trigger_warnings() {
        let mut appearance = SankeyAppearance::default();
        appearance.colors.insert(SankeyColor::Text, [255; 3]);
        appearance.colors.insert(SankeyColor::Mass, [140; 3]);
        let warning = contrast_warning(&appearance, false).unwrap();
        assert!(warning.contains("Text"));
        assert!(warning.contains("Mass ribbons"));
        appearance.ribbon_opacity_percent = 100;
        assert!(
            !contrast_warning(&appearance, false)
                .unwrap()
                .contains("Mass ribbons")
        );
        assert!(contrast_warning(&SankeyAppearance::default(), false).is_none());
    }
}
