use eframe::egui::{
    self, Button, FontId, Key, Pos2, Rect, RichText, Sense, Ui, UiBuilder, Vec2, pos2, vec2,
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
const MAX_DRAWING_COORDINATE: f32 = 1e6;

pub(super) struct View {
    zoom: f32,
    origin: Vec2,
    center: Vec2,
    drag: Option<(u32, Pos2)>,
    pub(super) fit: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            origin: vec2(20.0, 20.0),
            center: Vec2::ZERO,
            drag: None,
            fit: true,
        }
    }
}

impl View {
    pub(super) fn zoom(&self) -> f32 {
        self.zoom
    }

    pub(super) fn set_zoom(&mut self, zoom: f32) {
        let old = self.zoom;
        self.zoom = zoom.clamp(0.35, 1.65);
        self.origin = self.center - (self.center - self.origin) * (self.zoom / old);
        self.fit = false;
    }

    pub(super) fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.35, 1.65);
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

impl ModelBuilder {
    pub(super) fn canvas(
        &mut self,
        ui: &mut Ui,
        assembly: &ModuleAssemblySpec,
        positions: &Positions,
        edit: &mut Option<Edit>,
    ) {
        let theme = Theme::for_ui(ui);
        let (rect, background) =
            ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.view.center = rect.size() / 2.0;
        ui.ctx().accesskit_node_builder(background.id, |node| {
            node.set_label("Module graph");
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
            node.add_action(egui::accesskit::Action::ShowContextMenu);
        });
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme.background);
        let mut graph = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("module_graph"));
        graph.set_clip_rect(graph.clip_rect().intersect(rect));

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
                .clamp(0.35, 1.0);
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
            let position = self.view.position(module, index, positions);
            let top_left = self.view.point(rect, position);
            let card = Rect::from_min_size(top_left, card_size(module) * self.view.zoom);
            if !rect.contains_rect(card) {
                self.view.origin = rect.size() / 2.0
                    - (position.to_vec2() + card_size(module) / 2.0) * self.view.zoom;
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
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Place a module or load the starter heater",
                FontId::proportional(14.0),
                theme.line,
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
                    && ui.is_enabled()
                    && self.view.drag.is_none()
                    && !egui::Popup::is_any_open(ui.ctx())
                    && take_delete_shortcut(ui)
                {
                    self.request_delete(assembly, module.id, focus, edit);
                }
            }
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
                        .size((14.0 * zoom).max(9.0)),
                )
                .truncate()
                .frame(false)
                .sense(Sense::click_and_drag()),
            )
            .accessible_name(format!("Select {}", module.name));
        self.focus_diagnostic(&response, module.id, ModuleField::Module);
        let mut focus = response.has_focus().then_some(response.id);
        theme.focus_outline(ui, &response, -1.0);
        if response.clicked() || response.drag_started() {
            self.selected = Some(module.id);
        }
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
            *edit = Some(Edit::Move(module.id, p));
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
                        Button::new(RichText::new(label).size((12.0 * zoom).max(8.0)))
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
                if response.has_focus() {
                    focus = Some(response.id);
                }
                let state = match (direction, self.output) {
                    (_, _) if response.has_focus() || self.output == Some(end) => {
                        PortState::Focused
                    }
                    (PortDirection::Inlet, Some(from)) => {
                        if assembly.check_link(ModuleLink { from, to: end }).is_ok() {
                            PortState::Compatible
                        } else {
                            PortState::Invalid
                        }
                    }
                    _ => PortState::Normal,
                };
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
