//! Panel preferences shared across projects and desktop sessions.

use eframe::egui::{
    EventFilter, Key, Modifiers, Panel, Pos2, Rangef, Rect, Ui, UiBuilder, panel::PanelState,
};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "workspace_layout_v2";
const LEGACY_STORAGE_KEY: &str = "workspace_layout_v1";

const MIN_CANVAS_WIDTH: f32 = 290.0;
const MIN_CANVAS_HEIGHT: f32 = 225.0;
const RESIZE_STEP: f32 = 24.0;
const PALETTE: PanelSizing = PanelSizing::new(
    0,
    150.0,
    190.0,
    "Palette width",
    Key::ArrowRight,
    Key::ArrowLeft,
);
const INSPECTOR: PanelSizing = PanelSizing::new(
    0,
    240.0,
    320.0,
    "Inspector width",
    Key::ArrowLeft,
    Key::ArrowRight,
);
const RESULTS: PanelSizing = PanelSizing::new(
    1,
    110.0,
    180.0,
    "Results height",
    Key::ArrowUp,
    Key::ArrowDown,
);

struct PanelSizing {
    axis: usize,
    minimum: f32,
    initial: f32,
    name: &'static str,
    grow: Key,
    shrink: Key,
}

impl PanelSizing {
    const fn new(
        axis: usize,
        minimum: f32,
        initial: f32,
        name: &'static str,
        grow: Key,
        shrink: Key,
    ) -> Self {
        Self {
            axis,
            minimum,
            initial,
            name,
            grow,
            shrink,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutPreset {
    Draw,
    Inspect,
    Review,
    CanvasOnly,
}

impl LayoutPreset {
    pub(crate) const ALL: [Self; 4] = [Self::Draw, Self::Inspect, Self::Review, Self::CanvasOnly];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Draw => "Draw",
            Self::Inspect => "Inspect",
            Self::Review => "Review",
            Self::CanvasOnly => "Canvas only",
        }
    }

    fn panels(self) -> PanelArrangement {
        let mut panels = PanelArrangement::default();
        match self {
            Self::Draw => panels.results.visible = false,
            Self::Inspect => {}
            Self::Review => {
                panels.palette.visible = false;
                panels.results.preferred_size = Some(320.0);
            }
            Self::CanvasOnly => {
                panels.inspector.visible = false;
                panels.palette.visible = false;
                panels.results.visible = false;
            }
        }
        panels
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub(crate) struct PanelArrangement {
    pub(crate) palette: PanelPreference,
    pub(crate) inspector: PanelPreference,
    pub(crate) results: PanelPreference,
}

impl Default for PanelArrangement {
    fn default() -> Self {
        Self {
            palette: PanelPreference::new(Some(PALETTE.initial)),
            inspector: PanelPreference::new(None),
            results: PanelPreference::new(Some(RESULTS.initial)),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct WorkspaceLayout {
    pub(crate) panels: PanelArrangement,
    before_canvas_only: Option<PanelArrangement>,
    #[serde(skip)]
    reset_inspector_size: bool,
}

impl WorkspaceLayout {
    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut layout: Self = storage
            .and_then(|storage| {
                eframe::get_value(storage, STORAGE_KEY).or_else(|| {
                    let panels = eframe::get_value(storage, LEGACY_STORAGE_KEY)?;
                    Some(Self {
                        panels,
                        ..Self::default()
                    })
                })
            })
            .unwrap_or_default();
        layout.panels.validate();
        if let Some(previous) = &mut layout.before_canvas_only {
            previous.validate();
        }
        layout
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, self);
    }

    pub(crate) fn preset(&self) -> Option<LayoutPreset> {
        LayoutPreset::ALL
            .into_iter()
            .find(|preset| self.panels == preset.panels())
    }

    pub(crate) fn apply(&mut self, preset: LayoutPreset) {
        if preset == LayoutPreset::CanvasOnly {
            if self.preset() == Some(preset) {
                return;
            }
            self.before_canvas_only = Some(self.panels);
        } else {
            self.before_canvas_only = None;
            self.reset_inspector_size = true;
        }
        self.panels = preset.panels();
    }

    pub(crate) fn toggle_canvas_only(&mut self) {
        if self.preset() == Some(LayoutPreset::CanvasOnly) {
            self.panels = self.before_canvas_only.take().unwrap_or_default();
        } else {
            self.apply(LayoutPreset::CanvasOnly);
        }
    }

    pub(crate) fn show_results(
        &mut self,
        ui: &mut Ui,
        table_with_notice: bool,
        contents: impl FnOnce(&mut Ui),
    ) {
        // Reserve room for the tab strip and a second line of controls at
        // larger interface scales.
        let height = ui.available_height();
        let spacing = ui.spacing();
        let line_height = spacing.interact_size.y + spacing.item_spacing.y;
        let minimum_usable_results = 2.0 * line_height + spacing.item_spacing.y + 2.0;
        let short = crate::ui_style::short_workspace(ui);
        let maximum = if short {
            // Leave room for the table controls, a solve notice and a data row
            // while reserving at least one control height for the workspace.
            let canvas_space = (height * 0.40).max(2.0 * line_height);
            let maximum = height - canvas_space.min(height);
            if table_with_notice {
                maximum.max((3.0 * line_height).min(height - line_height))
            } else {
                maximum
            }
        } else {
            (height - MIN_CANVAS_HEIGHT.min(height * 0.65))
                .max(minimum_usable_results.min(height * 0.50))
        };
        self.panels.results.show(
            ui,
            "bottom_panel",
            Panel::bottom("bottom_panel"),
            RESULTS,
            maximum,
            |ui, _| {
                // Keep the frame at its allocated size. Results content may
                // need to scroll when the window is short at a larger scale.
                let mut results = ui.new_child(UiBuilder::new());
                if short {
                    let spacing = results.spacing_mut();
                    spacing.interact_size.y = 22.0;
                    spacing.item_spacing = eframe::egui::vec2(6.0, 4.0);
                    spacing.button_padding = eframe::egui::vec2(6.0, 2.0);
                }
                contents(&mut results);
            },
        );
    }

    pub(crate) fn show_palette(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        let short = crate::ui_style::short_workspace(ui);
        let minimum_scale = self.side_panel_minimum_scale(ui);
        let inspector_space = if self.panels.inspector.visible {
            INSPECTOR.minimum * minimum_scale
        } else {
            0.0
        };
        let maximum = ui.available_width() - minimum_canvas_width(ui) - inspector_space;
        self.panels.palette.show(
            ui,
            "palette",
            Panel::left("palette"),
            PanelSizing {
                minimum: PALETTE.minimum * minimum_scale,
                ..PALETTE
            },
            maximum,
            |ui, _| {
                if short {
                    // Keep the side-panel resize handle within the workspace.
                    contents(&mut ui.new_child(UiBuilder::new()));
                } else {
                    contents(ui);
                }
            },
        );
    }

    pub(crate) fn show_inspector(&mut self, ui: &mut Ui, contents: impl FnOnce(&mut Ui, bool)) {
        let short = crate::ui_style::short_workspace(ui);
        let minimum_scale = self.side_panel_minimum_scale(ui);
        let maximum = ui.available_width() - minimum_canvas_width(ui);
        if self.panels.inspector.visible && std::mem::take(&mut self.reset_inspector_size) {
            let id = ui.make_persistent_id("properties");
            ui.ctx().data_mut(|data| data.remove::<PanelState>(id));
        }
        self.panels.inspector.show(
            ui,
            "properties",
            Panel::right("properties"),
            PanelSizing {
                minimum: INSPECTOR.minimum * minimum_scale,
                ..INSPECTOR
            },
            maximum,
            |ui, width_limited| {
                if short {
                    contents(&mut ui.new_child(UiBuilder::new()), true);
                } else {
                    contents(ui, width_limited);
                }
            },
        );
    }

    fn side_panel_minimum_scale(&self, ui: &Ui) -> f32 {
        let available = ui.ctx().content_rect().width() - minimum_canvas_width(ui);
        let preferred_minimums = PALETTE.minimum + INSPECTOR.minimum;
        // Share the remaining space when a scaled window cannot fit both minimums.
        if self.panels.palette.visible && self.panels.inspector.visible {
            (available / preferred_minimums).min(1.0)
        } else {
            1.0
        }
    }
}

impl PanelArrangement {
    fn validate(&mut self) {
        let defaults = Self::default();
        self.palette.validate(PALETTE.minimum, defaults.palette);
        self.inspector
            .validate(INSPECTOR.minimum, defaults.inspector);
        self.results.validate(RESULTS.minimum, defaults.results);
    }
}

fn minimum_canvas_width(ui: &Ui) -> f32 {
    // Both side panels use the same reserve, based on the full viewport.
    MIN_CANVAS_WIDTH.min(ui.ctx().content_rect().width() * 0.40)
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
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
        // egui 0.37 uses this ID for the built-in pointer and AccessKit splitter.
        let splitter_id = id.with("__resize");
        let mut size = self
            .preferred_size
            .unwrap_or_else(|| {
                PanelState::load(ui.ctx(), id).map_or(sizing.initial, |state| {
                    state.size()[axis].max(sizing.initial)
                })
            })
            .clamp(minimum, maximum);
        if ui.memory(|mem| mem.has_focus(splitter_id)) {
            ui.memory_mut(|mem| {
                mem.set_focus_lock_filter(
                    splitter_id,
                    EventFilter {
                        horizontal_arrows: axis == 0,
                        vertical_arrows: axis == 1,
                        ..Default::default()
                    },
                );
            });
            let steps = ui.input_mut(|input| {
                input.count_and_consume_key(Modifiers::NONE, sizing.grow) as f32
                    - input.count_and_consume_key(Modifiers::NONE, sizing.shrink) as f32
            });
            if steps != 0.0 {
                ui.memory_mut(|mem| mem.move_focus(eframe::egui::FocusDirection::None));
            }
            let resized = (size + steps * RESIZE_STEP).clamp(minimum, maximum);
            if resized != size {
                size = resized;
                self.preferred_size = Some(size);
                ui.request_repaint();
            }
        }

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
        if let Some(splitter) = ui.ctx().read_response(splitter_id) {
            ui.ctx().accesskit_node_builder(splitter_id, |node| {
                node.set_label(sizing.name);
                node.set_description(if axis == 0 {
                    "Use the left and right arrow keys to resize."
                } else {
                    "Use the up and down arrow keys to resize."
                });
            });
            crate::symbols::Theme::for_ui(ui).focus_outline(ui, &splitter, 0.0);
        }
    }
}
