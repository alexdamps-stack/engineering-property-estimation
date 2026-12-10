use std::collections::BTreeMap;

use block_balance::{
    Block, BlockTemplate, Direction, Document, Endpoint, EnergyKind, Evaluation, Flow, FlowMedium,
    FlowSpec, Id, Quantity, Role, StageLayout, curve,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, vec2,
};

use crate::app::commands::Command;
use crate::canvas::{self, Item, MenuRequest};

const BLOCK_SIZE: Vec2 = vec2(140.0, 52.0);
const LANE_SPACING: f32 = 24.0;
const HIT_RADIUS: f32 = 7.0;

pub struct DiagramView {
    zoom: f32,
    fit: bool,
    placement: Option<Placement>,
    outlet: Option<(Endpoint, FlowMedium)>,
    expanded_stage: Option<Id>,
    reveal: bool,
}

impl Default for DiagramView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            fit: false,
            placement: None,
            outlet: None,
            expanded_stage: None,
            reveal: false,
        }
    }
}

impl DiagramView {
    pub fn place(&mut self, placement: Placement) {
        self.outlet = None;
        self.placement = Some(placement);
    }

    pub fn cancel_tool(&mut self) {
        self.placement = None;
        self.outlet = None;
    }

    pub fn reveal(&mut self, stage: Option<Id>) {
        self.cancel_tool();
        self.expanded_stage = stage;
        self.reveal = true;
    }

    pub fn fit(&mut self) {
        self.fit = true;
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.fit = false;
        self.zoom = (self.zoom * factor).clamp(0.01, 4.0);
    }
}

pub enum Placement {
    Block(Role),
    Template(BlockTemplate),
}

impl Placement {
    fn label(&self) -> &str {
        match self {
            Self::Block(role) => role.label(),
            Self::Template(template) => &template.name,
        }
    }
}

pub enum Action {
    Place(Placement, [f32; 2]),
    Connect(Endpoint, Endpoint, FlowMedium),
}

struct BlockLayout {
    rect: Rect,
    ports: Vec<(Pos2, FlowMedium, EnergyKind)>,
}

fn block_size(block: &Block) -> Vec2 {
    let longest_side = block.template.as_ref().map_or(0, |template| {
        let inlets = template
            .ports
            .iter()
            .filter(|port| port.direction == Direction::Inlet)
            .count();
        inlets.max(template.ports.len() - inlets)
    });
    vec2(
        BLOCK_SIZE.x,
        BLOCK_SIZE.y.max((longest_side + 1) as f32 * 15.0),
    )
}

impl BlockLayout {
    fn new(block: &Block) -> Self {
        let rect = Rect::from_min_size(Pos2::from(block.position), block_size(block));
        let ports = if let Some(template) = &block.template {
            let inlets = template
                .ports
                .iter()
                .filter(|port| port.direction == Direction::Inlet)
                .count();
            let totals = [inlets, template.ports.len() - inlets];
            let mut rows = [0; 2];
            template
                .ports
                .iter()
                .map(|port| {
                    let side = usize::from(port.direction == Direction::Outlet);
                    rows[side] += 1;
                    let y =
                        rect.top() + rect.height() * rows[side] as f32 / (totals[side] + 1) as f32;
                    let x = if side == 0 { rect.left() } else { rect.right() };
                    (
                        Pos2::new(x, y),
                        port.specification.medium(),
                        port.energy_kind,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        Self { rect, ports }
    }

    fn position(&self, port: Option<usize>, direction: Direction, offset: f32) -> Pos2 {
        if let Some((point, _, _)) = port.and_then(|index| self.ports.get(index)) {
            return *point;
        }
        let x = if direction == Direction::Inlet {
            self.rect.left()
        } else {
            self.rect.right()
        };
        Pos2::new(x, self.rect.center().y + offset)
    }
}

#[derive(Debug, PartialEq)]
struct Route {
    points: Vec<Pos2>,
    label_at: Pos2,
}

fn routes<'a>(
    document: &'a Document,
    stages: &StageLayout<'_>,
    blocks: &BTreeMap<Id, BlockLayout>,
) -> Vec<(&'a Flow, Route)> {
    let flows: Vec<_> = document
        .flows
        .iter()
        .filter_map(|flow| stages.endpoints(flow).map(|ends| (flow, ends)))
        .collect();
    let mut groups = BTreeMap::<_, Vec<Id>>::new();
    for (flow, [from, to]) in &flows {
        groups
            .entry((from.block, to.block))
            .or_default()
            .push(flow.id);
    }
    let mut lanes = BTreeMap::new();
    for ids in groups.values_mut() {
        ids.sort_unstable();
        for (index, &id) in ids.iter().enumerate() {
            lanes.insert(id, (index, ids.len() - 1));
        }
    }
    flows
        .into_iter()
        .filter_map(|(flow, [source, target])| {
            let from = blocks.get(&source.block)?;
            let to = blocks.get(&target.block)?;
            let (index, other_lanes) = lanes[&flow.id];
            let centered = index as f32 - other_lanes as f32 * 0.5;
            let offset = |block: &BlockLayout| {
                centered * 10.0_f32.min((block.rect.height() - 12.0) / other_lanes.max(1) as f32)
            };
            let base = generic_port_offset(flow.spec.medium());
            let start = from.position(source.port, Direction::Outlet, base + offset(from));
            let end = to.position(target.port, Direction::Inlet, base + offset(to));
            let mut midpoint = start.lerp(end, 0.5);
            let points = if end.x <= start.x {
                let clearance = 22.0 + index as f32 * 8.0;
                midpoint.y =
                    from.rect.bottom().max(to.rect.bottom()) + 32.0 + index as f32 * LANE_SPACING;
                let right = start.x + clearance;
                let left = end.x - clearance;
                vec![
                    start,
                    Pos2::new(right, start.y),
                    Pos2::new(right, midpoint.y),
                    Pos2::new(left, midpoint.y),
                    Pos2::new(left, end.y),
                    end,
                ]
            } else if other_lanes == 0 {
                curve_points(start, end).collect()
            } else {
                // Share a baseline so even links attached to different named ports have separate labels.
                midpoint.y =
                    (from.rect.center().y + to.rect.center().y) * 0.5 + centered * LANE_SPACING;
                curve_points(start, midpoint)
                    .chain(curve_points(midpoint, end).skip(1))
                    .collect()
            };
            Some((
                flow,
                Route {
                    points,
                    label_at: midpoint - vec2(0.0, 6.0),
                },
            ))
        })
        .collect()
}

fn curve_points(start: Pos2, end: Pos2) -> impl Iterator<Item = Pos2> {
    curve([start.x, start.y], [end.x, end.y])
        .into_iter()
        .map(Pos2::from)
}

pub fn draw_bfd(
    ui: &mut Ui,
    document: &mut Document,
    evaluation: &Evaluation,
    selected: &mut Option<Id>,
    view: &mut DiagramView,
) -> (egui::Response, Option<Action>, Option<MenuRequest>) {
    let mut action = None;
    let legend = |ui: &mut Ui| {
        for medium in [FlowMedium::Material, FlowMedium::Energy] {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                port_marker(
                    ui.painter(),
                    rect.center(),
                    medium,
                    ui.visuals().text_color(),
                );
                ui.weak(format!("{} port", medium.label()));
            });
        }
    };
    let narrow = ui.available_width() < 500.0;
    ui.horizontal_wrapped(|ui| {
        if ui.button(Command::Fit.label()).clicked() {
            view.fit();
        }
        for (command, factor) in [(Command::ZoomOut, 0.8), (Command::ZoomIn, 1.25)] {
            if ui.button(command.label()).clicked() {
                view.zoom_by(factor);
            }
        }
        if (view.placement.is_some() || view.outlet.is_some()) && ui.button("Cancel").clicked() {
            view.cancel_tool();
        }
        if !narrow {
            ui.separator();
            legend(ui);
        }
    });
    if narrow {
        if ui.available_width() < 190.0 {
            ui.vertical(legend);
        } else {
            ui.horizontal(legend);
        }
    }
    if let Some(placement) = &view.placement {
        ui.label(format!("Click the diagram to place {}.", placement.label()));
    } else if view.outlet.is_some() {
        ui.label("Select a compatible inlet to connect the flow.");
    } else if document.blocks.is_empty() {
        ui.label("Add process blocks, sources and sinks, or open an example.");
    }
    if (view.placement.is_some() || view.outlet.is_some())
        && canvas::keyboard_available(ui)
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        view.cancel_tool();
    }
    if view
        .outlet
        .is_some_and(|(endpoint, _)| !document.port_is_free(endpoint, Direction::Outlet))
    {
        view.outlet = None;
    }
    let viewport = ui.available_rect_before_wrap();
    if ui.rect_contains_pointer(viewport) {
        let zoom = ui.input(|input| input.zoom_delta());
        if zoom != 1.0 {
            view.zoom_by(zoom);
        }
    }
    let scroll_area = ScrollArea::both().id_salt("bfd_scroll");
    let mut moved = None;
    let content = scroll_area.show(ui, |ui| {
        let stages = StageLayout::new(document);
        let selected_stage = selected
            .and_then(|id| stages.stage_containing_item(id))
            .map(|stage| stage.id);
        view.expanded_stage = view.expanded_stage.filter(|id| Some(*id) == selected_stage);
        let stages = stages.with_expanded_stage(view.expanded_stage);
        let visible = stages.blocks();
        let blocks: BTreeMap<_, _> = visible
            .iter()
            .map(|block| (block.id, BlockLayout::new(block)))
            .collect();
        let mut bounds = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 260.0));
        for layout in blocks.values() {
            bounds.extend_with(layout.rect.max + vec2(45.0, 33.0));
        }
        let text_color = ui.visuals().text_color();
        let flows: Vec<_> = routes(document, &stages, &blocks)
            .into_iter()
            .map(|(flow, route)| {
                let label = flow_label(ui, flow, evaluation);
                let galley = ui.painter().layout_no_wrap(
                    label,
                    FontId::proportional(f32::from(engineering_desktop_style::MIN_TEXT_SIZE)),
                    text_color,
                );
                let rect = Align2::CENTER_BOTTOM.anchor_size(route.label_at, galley.size());
                bounds = bounds.union(rect.expand(HIT_RADIUS));
                for &point in &route.points {
                    bounds =
                        bounds.union(Rect::from_center_size(point, Vec2::splat(HIT_RADIUS * 2.0)));
                }
                (flow, route, rect, galley)
            })
            .collect();
        let canvas_id = ui.make_persistent_id("diagram_canvas");
        if canvas::keyboard_available(ui) && ui.memory(|mem| mem.has_focus(canvas_id)) {
            ui.input_mut(|input| {
                let modifiers = egui::Modifiers::NONE;
                if input.consume_key(modifiers, egui::Key::Home) {
                    view.fit = true;
                }
                if input.consume_key(modifiers, egui::Key::Plus)
                    || input.consume_key(modifiers, egui::Key::Equals)
                {
                    view.zoom_by(1.25);
                }
                if input.consume_key(modifiers, egui::Key::Minus) {
                    view.zoom_by(0.8);
                }
            });
        }
        if view.fit {
            let available = (viewport.size() - vec2(16.0, 16.0)).max(Vec2::splat(1.0));
            view.zoom = (available.x / bounds.width())
                .min(available.y / bounds.height())
                .min(1.0);
        }
        let zoom = view.zoom;
        let size = (bounds.size() * zoom).max(viewport.size());
        let (_, canvas_rect) = ui.allocate_space(size);
        let origin = canvas_rect.min - bounds.min.to_vec2() * zoom;
        let screen = |point: Pos2| origin + point.to_vec2() * zoom;
        let to_world = |point: Pos2| ((point - origin) / zoom).to_pos2();
        let items: Vec<_> = visible
            .iter()
            .map(|block| Item {
                id: block.id,
                name: if document.stage(block.id).is_some() {
                    format!("{} · Stage · #{}", block.name, block.id)
                } else {
                    let membership = stages
                        .stage_of(block.id)
                        .map_or_else(String::new, |stage| format!(" · Member of {}", stage.name));
                    format!(
                        "{} · {} block · #{}{membership}",
                        block.name,
                        block.role.label(),
                        block.id
                    )
                },
                point: screen(blocks[&block.id].rect.center()),
            })
            .chain(
                document
                    .stages()
                    .iter()
                    .filter(|stage| !stage.collapsed)
                    .map(|stage| {
                        let bounds = stage
                            .members
                            .iter()
                            .filter_map(|id| blocks.get(id))
                            .fold(Rect::NOTHING, |bounds, member| bounds.union(member.rect));
                        Item {
                            id: stage.id,
                            name: format!("{} · Stage · Expanded · #{}", stage.name, stage.id),
                            point: screen(bounds.center()),
                        }
                    }),
            )
            .chain(flows.iter().map(|(flow, route, _, _)| Item {
                id: flow.id,
                name: format!(
                    "{} · {} flow · #{}",
                    flow_label(ui, flow, evaluation),
                    flow.duty_kind().map_or("Material", EnergyKind::label),
                    flow.id
                ),
                point: screen(route.label_at),
            }))
            .collect();
        let traveled = canvas::navigate(ui, canvas_id, &items, selected);
        let response = ui.interact(canvas_rect, canvas_id, Sense::click());
        let requested = std::mem::take(&mut view.reveal);
        if requested {
            response.request_focus();
        }
        let painter = ui.painter().with_clip_rect(canvas_rect);
        let mut reveal = requested
            || traveled
            || ui.data(|data| {
                data.get_temp::<Option<Id>>(response.id.with("selection")) != Some(*selected)
            });
        let mut delta = Vec2::ZERO;
        if response.has_focus() && canvas::keyboard_available(ui) {
            delta = canvas::arrow_delta(ui, 8.0, 40.0);
            if selected.is_none_or(|id| !blocks.contains_key(&id) || document.stage(id).is_some()) {
                ui.scroll_with_delta(-delta * 5.0);
            }
        }
        for (flow, route, label_rect, galley) in &flows {
            let quantity = if matches!(flow.spec, FlowSpec::Material { .. }) {
                Quantity::Mass
            } else {
                Quantity::Energy
            };
            let points: Vec<_> = route.points.iter().copied().map(screen).collect();
            let color = flow_color(ui, quantity, flow.duty_kind());
            painter.add(Shape::line(
                points.clone(),
                Stroke::new(if *selected == Some(flow.id) { 4.0 } else { 2.0 }, color),
            ));
            if let Some([prior, end]) = points.last_chunk::<2>() {
                let direction = (*end - *prior).normalized();
                let cross = vec2(-direction.y, direction.x);
                painter.add(Shape::convex_polygon(
                    vec![
                        *end,
                        *end - direction * 9.0 + cross * 4.0,
                        *end - direction * 9.0 - cross * 4.0,
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            if zoom * 11.0 >= 7.0 {
                let galley = if zoom == 1.0 {
                    galley.clone()
                } else {
                    painter.layout_no_wrap(
                        flow_label(ui, flow, evaluation),
                        FontId::proportional(
                            (11.0 * zoom).max(f32::from(engineering_desktop_style::MIN_TEXT_SIZE)),
                        ),
                        text_color,
                    )
                };
                painter.galley(screen(label_rect.min), galley, text_color);
            }
        }
        if (response.clicked() || response.secondary_clicked())
            && response.interact_pointer_pos().is_some()
        {
            response.request_focus();
            let point = to_world(response.interact_pointer_pos().unwrap());
            if response.clicked()
                && let Some(placement) = view.placement.take()
            {
                action = Some(Action::Place(
                    placement,
                    [point.x.clamp(0.0, 50_000.0), point.y.clamp(0.0, 50_000.0)],
                ));
            } else {
                *selected = nearest(
                    flows
                        .iter()
                        .map(|(flow, route, label, _)| (flow.id, route, *label)),
                    point,
                );
            }
        }
        let mut pointer_menu = response
            .secondary_clicked()
            .then(|| response.interact_pointer_pos())
            .flatten();
        for block in &visible {
            let is_stage = document.stage(block.id).is_some();
            let layout = &blocks[&block.id];
            let rect = Rect::from_min_max(screen(layout.rect.min), screen(layout.rect.max));
            let control = ui.interact(
                rect,
                ui.scope_id().with(("block", block.id)),
                if is_stage {
                    Sense::click()
                } else {
                    Sense::click_and_drag()
                },
            );
            if control.secondary_clicked() {
                pointer_menu = control.interact_pointer_pos();
            }
            if control.clicked() || control.secondary_clicked() || control.dragged() {
                *selected = Some(block.id);
                response.request_focus();
            }
            let movement = if control.dragged() {
                reveal = false;
                ui.input(|input| input.pointer.delta()) / zoom
            } else if *selected == Some(block.id) {
                reveal |= delta != Vec2::ZERO;
                delta
            } else {
                Vec2::ZERO
            };
            if !is_stage && movement != Vec2::ZERO {
                moved = Some((
                    block.id,
                    [
                        (block.position[0] + movement.x).clamp(0.0, 50_000.0),
                        (block.position[1] + movement.y).clamp(0.0, 50_000.0),
                    ],
                ));
                ui.ctx().request_repaint();
            }
            let visuals = ui.visuals();
            let stroke = if *selected == Some(block.id) {
                visuals.selection.stroke
            } else {
                visuals.widgets.inactive.bg_stroke
            };
            painter.rect(
                rect,
                5.0,
                visuals.widgets.inactive.weak_bg_fill,
                stroke,
                StrokeKind::Inside,
            );
            if is_stage && zoom >= 0.2 {
                painter.rect_stroke(rect.shrink(4.0 * zoom), 3.0, stroke, StrokeKind::Inside);
            }
            let caption = if is_stage {
                Some("Stage · Collapsed".into())
            } else if let Some(stage) = stages.stage_of(block.id) {
                Some(short_label(&format!("In {}", stage.name)))
            } else {
                match &block.template {
                    Some(template) if template.name == block.name => None,
                    Some(template) => Some(short_label(&template.name)),
                    None => Some(block.role.label().to_owned()),
                }
            };
            let center = rect.center();
            if 14.0 * zoom >= 7.0 {
                painter.text(
                    center - vec2(0.0, if caption.is_some() { 8.0 } else { 0.0 }) * zoom,
                    Align2::CENTER_CENTER,
                    short_label(&block.name),
                    FontId::proportional(14.0 * zoom),
                    visuals.text_color(),
                );
            }
            if let Some(caption) = caption
                && 11.0 * zoom >= 7.0
            {
                painter.text(
                    center + vec2(0.0, 12.0) * zoom,
                    Align2::CENTER_CENTER,
                    caption,
                    FontId::proportional(
                        (11.0 * zoom).max(f32::from(engineering_desktop_style::MIN_TEXT_SIZE)),
                    ),
                    visuals.weak_text_color(),
                );
            }
            control.on_hover_text(&block.name);
        }
        if let Some(connection) = draw_ports(ui, document, &blocks, &painter, screen, view) {
            action = Some(connection);
        }
        canvas::describe(ui, &response, "Block Flow canvas", &items, *selected);
        let menu = canvas::context_menu(ui, &response, &items, selected);
        if (reveal || menu.is_some())
            && let Some(item) = items.iter().find(|item| Some(item.id) == *selected)
        {
            let target = Rect::from_center_size(item.point + delta * zoom, BLOCK_SIZE * zoom);
            ui.scroll_to_rect(target, None);
        }
        ui.data_mut(|data| data.insert_temp(response.id.with("selection"), *selected));
        let menu = pointer_menu
            .map(|anchor| MenuRequest {
                anchor,
                keyboard: false,
            })
            .or(menu);
        (response, menu)
    });
    if let Some((id, position)) = moved
        && let Some(block) = document.blocks.iter_mut().find(|block| block.id == id)
    {
        block.position = position;
    }
    let (response, menu) = content.inner;
    (response, action, menu)
}

fn port_marker(painter: &egui::Painter, center: Pos2, medium: FlowMedium, color: Color32) {
    if medium == FlowMedium::Material {
        painter.circle_filled(center, 3.2, color);
    } else {
        painter.add(Shape::convex_polygon(
            [
                vec2(0.0, -4.5),
                vec2(4.5, 0.0),
                vec2(0.0, 4.5),
                vec2(-4.5, 0.0),
            ]
            .map(|offset| center + offset)
            .to_vec(),
            color,
            Stroke::NONE,
        ));
    }
}

struct PortControl {
    endpoint: Endpoint,
    medium: FlowMedium,
    direction: Direction,
    kind: EnergyKind,
    position: Pos2,
    name: String,
}

fn port_controls(block: &Block, layout: &BlockLayout) -> Vec<PortControl> {
    if let Some(template) = &block.template {
        return template
            .ports
            .iter()
            .zip(&layout.ports)
            .enumerate()
            .map(|(index, (port, &(position, medium, kind)))| PortControl {
                endpoint: Endpoint {
                    block: block.id,
                    port: Some(index),
                },
                medium,
                direction: port.direction,
                kind,
                position,
                name: format!(
                    "{} · {} · {} {}",
                    block.name,
                    port.name,
                    medium.label().to_lowercase(),
                    port.direction.label().to_lowercase()
                ),
            })
            .collect();
    }
    let mut ports = Vec::new();
    for direction in [Direction::Inlet, Direction::Outlet] {
        if matches!(
            (block.role, direction),
            (Role::Source, Direction::Inlet) | (Role::Sink, Direction::Outlet)
        ) {
            continue;
        }
        for medium in [FlowMedium::Material, FlowMedium::Energy] {
            ports.push(PortControl {
                endpoint: Endpoint::block(block.id),
                medium,
                direction,
                kind: EnergyKind::Unspecified,
                position: layout.position(None, direction, generic_port_offset(medium)),
                name: format!(
                    "{} · {} {}",
                    block.name,
                    medium.label().to_lowercase(),
                    direction.label().to_lowercase()
                ),
            });
        }
    }
    ports
}

fn generic_port_offset(medium: FlowMedium) -> f32 {
    match medium {
        FlowMedium::Material => -8.0,
        FlowMedium::Energy => 8.0,
    }
}

fn draw_ports(
    ui: &Ui,
    document: &Document,
    blocks: &BTreeMap<Id, BlockLayout>,
    painter: &egui::Painter,
    screen: impl Fn(Pos2) -> Pos2,
    view: &mut DiagramView,
) -> Option<Action> {
    let mut action = None;
    for block in &document.blocks {
        let Some(layout) = blocks.get(&block.id) else {
            continue;
        };
        for port in port_controls(block, layout) {
            let center = screen(port.position);
            let armed = view.outlet == Some((port.endpoint, port.medium))
                && port.direction == Direction::Outlet;
            let available = view.placement.is_none()
                && match (port.direction, view.outlet) {
                    (Direction::Outlet, _) => {
                        document.port_is_free(port.endpoint, Direction::Outlet)
                    }
                    (Direction::Inlet, Some((outlet, medium))) => {
                        medium == port.medium
                            && document.can_connect_ports(outlet, port.endpoint, medium)
                    }
                    (Direction::Inlet, None) => false,
                };
            let quantity = if port.medium == FlowMedium::Material {
                Quantity::Mass
            } else {
                Quantity::Energy
            };
            port_marker(
                painter,
                center,
                port.medium,
                flow_color(ui, quantity, Some(port.kind)),
            );
            let control = ui.interact(
                Rect::from_center_size(center, Vec2::splat(12.0)),
                ui.make_persistent_id((
                    "port",
                    port.endpoint.block,
                    port.endpoint.port,
                    port.direction.label(),
                    port.medium.label(),
                )),
                if available {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            control.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, available, armed, &port.name)
            });
            if armed || control.has_focus() || (available && control.hovered()) {
                painter.circle_stroke(center, 6.5, Stroke::new(1.0, ui.visuals().text_color()));
            }
            if control.clicked() {
                if port.direction == Direction::Outlet {
                    view.outlet = (!armed).then_some((port.endpoint, port.medium));
                    ui.request_repaint();
                } else if let Some((outlet, medium)) = view.outlet.take() {
                    action = Some(Action::Connect(outlet, port.endpoint, medium));
                }
            }
            control.on_hover_text(&port.name);
        }
    }
    action
}

fn flow_label(ui: &Ui, flow: &Flow, evaluation: &Evaluation) -> String {
    let tag = flow.duty_kind().map_or("M", EnergyKind::tag);
    let units = crate::numbers::project_units(ui);
    let decimal = crate::numbers::decimal(ui);
    let values = [Quantity::Mass, Quantity::Energy]
        .into_iter()
        .filter_map(|quantity| {
            evaluation
                .rate(quantity, flow.id)
                .value()
                .map(|value| units.format_rate(quantity, value, decimal))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    if values.is_empty() {
        format!("[{tag}] {}", flow.name)
    } else {
        format!("[{tag}] {} · {values}", flow.name)
    }
}

fn short_label(text: &str) -> String {
    let mut label: String = text.chars().take(17).collect();
    if text.chars().nth(17).is_some() {
        label.push('…');
    }
    label
}

fn nearest<'a>(paths: impl Iterator<Item = (Id, &'a Route, Rect)>, pointer: Pos2) -> Option<Id> {
    paths
        .filter_map(|(id, route, label)| {
            if label.contains(pointer) {
                return Some((id, -1.0));
            }
            let distance = route
                .points
                .windows(2)
                .map(|ends| distance_to_segment(pointer, ends[0], ends[1]))
                .fold(f32::INFINITY, f32::min);
            (distance <= HIT_RADIUS).then_some((id, distance))
        })
        .min_by(|(_, first), (_, second)| first.total_cmp(second))
        .map(|(id, _)| id)
}

pub(crate) fn distance_to_segment(point: Pos2, start: Pos2, end: Pos2) -> f32 {
    let segment = end - start;
    let projection = if segment.length_sq() == 0.0 {
        start
    } else {
        start + segment * ((point - start).dot(segment) / segment.length_sq()).clamp(0.0, 1.0)
    };
    point.distance(projection)
}

pub(crate) fn flow_color(ui: &Ui, quantity: Quantity, kind: Option<EnergyKind>) -> Color32 {
    let [red, green, blue] = block_balance::flow_color(quantity, kind, ui.visuals().dark_mode);
    Color32::from_rgb(red, green, blue)
}

#[cfg(test)]
mod tests {
    use block_balance::{BlockTemplate, Endpoint, Role, TemplatePort};

    use super::*;

    fn layouts(document: &Document) -> BTreeMap<Id, BlockLayout> {
        document
            .blocks
            .iter()
            .map(|block| (block.id, BlockLayout::new(block)))
            .collect()
    }

    #[test]
    fn parallel_material_and_duty_routes_have_individual_paths_labels_and_hit_targets() {
        let mut document = Document::default();
        let a = document
            .add_block(Role::Process, "A".into(), [25.0, 100.0])
            .unwrap();
        let b = document
            .add_block(Role::Process, "B".into(), [425.0, 100.0])
            .unwrap();
        for (name, medium) in [
            ("First material", FlowMedium::Material),
            ("Second material", FlowMedium::Material),
            ("Duty", FlowMedium::Energy),
        ] {
            document
                .add_flow(a, b, name.into(), medium.empty_spec())
                .unwrap();
        }
        let paths = routes(&document, &StageLayout::new(&document), &layouts(&document));
        let labels = Align2::CENTER_BOTTOM;
        let hit_paths = || {
            paths.iter().map(|(flow, route)| {
                (
                    flow.id,
                    route,
                    labels.anchor_size(route.label_at, vec2(80.0, 12.0)),
                )
            })
        };
        for (flow, route, label) in hit_paths() {
            assert_eq!(
                nearest(hit_paths(), route.points[route.points.len() / 2]),
                Some(flow)
            );
            assert_eq!(nearest(hit_paths(), label.center()), Some(flow));
        }
        for adjacent in paths.windows(2) {
            assert_eq!(
                (adjacent[1].1.label_at.y - adjacent[0].1.label_at.y).abs(),
                LANE_SPACING
            );
        }

        let mut reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
        let loaded = routes(&reopened, &StageLayout::new(&reopened), &layouts(&reopened));
        assert_eq!(paths, loaded);
        drop(loaded);
        reopened
            .blocks
            .iter_mut()
            .find(|block| block.id == b)
            .unwrap()
            .position[1] += 60.0;
        for ((_, original), (_, moved)) in paths.iter().zip(routes(
            &reopened,
            &StageLayout::new(&reopened),
            &layouts(&reopened),
        )) {
            assert_eq!(original.points[0], moved.points[0]);
            assert_eq!(
                original.points.last().unwrap().y + 60.0,
                moved.points.last().unwrap().y
            );
            assert_eq!(original.label_at.y + 30.0, moved.label_at.y);
        }
    }

    #[test]
    fn named_return_routes_leave_the_source_and_enter_the_target_in_the_right_direction() {
        let mut document = Document::default();
        let mut template = BlockTemplate::blank();
        template.ports.push(TemplatePort::new(
            "In 2",
            Direction::Inlet,
            FlowMedium::Material,
        ));
        let left = document
            .place_template(template.clone(), [4.0, 35.0])
            .unwrap();
        template.ports.push(TemplatePort::new(
            "Out 2",
            Direction::Outlet,
            FlowMedium::Material,
        ));
        let right = document.place_template(template, [400.0, 100.0]).unwrap();
        for (outlet, inlet) in [(1, 0), (3, 2)] {
            document
                .connect_ports(
                    Endpoint {
                        block: right,
                        port: Some(outlet),
                    },
                    Endpoint {
                        block: left,
                        port: Some(inlet),
                    },
                    FlowMedium::Material,
                )
                .unwrap();
        }
        let blocks = layouts(&document);
        let paths = routes(&document, &StageLayout::new(&document), &blocks);
        for (flow, route) in &paths {
            assert_eq!(
                route.points[0],
                blocks[&right].ports[flow.from_port.unwrap()].0
            );
            assert_eq!(
                *route.points.last().unwrap(),
                blocks[&left].ports[flow.to_port.unwrap()].0
            );
            assert!(route.points[0].x < route.points[1].x);
            let [prior, end] = route.points.last_chunk::<2>().unwrap();
            assert!(prior.x < end.x && prior.y == end.y);
            assert!(route.label_at.y > blocks[&right].rect.bottom());
        }
        assert!(paths[0].1.label_at.y < paths[1].1.label_at.y);
    }
}
