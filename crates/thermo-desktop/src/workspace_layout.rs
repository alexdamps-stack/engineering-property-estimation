//! Panel preferences shared across projects and desktop sessions.

use eframe::egui::{Panel, Pos2, Rangef, Rect, Ui, UiBuilder, panel::PanelState};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "workspace_layout_v1";

const MIN_CANVAS_WIDTH: f32 = 290.0;
const MIN_CANVAS_HEIGHT: f32 = 225.0;
const PALETTE: PanelSizing = PanelSizing::new(0, 150.0, 190.0);
const INSPECTOR: PanelSizing = PanelSizing::new(0, 240.0, 320.0);
const RESULTS: PanelSizing = PanelSizing::new(1, 110.0, 180.0);

struct PanelSizing {
    axis: usize,
    minimum: f32,
    initial: f32,
}

impl PanelSizing {
    const fn new(axis: usize, minimum: f32, initial: f32) -> Self {
        Self {
            axis,
            minimum,
            initial,
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct WorkspaceLayout {
    pub(crate) palette: PanelPreference,
    pub(crate) inspector: PanelPreference,
    pub(crate) results: PanelPreference,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            palette: PanelPreference::new(Some(PALETTE.initial)),
            inspector: PanelPreference::new(None),
            results: PanelPreference::new(Some(RESULTS.initial)),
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
        layout.palette.validate(PALETTE.minimum, defaults.palette);
        layout
            .inspector
            .validate(INSPECTOR.minimum, defaults.inspector);
        layout.results.validate(RESULTS.minimum, defaults.results);
        layout
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, self);
    }

    pub(crate) fn show_results(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        // Reserve room for the tab strip and a second line of controls at
        // larger interface scales.
        let height = ui.available_height();
        let spacing = ui.spacing();
        let line_height = spacing.interact_size.y + spacing.item_spacing.y;
        let minimum_usable_results =
            (2.0 * line_height + spacing.item_spacing.y + 2.0).min(height * 0.5);
        let maximum = (height - MIN_CANVAS_HEIGHT.min(height * 0.65)).max(minimum_usable_results);
        self.results.show(
            ui,
            "bottom_panel",
            Panel::bottom("bottom_panel"),
            RESULTS,
            maximum,
            |ui, _| {
                // Keep the frame at its allocated size. Results content may
                // need to scroll when the window is short at a larger scale.
                let mut results = ui.new_child(UiBuilder::new());
                contents(&mut results);
            },
        );
    }

    pub(crate) fn show_palette(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        let minimum_scale = self.side_panel_minimum_scale(ui);
        let inspector_space = if self.inspector.visible {
            INSPECTOR.minimum * minimum_scale
        } else {
            0.0
        };
        let maximum = ui.available_width() - minimum_canvas_width(ui) - inspector_space;
        self.palette.show(
            ui,
            "palette",
            Panel::left("palette"),
            PanelSizing::new(0, PALETTE.minimum * minimum_scale, PALETTE.initial),
            maximum,
            |ui, _| contents(ui),
        );
    }

    pub(crate) fn show_inspector(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui, bool)) {
        let minimum_scale = self.side_panel_minimum_scale(ui);
        let maximum = ui.available_width() - minimum_canvas_width(ui);
        self.inspector.show(
            ui,
            "properties",
            Panel::right("properties"),
            PanelSizing::new(0, INSPECTOR.minimum * minimum_scale, INSPECTOR.initial),
            maximum,
            contents,
        );
    }

    fn side_panel_minimum_scale(&self, ui: &Ui) -> f32 {
        let available = ui.ctx().content_rect().width() - minimum_canvas_width(ui);
        let preferred_minimums = PALETTE.minimum + INSPECTOR.minimum;
        // Share the remaining space when a scaled window cannot fit both minimums.
        if self.palette.visible && self.inspector.visible {
            (available / preferred_minimums).min(1.0)
        } else {
            1.0
        }
    }
}

fn minimum_canvas_width(ui: &Ui) -> f32 {
    // Both side panels use the same reserve, based on the full viewport.
    MIN_CANVAS_WIDTH.min(ui.ctx().content_rect().width() * 0.40)
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PanelPreference {
    pub(crate) visible: bool,
    // The inspector can grow to fit a wide form until the first manual resize.
    preferred_size: Option<f32>,
}

impl PanelPreference {
    fn new(preferred_size: Option<f32>) -> Self {
        Self {
            visible: true,
            preferred_size,
        }
    }

    fn validate(&mut self, minimum: f32, default: Self) {
        if self
            .preferred_size
            .is_some_and(|size| !size.is_finite() || size < minimum)
        {
            self.preferred_size = default.preferred_size;
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        id: &'static str,
        panel: Panel,
        sizing: PanelSizing,
        maximum: f32,
        contents: impl FnOnce(&mut Ui, bool),
    ) {
        if !self.visible || maximum <= 0.0 {
            return;
        }
        let axis = sizing.axis;
        let minimum = sizing.minimum.min(maximum);
        let id = ui.make_persistent_id(id);
        let size = self
            .preferred_size
            .unwrap_or_else(|| {
                PanelState::load(ui.ctx(), id).map_or(sizing.initial, |state| {
                    state.size()[axis].max(sizing.initial)
                })
            })
            .clamp(minimum, maximum);

        // Supply the current clamped size to egui's built-in resize handle.
        // Window and neighboring panel changes must never replace our preference.
        let mut extent = ui.available_size();
        extent[axis] = size;
        ui.ctx().data_mut(|data| {
            data.insert_persisted(
                id,
                PanelState {
                    outer_rect: Rect::from_min_size(Pos2::ZERO, extent),
                },
            );
        });
        panel
            .resizable(true)
            .size_range(Rangef::new(minimum, maximum))
            .show(ui, |ui| {
                let allocated = ui.clip_rect().size_along(axis);
                // egui clips the panel to its allocation before laying out its contents.
                // Only a resize changes that allocation relative to the supplied size.
                if (allocated - size).abs() > 0.5 {
                    self.preferred_size = Some(allocated.clamp(minimum, maximum));
                }
                ui.take_available_space();
                contents(
                    ui,
                    self.preferred_size.is_some() || allocated >= maximum - 1.0,
                );
            });
    }
}
