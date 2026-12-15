//! Canvas windows are a projection of the existing graph. Never create proxy
//! units or reconnect real ports when folding a window.
use super::*;
use crate::units::{Quantity, format_quantity};
use flowsheet_core::{UnitSpec, units::HeatTransportSpec};
use flowsheet_project::Subflowsheet;

const HEADER_HEIGHT: f32 = 26.0;
const CONTROL_WIDTH: f32 = 28.0;
const PORT_SPACING: f32 = 26.0;
const MINIMIZED_WIDTH: f32 = 222.0;
const MINIMIZED_HEIGHT: f32 = 106.0;

impl Editor {
    pub(crate) fn create_window(&mut self) {
        if !self.can_create_window() {
            return;
        }
        let mut units: Vec<_> = self.selected_units().collect();
        units.sort();
        self.edit_infallible("create sub-flowsheet".into(), None, |inputs| {
            inputs.subflowsheets.push(Subflowsheet {
                units,
                minimized: false,
                tag: Subflowsheet::next_tag(&inputs.subflowsheets),
                name: None,
            });
        });
        self.select_window(self.subflowsheets.len() - 1);
    }

    pub(crate) fn select_window(&mut self, index: usize) {
        let units = self.subflowsheets[index].units.clone();
        self.replace_selection(units.into_iter().map(Selection::Unit));
    }

    pub(crate) fn selected_window(&self) -> Option<&Subflowsheet> {
        self.subflowsheets.iter().find(|w| {
            w.units.len() == self.selection_count()
                && w.units.iter().all(|&id| self.selected(Selection::Unit(id)))
        })
    }

    pub(crate) fn rename_window(&mut self, tag: u64, name: &str) {
        let name = name.trim();
        let Some((index, window)) = self
            .subflowsheets
            .iter()
            .enumerate()
            .find(|(_, w)| w.tag == tag)
        else {
            return;
        };
        let name = (!name.is_empty()).then(|| name.to_owned());
        if window.name != name {
            self.edit_infallible(format!("rename {}", window.title()), None, |inputs| {
                inputs.subflowsheets[index].name = name;
            });
        }
    }

    pub(crate) fn toggle_window(&mut self, index: usize) {
        let minimize = !self.subflowsheets[index].minimized;
        let action = if minimize { "minimize" } else { "restore" };
        self.edit_infallible(format!("{action} sub-flowsheet"), None, |inputs| {
            inputs.subflowsheets[index].minimized = minimize;
        });
        self.select_window(index);
    }

    pub(crate) fn ungroup_window(&mut self, index: usize) {
        self.edit_infallible("ungroup sub-flowsheet".into(), None, |inputs| {
            inputs.subflowsheets.remove(index);
        });
    }

    pub(crate) fn add_to_window(&mut self, index: usize) {
        if !self.window_destinations().any(|(i, _)| i == index) {
            return;
        }
        let mut additions: Vec<_> = self
            .selected_units()
            .filter(|id| !self.subflowsheets[index].units.contains(id))
            .collect();
        additions.sort();
        self.edit_infallible("add to sub-flowsheet".into(), None, |inputs| {
            inputs.subflowsheets[index].units.extend(additions);
        });
        if self.subflowsheets[index].minimized {
            self.select_window(index);
        }
    }

    /// The one window touched by the selected units, and the number of ungrouped
    /// units. A selection spanning multiple windows cannot use window commands.
    fn window_selection(&self) -> Option<(Option<usize>, usize)> {
        let mut window = None;
        let mut ungrouped = 0;
        for id in self.selected_units() {
            if let Some(index) = self
                .subflowsheets
                .iter()
                .position(|w| w.units.contains(&id))
            {
                if window.is_some_and(|w| w != index) {
                    return None;
                }
                window = Some(index);
            } else {
                ungrouped += 1;
            }
        }
        Some((window, ungrouped))
    }

    pub(crate) fn can_create_window(&self) -> bool {
        self.window_selection()
            .is_some_and(|(window, ungrouped)| window.is_none() && ungrouped >= 2)
    }

    pub(crate) fn window_for_selection(&self) -> Option<usize> {
        let (window, ungrouped) = self.window_selection()?;
        window.filter(|_| ungrouped == 0)
    }

    pub(crate) fn window_destinations(&self) -> impl Iterator<Item = (usize, &Subflowsheet)> {
        let selection = self.window_selection();
        self.subflowsheets
            .iter()
            .enumerate()
            .filter(move |(index, _)| {
                selection.is_some_and(|(window, ungrouped)| {
                    ungrouped > 0 && window.is_none_or(|w| w == *index)
                })
            })
    }
}

pub(super) struct Window {
    pub(super) rect: Rect,
    minimized: bool,
    inputs: Vec<StreamId>,
    outputs: Vec<StreamId>,
}

impl Window {
    fn header(&self, zoom: f32) -> Rect {
        Rect::from_min_size(self.rect.min, vec2(self.rect.width(), HEADER_HEIGHT / zoom))
    }

    fn endpoint(&self, id: StreamId, output: bool, zoom: f32) -> Option<(Pos2, Vec2)> {
        let (side, ports, direction) = if output {
            (self.rect.right(), &self.outputs, 1.0)
        } else {
            (self.rect.left(), &self.inputs, -1.0)
        };
        let slot = ports.iter().position(|&s| s == id)? as f32;
        let center = (self.header(zoom).bottom() + self.rect.bottom()) * 0.5;
        let y = center + (slot - (ports.len() as f32 - 1.0) * 0.5) * PORT_SPACING / zoom;
        Some((pos2(side, y), vec2(direction, 0.0)))
    }

    fn screen_rect(rect: Rect, ed: &Editor, canvas: Rect) -> Rect {
        Rect::from_min_max(
            ed.viewport.to_screen(canvas, rect.min),
            ed.viewport.to_screen(canvas, rect.max),
        )
    }
}

#[derive(Default)]
pub(crate) struct Windows {
    pub(super) windows: Vec<Window>,
    pub(super) hidden: HashMap<UnitId, usize>,
}

impl Windows {
    pub(crate) fn new(ed: &Editor) -> Self {
        let mut view = Self::default();
        for (index, w) in ed.subflowsheets.iter().enumerate() {
            let bounds = w
                .units
                .iter()
                .filter_map(|&id| Some(unit_block_rect(ed.fs.unit(id)?, ed.unit_center(id)?)))
                .reduce(Rect::union)
                .unwrap_or(Rect::ZERO);
            if w.minimized {
                view.hidden.extend(w.units.iter().map(|&id| (id, index)));
            }
            view.windows.push(Window {
                rect: bounds,
                minimized: w.minimized,
                inputs: vec![],
                outputs: vec![],
            });
        }
        if !view.hidden.is_empty() {
            for s in ed.fs.streams() {
                let from = view.hidden.get(&s.from.unit);
                let to = view.hidden.get(&s.to.unit);
                if from == to {
                    continue;
                }
                if let Some(&i) = from {
                    view.windows[i].outputs.push(s.id);
                }
                if let Some(&i) = to {
                    view.windows[i].inputs.push(s.id);
                }
            }
        }
        let z = ed.viewport.zoom;
        for w in &mut view.windows {
            let center = w.rect.center();
            if w.minimized {
                for (ports, output) in [(&mut w.inputs, false), (&mut w.outputs, true)] {
                    let y = |id| {
                        ed.fs
                            .stream(id)
                            .and_then(|s| port_world(ed, if output { s.from } else { s.to }))
                            .map_or(f32::INFINITY, |(p, _)| p.y)
                    };
                    ports.sort_by(|&a, &b| y(a).total_cmp(&y(b)).then_with(|| a.cmp(&b)));
                }
                let ports = w.inputs.len().max(w.outputs.len());
                w.rect = Rect::from_center_size(
                    center,
                    vec2(
                        MINIMIZED_WIDTH,
                        MINIMIZED_HEIGHT.max(HEADER_HEIGHT + ports as f32 * PORT_SPACING),
                    ) / z,
                );
            } else {
                w.rect = w.rect.expand(28.0 / z);
                w.rect.min.y -= 30.0 / z;
                if w.rect.width() < 148.0 / z {
                    w.rect.min.x = center.x - 74.0 / z;
                    w.rect.max.x = center.x + 74.0 / z;
                }
            }
        }
        view
    }

    pub(crate) fn bounds(&self, ed: &Editor) -> impl Iterator<Item = Rect> {
        ed.fs
            .units()
            .filter(|u| !self.hidden.contains_key(&u.id))
            .filter_map(|u| Some(unit_block_rect(u, ed.unit_center(u.id)?)))
            .chain(self.windows.iter().map(|w| w.rect))
    }

    pub(super) fn hit(&self, ed: &Editor, canvas: Rect, p: Pos2) -> Option<usize> {
        let world = ed.viewport.to_world(canvas, p);
        self.windows.iter().enumerate().rev().find_map(|(i, w)| {
            let header = w.header(ed.viewport.zoom);
            (header.contains(world) || (w.minimized && w.rect.contains(world))).then_some(i)
        })
    }

    pub(super) fn minimized_at(&self, ed: &Editor, canvas: Rect, at: Pos2) -> Option<usize> {
        self.hit(ed, canvas, at)
            .filter(|&i| self.windows[i].minimized)
    }

    pub(super) fn control_id(canvas_id: Id, tag: u64) -> Id {
        canvas_id.with(("sub-flowsheet toggle", tag))
    }

    pub(super) fn control_rect(&self, ed: &Editor, canvas: Rect, index: usize) -> Rect {
        let header = Window::screen_rect(self.windows[index].header(ed.viewport.zoom), ed, canvas);
        header.with_min_x(header.right() - CONTROL_WIDTH)
    }

    pub(super) fn controls(
        &self,
        ui: &Ui,
        ed: &Editor,
        canvas: &Response,
    ) -> Vec<(usize, Response)> {
        self.windows
            .iter()
            .zip(&ed.subflowsheets)
            .enumerate()
            .filter_map(|(i, (window, group))| {
                let rect = self.control_rect(ed, canvas.rect, i).intersect(canvas.rect);
                if !rect.is_positive() {
                    return None;
                }
                let response =
                    ui.interact(rect, Self::control_id(canvas.id, group.tag), Sense::click());
                let action = if window.minimized {
                    "Restore"
                } else {
                    "Minimize"
                };
                response.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Button,
                        response.enabled(),
                        format!("{action} {}", group.title()),
                    )
                });
                Some((i, response))
            })
            .collect()
    }

    pub(super) fn containing(&self, ed: &Editor, item: Selection) -> Option<usize> {
        match item {
            Selection::Unit(id) => self.hidden.get(&id).copied(),
            Selection::Stream(id) => {
                let s = ed.fs.stream(id)?;
                let i = self.hidden.get(&s.from.unit)?;
                (Some(i) == self.hidden.get(&s.to.unit)).then_some(*i)
            }
        }
    }

    pub(super) fn route(&self, ed: &Editor, canvas: Rect, s: &Stream) -> Option<Vec<Pos2>> {
        let from = self.hidden.get(&s.from.unit);
        let to = self.hidden.get(&s.to.unit);
        if from.is_some() && from == to {
            return None;
        }
        let (a, exit) = match from {
            Some(&i) => self.windows[i].endpoint(s.id, true, ed.viewport.zoom)?,
            None => port_world(ed, s.from)?,
        };
        let (b, entry) = match to {
            Some(&i) => self.windows[i].endpoint(s.id, false, ed.viewport.zoom)?,
            None => port_world(ed, s.to)?,
        };
        Some(to_screen(ed, canvas, stream_route_into(a, exit, b, entry)))
    }

    pub(super) fn boundary_anchors(
        &self,
        ed: &Editor,
        canvas: Rect,
        stream: &Stream,
    ) -> impl Iterator<Item = (Pos2, Vec2)> {
        [(stream.from.unit, true), (stream.to.unit, false)]
            .into_iter()
            .filter_map(move |(unit, output)| {
                let window = &self.windows[*self.hidden.get(&unit)?];
                let (port, direction) = window.endpoint(stream.id, output, ed.viewport.zoom)?;
                Some((ed.viewport.to_screen(canvas, port), direction))
            })
    }

    pub(super) fn obstacles(&self, ed: &Editor, canvas: Rect) -> Vec<Rect> {
        self.windows
            .iter()
            .map(|w| {
                let r = if w.minimized {
                    w.rect
                } else {
                    w.header(ed.viewport.zoom)
                };
                Rect::from_min_max(
                    ed.viewport.to_screen(canvas, r.min),
                    ed.viewport.to_screen(canvas, r.max),
                )
            })
            .collect()
    }

    pub(super) fn draw(
        &self,
        painter: &eframe::egui::Painter,
        ed: &Editor,
        canvas: Rect,
        theme: &Theme,
        statuses: &HashMap<UnitId, ItemStatus>,
    ) {
        for (w, group) in self.windows.iter().zip(&ed.subflowsheets) {
            let r = Window::screen_rect(w.rect, ed, canvas);
            if !canvas.intersects(r) {
                continue;
            }
            let selected = group
                .units
                .iter()
                .any(|&id| ed.selected(Selection::Unit(id)));
            let color = if selected { theme.select } else { theme.muted };
            let header = Rect::from_min_size(r.min, vec2(r.width(), HEADER_HEIGHT));
            if w.minimized {
                painter.rect_filled(r, 4.0, theme.background);
            }
            painter.rect_filled(header, 3.0, theme.background);
            painter.rect_filled(header, 3.0, color.gamma_multiply(0.15));
            painter.rect_stroke(
                r,
                4.0,
                Stroke::new(if selected { 2.0 } else { 1.0 }, color),
                StrokeKind::Inside,
            );
            let title = single_line(
                painter,
                group.title(),
                FontId::monospace(13.0),
                theme.line,
                header.width() - CONTROL_WIDTH - 14.0,
            );
            painter.galley(
                header.left_center() + vec2(10.0, -title.size().y / 2.0),
                title,
                theme.line,
            );
            let at = header.right_center() - vec2(15.0, 0.0);
            let stroke = Stroke::new(1.6, theme.line);
            painter.line_segment([at - vec2(5.0, 0.0), at + vec2(5.0, 0.0)], stroke);
            if w.minimized {
                painter.line_segment([at - vec2(0.0, 5.0), at + vec2(0.0, 5.0)], stroke);
                draw_summary(painter, ed, header, group, statuses, theme);
            }
        }
    }
}

pub(super) fn single_line(
    painter: &eframe::egui::Painter,
    text: String,
    font: FontId,
    ink: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = eframe::egui::text::LayoutJob::simple(text, font, ink, width);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}

fn draw_summary(
    painter: &eframe::egui::Painter,
    ed: &Editor,
    header: Rect,
    group: &Subflowsheet,
    statuses: &HashMap<UnitId, ItemStatus>,
    theme: &Theme,
) {
    let (info, status) = summary_lines(ed, group, statuses, theme);
    for (row, line) in info.into_iter().enumerate() {
        let at = header.left_bottom() + vec2(10.0, 12.0 + row as f32 * 17.0);
        let galley = single_line(
            painter,
            line,
            FontId::proportional(12.0),
            theme.line,
            header.width() - 20.0,
        );
        painter.galley(at - vec2(0.0, galley.size().y / 2.0), galley, theme.line);
    }
    if let Some(status) = status {
        status_badge(
            painter,
            header.right_bottom() + vec2(-16.0, 12.0),
            BADGE_RADIUS,
            status,
            theme,
        );
    }
}

pub(super) fn summary_lines(
    ed: &Editor,
    group: &Subflowsheet,
    statuses: &HashMap<UnitId, ItemStatus>,
    theme: &Theme,
) -> (Vec<String>, Option<ItemStatus>) {
    let status = group
        .units
        .iter()
        .filter_map(|id| statuses.get(id).copied())
        .min_by_key(|s| match s {
            ItemStatus::Failed => 0,
            ItemStatus::Underspecified => 1,
            ItemStatus::Warning => 2,
            ItemStatus::Stale => 3,
            ItemStatus::Ready => 4,
            ItemStatus::Solved => 5,
        });
    let mut info = vec![format!("{} units", group.units.len())];
    if let Some(status) = status {
        info.push(status_style(status, theme).1.into());
    }

    let (mut heat, mut power, mut available) = (0.0, 0.0, 0);
    let mut stale = false;
    let mut missing_fan_power = false;
    for &id in &group.units {
        let Some(&status) = statuses.get(&id) else {
            continue;
        };
        let Some(result) = ed.unit_result_values(id, status) else {
            continue;
        };
        let spec = ed.fs.unit(id).map(|unit| &unit.spec);
        if matches!(spec, Some(UnitSpec::Rotating(_))) && result.rotating.is_none() {
            // Older rotating results may have an energy balance without the shaft breakdown.
            continue;
        }
        let shaft = result
            .rotating
            .as_ref()
            .map_or(0.0, |machine| machine.power_w());
        // The rotating result's shaft work is included in the unit energy balance.
        heat += result.duty_w - shaft;
        power += shaft;
        if let Some(UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(spec))) = spec {
            if status != ItemStatus::Stale
                && let Ok(air) = spec.air_operating_point()
            {
                power += air.fan_power_w;
            } else {
                missing_fan_power = true;
            }
        }
        stale |= status == ItemStatus::Stale;
        available += 1;
    }
    if available > 0 {
        let units = ed.display();
        let qualifier = if stale {
            " (stale)"
        } else if available < group.units.len() {
            " (partial)"
        } else {
            ""
        };
        info.push(format!(
            "Net heat duty{qualifier} · {}",
            format_quantity(units, Quantity::Duty, heat)
        ));
        let power_qualifier = if missing_fan_power {
            " (partial)"
        } else {
            qualifier
        };
        info.push(format!(
            "Net shaft power{power_qualifier} · {}",
            format_quantity(units, Quantity::Duty, power)
        ));
    }
    (info, status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowsheet_project::Project;

    #[test]
    fn subflowsheet_add_extends_only_the_chosen_window_and_undo_restores_it() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let ids: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        for pair in [[ids[0], ids[1]], [ids[4], ids[5]]] {
            ed.replace_selection(pair.map(Selection::Unit));
            ed.create_window();
        }
        let original = ed.subflowsheets.clone();
        let title = original[1].title();
        ed.replace_selection([ids[3], ids[2], ids[4]].map(Selection::Unit));
        ed.add_to_window(1);
        assert_eq!(ed.subflowsheets[0], original[0]);
        assert_eq!(ed.subflowsheets[1].title(), title);
        assert_eq!(ed.subflowsheets[1].units, [ids[4], ids[5], ids[2], ids[3]]);
        assert!(!ed.subflowsheets[1].minimized);
        let saved = ed.to_project().unwrap().to_json().unwrap();
        assert_eq!(
            Project::from_json(&saved).unwrap().subflowsheets,
            ed.subflowsheets
        );
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets, original);
        assert!(ed.redo());
        ed.select(Some(Selection::Unit(ids[0])));
        ed.add_to_window(1);
        assert_eq!(ed.subflowsheets[1].units.len(), 4);
        ed.select(Some(Selection::Unit(ids[4])));
        ed.delete_selection();
        assert_eq!(ed.subflowsheets[1].title(), title);
        assert_eq!(ed.subflowsheets[1].units, [ids[5], ids[2], ids[3]]);
    }

    #[test]
    fn subflowsheet_projection_round_trips_without_changing_the_calculation() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let original = ed.to_project().unwrap();
        let stream = ed.fs.streams().next().unwrap().clone();
        let pair = [stream.from.unit, stream.to.unit];
        ed.replace_selection(pair.map(Selection::Unit));
        ed.create_window();
        ed.rename_window(1, "Feed mixing");
        ed.toggle_window(0);
        let saved = ed.to_project().unwrap();
        assert_eq!(original.layout, saved.layout);
        assert!(original.flowsheet.same_calculation_inputs(&saved.flowsheet));
        let loaded = Project::from_json(&saved.to_json().unwrap()).unwrap();
        assert_eq!(loaded.subflowsheets, saved.subflowsheets);
        ed.load_project(loaded);
        let view = Windows::new(&ed);
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        assert!(view.route(&ed, canvas, &stream).is_none());
        let boundary = ed
            .fs
            .streams()
            .find(|s| pair.contains(&s.from.unit) != pair.contains(&s.to.unit))
            .unwrap();
        let route = view.route(&ed, canvas, boundary).unwrap();
        let rect = view.windows[0].rect;
        if pair.contains(&boundary.from.unit) {
            assert_eq!(
                route[0].x,
                ed.viewport.to_screen(canvas, rect.right_center()).x
            );
        } else {
            assert_eq!(
                route.last().unwrap().x,
                ed.viewport.to_screen(canvas, rect.left_center()).x
            );
        }
        ed.toggle_window(0);
        assert!(Windows::new(&ed).route(&ed, canvas, &stream).is_some());
        assert!(ed.undo());
        assert!(ed.subflowsheets[0].minimized);
        ed.select(Some(Selection::Unit(pair[0])));
        ed.delete_selection();
        assert!(ed.subflowsheets.is_empty());
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets, saved.subflowsheets);
        ed.select_window(0);
        ed.duplicate().unwrap();
        assert_eq!(ed.subflowsheets.len(), 2);
        assert!(ed.subflowsheets[1].minimized);
        assert_eq!(ed.subflowsheets[1].title(), "SF-02 · Feed mixing");
        assert!(
            ed.subflowsheets[1]
                .units
                .iter()
                .all(|id| !pair.contains(id))
        );
        assert!(ed.to_project().unwrap().to_json().is_ok());
        ed.select_window(0);
        ed.copy().unwrap();
        ed.delete_selection();
        ed.paste().unwrap();
        assert_eq!(ed.subflowsheets[1].title(), "SF-03 · Feed mixing");
        let mut invalid = saved;
        invalid.subflowsheets.push(invalid.subflowsheets[0].clone());
        assert!(invalid.to_json().is_err());
    }

    #[test]
    fn boundary_ports_follow_member_port_height_instead_of_stream_id() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let feeds: Vec<_> = ed
            .fs
            .units()
            .filter(|u| u.kind == UnitKind::Feed)
            .map(|u| u.id)
            .collect();
        ed.replace_selection(feeds.iter().copied().map(Selection::Unit));
        ed.create_window();
        ed.toggle_window(0);
        let initial = Windows::new(&ed).windows[0].outputs.clone();
        assert_eq!(initial.len(), 2);
        ed.layout.insert(feeds[0], pos2(-100.0, 240.0));
        assert_eq!(
            Windows::new(&ed).windows[0].outputs,
            [initial[1], initial[0]]
        );
    }
}
