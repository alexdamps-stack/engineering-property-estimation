use std::collections::BTreeMap;

use block_balance::{
    Block, Direction, Document, EnergyKind, Evaluation, FlowMedium, FlowSpec, Id, Quantity, curve,
};
use eframe::egui::{
    Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    vec2,
};

const BLOCK_SIZE: Vec2 = vec2(140.0, 52.0);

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
    fn new(block: &Block, origin: Pos2) -> Self {
        let rect = Rect::from_min_size(origin + Vec2::from(block.position), block_size(block));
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

    fn position(&self, port: Option<usize>, direction: Direction) -> [f32; 2] {
        if let Some((point, _, _)) = port.and_then(|index| self.ports.get(index)) {
            return [point.x, point.y];
        }
        let x = if direction == Direction::Inlet {
            self.rect.left()
        } else {
            self.rect.right()
        };
        [x, self.rect.center().y]
    }
}

pub fn draw_bfd(
    ui: &mut Ui,
    document: &mut Document,
    evaluation: &Evaluation,
    selected: &mut Option<Id>,
) {
    if document.blocks.is_empty() {
        ui.heading("Block Flow");
        ui.label("Add process blocks, sources and sinks, or open an example.");
        return;
    }
    ScrollArea::both().id_salt("bfd_scroll").show(ui, |ui| {
        let size = document
            .blocks
            .iter()
            .fold(ui.available_size(), |size, block| {
                size.max(Vec2::from(block.position) + block_size(block) + vec2(45.0, 33.0))
            })
            .max(vec2(300.0, 260.0));
        let (response, painter) = ui.allocate_painter(size, Sense::click());
        let origin = response.rect.min;
        let blocks: BTreeMap<_, _> = document
            .blocks
            .iter()
            .map(|block| (block.id, BlockLayout::new(block, origin)))
            .collect();
        let mut flows = Vec::new();
        for flow in &document.flows {
            let Some(from) = blocks.get(&flow.from) else {
                continue;
            };
            let Some(to) = blocks.get(&flow.to) else {
                continue;
            };
            let quantity = if matches!(flow.spec, FlowSpec::Material { .. }) {
                Quantity::Mass
            } else {
                Quantity::Energy
            };
            let start = from.position(flow.from_port, Direction::Outlet);
            let end = to.position(flow.to_port, Direction::Inlet);
            let points = polyline(&curve(start, end), Pos2::ZERO);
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
            let mass_rate = label_rate(evaluation, Quantity::Mass, flow.id);
            let energy_rate = label_rate(evaluation, Quantity::Energy, flow.id);
            let values = [mass_rate, energy_rate]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let label = if values.is_empty() {
                flow.name.clone()
            } else {
                format!("{} · {values}", flow.name)
            };
            painter.text(
                points[points.len() / 2] - vec2(0.0, 6.0),
                Align2::CENTER_BOTTOM,
                label,
                FontId::proportional(11.0),
                ui.visuals().text_color(),
            );
            flows.push((flow.id, points, 7.0));
        }
        if response.clicked() {
            *selected = response
                .interact_pointer_pos()
                .and_then(|point| nearest(&flows, point));
        }
        for block in &mut document.blocks {
            let layout = &blocks[&block.id];
            let rect = layout.rect;
            let control = ui.interact(
                rect,
                ui.scope_id().with(("block", block.id)),
                Sense::click_and_drag(),
            );
            if control.clicked() || control.dragged() {
                *selected = Some(block.id);
            }
            if control.dragged() {
                let delta = ui.input(|input| input.pointer.delta());
                block.position[0] = (block.position[0] + delta.x).clamp(0.0, 50_000.0);
                block.position[1] = (block.position[1] + delta.y).clamp(0.0, 50_000.0);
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
            let caption = match &block.template {
                Some(template) if template.name == block.name => None,
                Some(template) => Some(short_label(&template.name)),
                None => Some(block.role.label().to_owned()),
            };
            let center = rect.center();
            painter.text(
                center - vec2(0.0, if caption.is_some() { 8.0 } else { 0.0 }),
                Align2::CENTER_CENTER,
                short_label(&block.name),
                FontId::proportional(14.0),
                visuals.text_color(),
            );
            if let Some(caption) = caption {
                painter.text(
                    center + vec2(0.0, 12.0),
                    Align2::CENTER_CENTER,
                    caption,
                    FontId::proportional(11.0),
                    visuals.weak_text_color(),
                );
            }
            for &(position, medium, kind) in &layout.ports {
                let quantity = if medium == FlowMedium::Material {
                    Quantity::Mass
                } else {
                    Quantity::Energy
                };
                painter.circle_filled(position, 3.2, flow_color(ui, quantity, Some(kind)));
            }
            control.on_hover_text(&block.name);
        }
    });
}

fn label_rate(evaluation: &Evaluation, quantity: Quantity, id: Id) -> Option<String> {
    evaluation
        .rate(quantity, id)
        .value()
        .map(|value| format!("{:.3} {}", quantity.to_display(value), quantity.unit()))
}

fn short_label(text: &str) -> String {
    let mut label: String = text.chars().take(17).collect();
    if text.chars().nth(17).is_some() {
        label.push('…');
    }
    label
}

fn polyline(points: &[[f32; 2]], origin: Pos2) -> Vec<Pos2> {
    points.iter().map(|&[x, y]| origin + vec2(x, y)).collect()
}

fn nearest(paths: &[(Id, Vec<Pos2>, f32)], pointer: Pos2) -> Option<Id> {
    paths
        .iter()
        .filter_map(|(id, points, radius)| {
            let distance = points
                .windows(2)
                .map(|ends| distance_to_segment(pointer, ends[0], ends[1]))
                .fold(f32::INFINITY, f32::min);
            (distance <= *radius).then_some((*id, distance))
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
