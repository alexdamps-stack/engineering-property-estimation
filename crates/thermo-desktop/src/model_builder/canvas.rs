use std::collections::BTreeSet;

use eframe::egui::{
    self, Button, Event, FocusDirection, Id, Key, Modifiers, Pos2, Rect, RichText, Sense,
    TextStyle, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use flowsheet_core::PortDirection;
use flowsheet_core::units::simple_logical::module_assembly::{
    ModuleAssemblySpec, ModuleEndpoint, ModuleField, ModuleInstance, ModuleLink, ModuleMedium,
    ModulePort,
};

use super::{
    Edit, ModelBuilder, PaletteEntry, Positions, direction_label, endpoint_label, visual_kind,
};
use crate::app::commands::CommandId;
use crate::model_builder_visual::{PortKind, PortState, draw_card, draw_port, draw_wire};
use crate::symbols::Theme;

const CARD_WIDTH: f32 = 234.0;
const HEADER_HEIGHT: f32 = 36.0;
const PORT_ROW: f32 = 26.0;
const MIN_ZOOM: f32 = 0.75;
const MAX_ZOOM: f32 = 1.65;
const MAX_DRAWING_COORDINATE: f32 = 1e6;

pub(super) struct View {
    zoom: f32,
    origin: Vec2,
    center: Vec2,
    drag: Option<(u32, Pos2)>,
    focused_card: Option<(u32, Id)>,
    reveal_focus: Option<u32>,
    nudge: Option<(Id, Key, Id)>,
    nudge_generation: u64,
    pub(super) fit: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            origin: vec2(20.0, 20.0),
            center: Vec2::ZERO,
            drag: None,
            focused_card: None,
            reveal_focus: None,
            nudge: None,
            nudge_generation: 0,
            fit: true,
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
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.origin = self.center - (self.center - self.origin) * (self.zoom / old);
        self.fit = false;
    }

    pub(super) fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    }

    fn position(&self, module: &ModuleInstance, index: usize, positions: &Positions) -> Pos2 {
        self.drag
            .filter(|(id, _)| *id == module.id)
            .map_or_else(|| saved_position(module.id, index, positions), |(_, p)| p)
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
        if !ui.is_enabled() || self.view.drag.is_some() || egui::Popup::is_any_open(ui.ctx()) {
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
        let selected = card.map(|(id, _)| id).or(self.selected);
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
                self.selected = Some(next);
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
        let Some(index) = assembly.modules.iter().position(|module| module.id == id) else {
            return;
        };
        let widget = card.map_or(surface, |(_, id)| id);
        let mut position = saved_position(id, index, positions);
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
            position += direction * if modifiers.shift { 40.0 } else { 8.0 };
            moved = Some(group);
            self.view.nudge = Some((widget, key, group));
            ui.input_mut(|input| input.consume_key(modifiers, key));
            ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
        }
        if let Some(group) = moved {
            *edit = Some(Edit::Move(id, position, Some(group)));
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
            node.set_description("Use Tab and Shift+Tab to select modules");
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
            node.add_action(egui::accesskit::Action::ShowContextMenu);
        });
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme.background);
        let mut graph = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("module_graph"));
        graph.set_clip_rect(graph.clip_rect().intersect(rect));
        self.view.focused_card = None;

        if background.dragged() {
            self.view.origin += background.drag_delta();
        }
        if background.hovered() {
            let (scroll, pointer) =
                ui.input(|input| (input.smooth_scroll_delta.y, input.pointer.hover_pos()));
            if scroll != 0.0
                && let Some(pointer) = pointer
            {
                let anchor = self.view.world(rect, pointer);
                self.view.zoom_by((scroll * 0.003).exp());
                self.view.origin = pointer - rect.min - anchor.to_vec2() * self.view.zoom;
            }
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

        if std::mem::take(&mut self.view.fit) && !assembly.modules.is_empty() {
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
            let available = (rect.size() - vec2(36.0, 36.0)).max(vec2(1.0, 1.0));
            self.view.zoom = (available.x / bounds.width())
                .min(available.y / bounds.height())
                .clamp(MIN_ZOOM, 1.0);
            self.view.origin = (rect.size() - bounds.size() * self.view.zoom) / 2.0
                - bounds.min.to_vec2() * self.view.zoom;
        }
        if let Some(id) = self.module_to_reveal.take()
            && let Some((index, module)) = assembly
                .modules
                .iter()
                .enumerate()
                .find(|(_, module)| module.id == id)
        {
            let position = match edit {
                Some(Edit::Move(moved, position, Some(_))) if *moved == id => *position,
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
            }
        }
        let spacing = 32.0 * self.view.zoom;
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

        let mut centers = std::collections::BTreeMap::new();
        for (index, module) in assembly.modules.iter().enumerate() {
            let card = Rect::from_min_size(
                self.view
                    .point(rect, self.view.position(module, index, positions)),
                card_size(module) * self.view.zoom,
            );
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
        for link in &assembly.links {
            if let (Some(&from), Some(&to)) = (
                centers.get(&(link.from.module, link.from.port, true)),
                centers.get(&(link.to.module, link.to.port, false)),
            ) {
                draw_wire(
                    &painter,
                    &wire_path(route_bounds.clamp(from), route_bounds.clamp(to)),
                    port_kind(link.from.port),
                    false,
                    &theme,
                );
            }
        }
        if let Some(from) = self.output
            && let Some(&start) = centers.get(&(from.module, from.port, true))
            && let Some(pointer) = ui
                .input(|input| input.pointer.hover_pos())
                .filter(|p| rect.contains(*p))
        {
            draw_wire(
                &painter,
                &wire_path(route_bounds.clamp(start), pointer),
                port_kind(from.port),
                false,
                &theme,
            );
        }
        for (index, module) in assembly.modules.iter().enumerate() {
            let position = self.view.position(module, index, positions);
            let card = Rect::from_min_size(
                self.view.point(rect, position),
                card_size(module) * self.view.zoom,
            );
            if card.intersects(rect) {
                if pointer_menu.is_some_and(|point| card.contains(point)) {
                    self.selected = Some(module.id);
                }
                let focus = graph
                    .push_id(module.id, |ui| {
                        self.card(ui, assembly, module, position, card, edit)
                    })
                    .inner;
                if let Some(focus) = focus
                    && let Some(response) = ui.ctx().read_response(focus)
                    && crate::canvas::context_menu_requested(ui, &response)
                {
                    self.selected = Some(module.id);
                    menu_anchor = Some((rect.clamp(card.center()), true));
                }
                if let Some(focus) = focus
                    && ui.is_enabled()
                    && self.view.drag.is_none()
                    && !egui::Popup::is_any_open(ui.ctx())
                    && take_delete_shortcut(ui)
                {
                    self.request_delete(assembly, module.id, focus, edit);
                }
            }
        }
        if let Some(module) = self.selected.and_then(|id| super::instance(assembly, id)) {
            let status = background.id.with("selection");
            ui.ctx().accesskit_node_builder(status, |node| {
                node.set_role(egui::accesskit::Role::Status);
                node.set_label(format!("Selected {}", module.name));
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
            && (self.output.is_some() || self.input.is_some() || self.rejection.is_some())
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.output = None;
            self.input = None;
            self.rejection = None;
        }
    }

    fn card(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        module: &ModuleInstance,
        position: Pos2,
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
            self.selected == Some(module.id),
            focused,
            &theme,
        );
        let kind = visual_kind(module.kind);
        let response = ui
            .put(
                header,
                Button::new(
                    RichText::new(format!("{} {}", kind.glyph(), module.name))
                        .size((14.0 * zoom).max(min_text_size)),
                )
                .truncate()
                .frame(false)
                .sense(Sense::click_and_drag()),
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
        if (response.has_focus() || response.clicked() || response.drag_started())
            && self.selected != Some(module.id)
        {
            self.selected = Some(module.id);
            ui.ctx().request_repaint();
        }
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_selected(self.selected == Some(module.id));
            node.set_description("Press Enter to focus the first port");
        });
        let mut enter_port = response.has_focus()
            && ui.is_enabled()
            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        let mut focus = response.has_focus().then_some(response.id);
        theme.focus_outline(ui, &response, -1.0);
        if response.dragged() {
            let delta = response.drag_delta() / zoom;
            let p = self
                .view
                .drag
                .filter(|(id, _)| *id == module.id)
                .map_or(position, |(_, p)| p);
            self.view.drag = Some((module.id, p + delta));
        }
        if response.drag_stopped()
            && let Some((_, p)) = self.view.drag.take()
        {
            *edit = Some(Edit::Move(module.id, p, None));
        }
        if self.view.drag.is_some_and(|(id, _)| id == module.id)
            && !ui.input(|input| input.pointer.any_down())
        {
            self.view.drag = None;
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
                let width = card.width() / 2.0 + 5.0;
                let x = if direction == PortDirection::Inlet {
                    card.left() - 7.0
                } else {
                    card.center().x + 2.0
                };
                let rect = Rect::from_min_size(
                    pos2(x, p.y - PORT_ROW * zoom / 2.0),
                    vec2(width, PORT_ROW * zoom),
                );
                let response = ui
                    .put(
                        rect,
                        Button::new(RichText::new(label).size((12.0 * zoom).max(min_text_size)))
                            .truncate()
                            .frame(false),
                    )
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
                let link = match direction {
                    PortDirection::Inlet => self.output.map(|from| ModuleLink { from, to: end }),
                    PortDirection::Outlet => self.input.map(|to| ModuleLink { from: end, to }),
                };
                let compatibility = link.map(|link| assembly.check_link(link));
                let state = match &compatibility {
                    Some(Ok(())) => PortState::Compatible,
                    Some(Err(_)) => PortState::Invalid,
                    None if self.output == Some(end) => PortState::Focused,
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
                        None if self.output == Some(end) => node.set_description("Selected output"),
                        None => {}
                    });
                theme.focus_outline(ui, &response, -1.0);
                draw_port(ui.painter(), p, port_kind, state, &theme);
                if response.clicked() {
                    self.selected = Some(module.id);
                    match direction {
                        PortDirection::Outlet => self.output = Some(end),
                        PortDirection::Inlet => {
                            self.input = Some(end);
                            if let Some(from) = self.output {
                                *edit = Some(Edit::Connect(ModuleLink { from, to: end }));
                            }
                        }
                    }
                    self.rejection = None;
                }
            }
        }
        focus
    }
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
