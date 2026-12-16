//! Interactive flowsheet canvas drawn as a technical process flow diagram:
//! orthogonal stream lines with ISO 128 arrowheads, numbered stream tags,
//! monochrome ISO 10628-style symbols, CAD lettering, a model-space grid,
//! and CAD-like grips and snap markers.

use eframe::egui::{
    Align2, Color32, Context, Event, FocusDirection, FontId, Galley, Id, Key, Modifiers,
    PointerButton, Popup, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo,
    accesskit::{Action, Live, Role},
    pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use flowsheet_core::{
    ConnectError, Flowsheet, PortDirection, PortMedium, PortRef, Stream, StreamId, UnitId, UnitKind,
};
use flowsheet_project::{Fingerprints, SubflowsheetTree};

use crate::editor::{Drag, Editor, ItemStatus, Selection};
use crate::panels::{presentation::stream_readout, status_style};
use crate::preferences::Density;
use crate::stream_overlay::{Marker, OverlayData, SPECIFIED_READOUT};
use crate::symbols::{Theme, arrowhead, draw_unit};
use crate::ui_style;
use crate::view::{
    SNAP, distance_to_polyline, place_tag, snap, stream_route_into, unit_block_rect,
    unit_port_exit, unit_port_pos,
};

mod minimap;
pub(crate) mod windows;
pub(crate) use windows::Windows;

const STREAM_HIT_DISTANCE: f32 = 5.0;
const MAJOR_EVERY: i32 = 5;
const BADGE_RADIUS: f32 = 6.5;
const MIN_LABEL_SIZE: f32 = 12.0;

/// Centre of the status badge of a symbol drawn in screen rectangle `r`.
fn badge_center(r: Rect, scale: f32, grip_size: f32) -> Pos2 {
    // Keep the entire badge clear of the upper-right selection grip.
    r.right_top()
        + vec2(
            grip_size * 0.5 + 2.0 + BADGE_RADIUS * 1.15 * scale,
            -4.0 * scale,
        )
}

#[derive(Clone, Copy)]
struct HitTargets {
    grip: f32,
    port_radius: f32,
}

impl HitTargets {
    fn for_ui(ui: &Ui) -> Self {
        match ui_style::density(ui) {
            Density::Compact => Self {
                grip: 7.0,
                port_radius: 9.0,
            },
            Density::Comfortable => Self {
                grip: 11.0,
                port_radius: 14.0,
            },
        }
    }

    fn unit_margin(self, selected: bool) -> f32 {
        if selected && self.grip > 7.0 {
            self.grip * 0.5
        } else {
            3.0
        }
    }
}

/// Anchor of the name of a unit drawn in screen rectangle `r`.
fn name_anchor(kind: UnitKind, r: Rect, scale: f32) -> (Pos2, Align2) {
    match kind {
        // Bottom nozzle is taken by the liquid line, the left side by the
        // feed.
        UnitKind::Separator => (pos2(r.right() + 8.0, r.top() + 4.0), Align2::LEFT_TOP),
        // Clear the heating/cooling medium stub below the shell.
        UnitKind::Heater | UnitKind::Cooler => {
            let gap = (2.0 * scale).max(3.0);
            (r.right_bottom() + Vec2::splat(gap), Align2::LEFT_TOP)
        }
        _ => (
            pos2(r.center().x, r.bottom() + 5.0 * scale),
            Align2::CENTER_TOP,
        ),
    }
}

/// Shows the canvas filling the available space of `ui`. While `dialog_open`
/// (a modal such as Unsaved changes or New project is shown) the canvas
/// ignores keyboard shortcuts, so keys meant for the dialog never edit the
/// flowsheet.
pub fn show(ui: &mut Ui, ed: &mut Editor, dialog_open: bool) {
    let (response, _, _) = show_revealing(ui, ed, dialog_open, None, None, false);
    if !dialog_open && !Popup::is_any_open(ui.ctx()) {
        if delete_requested(&response) {
            ed.delete_selection();
        }
        cancel_interaction(&response, ed, None);
    }
}

pub(crate) fn show_read_only(ui: &mut Ui, ed: &mut Editor, reveal: Option<Selection>) {
    let (response, _, _) = show_canvas(ui, ed, CanvasMode::ReadOnly, reveal, None, false);
    if !Popup::is_any_open(ui.ctx()) {
        cancel_interaction(&response, ed, None);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CanvasMode {
    Editable,
    ReadOnly,
    Blocked,
}

pub(crate) struct MenuRequest {
    pub(crate) anchor: Pos2,
    pub(crate) keyboard: bool,
}

pub(crate) fn inspector_return_id() -> Id {
    Id::unique("canvas_inspector_return")
}

pub(crate) fn show_revealing(
    ui: &mut Ui,
    ed: &mut Editor,
    dialog_open: bool,
    reveal: Option<Selection>,
    overlay: Option<&OverlayData>,
    show_minimap: bool,
) -> (Response, Option<MenuRequest>, Option<String>) {
    let mode = if dialog_open {
        CanvasMode::Blocked
    } else {
        CanvasMode::Editable
    };
    show_canvas(ui, ed, mode, reveal, overlay, show_minimap)
}

fn show_canvas(
    ui: &mut Ui,
    ed: &mut Editor,
    mode: CanvasMode,
    reveal: Option<Selection>,
    overlay: Option<&OverlayData>,
    show_minimap: bool,
) -> (Response, Option<MenuRequest>, Option<String>) {
    let id = ui.make_persistent_id("flowsheet_canvas");
    let dialog_open = mode == CanvasMode::Blocked;
    let editable = mode == CanvasMode::Editable;
    let keyboard_enabled = !dialog_open && !Popup::is_any_open(ui.ctx());
    // Handle travel before the response registers for egui's Tab navigation.
    // At either end, leave the event available to move focus out of the canvas.
    let traveled = if keyboard_enabled {
        travel(ui, ed, id, editable)
    } else {
        false
    };
    let (_, canvas) = ui.allocate_space(ui.available_size());
    let response = ui.interact(canvas, id, Sense::click_and_drag());
    let resized = ed.canvas_rect.size() != canvas.size();
    ed.canvas_rect = canvas;
    let painter = ui.painter().with_clip_rect(canvas);
    let theme = Theme::for_ui(ui);
    let targets = HitTargets::for_ui(ui);

    let old_zoom = ed.viewport.zoom;
    if std::mem::take(&mut ed.fit_requested) || (ed.refit_on_resize && resized) {
        ed.fit_to_content(canvas);
        ed.refit_on_resize = true;
    }

    if editable
        && let Some(target) = reveal
        && let Some(index) = Windows::new(ed).containing(ed, target)
    {
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        let owner = match target {
            Selection::Unit(id) => tree.innermost(id),
            Selection::Stream(id) => ed.fs.stream(id).and_then(|stream| {
                tree.common_scope(
                    tree.innermost(stream.from.unit)?,
                    tree.innermost(stream.to.unit)?,
                )
            }),
        };
        let restore: Vec<_> = owner
            .into_iter()
            .flat_map(|i| std::iter::once(i).chain(tree.ancestors(i)))
            .take_while(|&i| i != index)
            .chain(std::iter::once(index))
            .collect();
        ed.edit_infallible("restore sub-flowsheet".into(), None, |inputs| {
            for i in restore {
                inputs.subflowsheets[i].minimized = false;
            }
        });
        ed.select(Some(target));
    }
    let before_input = ed.viewport;
    let reveal_bounds = match reveal {
        Some(Selection::Unit(id)) => {
            ed.fs
                .unit(id)
                .zip(ed.unit_center(id))
                .map(|(unit, center)| {
                    let bounds = unit_block_rect(unit, center);
                    Rect::from_min_max(
                        ed.viewport.to_screen(canvas, bounds.min),
                        ed.viewport.to_screen(canvas, bounds.max),
                    )
                    .expand(12.0)
                })
        }
        Some(target @ Selection::Stream(_)) => selection_position(ed, canvas, target)
            .map(|at| Rect::from_center_size(at, Vec2::splat(48.0))),
        None => None,
    };
    if let Some(bounds) = reveal_bounds
        && !canvas.contains_rect(bounds)
        && canvas.center() != bounds.center()
    {
        ed.viewport.pan += canvas.center() - bounds.center();
        ui.ctx().request_repaint();
    }
    if !dialog_open {
        handle_view_input(ui, &response, ed, canvas);
    }
    let connection_error = if editable {
        handle_edit_input(ui, &response, ed, canvas, targets)
    } else {
        None
    };
    let minimap = show_minimap
        .then(|| minimap::Minimap::interact(ui, ed, canvas, keyboard_enabled))
        .flatten();
    let nudged = nudge(ui, &response, ed, editable && keyboard_enabled);
    if (traveled || nudged)
        && let Some(at) = ed.selection.and_then(|target| {
            ed.window_for_selection()
                .filter(|&i| {
                    ui.memory(|mem| mem.has_focus(Windows::control_id(id, ed.subflowsheets[i].tag)))
                })
                .and_then(|i| {
                    let windows = Windows::new(ed);
                    windows
                        .is_visible(i)
                        .then(|| windows.control_rect(ed, canvas, i).center())
                })
                .or_else(|| selection_position(ed, canvas, target))
        })
        && !canvas.shrink(24.0).contains(at)
    {
        ed.viewport.pan += canvas.center() - at;
    }
    if ed.viewport != before_input {
        ed.refit_on_resize = false;
    }
    if (ed.viewport.zoom * 100.0).round() != (old_zoom * 100.0).round() {
        ui.ctx().request_repaint();
    }

    let mut windows = Windows::new(ed);
    let controls = if editable {
        windows.controls(ui, ed, &response)
    } else {
        Vec::new()
    };
    let secondary_at = editable
        .then(|| {
            std::iter::once(&response)
                .chain(controls.iter().map(|(_, control)| control))
                .find(|response| response.secondary_clicked())?
                .interact_pointer_pos()
        })
        .flatten();
    let clicked = response.clicked_by(PointerButton::Primary) || secondary_at.is_some();
    let window_hit = secondary_at
        .or_else(|| response.interact_pointer_pos())
        .and_then(|p| windows.hit(ed, canvas, p));
    if editable
        && clicked
        && let Some(index) = window_hit
    {
        response.request_focus();
        if secondary_at.is_none() && response.double_clicked() {
            ed.toggle_window(index);
            windows = Windows::new(ed);
        } else if secondary_at.is_none()
            && ui.input(|input| input.modifiers.ctrl || input.modifiers.command)
        {
            ed.toggle_window_selection(index);
        } else if secondary_at.is_none()
            || ed.selection_count() <= windows.windows[index].units.len()
            || !windows.windows[index]
                .units
                .iter()
                .all(|&id| ed.selected(Selection::Unit(id)))
        {
            ed.select_window(index);
        }
        ui.request_repaint();
    }
    if keyboard_enabled
        && let Some((index, control)) = controls.iter().find(|(_, control)| control.clicked())
    {
        ed.toggle_window(*index);
        windows = Windows::new(ed);
        if canvas.intersects(windows.control_rect(ed, canvas, *index)) {
            control.request_focus();
        } else {
            response.request_focus();
        }
        ui.request_repaint();
    }

    let fps = ed.fingerprints();
    let checks = ed.unit_checks(ed.package.as_ref());
    let statuses: HashMap<UnitId, ItemStatus> = ed.unit_statuses(&fps, &checks).collect();

    let z = ed.viewport.zoom;
    let scale = z.clamp(0.6, 1.6);
    let process_w = (1.6 * z).clamp(1.0, 3.0);
    // Keep silhouettes heavier than the piping at Fit view. The traced
    // symbols still use the reference's relative line weights for details.
    let equipment_w = (1.85 * z).clamp(1.65, 2.5);
    let label_font = FontId::monospace((MIN_LABEL_SIZE * z).clamp(MIN_LABEL_SIZE, 18.0));

    draw_grid(&painter, ed, canvas, &theme);

    let hover = if matches!(ed.drag, Some(Drag::Connecting { .. })) {
        response
            .interact_pointer_pos()
            .filter(|p| canvas.contains(*p))
    } else {
        response
            .hover_pos()
            .filter(|&p| windows.hit(ed, canvas, p).is_none())
    };
    let idle = ed.drag.is_none();
    let hovered_port = hover
        .filter(|_| mode != CanvasMode::ReadOnly)
        .and_then(|p| port_at(ed, &windows, canvas, p, targets.port_radius));
    let connection_rejection = hovered_port.and_then(|port| {
        if let Some(reason) = ed.fs.port_spec(port)?.unavailable_reason {
            return Some(ed.connection_reason(ConnectError::PortUnavailable(port, reason)));
        }
        match ed.drag {
            Some(Drag::Connecting { from }) if from != port => ed.connection_rejection(from, port),
            _ => None,
        }
    });
    let routes: Vec<_> = ed
        .fs
        .streams()
        .filter_map(|s| Some((s.id, windows.route(ed, canvas, s)?)))
        .collect();
    let lines: Vec<&[Pos2]> = routes.iter().map(|(_, r)| r.as_slice()).collect();
    let specified = |item| overlay.is_some_and(|data| data.has_specified_inputs(item));
    let specified_stroke = Stroke::new(
        1.5,
        theme
            .value_colors(engineering_desktop_style::theme::ValueRole::Specified)
            .border,
    );
    let mut taken = windows.obstacles(ed, canvas);
    let mut unit_bounds = Vec::new();
    for unit in ed
        .fs
        .units()
        .filter(|u| !windows.hidden.contains_key(&u.id))
    {
        let Some(center) = ed.unit_center(unit.id) else {
            continue;
        };
        let world = unit_block_rect(unit, center);
        let r = Rect::from_min_max(
            ed.viewport.to_screen(canvas, world.min),
            ed.viewport.to_screen(canvas, world.max),
        );
        let outline = specified(Selection::Unit(unit.id)).then(|| r.expand(7.0));
        unit_bounds.push((unit.id, center, r, outline));
        taken.push(outline.unwrap_or(r).expand(2.0));
        if statuses
            .get(&unit.id)
            .is_some_and(|s| *s != ItemStatus::Ready)
        {
            let d = 2.0 * BADGE_RADIUS * scale + 4.0;
            taken.push(Rect::from_center_size(
                badge_center(r, scale, targets.grip),
                Vec2::splat(d),
            ));
        }
    }

    // Give status markers room when a stream overlay is active.
    let mut markers = Vec::new();
    if let Some(overlay) = overlay {
        for (id, route) in &routes {
            if let Some(marker) = overlay.marker(*id)
                && let Some(at) = place_tag(
                    route,
                    marker.half_size(),
                    &[2.0],
                    16.0 * scale,
                    &taken,
                    &lines,
                    Rect::EVERYTHING,
                )
            {
                let rect = Rect::from_center_size(at, marker.half_size() * 2.0);
                markers.push((*id, rect, marker));
                taken.push(rect.expand(1.0));
            }
        }
    }
    // Keep unit names next to their symbols. Defer any label that cannot fit
    // at a readable size.
    let mut unit_labels = Vec::new();
    for &(id, _, bounds, outline) in &unit_bounds {
        if !bounds.intersects(canvas) {
            continue;
        }
        let unit = ed.fs.unit(id).expect("bounds belong to an existing unit");
        let (pos, align) = name_anchor(unit.kind, outline.unwrap_or(bounds), scale);
        let galley = painter.layout_no_wrap(unit.name.clone(), label_font.clone(), theme.line);
        let rect = align.anchor_size(pos, galley.size());
        if canvas.contains_rect(rect) && !taken.iter().any(|obstacle| obstacle.intersects(rect)) {
            taken.push(rect.expand(1.0));
            unit_labels.push((unit.id, rect, galley));
        }
    }
    let names = stream_tag_names(&ed.fs);
    // Outlines can leave a clear path to the stream but block the usual
    // diamond positions beside short runs between equipment.
    let tag_gaps: &[f32] = if unit_bounds
        .iter()
        .any(|(_, _, _, outline)| outline.is_some())
    {
        &[3.0, 9.0, 15.0, 23.0, 31.0, 39.0]
    } else {
        &[3.0, 9.0, 15.0]
    };
    let mut tags = Vec::new();
    for (id, route) in &routes {
        let stream = ed
            .fs
            .stream(*id)
            .expect("route belongs to an existing stream");
        let mut anchors = windows.boundary_anchors(ed, canvas, stream).peekable();
        let boundary = anchors.peek().is_some();
        let mut at_boundary = false;
        for (port, outward) in anchors {
            let galley = windows::single_line(
                &painter,
                stream.name.clone(),
                label_font.clone(),
                Color32::PLACEHOLDER,
                142.0,
            );
            let half = tag_half_size(galley.size());
            let at = port + outward * (half.x + 5.0) - vec2(0.0, half.y + 3.0);
            let rect = Rect::from_center_size(at, half * 2.0);
            if canvas.contains_rect(rect) && !taken.iter().any(|obstacle| obstacle.intersects(rect))
            {
                tags.push(StreamTag {
                    id: *id,
                    at,
                    half,
                    galley,
                });
                taken.push(rect.expand(1.0));
                at_boundary = true;
            }
        }
        if at_boundary {
            continue;
        }
        let galley = if boundary {
            windows::single_line(
                &painter,
                stream.name.clone(),
                label_font.clone(),
                Color32::PLACEHOLDER,
                142.0,
            )
        } else {
            painter.layout_no_wrap(names[id].clone(), label_font.clone(), Color32::PLACEHOLDER)
        };
        let half = tag_half_size(galley.size());
        if let Some(at) = place_tag(route, half, tag_gaps, 16.0 * scale, &taken, &lines, canvas) {
            tags.push(StreamTag {
                id: *id,
                at,
                half,
                galley,
            });
            taken.push(Rect::from_center_size(at, half * 2.0).expand(1.0));
        }
    }
    let mut package_labels = Vec::new();
    let transitions = &ed.package_transitions().valid;
    if !transitions.is_empty() {
        // The longer package badges need space around equipment tags,
        // including tags beside a short run at a minimized window port.
        taken.extend(unit_labels.iter().map(|(_, rect, _)| rect.expand(10.0)));
        let galley = painter.layout_no_wrap(
            "Package change".into(),
            FontId::proportional(11.0),
            Color32::PLACEHOLDER,
        );
        let half = (galley.size() + vec2(20.0, 5.0)) / 2.0;
        for (id, route) in &routes {
            if transitions.contains_key(id)
                && let Some(at) = place_tag(
                    route,
                    half,
                    &[6.0, 12.0, 20.0, 30.0],
                    16.0 * scale,
                    &taken,
                    &lines,
                    canvas,
                )
            {
                let rect = Rect::from_center_size(at, half * 2.0);
                taken.push(rect.expand(2.0));
                package_labels.push((*id, rect, galley.clone()));
            }
        }
    }
    let unit_or_label_at = |p| {
        unit_at(ed, &windows, canvas, p, targets).or_else(|| {
            unit_labels
                .iter()
                .find(|(_, rect, _)| rect.contains(p))
                .map(|(id, _, _)| *id)
        })
    };
    let hovered_unit = hover
        .filter(|_| idle && hovered_port.is_none())
        .and_then(unit_or_label_at);
    let tag_at = |p| tags.iter().find(|tag| tag.contains(p));
    let marker_at = |p| {
        markers
            .iter()
            .find(|(_, rect, _)| rect.contains(p))
            .map(|(id, _, _)| *id)
            .or_else(|| {
                package_labels
                    .iter()
                    .find(|(_, rect, _)| rect.contains(p))
                    .map(|(id, _, _)| *id)
            })
    };
    let route_at = |p| {
        routes.iter().find_map(|(id, route)| {
            (distance_to_polyline(p, route) <= STREAM_HIT_DISTANCE).then_some(*id)
        })
    };
    if !dialog_open
        && window_hit.is_none()
        && clicked
        && let Some(p) = response.interact_pointer_pos()
    {
        response.request_focus();
        let target = unit_or_label_at(p)
            .map(Selection::Unit)
            .or_else(|| tag_at(p).map(|tag| Selection::Stream(tag.id)))
            .or_else(|| marker_at(p).map(Selection::Stream))
            .or_else(|| route_at(p).map(Selection::Stream));
        if secondary_at.is_some() {
            if let Some(target) = target {
                ed.focus_selection(target);
            } else if ed.selection_count() <= 1 {
                ed.select(None);
            }
        } else if editable && ui.input(|input| input.modifiers.ctrl || input.modifiers.command) {
            if let Some(target) = target {
                ed.toggle_selection(target);
            }
        } else {
            ed.select(target);
        }
        ui.request_repaint();
    }
    let menu = if let Some(anchor) = secondary_at {
        Some(MenuRequest {
            anchor,
            keyboard: false,
        })
    } else if editable && keyboard_enabled && context_menu_requested(ui, &response) {
        let anchor = ed
            .selection
            .and_then(|target| selection_position(ed, canvas, target))
            .filter(|&p| canvas.contains(p))
            .unwrap_or_else(|| canvas.center());
        Some(MenuRequest {
            anchor,
            keyboard: true,
        })
    } else {
        None
    };
    let hovered_stream = hover
        .filter(|_| idle && hovered_port.is_none() && hovered_unit.is_none())
        .and_then(|p| {
            tag_at(p)
                .map(|tag| tag.id)
                .or_else(|| marker_at(p))
                .or_else(|| route_at(p))
        });
    if keyboard_enabled && idle && menu.is_none() && !ui.input(|input| input.pointer.any_down()) {
        let unit = hovered_unit
            .or_else(|| hovered_port.map(|port| port.unit))
            .and_then(|id| ed.fs.unit(id));
        let hovered_window = response
            .hover_pos()
            .and_then(|p| windows.minimized_at(ed, canvas, p));
        if let Some(index) = hovered_window {
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(SubflowsheetTree::new(&ed.subflowsheets).path(index));
                for unit in windows.windows[index]
                    .units
                    .iter()
                    .filter_map(|&id| ed.fs.unit(id))
                {
                    ui.label(&unit.name);
                }
            });
        } else if let Some(unit) = unit {
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(&unit.name);
                if let Some(reason) = checks.warnings.get(&unit.id) {
                    let (glyph, label, color) = status_style(ItemStatus::Warning, &theme);
                    ui.colored_label(color, format!("{glyph} {label}"));
                    ui.label(reason);
                }
                if specified(Selection::Unit(unit.id)) {
                    ui.label(SPECIFIED_READOUT);
                }
            });
        } else if let Some(stream) = hovered_stream.and_then(|id| ed.fs.stream(id)) {
            response.clone().on_hover_ui_at_pointer(|ui| {
                let tag = stream_tag_name(&ed.fs, stream);
                ui.strong(&tag);
                if stream.name != tag {
                    ui.label(&stream.name);
                }
                let readout = stream_readout(ed, stream, &fps);
                let (glyph, label, color) = readout_status(readout.status, &theme);
                ui.colored_label(color, format!("{glyph} {label}"));
                if !readout.values.is_empty() {
                    eframe::egui::Grid::new("stream_readout").show(ui, |ui| {
                        for (label, value) in readout.values {
                            ui.label(label);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                }
                if let Some(detail) = readout.detail {
                    ui.label(detail);
                }
            });
        }
    }

    let focus_name = if response.has_focus() && keyboard_enabled && ed.selected_window().is_none() {
        match ed.selection {
            Some(Selection::Unit(id)) if !unit_labels.iter().any(|(label, _, _)| *label == id) => {
                ed.fs.unit(id).map(|unit| unit.name.as_str())
            }
            Some(Selection::Stream(id)) => ed.fs.stream(id).and_then(|stream| {
                (names[&id] != stream.name || !tags.iter().any(|tag| tag.id == id))
                    .then_some(stream.name.as_str())
            }),
            _ => None,
        }
    } else {
        None
    };

    // Process lines.
    let stream_color = |id: StreamId| {
        if ed.selected(Selection::Stream(id)) {
            theme.select
        } else {
            theme.line
        }
    };
    for (id, route) in &routes {
        let color = stream_color(*id);
        let overlay_ink = overlay.and_then(|data| data.route_ink(*id, &theme));
        let width = if overlay_ink.is_some() {
            process_w.max(2.2)
        } else {
            process_w
        };
        let width = if hovered_stream == Some(*id) {
            width * 1.8
        } else {
            width
        };
        // Keep the dashed energy routes visible even at minimum zoom.
        if ed.fs.stream_medium(*id) == Some(PortMedium::Energy) {
            let dash = 7.0 * scale;
            painter.extend(Shape::dashed_line(
                route,
                Stroke::new((width * 0.8).max(1.0), color),
                dash,
                dash * 0.6,
            ));
        } else {
            if overlay_ink.is_some() && ed.selected(Selection::Stream(*id)) {
                painter.line(route.clone(), Stroke::new(width + 2.0, theme.select));
            }
            painter.line(
                route.clone(),
                Stroke::new(width, overlay_ink.unwrap_or(color)),
            );
        }
        let n = route.len();
        if ed.package_transitions().valid.contains_key(id) {
            let stream = ed.fs.stream(*id).expect("routed stream");
            let at = windows
                .boundary_anchors(ed, canvas, stream)
                .next()
                .map_or_else(
                    || route[n / 2 - 1].lerp(route[n / 2], 0.5),
                    |(port, outward)| port + outward * 6.0,
                );
            let d = 4.0;
            painter.add(Shape::convex_polygon(
                vec![
                    at - vec2(d, 0.0),
                    at - vec2(0.0, d),
                    at + vec2(d, 0.0),
                    at + vec2(0.0, d),
                ],
                theme.background,
                Stroke::new(1.5, color),
            ));
        }
        arrowhead(
            &painter,
            route[n - 1],
            route[n - 1] - route[n - 2],
            11.0 * scale,
            color,
        );
        if ed.selected(Selection::Stream(*id)) {
            for &p in route {
                grip(&painter, p, &theme, targets.grip);
            }
            if ed.selection_count() > 1
                && ed.selection == Some(Selection::Stream(*id))
                && response.has_focus()
                && let Some(at) = selection_position(ed, canvas, Selection::Stream(*id))
            {
                painter.circle_stroke(at, targets.grip, Stroke::new(1.0, theme.focus));
            }
        }
    }

    for tag in tags {
        let color = stream_color(tag.id);
        stream_tag(&painter, tag.at, tag.half, tag.galley, color, &theme);
    }
    for (_, rect, marker) in markers {
        marker.draw(&painter, rect.center(), &theme);
    }

    for (id, rect, galley) in package_labels {
        let color = stream_color(id);
        painter.rect(
            rect,
            3.0,
            theme.background,
            Stroke::new(1.0, color),
            StrokeKind::Inside,
        );
        let at = rect.left_center() + vec2(7.0, 0.0);
        let d = 3.0;
        painter.add(Shape::closed_line(
            vec![
                at - vec2(d, 0.0),
                at - vec2(0.0, d),
                at + vec2(d, 0.0),
                at + vec2(0.0, d),
            ],
            Stroke::new(1.0, color),
        ));
        painter.galley(rect.left_top() + vec2(13.0, 2.5), galley, color);
    }

    // Rubber-band line while connecting.
    if let (Some(Drag::Connecting { from }), Some(pointer)) = (ed.drag, hover)
        && let Some(route) = pending_route(ed, canvas, from, pointer)
    {
        painter.extend(Shape::dashed_line(
            &route,
            Stroke::new(process_w, theme.select),
            8.0,
            5.0,
        ));
    }

    // Equipment.
    for (id, center, r, outline) in unit_bounds {
        let unit = ed.fs.unit(id).expect("bounds belong to an existing unit");
        let item = Selection::Unit(unit.id);
        let selected = ed.selected(item);
        // Proposal section 4.6: status by colour *and* badge shape, so it is
        // readable without colour perception. Ready units have no badge.
        let status = statuses.get(&unit.id).copied().unwrap_or(ItemStatus::Ready);
        let width = if hovered_unit == Some(unit.id) {
            equipment_w + 0.8
        } else {
            equipment_w
        };
        draw_unit(
            &painter,
            unit.kind,
            r,
            Stroke::new(width, theme.line),
            theme.background,
        );
        if let Some(outline) = outline {
            painter.rect_stroke(outline, 2, specified_stroke, StrokeKind::Outside);
        }

        if status == ItemStatus::Stale && !selected {
            // A selected stale unit still shows its dashed status badge.
            painter.extend(Shape::dashed_line(
                &[
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ]
                .map(|p| p + (p - r.center()).normalized() * 4.0),
                Stroke::new(1.0, theme.stale),
                4.0,
                3.0,
            ));
        }
        status_badge(
            &painter,
            badge_center(r, scale, targets.grip),
            BADGE_RADIUS * scale,
            status,
            &theme,
        );
        if selected {
            painter.extend(Shape::dashed_line(
                &[
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ],
                Stroke::new(1.0, theme.select),
                5.0,
                4.0,
            ));
            for p in [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.center(),
            ] {
                grip(&painter, p, &theme, targets.grip);
            }
            if ed.selection_count() > 1 && ed.selection == Some(item) && response.has_focus() {
                painter.rect_stroke(
                    r.expand(targets.grip * 0.5 + 2.0),
                    0,
                    Stroke::new(1.0, theme.focus),
                    StrokeKind::Outside,
                );
            }
        }

        // Nozzles: free ones carry a snap marker; connected ones are plain
        // line ends, as on a drawing. Free optional nozzles (energy ports)
        // are only marked on the hovered or selected unit or while
        // connecting, so they do not read as missing connections.
        let show_optional = selected
            || hovered_unit == Some(unit.id)
            || matches!(ed.drag, Some(Drag::Connecting { .. }));
        for (index, spec) in unit.ports().iter().enumerate() {
            let port = PortRef::new(unit.id, index);
            let p = ed
                .viewport
                .to_screen(canvas, unit_port_pos(unit, center, index));
            let free = ed.fs.stream_at(port).is_none();
            let target =
                matches!(ed.drag, Some(Drag::Connecting { from }) if ed.can_connect(from, port));
            let hovered = hovered_port == Some(port);
            let rejected = hovered && connection_rejection.is_some();
            if (free && spec.unavailable_reason.is_none() && (!spec.optional || show_optional))
                || hovered
            {
                let size = if hovered || target { 10.0 } else { 7.0 };
                let marker = Rect::from_center_size(p, Vec2::splat(size));
                let fill = if target {
                    theme.snap
                } else {
                    Color32::TRANSPARENT
                };
                painter.rect(
                    marker,
                    0,
                    fill,
                    Stroke::new(1.5, if rejected { theme.error } else { theme.snap }),
                    eframe::egui::StrokeKind::Middle,
                );
                if rejected {
                    let stroke = Stroke::new(1.5, theme.error);
                    painter.line_segment([marker.left_top(), marker.right_bottom()], stroke);
                    painter.line_segment([marker.left_bottom(), marker.right_top()], stroke);
                }
            }
            if hovered {
                let exit = unit_port_exit(unit, index);
                let (align, offset) = match (spec.direction, exit.y) {
                    (_, y) if y < 0.0 => (Align2::LEFT_BOTTOM, vec2(8.0, -6.0)),
                    (_, y) if y > 0.0 => (Align2::LEFT_TOP, vec2(8.0, 6.0)),
                    (PortDirection::Inlet, _) => (Align2::RIGHT_BOTTOM, vec2(-8.0, -6.0)),
                    (PortDirection::Outlet, _) => (Align2::LEFT_BOTTOM, vec2(8.0, -6.0)),
                };
                painter.text(
                    p + offset,
                    align,
                    spec.label(),
                    label_font.clone(),
                    theme.snap,
                );
            }
        }
    }
    for (_, rect, galley) in unit_labels {
        painter.galley(rect.min, galley, theme.line);
    }

    windows.draw(&painter, ed, canvas, &theme, &statuses);
    for (index, control) in controls {
        if ed.subflowsheets[index].minimized {
            let (lines, _) =
                windows::summary_lines(ed, &windows.windows[index].units, &statuses, &theme);
            ui.ctx()
                .accesskit_node_builder(control.id, |node| node.set_description(lines.join(". ")));
        }
        theme.focus_outline(ui, &control, -2.0);
    }
    if let Some(Drag::Marquee { start, end }) = ed.drag {
        let rect = Rect::from_two_pos(
            ed.viewport.to_screen(canvas, start),
            ed.viewport.to_screen(canvas, end),
        );
        painter.rect(
            rect,
            0,
            theme.select_fill.gamma_multiply(0.25),
            Stroke::new(1.0, theme.select),
            StrokeKind::Inside,
        );
    }
    let notice = connection_rejection
        .map(|reason| (reason, theme.error))
        .or_else(|| focus_name.map(|name| (name.to_owned(), theme.line)));
    if let Some((text, color)) = notice {
        let galley = painter.layout(text, label_font, color, (canvas.width() - 24.0).max(1.0));
        let at = canvas.min + vec2(12.0, 12.0);
        painter.rect_filled(
            Rect::from_min_size(at, galley.size()).expand(4.0),
            2.0,
            theme.background,
        );
        painter.galley(at, galley, color);
    }
    if mode != CanvasMode::ReadOnly && ed.fs.units().next().is_none() {
        let guide = painter.layout(
            "Place a unit or open a flowsheet.\n\
             Drag between ports to connect.\n\
             Drag blocks to move them.\n\
             Scroll to pan. Ctrl+scroll to zoom."
                .to_owned(),
            eframe::egui::TextStyle::Monospace.resolve(ui.style()),
            theme.muted,
            (canvas.width() - 24.0).max(1.0),
        );
        painter.galley(canvas.center() - guide.size() / 2.0, guide, theme.muted);
    }
    if !dialog_open {
        theme.focus_outline(ui, &response, 2.0);
    }
    if let Some(minimap) = minimap {
        minimap.draw(ui, ed, canvas, &routes, &theme);
    }
    describe_canvas(
        ui,
        &response,
        ed,
        (&fps, &checks),
        &theme,
        dialog_open,
        overlay,
    );
    (response, menu, connection_error)
}

/// Status badge: `!` underspecified, check mark solved, triangle warning,
/// cross failed, two dashes stale.
fn status_badge(
    painter: &eframe::egui::Painter,
    at: Pos2,
    rad: f32,
    status: ItemStatus,
    theme: &Theme,
) {
    if status == ItemStatus::Ready {
        return;
    }
    let color = crate::symbols::status_color(theme, status);
    let filled = matches!(
        status,
        ItemStatus::Solved | ItemStatus::Warning | ItemStatus::Failed
    );
    let ink = if filled { theme.background } else { color };
    let stroke = Stroke::new((rad * 0.28).max(1.2), ink);
    if status == ItemStatus::Warning {
        let h = rad * 1.15;
        painter.add(Shape::convex_polygon(
            vec![
                at + vec2(0.0, -h),
                at + vec2(h, h * 0.8),
                at + vec2(-h, h * 0.8),
            ],
            color,
            Stroke::NONE,
        ));
        painter.line_segment(
            [at + vec2(0.0, -h * 0.35), at + vec2(0.0, h * 0.25)],
            stroke,
        );
        painter.circle_filled(at + vec2(0.0, h * 0.55), stroke.width * 0.6, ink);
        return;
    }
    if filled {
        painter.circle_filled(at, rad, color);
    } else {
        painter.circle(at, rad, theme.background, Stroke::new(1.0, color));
    }
    let s = rad * 0.5;
    match status {
        ItemStatus::Solved => {
            painter.line(
                vec![
                    at + vec2(-s, 0.0),
                    at + vec2(-s * 0.2, s * 0.8),
                    at + vec2(s, -s * 0.8),
                ],
                stroke,
            );
        }
        ItemStatus::Failed => {
            painter.line_segment([at + vec2(-s, -s), at + vec2(s, s)], stroke);
            painter.line_segment([at + vec2(-s, s), at + vec2(s, -s)], stroke);
        }
        ItemStatus::Underspecified => {
            painter.line_segment([at + vec2(0.0, -s * 1.1), at + vec2(0.0, s * 0.3)], stroke);
            painter.circle_filled(at + vec2(0.0, s * 0.9), stroke.width * 0.6, ink);
        }
        ItemStatus::Stale => {
            for side in [-1.0, 1.0] {
                painter.line_segment(
                    [
                        at + vec2(s * side * 0.4, 0.0),
                        at + vec2(s * side * 1.35, 0.0),
                    ],
                    stroke,
                );
            }
        }
        ItemStatus::Ready | ItemStatus::Warning => {}
    }
}

/// Model-space grid with a major line every fifth snap increment.
fn draw_grid(painter: &eframe::egui::Painter, ed: &Editor, canvas: Rect, theme: &Theme) {
    painter.rect_filled(canvas, 0, theme.background);
    let minor = SNAP * ed.viewport.zoom;
    let major = minor * MAJOR_EVERY as f32;
    // Fade subdivisions as their screen spacing contracts. Major lines
    // keep their contrast and stay anchored to every fifth snap increment.
    let strength = eframe::egui::remap_clamp(minor, 7.0..=SNAP, 0.0..=1.0);
    let minor_color = theme.background.lerp_to_gamma(theme.grid_minor, strength);
    let (step, every) = if strength > 0.0 {
        (minor, MAJOR_EVERY)
    } else if major >= 7.0 {
        (major, 1)
    } else {
        return;
    };
    let origin = ed.viewport.to_screen(canvas, Pos2::ZERO);
    let first_x = ((canvas.left() - origin.x) / step).floor() as i32;
    let first_y = ((canvas.top() - origin.y) / step).floor() as i32;
    let pick = |i: i32| {
        let c = if i.rem_euclid(every) == 0 {
            theme.grid_major
        } else {
            minor_color
        };
        Stroke::new(1.0, c)
    };
    let mut i = first_x;
    loop {
        let x = origin.x + i as f32 * step;
        if x > canvas.right() {
            break;
        }
        painter.vline(x, canvas.y_range(), pick(i));
        i += 1;
    }
    let mut j = first_y;
    loop {
        let y = origin.y + j as f32 * step;
        if y > canvas.bottom() {
            break;
        }
        painter.hline(canvas.x_range(), y, pick(j));
        j += 1;
    }
}

fn is_short_stream_name(name: &str) -> bool {
    if !(1..=5).contains(&name.len()) || !name.bytes().all(|b| b.is_ascii_graphic()) {
        return false;
    }
    // Reserve both forms of the generated tags for their owners.
    !name
        .strip_prefix(['S', 's', 'Q', 'q'])
        .filter(|rest| !rest.is_empty())
        .is_some_and(|rest| {
            rest.bytes().all(|b| b.is_ascii_digit())
                || rest.strip_prefix('-').is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_alphanumeric())
                })
        })
}

/// Keeps short unique names. Case-insensitive collisions get identifiers so
/// each diamond maps to one stream.
pub(crate) fn stream_tag_names(fs: &Flowsheet) -> HashMap<StreamId, String> {
    let mut counts = HashMap::new();
    for stream in fs.streams().filter(|s| is_short_stream_name(&s.name)) {
        *counts.entry(stream.name.to_ascii_uppercase()).or_insert(0) += 1;
    }
    fs.streams()
        .map(|s| {
            let name = if is_short_stream_name(&s.name) && counts[&s.name.to_ascii_uppercase()] == 1
            {
                s.name.clone()
            } else {
                generated_tag(s.id, fs.stream_medium(s.id))
            };
            (s.id, name)
        })
        .collect()
}

/// Resolves just the selected stream's tag for the inspector.
pub(crate) fn stream_tag_name(fs: &Flowsheet, stream: &Stream) -> String {
    if is_short_stream_name(&stream.name)
        && !fs
            .streams()
            .any(|other| other.id != stream.id && other.name.eq_ignore_ascii_case(&stream.name))
    {
        stream.name.clone()
    } else {
        generated_tag(stream.id, fs.stream_medium(stream.id))
    }
}

fn generated_tag(id: StreamId, medium: Option<PortMedium>) -> String {
    let prefix = if medium == Some(PortMedium::Energy) {
        'Q'
    } else {
        'S'
    };
    if id.0 < 10_000 {
        return format!("{prefix}{}", id.0);
    }
    // Imported or extensively edited projects can have sparse, very large IDs.
    // The hyphen distinguishes the base-36 form from ordinary decimal tags.
    let mut value = id.0;
    let mut digits = Vec::new();
    while value > 0 {
        digits.push(
            char::from_digit((value % 36) as u32, 36)
                .unwrap()
                .to_ascii_uppercase(),
        );
        value /= 36;
    }
    format!("{prefix}-{}", digits.into_iter().rev().collect::<String>())
}

struct StreamTag {
    id: StreamId,
    at: Pos2,
    half: Vec2,
    galley: Arc<Galley>,
}

impl StreamTag {
    fn contains(&self, pointer: Pos2) -> bool {
        let offset = (pointer - self.at).abs() / self.half;
        offset.x + offset.y <= 1.0
    }
}

/// Half extents of the diamond enclosing a stream number of text size `text`.
fn tag_half_size(text: Vec2) -> Vec2 {
    let hw = text.x / 2.0 + text.y;
    vec2(hw, hw / 2.0 + 1.0)
}

/// Draws a stream number in a diamond centred at `at`.
fn stream_tag(
    painter: &eframe::egui::Painter,
    at: Pos2,
    half: Vec2,
    galley: Arc<Galley>,
    color: Color32,
    theme: &Theme,
) {
    let size = galley.size();
    let diamond = vec![
        at - vec2(half.x, 0.0),
        at - vec2(0.0, half.y),
        at + vec2(half.x, 0.0),
        at + vec2(0.0, half.y),
    ];
    painter.add(Shape::convex_polygon(
        diamond,
        theme.background,
        Stroke::new(1.0, color),
    ));
    painter.galley(at - size / 2.0, galley, color);
}

/// CAD grip: small filled square.
fn grip(painter: &eframe::egui::Painter, at: Pos2, theme: &Theme, size: f32) {
    painter.rect(
        Rect::from_center_size(at, Vec2::splat(size)),
        0,
        theme.select,
        Stroke::new(1.0, theme.background),
        eframe::egui::StrokeKind::Middle,
    );
}

fn handle_view_input(ui: &Ui, response: &Response, ed: &mut Editor, canvas: Rect) {
    if !response.hovered() {
        return;
    }
    let (zoom, scroll, pointer) =
        ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.pointer.hover_pos()));
    if zoom != 1.0 {
        let anchor = pointer.unwrap_or(canvas.center());
        ed.viewport.zoom_about(canvas, anchor, zoom);
    }
    if scroll != Vec2::ZERO {
        ed.viewport.pan += scroll;
    }
}

fn handle_edit_input(
    ui: &Ui,
    response: &Response,
    ed: &mut Editor,
    canvas: Rect,
    targets: HitTargets,
) -> Option<String> {
    let press_origin = ui.input(|i| i.pointer.press_origin());

    if response.drag_started_by(PointerButton::Middle) {
        ed.drag = Some(Drag::Panning);
    } else if response.drag_started_by(PointerButton::Primary)
        && let Some(origin) = press_origin
    {
        let shift = ui.input(|i| i.modifiers.shift);
        let drag = start_drag(ed, canvas, origin, targets, shift);
        if !matches!(drag, Drag::Panning) {
            response.request_focus();
        }
        ed.drag = Some(drag);
    }

    if (response.dragged() || response.drag_stopped())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let world = ed.viewport.to_world(canvas, pointer);
        match &mut ed.drag {
            Some(Drag::Panning) if response.dragged() => ed.viewport.pan += response.drag_delta(),
            Some(Drag::Moving {
                origin,
                grab,
                offset,
            }) => {
                // Snap the anchor and preserve every unit's offset from it.
                *offset = snap(world - *grab) - *origin;
            }
            Some(Drag::Marquee { end, .. }) => *end = world,
            _ => {}
        }
    }

    if response.drag_stopped() {
        match ed.drag.take() {
            Some(Drag::Connecting { from }) => {
                if let Some(to) = response
                    .interact_pointer_pos()
                    .filter(|p| canvas.contains(*p))
                    .and_then(|p| port_at(ed, &Windows::new(ed), canvas, p, targets.port_radius))
                    && from != to
                    && ed.connect(from, to).is_none()
                {
                    ui.request_repaint();
                    return ed.status.clone();
                }
            }
            Some(Drag::Moving { offset, .. }) => ed.move_selection(offset, None),
            Some(Drag::Marquee { start, end }) => {
                select_marquee(ed, canvas, Rect::from_two_pos(start, end));
                ui.request_repaint();
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn cancel_interaction(
    response: &Response,
    ed: &mut Editor,
    previous_focus: Option<Id>,
) -> bool {
    let ctx = &response.ctx;
    let had_focus = ctx.memory(|mem| mem.had_focus_last_frame(response.id));
    let owns_selection = response.has_focus()
        || had_focus
        || (previous_focus.is_none() && !ctx.egui_wants_keyboard_input());
    if (ed.drag.is_some() || owns_selection && ed.selection.is_some())
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    {
        if ed.drag.take().is_none() {
            ed.select(None);
        } else {
            ctx.stop_dragging();
        }
        if had_focus {
            response.request_focus();
        }
        ctx.request_repaint();
        return true;
    }
    false
}

/// Keep Delete scoped to the canvas. Backspace follows text editing conventions.
pub(crate) fn delete_requested(response: &Response) -> bool {
    let ctx = &response.ctx;
    (response.has_focus() || (response.hovered() && !ctx.egui_wants_keyboard_input()))
        && !Popup::is_any_open(ctx)
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete))
}

fn select_marquee(ed: &mut Editor, canvas: Rect, bounds: Rect) {
    let windows = Windows::new(ed);
    let tags = windows.contained_windows(ed, bounds);
    let items: Vec<_> = ed
        .fs
        .units()
        .filter_map(|unit| {
            let rect = match windows.hidden.get(&unit.id) {
                Some(&i) => windows.windows[i].rect,
                None => unit_block_rect(unit, ed.unit_center(unit.id)?),
            };
            bounds
                .contains_rect(rect)
                .then_some(Selection::Unit(unit.id))
        })
        .chain(ed.fs.streams().filter_map(|stream| {
            let route = windows.route(ed, canvas, stream)?;
            route
                .iter()
                .all(|&point| bounds.contains(ed.viewport.to_world(canvas, point)))
                .then_some(Selection::Stream(stream.id))
        }))
        .collect();
    ed.replace_selection(items);
    ed.selected_window_tags = tags;
}

fn travel(ui: &Ui, ed: &mut Editor, id: Id, editable: bool) -> bool {
    if ed.drag.is_some() {
        return false;
    }
    let Some(reverse) = ui.input(|input| {
        input.events.iter().find_map(|event| match event {
            Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.any() => Some(false),
            Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if modifiers.shift_only() => Some(true),
            _ => None,
        })
    }) else {
        return false;
    };
    let windows = Windows::new(ed);
    let selected_window = ed.window_for_selection().filter(|&i| windows.is_visible(i));
    let control = selected_window
        .filter(|_| editable)
        .map(|i| Windows::control_id(id, ed.subflowsheets[i].tag));
    if !ui.memory(|mem| mem.has_focus(id) || control.is_some_and(|id| mem.has_focus(id))) {
        return false;
    }
    let modifiers = if reverse {
        Modifiers::SHIFT
    } else {
        Modifiers::NONE
    };
    let from_canvas = ui.memory(|mem| mem.has_focus(id));
    if let Some(control) = control
        && from_canvas != reverse
    {
        ui.input_mut(|input| input.consume_key(modifiers, Key::Tab));
        ui.memory_mut(|mem| {
            mem.move_focus(FocusDirection::None);
            mem.request_focus(if from_canvas { control } else { id });
        });
        return true;
    }
    #[derive(PartialEq)]
    enum Stop {
        Window(usize),
        Item(Selection),
    }
    let tree = SubflowsheetTree::new(&ed.subflowsheets);
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for unit in ed.fs.flow_order() {
        let scopes = tree
            .innermost(unit)
            .into_iter()
            .flat_map(|i| std::iter::once(i).chain(tree.ancestors(i)));
        let scopes: Vec<_> = scopes.collect();
        for &i in scopes.iter().rev() {
            let minimized = ed.subflowsheets[i].minimized;
            if (editable || minimized) && seen.insert(i) {
                order.push(Stop::Window(i));
            }
            if minimized {
                break;
            }
        }
        if !windows.hidden.contains_key(&unit) {
            order.push(Stop::Item(Selection::Unit(unit)));
        }
    }
    order.extend(ed.fs.streams().filter_map(|stream| {
        let item = Selection::Stream(stream.id);
        windows
            .containing(ed, item)
            .is_none()
            .then_some(Stop::Item(item))
    }));
    if reverse {
        order.reverse();
    }
    let mut items = order.into_iter();
    if let Some(selected) = ed.selection {
        let selected = selected_window
            .filter(|_| editable)
            .or_else(|| windows.containing(ed, selected))
            .map_or(Stop::Item(selected), Stop::Window);
        items.find(|item| *item == selected);
    }
    if ed.selection_count() > 1
        && ed
            .selection
            .and_then(|s| windows.containing(ed, s))
            .is_none()
        && ed.window_for_selection().is_none()
    {
        ed.select(ed.selection);
        ui.request_repaint();
    }
    let Some(next) = items.next() else {
        return false;
    };
    ui.input_mut(|input| input.consume_key(modifiers, Key::Tab));
    ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
    match next {
        Stop::Window(i) => ed.select_window(i),
        Stop::Item(item) => ed.select(Some(item)),
    }
    if !from_canvas {
        ui.memory_mut(|mem| mem.request_focus(id));
    }
    ui.request_repaint();
    true
}

fn nudge(ui: &Ui, response: &Response, ed: &mut Editor, enabled: bool) -> bool {
    let group_slot = response.id.with("nudge");
    if !enabled
        || !response.has_focus()
        || ed.drag.is_some()
        || ed.selected_units().next().is_none()
    {
        ui.data_mut(|data| data.remove::<(Key, Id)>(group_slot));
        return false;
    }
    let mut nudged = false;
    // Process presses in event order so that two quick taps stay distinct,
    // even when both arrive in the same frame.
    let events = ui.input(|input| input.events.clone());
    for event in events {
        let Event::Key {
            key,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = event
        else {
            continue;
        };
        if modifiers.any() && !modifiers.shift_only() {
            continue;
        }
        let direction = match key {
            Key::ArrowUp => vec2(0.0, -1.0),
            Key::ArrowDown => vec2(0.0, 1.0),
            Key::ArrowLeft => vec2(-1.0, 0.0),
            Key::ArrowRight => vec2(1.0, 0.0),
            _ => continue,
        };
        let group = group_slot.with((ed.selection, key));
        if !repeat {
            ed.keep_edit_group(None);
        }
        let offset = direction * SNAP * if modifiers.shift { 5.0 } else { 1.0 };
        ed.move_selection(offset, Some(group));
        nudged = true;
        ui.data_mut(|data| data.insert_temp(group_slot, (key, group)));
        ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
    }
    nudged
}

pub(crate) fn nudge_group(ctx: &Context) -> Option<Id> {
    let focused = ctx.memory(|mem| mem.focused())?;
    let (key, group): (Key, Id) = ctx.data(|data| data.get_temp(focused.with("nudge")))?;
    ctx.input(|input| input.key_down(key)).then_some(group)
}

pub(crate) fn context_menu_requested(ui: &Ui, response: &Response) -> bool {
    let focused = response.has_focus();
    ui.input_mut(|input| {
        input.has_accesskit_action_request(response.id, Action::ShowContextMenu)
            || (focused
                && (input.consume_key(Modifiers::SHIFT, Key::F10)
                    || input.consume_key(Modifiers::NONE, Key::Menu)))
    })
}

fn selection_position(ed: &Editor, canvas: Rect, target: Selection) -> Option<Pos2> {
    let windows = Windows::new(ed);
    if ed.selection == Some(target)
        && let Some(i) = ed.window_for_selection()
        && windows.is_visible(i)
    {
        return Some(
            ed.viewport
                .to_screen(canvas, windows.windows[i].header(ed.viewport.zoom).center()),
        );
    }
    if let Some(i) = windows.containing(ed, target) {
        return Some(
            ed.viewport
                .to_screen(canvas, windows.windows[i].rect.center()),
        );
    }
    match target {
        Selection::Unit(id) => Some(ed.viewport.to_screen(canvas, ed.unit_center(id)?)),
        Selection::Stream(id) => windows
            .route(ed, canvas, ed.fs.stream(id)?)?
            .windows(2)
            .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
            .map(|pair| pair[0].lerp(pair[1], 0.5)),
    }
}

fn readout_status(
    status: Option<ItemStatus>,
    theme: &Theme,
) -> (&'static str, &'static str, Color32) {
    status.map_or_else(
        || Marker::Unavailable.style(theme),
        |status| status_style(status, theme),
    )
}

pub(crate) fn selection_summary(ed: &Editor, items: impl IntoIterator<Item = Selection>) -> String {
    let mut items: Vec<_> = items.into_iter().collect();
    items.sort_unstable();
    let tree = SubflowsheetTree::new(&ed.subflowsheets);
    let groups = windows::WindowSelection::new(
        ed,
        items
            .iter()
            .filter_map(|item| match item {
                Selection::Unit(id) => Some(*id),
                Selection::Stream(_) => None,
            })
            .collect(),
    );
    if let Some(i) = groups
        .single_window()
        .filter(|&i| tree.units(i).count() == items.len())
    {
        let state = if ed.subflowsheets[i].minimized {
            "minimized sub-flowsheet"
        } else {
            "sub-flowsheet"
        };
        return format!("{}, {state}, {} units", tree.path(i), items.len());
    }
    let grouped: BTreeSet<_> = groups.windows.iter().flat_map(|&i| tree.units(i)).collect();
    let labels: Vec<_> = groups
        .windows
        .into_iter()
        .map(|i| tree.path(i))
        .chain(items.into_iter().filter_map(|item| {
            match item {
                Selection::Unit(id) if grouped.contains(&id) => None,
                Selection::Unit(id) => ed.fs.unit(id).map(|unit| unit.name.clone()),
                Selection::Stream(id) => ed
                    .fs
                    .stream(id)
                    .map(|stream| stream_full_label(&ed.fs, stream)),
            }
        }))
        .collect();
    match labels.len() {
        0 => "No canvas selection".into(),
        1 => format!("1 item selected. {}", labels[0]),
        count => format!("{count} items selected. {}", labels.join(", ")),
    }
}

pub(crate) fn stream_full_label(fs: &Flowsheet, stream: &Stream) -> String {
    stream_label(stream_tag_name(fs, stream), &stream.name)
}

pub(crate) fn stream_label(tag: String, name: &str) -> String {
    if tag == name {
        tag
    } else {
        format!("{tag} · {name}")
    }
}

fn describe_canvas(
    ui: &Ui,
    response: &Response,
    ed: &Editor,
    (fps, checks): (&Fingerprints, &crate::unit_availability::UnitChecks),
    theme: &Theme,
    dialog_open: bool,
    overlay: Option<&OverlayData>,
) {
    response.widget_info(|| WidgetInfo::labeled(Role::Pane, !dialog_open, "Flowsheet canvas"));
    let active_reading = ed.selection.and_then(|selected| {
        let Selection::Stream(id) = selected else {
            return None;
        };
        let stream = ed.fs.stream(id)?;
        overlay?.reading_label(&stream_tag_name(&ed.fs, stream), id, ed.display(), theme)
    });
    let specified = ed
        .selection
        .is_some_and(|item| overlay.is_some_and(|data| data.has_specified_inputs(item)));
    if let Some(Selection::Stream(id)) = ed.selection
        && let Some(stream) = ed.fs.stream(id)
    {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            let readout = stream_readout(ed, stream, fps);
            let (_, status, _) = readout_status(readout.status, theme);
            let tag = stream_full_label(&ed.fs, stream);
            let mut description = format!("{tag}. {status}");
            for (label, value) in readout.values {
                description.push_str(&format!(". {label} {value}"));
            }
            if let Some(detail) = readout.detail {
                description.push_str(". ");
                description.push_str(detail);
            }
            if let Some(error) = ed.package_transitions().errors.get(&id) {
                description.push_str(&format!(". {error}"));
            }
            if let Some(transition) = ed.package_transitions().valid.get(&id) {
                description.push_str(&format!(
                    ". Package change from {} to {}",
                    ed.package_name(transition.source),
                    ed.package_name(transition.destination)
                ));
            }
            node.set_description(description);
        });
    } else if overlay.is_some() {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(
                "Press Tab to move through the flowsheet and read overlay information.",
            );
        });
    }
    ui.ctx()
        .accesskit_node_builder(response.id.with("selection"), |node| {
            let count = ed.selection_count();
            let label = if count > 1 {
                Some(selection_summary(ed, ed.selected_items()))
            } else {
                match ed.selection {
                    Some(Selection::Unit(id)) => ed.fs.unit(id).map(|unit| {
                        let mut label = format!("{} ({})", unit.name, unit.kind.label());
                        if let Some(reason) = checks.warnings.get(&unit.id) {
                            label.push_str(&format!(". Warning. {reason}"));
                        }
                        label
                    }),
                    Some(Selection::Stream(id)) => ed.fs.stream(id).map(|stream| {
                        if let Some(reading) = &active_reading {
                            return reading.clone();
                        }
                        let kind = if ed.fs.stream_medium(id) == Some(PortMedium::Energy) {
                            "Energy stream"
                        } else {
                            "Material stream"
                        };
                        format!("{} ({kind})", stream_full_label(&ed.fs, stream))
                    }),
                    None => None,
                }
            };
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
            node.set_live_atomic();
            let mut label = label.unwrap_or_else(|| "No canvas selection".into());
            if specified && count == 1 {
                label.push_str(". ");
                label.push_str(SPECIFIED_READOUT);
            }
            node.set_label(label);
        });
}

fn start_drag(
    ed: &mut Editor,
    canvas: Rect,
    origin: Pos2,
    targets: HitTargets,
    shift: bool,
) -> Drag {
    let windows = Windows::new(ed);
    if let Some(index) = windows.hit(ed, canvas, origin) {
        ed.select_window(index);
        let center = windows.windows[index]
            .units
            .iter()
            .find_map(|id| ed.layout.get(id).copied())
            .unwrap_or_else(|| windows.windows[index].rect.center());
        return Drag::Moving {
            origin: center,
            grab: ed.viewport.to_world(canvas, origin) - center,
            offset: Vec2::ZERO,
        };
    }
    if let Some(port) = port_at(ed, &windows, canvas, origin, targets.port_radius)
        && ed.fs.stream_at(port).is_none()
    {
        return Drag::Connecting { from: port };
    }
    if let Some(unit) = unit_at(ed, &windows, canvas, origin, targets) {
        ed.focus_selection(Selection::Unit(unit));
        let center = ed.layout.get(&unit).copied().unwrap_or_default();
        let grab = ed.viewport.to_world(canvas, origin) - center;
        return Drag::Moving {
            origin: center,
            grab,
            offset: Vec2::ZERO,
        };
    }
    if shift
        && !ed.fs.streams().any(|stream| {
            windows
                .route(ed, canvas, stream)
                .is_some_and(|route| distance_to_polyline(origin, &route) <= STREAM_HIT_DISTANCE)
        })
    {
        let start = ed.viewport.to_world(canvas, origin);
        return Drag::Marquee { start, end: start };
    }
    Drag::Panning
}

fn port_world(ed: &Editor, port: PortRef) -> Option<(Pos2, Vec2)> {
    let unit = ed.fs.unit(port.unit)?;
    let center = ed.unit_center(port.unit)?;
    Some((
        unit_port_pos(unit, center, port.port),
        unit_port_exit(unit, port.port),
    ))
}

fn to_screen(ed: &Editor, canvas: Rect, route: Vec<Pos2>) -> Vec<Pos2> {
    route
        .into_iter()
        .map(|p| ed.viewport.to_screen(canvas, p))
        .collect()
}

/// Route from the nozzle being connected to the pointer.
fn pending_route(ed: &Editor, canvas: Rect, from: PortRef, pointer: Pos2) -> Option<Vec<Pos2>> {
    let (p, exit) = port_world(ed, from)?;
    let cursor = ed.viewport.to_world(canvas, pointer);
    let route = match ed.fs.port_spec(from)?.direction {
        PortDirection::Outlet => stream_route_into(p, exit, cursor, vec2(-1.0, 0.0)),
        PortDirection::Inlet => stream_route_into(cursor, vec2(1.0, 0.0), p, exit),
    };
    Some(to_screen(ed, canvas, route))
}

fn port_at(ed: &Editor, windows: &Windows, canvas: Rect, p: Pos2, radius: f32) -> Option<PortRef> {
    ed.fs
        .units()
        .filter(|u| !windows.hidden.contains_key(&u.id))
        .flat_map(|unit| {
            (0..unit.ports().len()).filter_map(move |i| {
                let port = PortRef::new(unit.id, i);
                let (pos, _) = port_world(ed, port)?;
                let distance = ed.viewport.to_screen(canvas, pos).distance(p);
                (distance <= radius).then_some((distance, port))
            })
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, port)| port)
}

fn unit_at(
    ed: &Editor,
    windows: &Windows,
    canvas: Rect,
    p: Pos2,
    targets: HitTargets,
) -> Option<UnitId> {
    let world = ed.viewport.to_world(canvas, p);
    // Topmost (last drawn) first.
    let units: Vec<_> = ed
        .fs
        .units()
        .filter(|u| !windows.hidden.contains_key(&u.id))
        .collect();
    units.into_iter().rev().find_map(|unit| {
        let center = ed.unit_center(unit.id)?;
        let tolerance =
            targets.unit_margin(ed.selected(Selection::Unit(unit.id))) / ed.viewport.zoom;
        unit_block_rect(unit, center)
            .expand(tolerance)
            .contains(world)
            .then_some(unit.id)
    })
}
