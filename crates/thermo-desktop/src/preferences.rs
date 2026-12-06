//! Application-wide preferences and their keyboard-accessible dialog.

use eframe::egui::{self, Context, Id, Key, Modifiers, Ui, accesskit::Role};
use serde::{Deserialize, Serialize};

use crate::appearance::ThemePreset;
use crate::dropdown::dropdown;

const APPEARANCE_KEY: &str = "desktop_appearance_v1";
const BEHAVIOUR_KEY: &str = "desktop_behaviour_v1";
const MINIMAP_KEY: &str = "desktop_minimap_v1";
pub(crate) const SCALES: [u16; 5] = [90, 100, 125, 150, 200];
const TEXT_SIZES: [u8; 3] = [12, 14, 16];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) enum Density {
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

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Appearance {
    pub(crate) scale: u16,
    pub(crate) density: Density,
    pub(crate) smallest_text: u8,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scale: 100,
            density: Density::Compact,
            smallest_text: 12,
        }
    }
}

#[derive(Default)]
pub(crate) struct Preferences {
    pub(crate) theme: Option<ThemePreset>,
    pub(crate) appearance: Appearance,
    pub(crate) auto_solve: bool,
    pub(crate) minimap: Option<bool>,
}

impl Preferences {
    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(storage) = storage else {
            return Self::default();
        };
        let mut appearance: Appearance =
            eframe::get_value(storage, APPEARANCE_KEY).unwrap_or_default();
        if !SCALES.contains(&appearance.scale) {
            appearance.scale = Appearance::default().scale;
        }
        if !TEXT_SIZES.contains(&appearance.smallest_text) {
            appearance.smallest_text = Appearance::default().smallest_text;
        }
        Self {
            theme: ThemePreset::load(Some(storage)),
            appearance,
            auto_solve: eframe::get_value(storage, BEHAVIOUR_KEY).unwrap_or_default(),
            minimap: eframe::get_value(storage, MINIMAP_KEY).unwrap_or_default(),
        }
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        ThemePreset::save(self.theme, storage);
        eframe::set_value(storage, APPEARANCE_KEY, &self.appearance);
        eframe::set_value(storage, BEHAVIOUR_KEY, &self.auto_solve);
        eframe::set_value(storage, MINIMAP_KEY, &self.minimap);
    }

    pub(crate) fn apply_scale(&self, ctx: &Context) {
        ctx.set_zoom_factor(f32::from(self.appearance.scale) / 100.0);
    }

    pub(crate) fn set_scale(&mut self, ctx: &Context, scale: u16) {
        self.appearance.scale = scale;
        self.apply_scale(ctx);
    }
}

pub(crate) fn scale_label(scale: u16) -> &'static str {
    match scale {
        90 => "90 %",
        100 => "100 %",
        125 => "125 %",
        150 => "150 %",
        200 => "200 %",
        _ => unreachable!("unsupported interface scale"),
    }
}

pub(crate) fn theme_options() -> impl Iterator<Item = Option<ThemePreset>> {
    std::iter::once(None).chain(ThemePreset::ALL.into_iter().map(Some))
}

pub(crate) fn theme_label(theme: Option<ThemePreset>) -> &'static str {
    theme.map_or("Follow system", ThemePreset::label)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Appearance,
    Units,
    Canvas,
    Behaviour,
    Keyboard,
}

impl Page {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Units,
        Self::Canvas,
        Self::Behaviour,
        Self::Keyboard,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Units => "Units and numbers",
            Self::Canvas => "Canvas",
            Self::Behaviour => "Behaviour",
            Self::Keyboard => "Keyboard",
        }
    }
}

pub(crate) struct PreferencesWindow {
    page: Page,
    focus_on_open: bool,
    return_focus: Option<Id>,
    closing: bool,
}

impl PreferencesWindow {
    pub(crate) fn new(return_focus: Option<Id>) -> Self {
        Self {
            page: Page::default(),
            focus_on_open: true,
            return_focus,
            closing: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closing
    }

    pub(crate) fn show(&mut self, ctx: &Context, preferences: &mut Preferences) -> bool {
        if self.closing {
            // Wait until the background controls are enabled to restore focus.
            if let Some(id) = self.return_focus {
                ctx.memory_mut(|mem| mem.request_focus(id));
            }
            ctx.request_repaint();
            return true;
        }
        let before = preferences.appearance;
        let theme = preferences.theme;
        let id = Id::unique("preferences_window");
        let area = egui::Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name("Preferences");
        let dialog = egui::Modal::new(id).area(area).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            let width = (size.x - 36.0).clamp(240.0, 490.0);
            ui.set_width(width);
            ui.set_max_width(width);
            ui.heading("Preferences");
            egui::ScrollArea::vertical()
                .max_height((size.y - 100.0).max(80.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    self.tabs(ui);
                    ui.separator();
                    ui.scope(|ui| self.page_contents(ui, preferences));
                });
            ui.separator();
            ui.horizontal(|ui| {
                let can_restore = matches!(self.page, Page::Appearance | Page::Behaviour);
                if ui
                    .add_enabled(can_restore, egui::Button::new("Restore defaults"))
                    .clicked()
                {
                    match self.page {
                        Page::Appearance => {
                            preferences.theme = None;
                            preferences.appearance = Appearance::default();
                        }
                        Page::Behaviour => preferences.auto_solve = false,
                        _ => {}
                    }
                }
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
        });
        if preferences.appearance.scale != before.scale {
            preferences.apply_scale(ctx);
        }
        if before != preferences.appearance || theme != preferences.theme {
            ctx.request_repaint();
        }
        ctx.accesskit_node_builder(id, |node| node.set_modal());
        if dialog.should_close() {
            self.closing = true;
            ctx.request_repaint();
        }
        false
    }

    fn tabs(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::TabList);
                node.set_label("Preferences pages");
            });
            let tabs = Page::ALL.map(|page| ui.selectable_label(self.page == page, page.label()));
            for (index, (page, response)) in Page::ALL.into_iter().zip(&tabs).enumerate() {
                if response.clicked() {
                    self.page = page;
                }
                if response.has_focus() {
                    let offset = ui.input_mut(|input| {
                        if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                            Some(tabs.len() - 1)
                        } else {
                            input
                                .consume_key(Modifiers::NONE, Key::ArrowRight)
                                .then_some(1)
                        }
                    });
                    if let Some(offset) = offset {
                        let next = (index + offset) % tabs.len();
                        self.page = Page::ALL[next];
                        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
                        tabs[next].request_focus();
                    }
                }
            }
            for (page, response) in Page::ALL.into_iter().zip(tabs) {
                let selected = page == self.page;
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_role(Role::Tab);
                    node.clear_toggled();
                    node.set_selected(selected);
                });
                if selected && self.focus_on_open && !ui.is_sizing_pass() {
                    response.request_focus();
                    self.focus_on_open = false;
                }
            }
        });
    }

    fn page_contents(&self, ui: &mut Ui, preferences: &mut Preferences) {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::TabPanel);
            node.set_label(self.page.label());
        });
        match self.page {
            Page::Appearance => show_appearance(ui, preferences),
            Page::Units => {
                ui.label("Display units and number formats will be set here.");
            }
            Page::Canvas => {
                ui.label("Canvas and drawing defaults will be set here.");
            }
            Page::Behaviour => {
                ui.checkbox(
                    &mut preferences.auto_solve,
                    "Auto-solve after edits in new projects",
                );
            }
            Page::Keyboard => crate::app::commands::show_shortcuts(ui),
        }
    }
}

fn show_appearance(ui: &mut Ui, preferences: &mut Preferences) {
    egui::Grid::new("appearance_settings")
        .num_columns(2)
        .show(ui, |ui| {
            if let Some(theme) = dropdown(
                ui,
                "theme",
                "Theme",
                preferences.theme,
                theme_label,
                theme_options().map(|value| (value, None)),
            ) {
                preferences.theme = theme;
            }
            ui.end_row();
            let appearance = &mut preferences.appearance;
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
