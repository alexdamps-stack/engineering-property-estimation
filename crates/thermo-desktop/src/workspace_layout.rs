//! Panel preferences shared across projects and desktop sessions.

use eframe::egui::{Panel, Pos2, Rangef, Rect, Ui, panel::PanelState};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "workspace_layout_v1";

const MIN_CANVAS_WIDTH: f32 = 290.0;
const MIN_CANVAS_HEIGHT: f32 = 225.0;
const MIN_PALETTE_WIDTH: f32 = 150.0;
const MIN_INSPECTOR_WIDTH: f32 = 240.0;
const MIN_RESULTS_HEIGHT: f32 = 110.0;

#[derive(Deserialize, Serialize)]
pub(crate) struct WorkspaceLayout {
    pub(crate) palette: PanelPreference,
    pub(crate) inspector: PanelPreference,
    pub(crate) results: PanelPreference,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            palette: PanelPreference::new(190.0),
            inspector: PanelPreference::new(320.0),
            results: PanelPreference::new(180.0),
        }
    }
}

impl WorkspaceLayout {
    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(mut layout): Option<Self> =
            storage.and_then(|storage| eframe::get_value(storage, STORAGE_KEY))
        else {
            return Self::default();
        };
        let defaults = Self::default();
        layout.palette.validate(MIN_PALETTE_WIDTH, defaults.palette);
        layout
            .inspector
            .validate(MIN_INSPECTOR_WIDTH, defaults.inspector);
        layout
            .results
            .validate(MIN_RESULTS_HEIGHT, defaults.results);
        layout
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, self);
    }

    pub(crate) fn show_results(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        let maximum = ui.available_height() - MIN_CANVAS_HEIGHT;
        self.results.show(
            ui,
            "bottom_panel",
            Panel::bottom("bottom_panel"),
            1,
            Rangef::new(MIN_RESULTS_HEIGHT, maximum),
            contents,
        );
    }

    pub(crate) fn show_palette(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        let inspector_space = if self.inspector.visible {
            MIN_INSPECTOR_WIDTH
        } else {
            0.0
        };
        let maximum = ui.available_width() - MIN_CANVAS_WIDTH - inspector_space;
        self.palette.show(
            ui,
            "palette",
            Panel::left("palette"),
            0,
            Rangef::new(MIN_PALETTE_WIDTH, maximum),
            contents,
        );
    }

    pub(crate) fn show_inspector(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        let maximum = ui.available_width() - MIN_CANVAS_WIDTH;
        self.inspector.show(
            ui,
            "properties",
            Panel::right("properties"),
            0,
            Rangef::new(MIN_INSPECTOR_WIDTH, maximum),
            contents,
        );
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PanelPreference {
    pub(crate) visible: bool,
    preferred_size: f32,
}

impl PanelPreference {
    fn new(preferred_size: f32) -> Self {
        Self {
            visible: true,
            preferred_size,
        }
    }

    fn validate(&mut self, minimum: f32, default: Self) {
        if !self.preferred_size.is_finite() || self.preferred_size < minimum {
            self.preferred_size = default.preferred_size;
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        id: &'static str,
        panel: Panel,
        axis: usize,
        range: Rangef,
        contents: impl FnOnce(&mut Ui),
    ) {
        if !self.visible || range.max <= 0.0 {
            return;
        }
        let maximum = range.max;
        let minimum = range.min.min(maximum);
        let size = self.preferred_size.clamp(minimum, maximum);

        // Supply the current clamped size to egui's built-in resize handle.
        // Window and neighboring panel changes must never replace our preference.
        let mut extent = ui.available_size();
        extent[axis] = size;
        ui.ctx().data_mut(|data| {
            data.insert_persisted(
                ui.make_persistent_id(id),
                PanelState {
                    outer_rect: Rect::from_min_size(Pos2::ZERO, extent),
                },
            );
        });
        panel
            .resizable(true)
            .size_range(minimum..=maximum)
            .show(ui, |ui| {
                let allocated = ui.clip_rect().size_along(axis);
                // egui clips the panel to its allocation before laying out its contents.
                // Only a resize changes that allocation relative to the supplied size.
                if (allocated - size).abs() > 0.5 {
                    self.preferred_size = allocated.clamp(minimum, maximum);
                }
                ui.take_available_space();
                contents(ui);
            });
    }
}
