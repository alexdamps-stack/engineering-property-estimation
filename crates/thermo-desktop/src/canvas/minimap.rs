use eframe::egui::{
    EventFilter, Key, Modifiers, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, Vec2, WidgetInfo, accesskit::Role, emath::RectTransform, vec2,
};
use flowsheet_core::StreamId;

use crate::editor::Editor;
use crate::preferences::Density;
use crate::symbols::Theme;
use crate::ui_style;
use crate::view::{SNAP, unit_block_rect};

pub(super) struct Minimap {
    response: Response,
    world_to_map: RectTransform,
}

impl Minimap {
    pub(super) fn interact(ui: &Ui, ed: &mut Editor, canvas: Rect, enabled: bool) -> Option<Self> {
        let margin = 8.0;
        let preferred_size = match ui_style::density(ui) {
            Density::Compact => vec2(184.0, 116.0),
            Density::Comfortable => vec2(200.0, 128.0),
        };
        let size = preferred_size.min(canvas.size() * 0.48);
        if size.min_elem() <= 2.0 * margin {
            return None;
        }
        let rect = Rect::from_min_size(canvas.right_bottom() - Vec2::splat(margin) - size, size);
        let response = ui
            .interact(
                rect,
                ui.make_persistent_id("canvas_minimap"),
                Sense::click_and_drag(),
            )
            .on_hover_text("Geometry only. Click or drag to pan.");
        response.widget_info(|| WidgetInfo::labeled(Role::Pane, enabled, "Minimap"));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(
                "Geometry only. Click or drag to pan. Use the arrow keys to pan from the keyboard.",
            );
        });

        let viewport = world_viewport(ed, canvas);
        let bounds = ed.content_bounds().map_or(viewport, |content| {
            content.expand(SNAP * 3.0).union(viewport)
        });
        let inner = rect.shrink(margin);
        let scale = (inner.size() / bounds.size()).min_elem();
        let transform = RectTransform::from_to(
            bounds,
            Rect::from_center_size(inner.center(), bounds.size() * scale),
        );
        // Keep the map's coordinate system fixed for the duration of a drag
        // even when panning changes the world bounds visible in the canvas.
        let drag_id = response.id.with("drag_transform");
        let dragging = response.dragged_by(PointerButton::Primary);
        if response.drag_started_by(PointerButton::Primary) {
            ui.data_mut(|data| data.insert_temp(drag_id, transform));
        }
        let world_to_map = if dragging {
            ui.data(|data| data.get_temp(drag_id)).unwrap_or(transform)
        } else {
            transform
        };

        if enabled && ed.drag.is_none() {
            let previous_pan = ed.viewport.pan;
            if (response.clicked_by(PointerButton::Primary) || dragging)
                && let Some(at) = response.interact_pointer_pos()
            {
                let center = world_to_map.inverse().transform_pos_clamped(at);
                ed.viewport.pan = canvas.size() * 0.5 - center.to_vec2() * ed.viewport.zoom;
                response.request_focus();
            }
            if response.has_focus() {
                ui.memory_mut(|mem| {
                    mem.set_focus_lock_filter(
                        response.id,
                        EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    );
                });
                let direction = ui.input_mut(|input| {
                    let mut delta = Vec2::ZERO;
                    for (key, step) in [
                        (Key::ArrowUp, vec2(0.0, 1.0)),
                        (Key::ArrowDown, vec2(0.0, -1.0)),
                        (Key::ArrowLeft, vec2(1.0, 0.0)),
                        (Key::ArrowRight, vec2(-1.0, 0.0)),
                    ] {
                        delta += step * input.count_and_consume_key(Modifiers::NONE, key) as f32;
                    }
                    delta
                });
                ed.viewport.pan += direction * 48.0;
            }
            if ed.viewport.pan != previous_pan {
                ui.request_repaint();
            }
        }

        Some(Self {
            response,
            world_to_map,
        })
    }

    pub(super) fn draw(
        &self,
        ui: &Ui,
        ed: &Editor,
        canvas: Rect,
        routes: &[(StreamId, Vec<Pos2>)],
        theme: &Theme,
    ) {
        let rect = self.response.rect;
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect(
            rect,
            3.0,
            theme.background,
            Stroke::new(1.0, theme.line),
            StrokeKind::Inside,
        );

        for (_, route) in routes {
            let points = route
                .iter()
                .map(|&point| {
                    self.world_to_map
                        .transform_pos(ed.viewport.to_world(canvas, point))
                })
                .collect();
            painter.line(points, Stroke::new(0.8, theme.muted));
        }
        for unit in ed.fs.units() {
            if let Some(center) = ed.unit_center(unit.id) {
                let block = self
                    .world_to_map
                    .transform_rect(unit_block_rect(unit, center));
                painter.rect_filled(
                    Rect::from_center_size(block.center(), block.size().max(Vec2::splat(2.0))),
                    0.0,
                    theme.line,
                );
            }
        }
        let viewport = self.world_to_map.transform_rect(world_viewport(ed, canvas));
        painter.rect(
            viewport,
            0.0,
            theme.select.gamma_multiply(0.14),
            Stroke::new(1.5, theme.select),
            StrokeKind::Inside,
        );
        theme.focus_outline(ui, &self.response, 2.0);
    }
}

fn world_viewport(ed: &Editor, canvas: Rect) -> Rect {
    Rect::from_min_max(
        ed.viewport.to_world(canvas, canvas.min),
        ed.viewport.to_world(canvas, canvas.max),
    )
}
