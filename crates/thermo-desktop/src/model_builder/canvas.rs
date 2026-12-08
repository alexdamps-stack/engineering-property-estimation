use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{
    self, Align2, Button, Event, FocusDirection, FontId, Id, Key, Modifiers, PointerButton, Pos2,
    Rect, RichText, Sense, Stroke, TextStyle, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use flowsheet_core::PortDirection;
use flowsheet_core::units::simple_logical::module_assembly::{
    ModuleAssemblySpec, ModuleEndpoint, ModuleField, ModuleInstance, ModuleLink, ModuleMedium,
    ModulePort,
};

use super::{
    Edit, ModelBuilder, PaletteEntry, Positions, ReturnFocus, direction_label, endpoint_label,
    visual_kind,
};
use crate::app::commands::CommandId;
use crate::model_builder_visual::{PortKind, PortState, draw_card, draw_port, draw_wire};
use crate::symbols::Theme;
use crate::view::distance_to_polyline;

mod routing;

const CARD_WIDTH: f32 = 234.0;
const HEADER_HEIGHT: f32 = 36.0;
const PORT_ROW: f32 = 26.0;
const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 1.65;
// Route stubs can extend 18 points beyond the card bounds. Leave room for
// their strokes, port markers and the inset graph focus outline as well.
const FIT_MARGIN: f32 = 24.0;
const MAX_DRAWING_COORDINATE: f32 = 1e6;
const WIRE_HIT_DISTANCE: f32 = 6.0;

struct ModuleDrag {
    anchor: u32,
    modules: BTreeSet<u32>,
    offset: Vec2,
}

pub(super) struct View {
    zoom: f32,
    origin: Vec2,
    center: Vec2,
    drag: Option<ModuleDrag>,
    connecting: Option<(ModuleEndpoint, PortDirection)>,
    marquee: Option<(Pos2, Pos2)>,
    focused_card: Option<(u32, Id)>,
    reveal_focus: Option<u32>,
    nudge: Option<(Id, Key, Id)>,
    nudge_generation: u64,
    pub(super) fit: bool,
    fitted_size: Option<Vec2>,
    pub(super) reveal_wire: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            origin: vec2(20.0, 20.0),
            center: Vec2::ZERO,
            drag: None,
            connecting: None,
            marquee: None,
            focused_card: None,
            reveal_focus: None,
            nudge: None,
            nudge_generation: 0,
            fit: true,
            fitted_size: None,
            reveal_wire: false,
        }
    }
}

impl View {
    pub(super) fn nudge_group(&self, ctx: &egui::Context) -> Option<Id> {
        let (focus, key, group) = self.nudge?;
        (ctx.memory(|memory| memory.has_focus(focus)) && ctx.input(|input| input.key_down(key)))
            .then_some(group)
    }

    pub(super) fn zoom(&self) -> f32 {
        self.zoom
    }

    pub(super) fn set_zoom(&mut self, zoom: f32) {
        let old = self.zoom;
        self.zoom = zoom.clamp(MIN_ZOOM.min(old), MAX_ZOOM);
        self.origin = self.center - (self.center - self.origin) * (self.zoom / old);
        self.fit = false;
        self.fitted_size = None;
    }

    pub(super) fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM.min(self.zoom), MAX_ZOOM);
        self.fitted_size = None;
    }

    pub(super) fn reveal_focus(&mut self, module: u32) {
        self.reveal_focus = Some(module);
    }

    fn position(&self, module: &ModuleInstance, index: usize, positions: &Positions) -> Pos2 {
        let offset = self
            .drag
            .as_ref()
            .filter(|drag| drag.modules.contains(&module.id))
            .map_or(Vec2::ZERO, |drag| drag.offset);
        saved_position(module.id, index, positions) + offset
    }

    fn point(&self, canvas: Rect, world: Pos2) -> Pos2 {
        canvas.min + self.origin + world.to_vec2() * self.zoom
    }

    fn world(&self, canvas: Rect, screen: Pos2) -> Pos2 {
        let p = (screen - canvas.min - self.origin) / self.zoom;
        pos2(p.x, p.y)
    }
}

fn saved_position(id: u32, index: usize, positions: &Positions) -> Pos2 {
    positions
        .get(&id)
        .filter(|position| position.iter().all(|coordinate| coordinate.is_finite()))
        .map_or_else(
            || grid_position(index),
            |&[x, y]| {
                let limit = MAX_DRAWING_COORDINATE;
                pos2(x.clamp(-limit, limit), y.clamp(-limit, limit))
            },
        )
}

fn grid_position(index: usize) -> Pos2 {
    pos2(
        20.0 + (index % 3) as f32 * 270.0,
        20.0 + (index / 3) as f32 * 160.0,
    )
}

fn moved_positions(
    assembly: &ModuleAssemblySpec,
    positions: &Positions,
    selected: impl Fn(u32) -> bool,
    offset: Vec2,
) -> Positions {
    assembly
        .modules
        .iter()
        .enumerate()
        .filter(|(_, module)| selected(module.id))
        .map(|(index, module)| {
            let p = saved_position(module.id, index, positions) + offset;
            (module.id, [p.x, p.y])
        })
        .collect()
}

pub(super) fn free_position(assembly: &ModuleAssemblySpec, positions: &Positions) -> Pos2 {
    (0..)
        .map(grid_position)
        .find(|&pos| {
            let candidate = Rect::from_min_size(pos, vec2(CARD_WIDTH, 136.0));
            assembly.modules.iter().enumerate().all(|(index, module)| {
                !candidate.intersects(Rect::from_min_size(
                    saved_position(module.id, index, positions),
                    card_size(module),
                ))
            })
        })
        .expect("finite graph has a free position")
}

fn card_size(module: &ModuleInstance) -> Vec2 {
    let ports = module.kind.ports();
    let inputs = ports
        .iter()
        .filter(|port| port.direction == PortDirection::Inlet)
        .count();
    let outputs = ports.len() - inputs;
    vec2(
        CARD_WIDTH,
        HEADER_HEIGHT + PORT_ROW * inputs.max(outputs) as f32 + 8.0,
    )
}

fn port_kind(port: ModulePort) -> PortKind {
    match port.medium() {
        ModuleMedium::Material => PortKind::Material,
        ModuleMedium::Energy => PortKind::Energy,
        ModuleMedium::Scalar => PortKind::Scalar,
    }
}

fn module_flow_order(assembly: &ModuleAssemblySpec) -> Vec<u32> {
    let mut remaining: BTreeSet<_> = assembly.modules.iter().map(|module| module.id).collect();
    let mut order = Vec::with_capacity(remaining.len());
    while let Some(&first) = remaining.first() {
        let next = remaining
            .iter()
            .copied()
            .find(|module| {
                !assembly
                    .links
                    .iter()
                    .any(|link| link.to.module == *module && remaining.contains(&link.from.module))
            })
            .unwrap_or(first); // Keep cyclic drafts traversable in ID order.
        remaining.remove(&next);
        order.push(next);
    }
    order
}

impl ModelBuilder {
    fn graph_keyboard(
        &mut self,
        ui: &Ui,
        surface: Id,
        assembly: &ModuleAssemblySpec,
        positions: &Positions,
        edit: &mut Option<Edit>,
    ) {
        if !ui.is_enabled()
            || self.view.drag.is_some()
            || self.view.connecting.is_some()
            || self.view.marquee.is_some()
            || egui::Popup::is_any_open(ui.ctx())
        {
            self.view.nudge = None;
            return;
        }
        let card = self
            .view
            .focused_card
            .filter(|&(_, id)| ui.memory(|mem| mem.has_focus(id)));
        if card.is_none() && !ui.memory(|mem| mem.has_focus(surface)) {
            self.view.nudge = None;
            return;
        }
        let selected = self.selected;
        let tab = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.any() || modifiers.shift_only() => Some(*modifiers),
                _ => None,
            })
        });
        if let Some(modifiers) = tab {
            let mut order = module_flow_order(assembly);
            if modifiers.shift {
                order.reverse();
            }
            let mut order = order.into_iter();
            if let Some(id) = selected {
                order.find(|candidate| *candidate == id);
            }
            if let Some(next) = order.next() {
                ui.input_mut(|input| input.consume_key(modifiers, Key::Tab));
                ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
                self.select_module(Some(next));
                self.module_to_reveal = Some(next);
                self.view.reveal_focus = Some(next);
                self.view.nudge = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        let Some(id) = selected else {
            return;
        };
        let widget = card.map_or(surface, |(_, id)| id);
        let mut offset = Vec2::ZERO;
        let mut moved = None;
        for event in ui.input(|input| input.events.clone()) {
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
            if !repeat
                || self
                    .view
                    .nudge
                    .is_none_or(|(focus, previous, _)| focus != widget || previous != key)
            {
                self.view.nudge_generation += 1;
            }
            let group = widget.with((id, key, self.view.nudge_generation));
            offset += direction * if modifiers.shift { 40.0 } else { 8.0 };
            moved = Some(group);
            self.view.nudge = Some((widget, key, group));
            ui.input_mut(|input| input.consume_key(modifiers, key));
            ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
        }
        if let Some(group) = moved {
            let moved = moved_positions(
                assembly,
                positions,
                |module| module == id || self.module_selected(module),
                offset,
            );
            *edit = Some(Edit::Move(moved, Some(group)));
            self.module_to_reveal = Some(id);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn canvas(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        positions: &Positions,
        edit: &mut Option<Edit>,
        graph_fallback: bool,
    ) {
        let theme = Theme::for_ui(ui);
        let surface = ui.make_persistent_id("module_graph_surface");
        // Consume graph travel before egui registers the surface for ordinary Tab navigation.
        self.graph_keyboard(ui, surface, assembly, positions, edit);
        let (_, rect) = ui.allocate_space(ui.available_size());
        let background = ui.interact(rect, surface, Sense::click_and_drag());
        background.widget_info(|| {
            WidgetInfo::labeled(egui::accesskit::Role::Pane, ui.is_enabled(), "Module graph")
        });
        self.view.center = rect.size() / 2.0;
        ui.ctx().accesskit_node_builder(background.id, |node| {
            node.set_role(egui::accesskit::Role::Pane);
            node.set_label("Module graph");
            node.set_description(
                "Use Tab and Shift+Tab to select modules. Shift-drag to select several modules.",
            );
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
            node.add_action(egui::accesskit::Action::ShowContextMenu);
        });
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme.background);
        let mut graph = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .scope_id(surface.with("cards")),
        );
        graph.set_clip_rect(graph.clip_rect().intersect(rect));
        self.view.focused_card = None;

        if background.container_hovered() && !egui::Popup::is_any_open(ui.ctx()) {
            let (zoom, scroll, pointer) = ui.input(|input| {
                (
                    input.zoom_delta(),
                    input.smooth_scroll_delta,
                    input.pointer.hover_pos(),
                )
            });
            if zoom != 1.0 {
                let pointer = pointer.unwrap_or(rect.center());
                let anchor = self.view.world(rect, pointer);
                self.view.zoom_by(zoom);
                self.view.origin = pointer - rect.min - anchor.to_vec2() * self.view.zoom;
            }
            if scroll != Vec2::ZERO {
                self.view.fitted_size = None;
                self.view.origin += scroll;
            }
        }
        let middle_pan = ui.input(|input| {
            input.pointer.button_down(PointerButton::Middle)
                && input
                    .pointer
                    .press_origin()
                    .is_some_and(|p| rect.contains(p))
        });
        if ui.is_enabled() && middle_pan && !egui::Popup::is_any_open(ui.ctx()) {
            self.view.fitted_size = None;
            self.view.origin += ui.input(|input| input.pointer.delta());
        }
        let pointer_menu = ui
            .input(|input| {
                input
                    .pointer
                    .secondary_clicked()
                    .then(|| input.pointer.interact_pos())
                    .flatten()
            })
            .filter(|point| ui.is_enabled() && rect.contains(*point));
        let mut menu_anchor = pointer_menu.map(|point| (point, false));
        if ui.is_enabled() && crate::canvas::context_menu_requested(ui, &background) {
            menu_anchor = Some((rect.center(), true));
        }

        let fit_requested = std::mem::take(&mut self.view.fit);
        let fitted_size_changed = self
            .view
            .fitted_size
            .is_some_and(|size| size != rect.size());
        if (fit_requested || fitted_size_changed) && !assembly.modules.is_empty() {
            let bounds = assembly
                .modules
                .iter()
                .enumerate()
                .map(|(index, module)| {
                    Rect::from_min_size(
                        saved_position(module.id, index, positions),
                        card_size(module),
                    )
                })
                .reduce(|a, b| a.union(b))
                .expect("nonempty module graph");
            let available = (rect.size() - Vec2::splat(2.0 * FIT_MARGIN)).max(Vec2::splat(1.0));
            self.view.zoom = (available.x / bounds.width())
                .min(available.y / bounds.height())
                .min(1.0);
            self.view.origin = (rect.size() - bounds.size() * self.view.zoom) / 2.0
                - bounds.min.to_vec2() * self.view.zoom;
            self.view.fitted_size = Some(rect.size());
            if fit_requested {
                self.module_to_reveal = None;
            }
        }
        if let Some(id) = self.module_to_reveal.take()
            && let Some((index, module)) = assembly
                .modules
                .iter()
                .enumerate()
                .find(|(_, module)| module.id == id)
        {
            let position = match edit {
                Some(Edit::Move(moved, Some(_))) => moved.get(&id).map_or_else(
                    || self.view.position(module, index, positions),
                    |&[x, y]| pos2(x, y),
                ),
                _ => self.view.position(module, index, positions),
            };
            let top_left = self.view.point(rect, position);
            let card = Rect::from_min_size(top_left, card_size(module) * self.view.zoom);
            if !rect.contains_rect(card) {
                let mut anchor = card.center();
                if card.height() > rect.height() {
                    anchor.y = card.top() + HEADER_HEIGHT * self.view.zoom / 2.0;
                }
                if let Some(ModuleField::Port(port)) = self
                    .diagnostic_focus
                    .filter(|target| target.module == id)
                    .map(|target| target.field)
                    && let Some(spec) = module.kind.ports().iter().find(|spec| spec.port == port)
                {
                    let row = module
                        .kind
                        .ports()
                        .iter()
                        .filter(|other| other.direction == spec.direction)
                        .position(|other| other.port == port)
                        .unwrap_or_default();
                    anchor.y = port_point(card, spec.direction, row, self.view.zoom).y;
                    if card.width() > rect.width() {
                        anchor.x = if spec.direction == PortDirection::Inlet {
                            card.left() + card.width() / 4.0
                        } else {
                            card.right() - card.width() / 4.0
                        };
                    }
                }
                self.view.origin += rect.center() - anchor;
                self.view.fitted_size = None;
            }
        }
        let spacing = (32.0 * self.view.zoom).max(16.0);
        let first = rect.min
            + vec2(
                self.view.origin.x.rem_euclid(spacing),
                self.view.origin.y.rem_euclid(spacing),
            );
        let grid_stroke = egui::Stroke::new(1.0, theme.grid_minor);
        for column in 0..=((rect.right() - first.x) / spacing).max(0.0) as usize {
            painter.vline(
                first.x + column as f32 * spacing,
                rect.y_range(),
                grid_stroke,
            );
        }
        for row in 0..=((rect.bottom() - first.y) / spacing).max(0.0) as usize {
            painter.hline(rect.x_range(), first.y + row as f32 * spacing, grid_stroke);
        }
        if let Some(pointer) = ui.input(|input| input.pointer.interact_pos())
            && rect.contains(pointer)
            && ui.input(|input| input.pointer.any_released())
            && let Some(item) = egui::DragAndDrop::take_payload::<PaletteEntry>(ui.ctx())
        {
            *edit = Some(Edit::Place(
                (*item).clone(),
                Some(self.view.world(rect, pointer)),
            ));
        }
        if assembly.modules.is_empty() {
            graph.with_layout(
                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                |ui| {
                    ui.label("Place a module or load the starter heater");
                },
            );
        }

        let mut cards = BTreeMap::new();
        let mut centers = BTreeMap::new();
        for (index, module) in assembly.modules.iter().enumerate() {
            let card = Rect::from_min_size(
                self.view
                    .point(rect, self.view.position(module, index, positions)),
                card_size(module) * self.view.zoom,
            );
            cards.insert(module.id, card);
            for direction in [PortDirection::Inlet, PortDirection::Outlet] {
                for (row, port) in module
                    .kind
                    .ports()
                    .iter()
                    .filter(|p| p.direction == direction)
                    .enumerate()
                {
                    centers.insert(
                        (module.id, port.port, direction == PortDirection::Outlet),
                        port_point(card, direction, row, self.view.zoom),
                    );
                }
            }
        }
        let route_bounds = rect.expand(32.0);
        let obstacles: Vec<_> = cards.values().copied().collect();
        let wires: Vec<_> = assembly
            .links
            .iter()
            .filter_map(|&link| {
                let from = centers.get(&(link.from.module, link.from.port, true))?;
                let to = centers.get(&(link.to.module, link.to.port, false))?;
                let path = routing::around_cards(
                    *from,
                    *to,
                    cards[&link.from.module],
                    cards[&link.to.module],
                    &obstacles,
                )
                // A card can be dragged directly over a port.
                .unwrap_or_else(|| {
                    wire_path(route_bounds.clamp(*from), route_bounds.clamp(*to)).to_vec()
                });
                Some((link, path))
            })
            .collect();
        if std::mem::take(&mut self.view.reveal_wire)
            && let Some((_, path)) = wires
                .iter()
                .find(|(link, _)| Some(*link) == self.selected_wire)
        {
            let bounds = Rect::from_points(path);
            if !rect.shrink(12.0).contains_rect(bounds) {
                self.view.origin += rect.center() - bounds.center();
                self.view.fitted_size = None;
            }
            background.request_focus();
            ui.ctx().request_repaint();
        }
        let wire_at = |point| {
            if cards.values().any(|card| card.contains(point)) {
                return None;
            }
            wires
                .iter()
                .filter_map(|(link, path)| {
                    let distance = distance_to_polyline(point, path);
                    (distance <= WIRE_HIT_DISTANCE).then_some((*link, distance))
                })
                .min_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(link, _)| link)
        };
        if background.drag_started_by(PointerButton::Primary)
            && let Some(start) = ui.input(|input| input.pointer.press_origin())
            && ui.input(|input| input.modifiers.shift)
            && wire_at(start).is_none()
        {
            self.view.marquee = Some((start, start));
        }
        if let Some((_, end)) = &mut self.view.marquee {
            if let Some(pointer) = background.interact_pointer_pos() {
                *end = pointer;
            }
        } else if background.dragged_by(PointerButton::Primary) {
            self.view.fitted_size = None;
            self.view.origin += background.drag_delta();
            ui.ctx().request_repaint();
        }
        if background.clicked_by(PointerButton::Primary)
            && let Some(pointer) = background.interact_pointer_pos()
        {
            self.select_module(None);
            self.selected_wire = wire_at(pointer);
            background.request_focus();
        }
        if let Some(pointer) = pointer_menu
            && let Some(wire) = wire_at(pointer)
        {
            self.select_module(None);
            self.selected_wire = Some(wire);
        }
        for (link, path) in &wires {
            if self.selected_wire != Some(*link) {
                draw_wire(&painter, path, port_kind(link.from.port), false, &theme);
            }
        }
        if let Some((link, path)) = wires
            .iter()
            .find(|(link, _)| self.selected_wire == Some(*link))
        {
            painter.line(path.to_vec(), Stroke::new(6.0, theme.select));
            painter.line(path.to_vec(), Stroke::new(4.0, theme.background));
            draw_wire(&painter, path, port_kind(link.from.port), false, &theme);
        }
        let connecting = self
            .view
            .connecting
            .or(self.output.map(|port| (port, PortDirection::Outlet)))
            .or(self.input.map(|port| (port, PortDirection::Inlet)));
        if let Some((port, direction)) = connecting
            && let Some(&start) =
                centers.get(&(port.module, port.port, direction == PortDirection::Outlet))
            && let Some(pointer) = ui
                .input(|input| input.pointer.hover_pos())
                .filter(|p| rect.contains(*p))
        {
            let (from, to) = if direction == PortDirection::Outlet {
                (route_bounds.clamp(start), pointer)
            } else {
                (pointer, route_bounds.clamp(start))
            };
            draw_wire(
                &painter,
                &wire_path(from, to),
                port_kind(port.port),
                false,
                &theme,
            );
        }
        for module in &assembly.modules {
            let card = cards[&module.id];
            if card.intersects(rect) {
                if pointer_menu.is_some_and(|point| card.contains(point)) {
                    self.focus_module(module.id);
                }
                let focus = graph
                    .scope_builder(
                        UiBuilder::new().scope_id(surface.with(("card", module.id))),
                        |ui| self.card(ui, assembly, module, card, edit),
                    )
                    .inner;
                if let Some(focus) = focus
                    && let Some(response) = ui.ctx().read_response(focus)
                    && crate::canvas::context_menu_requested(ui, &response)
                {
                    self.focus_module(module.id);
                    menu_anchor = Some((rect.clamp(card.center()), true));
                }
                if focus.is_some()
                    && ui.is_enabled()
                    && self.view.drag.is_none()
                    && !egui::Popup::is_any_open(ui.ctx())
                    && take_delete_shortcut(ui)
                {
                    self.request_delete(assembly, ReturnFocus::Card(module.id), edit);
                }
            }
        }
        if let Some((start, end)) = self.view.marquee {
            let bounds = Rect::from_two_pos(start, end);
            painter.rect(
                bounds,
                0.0,
                theme.select_fill.gamma_multiply(0.25),
                Stroke::new(1.0, theme.select),
                egui::StrokeKind::Inside,
            );
            if background.drag_stopped_by(PointerButton::Primary) {
                self.select_module(None);
                self.other_selected.extend(
                    cards
                        .iter()
                        .filter_map(|(&id, card)| bounds.contains_rect(*card).then_some(id)),
                );
                self.selected = self.other_selected.pop_first();
                self.view.marquee = None;
                ui.ctx().request_repaint();
            }
        }
        if ui.input(|input| input.pointer.button_released(PointerButton::Primary)) {
            if let Some(drag) = self.view.drag.take()
                && drag.offset != Vec2::ZERO
            {
                let moved = moved_positions(
                    assembly,
                    positions,
                    |module| drag.modules.contains(&module),
                    drag.offset,
                );
                *edit = Some(Edit::Move(moved, None));
            }
            if let Some((start, direction)) = self.view.connecting.take()
                && let Some(pointer) = ui
                    .input(|input| input.pointer.interact_pos())
                    .filter(|p| rect.contains(*p))
                && let Some((&(module, port, _), _)) = centers
                    .iter()
                    .filter(|&(&(_, _, output), _)| output != (direction == PortDirection::Outlet))
                    .filter(|&(&(module, _, output), center)| {
                        let card = cards[&module];
                        port_hit_rect(card, *center, output, self.view.zoom).contains(pointer)
                    })
                    .min_by(|(_, a), (_, b)| a.distance(pointer).total_cmp(&b.distance(pointer)))
            {
                let end = ModuleEndpoint { module, port };
                let (from, to) = if direction == PortDirection::Outlet {
                    (start, end)
                } else {
                    (end, start)
                };
                *edit = Some(Edit::Connect(ModuleLink { from, to }));
            }
        }
        for (link, path) in &wires {
            self.wire_control(&graph, assembly, *link, path, rect, edit);
        }
        if ui.is_enabled()
            && background.has_focus()
            && !egui::Popup::is_any_open(ui.ctx())
            && let Some(wire) = self.selected_wire
            && take_delete_shortcut(ui)
        {
            *edit = Some(Edit::Disconnect(wire));
        }
        if let Some(module) = self.selected.and_then(|id| super::instance(assembly, id)) {
            let status = background.id.with("selection");
            ui.ctx().accesskit_node_builder(status, |node| {
                node.set_role(egui::accesskit::Role::Status);
                if self.other_selected.is_empty() {
                    node.set_label(format!("Selected {}", module.name));
                } else {
                    node.set_label(format!(
                        "{} modules selected",
                        self.other_selected.len() + 1
                    ));
                }
                node.set_live(egui::accesskit::Live::Polite);
            });
        }
        let popup = egui::Popup::default_response_id(&background);
        if let Some(anchor) = menu_anchor {
            ui.data_mut(|data| data.insert_temp(popup, anchor));
            egui::Popup::open_id(ui.ctx(), popup);
        }
        if let Some((point, keyboard)) = ui.data(|data| data.get_temp::<(Pos2, bool)>(popup)) {
            egui::Popup::menu(&background)
                .open_memory(None)
                .at_position(point)
                .accessible_name("Module graph context menu")
                .style(crate::ui_style::menu)
                .show(|ui| {
                    if keyboard && !ui.is_sizing_pass() {
                        background.request_focus();
                        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::Down));
                        ui.data_mut(|data| data.insert_temp(popup, (point, false)));
                    }
                    if let Some(link) = self.selected_wire
                        && ui.button("Disconnect selected wire").clicked()
                    {
                        *edit = Some(Edit::Disconnect(link));
                        ui.close();
                    }
                    self.graph_commands(ui, assembly, background.id, self.view.world(rect, point));
                });
        }
        if ui.is_enabled() && background.has_focus() && !egui::Popup::is_any_open(ui.ctx()) {
            for id in [CommandId::Fit, CommandId::ZoomIn, CommandId::ZoomOut] {
                if id.command().take_shortcut(ui.ctx()) {
                    self.run_graph_command(id, assembly, background.id, None);
                    ui.ctx().request_repaint();
                }
            }
        }
        if ui.is_enabled()
            && !ui.ctx().text_edit_focused()
            && !egui::Popup::is_any_open(ui.ctx())
            && (self.output.is_some()
                || self.input.is_some()
                || self.rejection.is_some()
                || self.view.connecting.is_some()
                || self.view.marquee.is_some()
                || self.view.drag.is_some()
                || background.has_focus() && self.selected_wire.is_some())
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.output = None;
            self.input = None;
            self.rejection = None;
            self.view.connecting = None;
            self.view.marquee = None;
            self.view.drag = None;
            self.selected_wire = None;
            ui.ctx().stop_dragging();
        }
        if graph_fallback && self.view.focused_card.is_none() {
            self.view.reveal_focus = None;
            background.request_focus();
        }
        theme.focus_outline(ui, &background, 3.0);
    }

    fn wire_control(
        &mut self,
        ui: &Ui,
        assembly: &ModuleAssemblySpec,
        link: ModuleLink,
        path: &[Pos2],
        canvas: Rect,
        edit: &mut Option<Edit>,
    ) {
        let Some(bounds) = path
            .windows(2)
            .filter(|pair| pair[0] != pair[1])
            .map(|pair| {
                Rect::from_two_pos(pair[0], pair[1])
                    .expand(WIRE_HIT_DISTANCE)
                    .intersect(canvas)
            })
            .filter(|bounds| bounds.is_positive())
            .max_by(|a, b| a.area().total_cmp(&b.area()))
        else {
            return;
        };
        use egui::accesskit::{Action, Role};
        let id = ui.make_persistent_id((
            "module_wire",
            link.from.module,
            link.from.port.label(),
            link.to.module,
            link.to.port.label(),
        ));
        let response = ui.interact(bounds, id, Sense::focusable_noninteractive());
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(Role::Button);
            node.set_label(format!(
                "Select wire from {} to {}",
                endpoint_label(assembly, link.from),
                endpoint_label(assembly, link.to)
            ));
            node.set_selected(self.selected_wire == Some(link));
            node.set_description("Press Delete to disconnect this wire");
            node.add_action(Action::Click);
        });
        if ui.is_enabled()
            && (response.gained_focus()
                || ui.input(|input| input.num_accesskit_action_requests(id, Action::Click) > 0))
        {
            self.select_module(None);
            self.selected_wire = Some(link);
            response.request_focus();
            ui.ctx().request_repaint();
        }
        if ui.is_enabled()
            && response.has_focus()
            && !egui::Popup::is_any_open(ui.ctx())
            && take_delete_shortcut(ui)
        {
            *edit = Some(Edit::Disconnect(link));
        }
    }

    fn card(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        module: &ModuleInstance,
        card: Rect,
        edit: &mut Option<Edit>,
    ) -> Option<egui::Id> {
        let theme = Theme::for_ui(ui);
        let zoom = self.view.zoom;
        let min_text_size = TextStyle::Small.resolve(ui.style()).size;
        let header = Rect::from_min_size(card.min, vec2(card.width(), HEADER_HEIGHT * zoom));
        let focus_id = ui.next_auto_id();
        let focused = ui.memory(|mem| mem.has_focus(focus_id));
        draw_card(
            ui.painter(),
            card,
            self.module_selected(module.id),
            focused,
            &theme,
        );
        let kind = visual_kind(module.kind);
        let response = graph_button(
            ui,
            header,
            format!("{} {}", kind.glyph(), module.name),
            (14.0 * zoom).max(min_text_size),
            zoom,
        )
        .accessible_name(format!("Select {}", module.name));
        self.focus_diagnostic(&response, module.id, ModuleField::Module);
        if self.view.reveal_focus == Some(module.id) {
            response.request_focus();
            self.view.reveal_focus = None;
        }
        if response.has_focus() {
            self.view.focused_card = Some((module.id, response.id));
        }
        if response.clicked() {
            if ui.input(|input| input.modifiers.shift) {
                self.toggle_module(module.id);
            } else {
                self.select_module(Some(module.id));
            }
            ui.ctx().request_repaint();
        } else if response.drag_started_by(PointerButton::Primary) {
            self.focus_module(module.id);
            self.view.drag = Some(ModuleDrag {
                anchor: module.id,
                modules: self
                    .selected
                    .into_iter()
                    .chain(self.other_selected.iter().copied())
                    .collect(),
                offset: Vec2::ZERO,
            });
        } else if response.gained_focus() {
            self.focus_module(module.id);
            ui.ctx().request_repaint();
        }
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_selected(self.module_selected(module.id));
            node.set_description("Press Enter to focus the first port");
        });
        let mut enter_port = response.has_focus()
            && ui.is_enabled()
            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        let mut focus = response.has_focus().then_some(response.id);
        theme.focus_outline(ui, &response, -1.0);
        if response.dragged_by(PointerButton::Primary)
            && let Some(drag) = self
                .view
                .drag
                .as_mut()
                .filter(|drag| drag.anchor == module.id)
        {
            if let Some(delta) = response.total_drag_delta() {
                drag.offset = delta / zoom;
            }
            ui.ctx().request_repaint();
        }
        for direction in [PortDirection::Inlet, PortDirection::Outlet] {
            for (row, port) in module
                .kind
                .ports()
                .iter()
                .filter(|p| p.direction == direction)
                .enumerate()
            {
                let end = ModuleEndpoint {
                    module: module.id,
                    port: port.port,
                };
                let p = port_point(card, direction, row, zoom);
                let port_kind = port_kind(port.port);
                let label = if port.port.medium() == ModuleMedium::Material {
                    port.port.label().to_owned()
                } else {
                    format!("{} · {}", port.port.label(), port.port.quantity().unit())
                };
                let rect = port_hit_rect(card, p, direction == PortDirection::Outlet, zoom);
                let response =
                    graph_button(ui, rect, label, (12.0 * zoom).max(min_text_size), zoom)
                        .accessible_name(format!(
                            "{} {}",
                            direction_label(direction),
                            endpoint_label(assembly, end)
                        ))
                        .on_hover_text(endpoint_label(assembly, end));
                self.focus_diagnostic(&response, module.id, ModuleField::Port(port.port));
                if std::mem::take(&mut enter_port) {
                    response.request_focus();
                }
                if response.has_focus() {
                    focus = Some(response.id);
                }
                if response.gained_focus() && self.selected != Some(module.id) {
                    self.focus_module(module.id);
                    ui.ctx().request_repaint();
                }
                if response.drag_started_by(PointerButton::Primary) {
                    self.select_module(Some(module.id));
                    self.output = None;
                    self.input = None;
                    self.rejection = None;
                    self.view.connecting = Some((end, direction));
                    ui.ctx().request_repaint();
                }
                let link = match (direction, self.view.connecting) {
                    (PortDirection::Inlet, Some((from, PortDirection::Outlet))) => {
                        Some(ModuleLink { from, to: end })
                    }
                    (PortDirection::Outlet, Some((to, PortDirection::Inlet))) => {
                        Some(ModuleLink { from: end, to })
                    }
                    (PortDirection::Inlet, _) => {
                        self.output.map(|from| ModuleLink { from, to: end })
                    }
                    (PortDirection::Outlet, _) => self.input.map(|to| ModuleLink { from: end, to }),
                };
                let compatibility = link.map(|link| assembly.check_link(link));
                let selected = match direction {
                    PortDirection::Inlet => self.input == Some(end),
                    PortDirection::Outlet => self.output == Some(end),
                };
                let state = match &compatibility {
                    Some(Ok(())) => PortState::Compatible,
                    Some(Err(_)) => PortState::Invalid,
                    None if selected || self.view.connecting == Some((end, direction)) => {
                        PortState::Focused
                    }
                    None if self.selected_wire.is_some_and(|link| {
                        if direction == PortDirection::Outlet {
                            link.from == end
                        } else {
                            link.to == end
                        }
                    }) =>
                    {
                        PortState::Focused
                    }
                    None => PortState::Normal,
                };
                ui.ctx()
                    .accesskit_node_builder(response.id, |node| match compatibility {
                        Some(Ok(())) => node.set_description(match direction {
                            PortDirection::Inlet => "Compatible with the selected output",
                            PortDirection::Outlet => "Compatible with the selected input",
                        }),
                        Some(Err(error)) => {
                            node.set_description(format!("Incompatible: {}", error.message))
                        }
                        None if selected => node.set_description(match direction {
                            PortDirection::Inlet => "Selected input",
                            PortDirection::Outlet => "Selected output",
                        }),
                        None => {}
                    });
                theme.focus_outline(ui, &response, -1.0);
                draw_port(ui.painter(), p, port_kind, state, &theme);
                if response.clicked() {
                    self.select_module(Some(module.id));
                    if let Some(link) = link {
                        *edit = Some(Edit::Connect(link));
                    } else {
                        match direction {
                            PortDirection::Outlet => self.output = Some(end),
                            PortDirection::Inlet => self.input = Some(end),
                        }
                        self.rejection = None;
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
        focus
    }
}

fn graph_button(
    ui: &mut Ui,
    rect: Rect,
    label: String,
    font_size: f32,
    zoom: f32,
) -> egui::Response {
    let sense = Sense::click_and_drag();
    if zoom >= 0.75 {
        return ui.put(
            rect,
            Button::new(RichText::new(label).size(font_size))
                .truncate()
                .frame(false)
                .sense(sense),
        );
    }
    // At overview zoom, keep the hit area within its row even when the
    // minimum interface text size is taller than the row itself.
    ui.put(rect, |ui: &mut Ui| {
        let response = ui.allocate_rect(rect, sense);
        response.widget_info(|| {
            WidgetInfo::labeled(egui::accesskit::Role::Button, ui.is_enabled(), &label)
        });
        if rect.height() >= font_size + 2.0 {
            ui.painter_at(rect).text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(font_size),
                ui.visuals().text_color(),
            );
        }
        response
    })
}

fn take_delete_shortcut(ui: &Ui) -> bool {
    let Some(shortcut) = CommandId::Delete.command().shortcut else {
        return false;
    };
    ui.input_mut(|input| {
        let count = input.events.len();
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                    if *key == shortcut.logical_key && modifiers.matches_exact(shortcut.modifiers)
            )
        });
        input.events.len() != count
    })
}

fn port_point(card: Rect, direction: PortDirection, row: usize, zoom: f32) -> Pos2 {
    let x = if direction == PortDirection::Inlet {
        card.left()
    } else {
        card.right()
    };
    pos2(
        x,
        card.top() + (HEADER_HEIGHT + PORT_ROW * (row as f32 + 0.5)) * zoom,
    )
}

fn port_hit_rect(card: Rect, center: Pos2, output: bool, zoom: f32) -> Rect {
    let x = if output {
        card.center().x + 2.0
    } else {
        card.left() - 7.0
    };
    Rect::from_min_size(
        pos2(x, center.y - PORT_ROW * zoom / 2.0),
        vec2(card.width() / 2.0 + 5.0, PORT_ROW * zoom),
    )
}

fn wire_path(from: Pos2, to: Pos2) -> [Pos2; 6] {
    let mid_y = (from.y + to.y) / 2.0;
    let right = from.x + 17.0;
    let left = to.x - 17.0;
    [
        from,
        pos2(right, from.y),
        pos2(right, mid_y),
        pos2(left, mid_y),
        pos2(left, to.y),
        to,
    ]
}
