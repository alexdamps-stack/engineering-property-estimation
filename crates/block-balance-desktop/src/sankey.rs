use block_balance::{
    Chart, ChartBlock, EnergyKind, Id, Quantity, Ribbon, SankeyAppearance, SankeyColor,
};
use eframe::egui::{
    self, CursorIcon, FontId, Key, Label, Modifiers, Painter, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::app::commands::Command;
use crate::canvas::{self, Item};
use crate::diagram::distance_to_segment;
use crate::sankey_appearance::{Editor, color};

#[derive(Default)]
pub struct SankeyView {
    quantity: Option<Quantity>,
    camera: Option<Camera>,
    show_returns: bool,
    reveal: bool,
    zoom_request: Option<f32>,
    hide_stage_details: bool,
    focus_canvas: bool,
    appearance_editor: Editor,
}

pub enum Action {
    Export(egui::Id),
    OpenBlockFlow,
    OpenBalances,
}

fn zoom_button(ui: &mut Ui, symbol: &str, name: &str) -> Response {
    let response = ui.button(symbol).on_hover_text(name);
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    response
}

impl SankeyView {
    pub fn document_changed(&mut self) {
        self.camera = None;
    }

    pub fn dialog_open(&self) -> bool {
        self.appearance_editor.open
    }

    pub fn fit(&mut self) {
        self.camera = None;
        self.zoom_request = None;
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_request = Some(self.zoom_request.unwrap_or(1.0) * factor);
    }

    pub fn open_appearance(&mut self, opener: Option<egui::Id>) {
        self.appearance_editor.open_from(opener);
    }

    pub fn toggle_returns(&mut self) {
        self.show_returns = !self.show_returns;
    }

    pub fn show_returns(&self) -> bool {
        self.show_returns
    }

    pub fn stage_details_visible(&self) -> bool {
        !self.hide_stage_details
    }

    pub fn focus_canvas(&mut self) {
        self.focus_canvas = true;
    }

    #[cfg(test)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        chart: &Chart,
        selected: &mut Option<Id>,
        appearance: &mut SankeyAppearance,
    ) -> Option<Action> {
        self.show_with_stage(ui, chart, selected, appearance, false, false)
            .0
    }

    pub fn show_with_stage(
        &mut self,
        ui: &mut Ui,
        chart: &Chart,
        selected: &mut Option<Id>,
        appearance: &mut SankeyAppearance,
        stage_selected: bool,
        stage_on_side: bool,
    ) -> (Option<Action>, Option<f32>) {
        if self.quantity != Some(chart.quantity) {
            self.quantity = Some(chart.quantity);
            self.camera = None;
            self.reveal = false;
        }
        let compact = ui.available_height() < 200.0;
        let mut export = None;
        let mut open_balances = false;
        ui.horizontal_wrapped(|ui| {
            if !compact {
                ui.label(format!("{} · {}", chart.unit(), chart.status.label()));
                ui.separator();
            }
            ui.add_enabled_ui(!chart.blocks.is_empty(), |ui| {
                if ui
                    .button(Command::Fit.label())
                    .on_hover_text("Fit the diagram to the canvas")
                    .clicked()
                {
                    self.fit();
                }
                if zoom_button(ui, "−", Command::ZoomOut.label()).clicked() {
                    self.zoom_by(0.8);
                }
                if zoom_button(ui, "+", Command::ZoomIn.label()).clicked() {
                    self.zoom_by(1.25);
                }
                if chart.ribbons.iter().any(|ribbon| ribbon.is_return) {
                    ui.toggle_value(&mut self.show_returns, Command::Returns.label())
                        .on_hover_text("Highlight ribbons routed back to an earlier column");
                }
                self.choose_item(ui, chart, selected);
            });
            ui.separator();
            if stage_selected {
                let mut visible = self.stage_details_visible();
                let toggle = ui.toggle_value(&mut visible, "Stage details");
                if toggle.changed() {
                    self.hide_stage_details = !visible;
                    toggle.request_focus();
                    ui.request_repaint();
                }
            }
            if compact {
                let menu = ui.menu_button("Chart options", |ui| {
                    ui.label(format!("{} · {}", chart.unit(), chart.status.label()));
                    if let Some(reason) = chart.export_blocker() {
                        ui.label(reason);
                        if ui.link("Open Balances").clicked() {
                            open_balances = true;
                            ui.close();
                        }
                    }
                    energy_legend(ui, chart);
                    ui.separator();
                    let appearance = ui.button(Command::SankeyAppearance.label());
                    let export = export_button(ui, chart, true);
                    if appearance.clicked() {
                        ui.close();
                    }
                    (appearance.clicked(), export.clicked())
                });
                if let Some((appearance, svg)) = menu.inner {
                    if appearance {
                        self.open_appearance(Some(menu.response.id));
                    }
                    export = svg.then_some(menu.response.id);
                }
            } else {
                let appearance = ui.button(Command::SankeyAppearance.label());
                if appearance.clicked() {
                    self.open_appearance(Some(appearance.id));
                }
                let svg = export_button(ui, chart, false);
                export = svg.clicked().then_some(svg.id);
            }
        });
        let previous_spacing = appearance.spacing;
        if self.appearance_editor.show(ui, appearance) {
            if previous_spacing != appearance.spacing {
                self.camera = None;
            }
            ui.ctx().request_repaint();
        }
        if chart.blocks.is_empty() && !stage_selected {
            ui.label(chart.export_blocker().unwrap_or("No flows to plot."));
            let action = if ui.link("Open Block Flow").clicked() {
                Some(Action::OpenBlockFlow)
            } else if ui.link("Open Balances").clicked() {
                Some(Action::OpenBalances)
            } else {
                None
            };
            return (action, None);
        }
        if !compact {
            open_balances = chart.export_blocker().is_some_and(|reason| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(reason);
                    ui.link("Open Balances").clicked()
                })
                .inner
            });
            energy_legend(ui, chart);
        }
        let available = ui
            .available_height()
            .min(ui.clip_rect().bottom() - ui.next_widget_position().y)
            .max(0.0);
        let bottom_stage = stage_selected && !stage_on_side;
        let stage_height =
            (bottom_stage && self.stage_details_visible()).then(|| (available * 0.42).min(180.0));
        let summary_height: f32 =
            if bottom_stage || (stage_selected && !self.stage_details_visible()) {
                0.0
            } else if chart.quantity == Quantity::Mass {
                69.0
            } else {
                114.0
            };
        let reserved = stage_height.unwrap_or(0.0) + summary_height.min(available * 0.46);
        let spacing = ui.spacing().item_spacing.y * 2.0 + 1.0;
        let canvas_height = (available - reserved - spacing).max(24.0);
        let zoom = self.zoom_request.take().unwrap_or(1.0);
        self.canvas(ui, chart, selected, zoom, canvas_height);
        let open_block_flow = summary_height > 0.0 && {
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("sankey_details")
                .show(ui, |ui| self.details(ui, chart, selected))
                .inner
        };
        let action = if open_balances {
            Some(Action::OpenBalances)
        } else if open_block_flow {
            Some(Action::OpenBlockFlow)
        } else {
            export.map(Action::Export)
        };
        (action, stage_height)
    }

    fn choose_item(&mut self, ui: &mut Ui, chart: &Chart, selected: &mut Option<Id>) {
        ui.menu_button("Find in Sankey", |ui| {
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    if ui.button("Clear selection").clicked() {
                        *selected = None;
                        ui.close();
                    }
                    for (title, items) in [
                        (
                            "Blocks",
                            chart
                                .blocks
                                .iter()
                                .map(|block| {
                                    (
                                        block.id,
                                        format!(
                                            "{} · #{} · {}{}",
                                            block.caption(),
                                            block.id,
                                            block_summary(chart, block),
                                            plotted_summary(chart, block)
                                                .map_or_else(String::new, |summary| format!(
                                                    " · {summary}"
                                                ))
                                        ),
                                    )
                                })
                                .collect::<Vec<_>>(),
                        ),
                        (
                            "Flows",
                            chart
                                .ribbons
                                .iter()
                                .map(|ribbon| {
                                    (
                                        ribbon.id,
                                        format!(
                                            "{} · #{} · {}",
                                            ribbon.name,
                                            ribbon.id,
                                            chart.format_rate(ribbon.value)
                                        ),
                                    )
                                })
                                .collect(),
                        ),
                    ] {
                        ui.separator();
                        ui.strong(title);
                        for (id, name) in items {
                            if ui.selectable_label(*selected == Some(id), name).clicked() {
                                *selected = Some(id);
                                self.reveal = true;
                                ui.close();
                            }
                        }
                    }
                });
        });
    }

    fn canvas(
        &mut self,
        ui: &mut Ui,
        chart: &Chart,
        selected: &mut Option<Id>,
        zoom: f32,
        height: f32,
    ) {
        let size = vec2(ui.available_width(), height);
        let canvas_id = ui.make_persistent_id("sankey_canvas");
        let (_, canvas) = ui.allocate_space(size);
        let mut items: Vec<_> = chart
            .blocks
            .iter()
            .map(|block| Item {
                id: block.id,
                name: format!(
                    "{} · {} · #{}{}",
                    block.name,
                    block.kind(),
                    block.id,
                    block
                        .stage_name
                        .as_ref()
                        .map_or_else(String::new, |stage| format!(" · Member of {stage}"))
                ),
                point: block_center(block),
            })
            .chain(chart.ribbons.iter().map(|ribbon| {
                let kind = if chart.quantity == Quantity::Energy {
                    ribbon.energy_label()
                } else {
                    "Material"
                };
                Item {
                    id: ribbon.id,
                    name: format!(
                        "{} · {kind} flow · #{} · {}",
                        ribbon.name,
                        ribbon.id,
                        chart.format_rate(ribbon.value)
                    ),
                    point: ribbon_center(ribbon),
                }
            }))
            .collect();
        if !self.dialog_open() {
            self.reveal |= canvas::navigate(ui, canvas_id, &items, selected);
        }
        let response = ui.interact(canvas, canvas_id, Sense::click_and_drag());
        if std::mem::take(&mut self.focus_canvas) {
            response.request_focus();
        }
        let painter = ui.painter().with_clip_rect(canvas);
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(chart.width, chart.height));
        let fit = Camera::fit(canvas, bounds);
        let mut zoom = zoom;
        let mut keyboard_pan = Vec2::ZERO;
        let keyboard =
            response.has_focus() && !self.dialog_open() && canvas::keyboard_available(ui);
        if keyboard {
            keyboard_pan = -canvas::arrow_delta(ui, 36.0, 144.0);
            ui.input_mut(|input| {
                if input.consume_key(Modifiers::NONE, Key::Home) {
                    self.camera = None;
                }
                if input.consume_key(Modifiers::NONE, Key::Plus)
                    || input.consume_key(Modifiers::NONE, Key::Equals)
                {
                    zoom *= 1.25;
                }
                if input.consume_key(Modifiers::NONE, Key::Minus) {
                    zoom *= 0.8;
                }
            });
        }
        let mut camera = self.camera.unwrap_or(fit);
        let (wheel_zoom, scroll) = if response.hovered() {
            ui.input(|input| (input.zoom_delta(), input.smooth_scroll_delta))
        } else {
            (1.0, Vec2::ZERO)
        };
        let pan = keyboard_pan
            + response.drag_delta()
            + if wheel_zoom == 1.0 {
                scroll
            } else {
                Vec2::ZERO
            };
        let scale = zoom * wheel_zoom;
        if pan != Vec2::ZERO || scale != 1.0 {
            let anchor = if wheel_zoom != 1.0 {
                response.hover_pos().unwrap_or(canvas.center())
            } else {
                canvas.center()
            };
            camera.zoom_at(canvas, anchor, scale, fit.zoom * 0.35);
            camera.center = bounds.clamp(camera.center - pan / camera.zoom);
            self.camera = Some(camera);
        }
        if std::mem::take(&mut self.reveal)
            && let Some(item) = items.iter().find(|item| Some(item.id) == *selected)
            && !canvas
                .shrink(16.0)
                .contains(camera.to_screen(canvas, item.point))
        {
            camera.center = item.point;
            self.camera = Some(camera);
        }

        draw(
            ui,
            &response,
            &painter,
            chart,
            camera,
            selected,
            self.show_returns,
        );
        for item in &mut items {
            item.point = camera.to_screen(canvas, item.point);
        }
        canvas::describe(ui, &response, "Sankey canvas", &items, *selected);
    }

    pub fn details(&mut self, ui: &mut Ui, chart: &Chart, selected: &mut Option<Id>) -> bool {
        let Some(id) = *selected else {
            ui.weak("Select a block or flow. Tab moves between items. Arrow keys pan, + and − zoom, and Home fits the chart.");
            return false;
        };
        let mut open_block_flow = false;
        if let Some(ribbon) = chart.ribbons.iter().find(|ribbon| ribbon.id == id) {
            detail_title(
                ui,
                &ribbon.name,
                &chart.format_rate(ribbon.value),
                (chart.quantity == Quantity::Energy).then(|| ribbon.energy_label()),
            );
            let is_energy = chart.quantity == Quantity::Energy;
            let [from, to] = ribbon.flow_endpoints();
            ui.horizontal_wrapped(|ui| {
                if is_energy {
                    ui.weak(if ribbon.original_endpoints.is_some() {
                        "Diagram endpoints"
                    } else if ribbon.energy_kind.is_none() {
                        "Material direction"
                    } else {
                        "Duty direction"
                    });
                }
                for (id, lead) in [(from, None), (to, Some("to"))] {
                    if let Some(lead) = lead {
                        ui.weak(lead);
                    }
                    if ui.link(block_name(chart, id)).clicked() {
                        *selected = Some(id);
                        self.reveal = true;
                    }
                }
                ui.separator();
                open_block_flow = ui.link("Open in Block Flow").clicked();
            });
            if is_energy {
                ui.label(format!(
                    "Plotted direction: {} to {}",
                    block_name(chart, ribbon.from),
                    block_name(chart, ribbon.to)
                ));
                if let Some(reference) = material_reference(chart, ribbon) {
                    ui.label(format!("Material energy reference: {reference}"));
                }
            }
            if let Some([source, target]) = &ribbon.original_endpoints {
                let direction = if !is_energy || ribbon.energy_kind.is_none() {
                    "Material direction"
                } else {
                    "Duty direction"
                };
                ui.label(format!("{direction}: {source} to {target}"));
            }
        } else if let Some(block) = chart.blocks.iter().find(|block| block.id == id) {
            let connected = || chart.ribbons.iter().filter(|r| r.from == id || r.to == id);
            ui.strong(block.caption());
            ui.label(block_summary(chart, block));
            if let Some(summary) = plotted_summary(chart, block) {
                ui.label(summary);
            }
            ui.horizontal(|ui| {
                ui.menu_button("Connected flows", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for ribbon in connected() {
                                let direction = if ribbon.to == id { "In" } else { "Out" };
                                let label = format!(
                                    "{} · {} · {}",
                                    direction,
                                    ribbon.name,
                                    chart.format_rate(ribbon.value)
                                );
                                if ui.button(label).clicked() {
                                    *selected = Some(ribbon.id);
                                    self.reveal = true;
                                    ui.close();
                                }
                            }
                        });
                });
                open_block_flow = ui.link("Open in Block Flow").clicked();
            });
        } else {
            ui.weak("The selected item has no visible ribbon in this view.");
            open_block_flow = ui.link("Open in Block Flow").clicked();
        }
        open_block_flow
    }
}

fn export_button(ui: &mut Ui, chart: &Chart, menu: bool) -> Response {
    engineering_desktop_style::commands::command_button(
        ui,
        Command::ExportSvg.label(),
        None,
        crate::app::commands::svg_disabled(chart),
        menu,
        false,
    )
}

fn energy_legend(ui: &mut Ui, chart: &Chart) {
    let appearance = chart.appearance();
    if chart.quantity == Quantity::Energy && appearance.show_legend {
        ui.horizontal_wrapped(|ui| {
            for kind in chart.energy_kinds() {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(
                        rect.shrink2(vec2(0.0, 3.0)),
                        2.0,
                        color(
                            appearance,
                            SankeyColor::for_ribbon(chart.quantity, kind),
                            ui.visuals().dark_mode,
                        ),
                    );
                    ui.label(EnergyKind::legend_entry(kind));
                });
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Camera {
    center: Pos2,
    zoom: f32,
}

impl Camera {
    fn fit(canvas: Rect, bounds: Rect) -> Self {
        let available = (canvas.size() - vec2(20.0, 20.0)).max(Vec2::splat(1.0));
        Self {
            center: bounds.center(),
            zoom: (available.x / bounds.width())
                .min(available.y / bounds.height())
                .min(1.15),
        }
    }

    fn to_screen(self, canvas: Rect, world: Pos2) -> Pos2 {
        canvas.center() + (world - self.center) * self.zoom
    }

    fn zoom_at(&mut self, canvas: Rect, anchor: Pos2, factor: f32, minimum: f32) {
        let offset = anchor - canvas.center();
        let old_zoom = self.zoom;
        self.zoom = (old_zoom * factor).clamp(minimum, 4.0);
        self.center += offset / old_zoom - offset / self.zoom;
    }
}

fn draw(
    ui: &Ui,
    response: &Response,
    painter: &Painter,
    chart: &Chart,
    camera: Camera,
    selected: &mut Option<Id>,
    show_returns: bool,
) {
    let canvas = response.rect;
    let visuals = ui.visuals();
    let appearance = chart.appearance();
    let paint = |target| color(appearance, target, visuals.dark_mode);
    let background = paint(SankeyColor::Background);
    let text_color = paint(SankeyColor::Text);
    let block_color = paint(SankeyColor::Blocks);
    painter.rect(
        canvas,
        5.0,
        background,
        visuals.widgets.noninteractive.bg_stroke,
        StrokeKind::Inside,
    );
    let screen = |point: [f32; 2]| camera.to_screen(canvas, pos2(point[0], point[1]));
    let label_size = f32::from(appearance.effective_label_size()) * camera.zoom;
    let font = FontId::proportional(
        label_size.clamp(f32::from(engineering_desktop_style::MIN_TEXT_SIZE), 26.0),
    );
    let nodes: Vec<_> = chart
        .blocks
        .iter()
        .map(|block| {
            let rect = Rect::from_min_size(
                screen([block.x, block.y]),
                vec2(block.width, block.height) * camera.zoom,
            );
            let label = block
                .label
                .as_ref()
                .filter(|_| label_size >= 7.0)
                .map(|label| {
                    let galley =
                        painter.layout_no_wrap(label.text.clone(), font.clone(), text_color);
                    (galley, screen(label.position))
                });
            (block, rect, label)
        })
        .collect();

    let pointer = if response.clicked() {
        response.interact_pointer_pos()
    } else {
        response.hover_pos()
    };
    let hover = pointer.filter(|_| !response.dragged()).and_then(|pointer| {
        nodes
            .iter()
            .find_map(|(block, rect, label)| {
                (rect.expand(4.0).contains(pointer)
                    || label.as_ref().is_some_and(|(label, at)| {
                        Rect::from_min_size(*at, label.size()).contains(pointer)
                    }))
                .then_some(block.id)
            })
            .or_else(|| {
                chart
                    .ribbons
                    .iter()
                    .filter_map(|ribbon| {
                        let distance = ribbon
                            .points
                            .windows(2)
                            .map(|ends| {
                                distance_to_segment(pointer, screen(ends[0]), screen(ends[1]))
                            })
                            .fold(f32::INFINITY, f32::min);
                        (distance <= (ribbon.width * camera.zoom * 0.5).max(5.0))
                            .then_some((ribbon.id, distance))
                    })
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(id, _)| id)
            })
    });
    if response.clicked() && response.interact_pointer_pos().is_some() {
        response.request_focus();
        *selected = hover;
    }
    let focus = [*selected, hover];
    let active = focus.into_iter().any(|id| {
        id.is_some_and(|id| {
            chart.blocks.iter().any(|block| block.id == id)
                || chart.ribbons.iter().any(|ribbon| ribbon.id == id)
        })
    });
    let mut highlighted = Vec::new();
    let mut selection_guide = Vec::new();
    let base_opacity = appearance.ribbon_opacity();
    for ribbon in &chart.ribbons {
        let related = focus
            .into_iter()
            .flatten()
            .any(|id| matches_ribbon(ribbon, id));
        let color = paint(SankeyColor::for_ribbon(chart.quantity, ribbon.energy_kind));
        let opacity = if related || (show_returns && ribbon.is_return) {
            base_opacity.max(0.9)
        } else if active || show_returns {
            base_opacity * 0.32
        } else {
            base_opacity
        };
        let points: Vec<_> = ribbon.points.iter().copied().map(screen).collect();
        let width = ribbon.width * camera.zoom;
        if *selected == Some(ribbon.id) {
            if width < 3.0 {
                let guide: Vec<_> = points.iter().map(|point| *point - vec2(0.0, 5.0)).collect();
                selection_guide =
                    Shape::dashed_line(&guide, Stroke::new(1.5, text_color), 5.0, 3.0);
            } else {
                highlighted.push(Shape::line(
                    points.clone(),
                    Stroke::new(width + 2.0, text_color),
                ));
            }
        }
        let path = Shape::line(points, Stroke::new(width, color.gamma_multiply(opacity)));
        if related {
            highlighted.push(path);
        } else {
            painter.add(path);
        }
    }
    painter.extend(highlighted);
    painter.extend(selection_guide);
    if chart.quantity == Quantity::Energy {
        for ribbon in &chart.ribbons {
            let at = screen(ribbon.marker_position());
            let galley = painter.layout_no_wrap(
                ribbon.category_tag().to_owned(),
                FontId::proportional(f32::from(engineering_desktop_style::MIN_TEXT_SIZE)),
                text_color,
            );
            let rect = Rect::from_center_size(at, galley.size());
            painter.rect_filled(rect.expand2(vec2(2.0, 0.0)), 2.0, background);
            painter.galley(rect.min, galley, text_color);
        }
    }
    let active_ribbons =
        focus.map(|id| id.and_then(|id| chart.ribbons.iter().find(|ribbon| ribbon.id == id)));
    for (block, rect, label) in nodes {
        let selected_endpoint = active_ribbons
            .into_iter()
            .flatten()
            .any(|ribbon| ribbon.from == block.id || ribbon.to == block.id);
        let node_fill = if selected_endpoint || focus.contains(&Some(block.id)) {
            visuals.selection.stroke.color
        } else {
            block_color
        };
        painter.rect_filled(rect, appearance.block_radius() * camera.zoom, node_fill);
        if block.stage_balance.is_some() {
            painter.vline(
                rect.center().x,
                rect.y_range(),
                Stroke::new(camera.zoom, background),
            );
        }
        if *selected == Some(block.id) {
            painter.rect_stroke(
                rect.expand(2.0),
                appearance.block_radius() * camera.zoom,
                Stroke::new(1.0, text_color),
                StrokeKind::Outside,
            );
        }
        if let Some((label, at)) = label {
            painter.galley(at, label, text_color);
        }
    }

    if let Some(id) = hover {
        let response = response.clone().on_hover_cursor(CursorIcon::PointingHand);
        if let Some(ribbon) = chart.ribbons.iter().find(|ribbon| ribbon.id == id) {
            response.on_hover_text_at_pointer(ribbon_tooltip(chart, ribbon));
        } else if let Some(block) = chart.blocks.iter().find(|block| block.id == id) {
            response.on_hover_text_at_pointer(block.caption());
        }
    } else if response.dragged() {
        response.clone().on_hover_cursor(CursorIcon::Grabbing);
    } else {
        response.clone().on_hover_cursor(CursorIcon::Grab);
    }
}

fn matches_ribbon(ribbon: &Ribbon, id: Id) -> bool {
    ribbon.id == id || ribbon.from == id || ribbon.to == id
}

fn block_center(block: &ChartBlock) -> Pos2 {
    pos2(block.x + block.width * 0.5, block.y + block.height * 0.5)
}

fn ribbon_center(ribbon: &Ribbon) -> Pos2 {
    Pos2::from(ribbon.marker_position())
}

fn detail_title(ui: &mut Ui, name: &str, value: &str, category: Option<&str>) {
    ui.horizontal(|ui| {
        ui.strong(value);
        ui.separator();
        if let Some(category) = category {
            ui.label(category);
            ui.separator();
        }
        ui.add(Label::new(RichText::new(name).strong()).truncate());
    });
}

fn block_name(chart: &Chart, id: Id) -> &str {
    chart
        .blocks
        .iter()
        .find(|block| block.id == id)
        .map_or("Unknown block", |block| block.name.as_str())
}

fn block_summary(chart: &Chart, block: &ChartBlock) -> String {
    let [incoming, outgoing] = block
        .balance_rates
        .map(|rate| chart.format_balance_rate(rate));
    let prefix = if chart.quantity == Quantity::Energy {
        "Balance · "
    } else {
        ""
    };
    format!("{prefix}In {incoming} · Out {outgoing}")
}

fn plotted_summary(chart: &Chart, block: &ChartBlock) -> Option<String> {
    (chart.quantity == Quantity::Energy).then(|| {
        let [incoming, outgoing] = chart
            .block_rates(block.id)
            .map(|rate| chart.format_rate(rate));
        format!("Plotted subtotals · In {incoming} · Out {outgoing}")
    })
}

fn material_reference<'a>(chart: &'a Chart, ribbon: &Ribbon) -> Option<&'a str> {
    let reference = chart.energy_reference();
    (chart.quantity == Quantity::Energy
        && ribbon.energy_kind.is_none()
        && !reference.trim().is_empty())
    .then_some(reference)
}

fn ribbon_tooltip(chart: &Chart, ribbon: &Ribbon) -> String {
    use std::fmt::Write as _;

    let mut description = format!("{} · {}", ribbon.name, chart.format_rate(ribbon.value));
    if chart.quantity == Quantity::Energy {
        let [from, to] = ribbon.original_endpoints.as_ref().map_or_else(
            || ribbon.flow_endpoints().map(|id| block_name(chart, id)),
            |endpoints| endpoints.each_ref().map(String::as_str),
        );
        let category = ribbon.energy_label();
        let _ = write!(
            description,
            "\n{category}: {from} to {to}\nPlotted: {} to {}",
            block_name(chart, ribbon.from),
            block_name(chart, ribbon.to)
        );
        if let Some(reference) = material_reference(chart, ribbon) {
            let _ = write!(description, "\nMaterial energy reference: {reference}");
        }
    }
    description
}

#[cfg(test)]
mod tests {
    use block_balance::{
        Document, EnergySpec, FlowSpec, MassSpec, PtlExample, Role as BlockRole, SankeySpacing,
    };
    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;

    #[test]
    fn finder_reveals_a_thin_ribbon_without_changing_proportional_widths() {
        let mut document = Document::example();
        let [from, to] = [document.flows[0].from, document.flows[0].to];
        let tiny = document
            .add_flow(
                from,
                to,
                "Trace feed".into(),
                FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(1.0e-8)),
                    energy: None,
                },
            )
            .unwrap();
        let chart = Chart::new(&document, &document.evaluate(), Quantity::Mass);
        let ribbon = chart
            .ribbons
            .iter()
            .find(|ribbon| ribbon.id == tiny)
            .unwrap();
        let feed = &chart.ribbons[0];
        let original_width = ribbon.width;
        assert!(
            (f64::from(ribbon.width / feed.width) / (ribbon.value / feed.value) - 1.0).abs() < 1e-6
        );
        let mut appearance = document.sankey_appearance.clone();
        let mut harness = Harness::builder()
            .with_size(vec2(800.0, 530.0))
            .build_ui_state(
                |ui, (view, selection)| {
                    view.show(ui, &chart, selection, &mut appearance);
                },
                (SankeyView::default(), None),
            );
        harness.state_mut().0.camera = Some(Camera {
            center: pos2(chart.width, chart.height),
            zoom: 4.0,
        });
        harness.run();
        harness.get_by_label("Find in Sankey").click();
        harness.run();
        harness
            .get_by_label(&format!(
                "Trace feed · #{tiny} · {}",
                Quantity::Mass.format_rate(ribbon.value)
            ))
            .click_accesskit();
        harness.run();
        assert_eq!(harness.state().1, Some(tiny));
        let camera = harness.state().0.camera.unwrap();
        assert_eq!(camera.center, ribbon_center(ribbon));
        assert!(original_width * camera.zoom < 3.0);
        assert_eq!(ribbon.width, original_width);
    }

    #[test]
    fn energy_categories_share_visible_ribbon_legend_and_rate_tags() {
        let mut document = Document::default();
        document.energy_enabled = true;
        document.energy_reference = "Reference".into();
        let a = document
            .add_block(BlockRole::Source, "A".into(), [0.0; 2])
            .unwrap();
        let b = document
            .add_block(BlockRole::Process, "B".into(), [0.0; 2])
            .unwrap();
        let c = document
            .add_block(BlockRole::Sink, "C".into(), [0.0; 2])
            .unwrap();
        for (from, to) in [(a, b), (b, c)] {
            document
                .add_flow(
                    from,
                    to,
                    "Material".into(),
                    FlowSpec::Material {
                        mass: Some(MassSpec::Fixed(1.0)),
                        energy: Some(EnergySpec::Fixed(1000.0)),
                    },
                )
                .unwrap();
            for kind in EnergyKind::ALL {
                document
                    .add_energy_flow(
                        from,
                        to,
                        kind.label().into(),
                        kind,
                        EnergySpec::Fixed(1000.0),
                    )
                    .unwrap();
            }
        }
        let chart = Chart::new(&document, &document.evaluate(), Quantity::Energy);
        let svg = chart.svg().unwrap();
        let parsed = roxmltree::Document::parse(&svg).unwrap();
        let texts: Vec<_> = parsed
            .descendants()
            .filter(|node| node.has_tag_name("text"))
            .collect();
        for ribbon in &chart.ribbons {
            let tag = ribbon.category_tag();
            let legend = EnergyKind::legend_entry(ribbon.energy_kind);
            assert!(texts.iter().any(|text| text.text() == Some(&legend)));
            assert!(texts.iter().any(|text| {
                text.text() == Some(tag) && text.attribute("text-anchor") == Some("middle")
            }));
            let suffix = format!("1 kW · {tag}");
            assert!(texts.iter().any(|text| {
                text.text()
                    .is_some_and(|row| row.starts_with(&ribbon.name) && row.ends_with(&suffix))
            }));
        }
        let mut appearance = document.sankey_appearance.clone();
        let harness = Harness::builder().build_ui_state(
            |ui, view: &mut SankeyView| {
                view.show(ui, &chart, &mut None, &mut appearance);
            },
            SankeyView::default(),
        );
        for kind in chart.energy_kinds() {
            harness.get_by_label(&EnergyKind::legend_entry(kind));
        }
    }

    #[test]
    fn keyboard_reveals_offscreen_items_and_pans_the_zoomed_chart() {
        let document = PtlExample::FischerTropsch.document();
        let chart = Chart::new(&document, &document.evaluate(), Quantity::Energy);
        let first = &chart.blocks[0];
        let second = &chart.blocks[1];
        let mut appearance = document.sankey_appearance.clone();
        let mut harness = Harness::builder()
            .with_size(vec2(800.0, 530.0))
            .build_ui_state(
                |ui, (view, selection)| {
                    view.show(ui, &chart, selection, &mut appearance);
                },
                (SankeyView::default(), Some(first.id)),
            );
        harness.state_mut().0.camera = Some(Camera {
            center: pos2(chart.width, chart.height),
            zoom: 2.0,
        });
        harness.run();
        let name = format!(
            "{} · {} block · #{}",
            second.name,
            second.role.label(),
            second.id
        );
        harness.get_by_role_and_label(egui::Role::Button, &name);
        harness.get_by_label("Sankey canvas").focus();
        harness.run();
        harness.key_press(Key::Tab);
        harness.run();
        let target = block_center(second);
        assert_eq!(harness.state().1, Some(second.id));
        assert_eq!(harness.state().0.camera.unwrap().center, target);
        harness.key_press(Key::ArrowRight);
        harness.run();
        assert!(harness.state().0.camera.unwrap().center.x > target.x);
        assert_eq!(harness.state().1, Some(second.id));
        harness.key_press(Key::Plus);
        harness.run();
        assert!(harness.state().0.camera.unwrap().zoom > 2.0);
        harness.key_press(Key::Home);
        harness.run();
        assert!(harness.state().0.camera.is_none());
    }

    #[test]
    fn signed_energy_details_preserve_the_material_direction_and_basis() {
        let mut document = Document::default();
        document.energy_enabled = true;
        document.energy_reference = "Caloric basis A".into();
        let a = document
            .add_block(BlockRole::Source, "A".into(), [0.0; 2])
            .unwrap();
        let b = document
            .add_block(BlockRole::Process, "B".into(), [0.0; 2])
            .unwrap();
        let flow = document
            .add_flow(
                a,
                b,
                "Material".into(),
                FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(1.0)),
                    energy: Some(EnergySpec::Fixed(-5000.0)),
                },
            )
            .unwrap();
        let chart = Chart::new(&document, &document.evaluate(), Quantity::Energy);
        let ribbon = &chart.ribbons[0];
        assert_eq!([ribbon.from, ribbon.to], [b, a]);
        let block = chart.blocks.iter().find(|block| block.id == b).unwrap();
        assert_eq!(block.balance_rates, [Some(-5000.0), Some(0.0)]);
        assert_eq!(chart.block_rates(b), [0.0, 5000.0]);
        let tooltip = ribbon_tooltip(&chart, ribbon);
        for expected in ["-5 kW", "A to B", "B to A", "Caloric basis A"] {
            assert!(tooltip.contains(expected), "{tooltip}");
        }
        let mut harness = Harness::builder().build_ui_state(
            |ui, (view, selection): &mut (SankeyView, Option<Id>)| {
                view.details(ui, &chart, selection);
            },
            (SankeyView::default(), Some(flow)),
        );
        for label in [
            "-5 kW",
            "Material direction",
            "Plotted direction: B to A",
            "Material energy reference: Caloric basis A",
        ] {
            harness.get_by_label(label);
        }
        harness.state_mut().1 = Some(b);
        harness.run();
        harness.get_by_label("Balance · In -5 kW · Out 0 kW");
        harness.get_by_label("Plotted subtotals · In 0 kW · Out 5 kW");
    }

    #[test]
    fn svg_contains_complete_unicode_rows_inside_the_view_box() {
        let mut document = Document::default();
        document.energy_enabled = true;
        document.sankey_appearance.spacing = SankeySpacing::Compact;
        let name = "工業🧪é<&>".repeat(80);
        let reference = "蒸気♨️ <温度 & 圧力>".repeat(90);
        document.energy_reference.clone_from(&reference);
        let a = document
            .add_block(BlockRole::Source, "A".into(), [0.0; 2])
            .unwrap();
        let b = document
            .add_block(BlockRole::Process, "B".into(), [0.0; 2])
            .unwrap();
        let c = document
            .add_block(BlockRole::Sink, "C".into(), [0.0; 2])
            .unwrap();
        for (from, to, name) in [(a, b, name.clone()), (b, c, "Product".into())] {
            document
                .add_flow(
                    from,
                    to,
                    name,
                    FlowSpec::Material {
                        mass: Some(MassSpec::Fixed(1.0)),
                        energy: Some(EnergySpec::Fixed(-0.000_1)),
                    },
                )
                .unwrap();
            document
                .add_energy_flow(
                    from,
                    to,
                    "Heat".into(),
                    EnergyKind::Heat,
                    EnergySpec::Fixed(5000.0),
                )
                .unwrap();
        }
        let evaluation = document.evaluate();
        let chart = Chart::new(&document, &evaluation, Quantity::Energy);
        let svg = chart.svg().unwrap();
        let parsed = roxmltree::Document::parse(&svg).unwrap();
        let root = parsed.root_element();
        let width = root.attribute("width").unwrap().parse::<f32>().unwrap();
        let height = root.attribute("height").unwrap().parse::<f32>().unwrap();
        assert_eq!(
            root.attribute("viewBox").unwrap(),
            format!("0 0 {width} {height}")
        );
        let texts: Vec<_> = root
            .descendants()
            .filter(|node| node.has_tag_name("text"))
            .collect();
        let ribbon = chart
            .ribbons
            .iter()
            .find(|ribbon| ribbon.name == name)
            .unwrap();
        let row = format!(
            "{name} (#{}) · {} · ME",
            ribbon.id,
            Quantity::Energy.format_rate(ribbon.value)
        );
        assert!(
            row.contains(" · -1") && row.ends_with("e-7 kW · ME"),
            "{row}"
        );
        assert!(texts.iter().any(|node| node.text() == Some(row.as_str())));
        assert!(
            texts
                .iter()
                .any(|node| node.text().unwrap().ends_with(&reference))
        );
        let mut previous_row = chart.height;
        for text in texts {
            let number = |attr| text.attribute(attr).unwrap().parse::<f32>().unwrap();
            let x = number("x");
            let y = number("y");
            let size = number("font-size");
            let content = text.text().unwrap();
            assert!(x + content.chars().count() as f32 * size <= width);
            assert!(y > size && y + size <= height);
            if content == "Flow rates" || content.contains(" (#") {
                assert!(y - previous_row > size);
                previous_row = y;
            }
        }
    }

    #[test]
    fn recycle_ribbon_can_be_inspected_after_fitting_and_the_canvas_can_be_moved() {
        let document = PtlExample::FischerTropsch.document();
        let chart = Chart::new(&document, &document.evaluate(), Quantity::Energy);
        let ribbon = chart
            .ribbons
            .iter()
            .find(|ribbon| ribbon.name == "Light-gas recycle")
            .unwrap();
        let mut appearance = document.sankey_appearance.clone();
        let mut harness = Harness::builder()
            .with_size(vec2(800.0, 530.0))
            .with_max_steps(20)
            .build_ui_state(
                |ui, (view, selection)| {
                    view.show(ui, &chart, selection, &mut appearance);
                },
                (SankeyView::default(), None),
            );
        harness.get_by_label("Returns").click();
        harness.run();
        assert!(harness.state().0.show_returns);
        assert!(harness.state().0.camera.is_none());

        let canvas = harness.get_by_label("Sankey canvas").rect();
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(chart.width, chart.height));
        let fit = Camera::fit(canvas, bounds);
        let [a, b] = [ribbon.points[2], ribbon.points[3]];
        let pointer = fit.to_screen(canvas, pos2((a[0] + b[0]) * 0.5, a[1]));
        harness.hover_at(pointer);
        harness.drag_at(pointer);
        harness.event(egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        assert_eq!(harness.state().1, Some(ribbon.id));
        harness.get_by_label("4800 kW");
        harness.get_by_label("FT synthesis");
        harness.get_by_label("Syngas preparation");

        harness
            .get_by_role_and_label(egui::Role::Button, "Zoom in")
            .click();
        harness.run();
        let zoomed = harness.state().0.camera.unwrap();
        assert!(zoomed.zoom > fit.zoom);
        let start = canvas.center_bottom() - vec2(0.0, 20.0);
        let end = start + vec2(75.0, -20.0);
        harness.hover_at(start);
        harness.drag_at(start);
        harness.run();
        harness.hover_at(end);
        harness.run();
        harness.drop_at(end);
        harness.run();
        assert!(harness.state().0.camera.unwrap().center.x < zoomed.center.x);
        assert_eq!(harness.state().1, Some(ribbon.id));

        harness.get_by_label("Fit diagram").click();
        harness.run();
        assert!(harness.state().0.camera.is_none());

        harness.hover_at(canvas.center());
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 60.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::CTRL,
        });
        harness.run();
        let wheel_zoomed = harness.state().0.camera.unwrap();
        assert!(wheel_zoomed.zoom > fit.zoom);
        assert!(wheel_zoomed.center.distance(fit.center) < 0.01);
    }
}
