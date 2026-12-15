//! Canvas windows are a projection of the existing graph. Never create proxy
//! units or reconnect real ports when folding a window.
use super::*;
use crate::menu_bar::context_action;
use flowsheet_project::Subflowsheet;

fn window_title(window: &Subflowsheet) -> String {
    format!("SF-{:02}", window.units[0].0)
}

impl Editor {
    pub(crate) fn create_window(&mut self) {
        let mut units: Vec<_> = self.selected_units().collect();
        if units.len() < 2
            || units
                .iter()
                .any(|id| self.subflowsheets.iter().any(|w| w.units.contains(id)))
        {
            return;
        }
        units.sort();
        self.edit_infallible("create sub-flowsheet".into(), None, |inputs| {
            inputs.subflowsheets.push(Subflowsheet {
                units,
                minimized: false,
            });
        });
        self.select_window(self.subflowsheets.len() - 1);
    }

    pub(crate) fn select_window(&mut self, index: usize) {
        let units = self.subflowsheets[index].units.clone();
        self.replace_selection(units.into_iter().map(Selection::Unit));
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

    fn add_to_window(&mut self, index: usize) {
        let mut additions: Vec<_> = self
            .selected_units()
            .filter(|id| !self.subflowsheets[index].units.contains(id))
            .collect();
        if additions.is_empty()
            || self
                .subflowsheets
                .iter()
                .any(|w| additions.iter().any(|id| w.units.contains(id)))
        {
            return;
        }
        // Keep the original first member, which supplies the window's tag.
        additions.sort();
        self.edit_infallible("add to sub-flowsheet".into(), None, |inputs| {
            inputs.subflowsheets[index].units.extend(additions);
        });
        if self.subflowsheets[index].minimized {
            self.select_window(index);
        }
    }

    pub(crate) fn window_menu(&mut self, ui: &mut Ui) {
        let selected: Vec<_> = self.selected_units().collect();
        let mut groups = self
            .subflowsheets
            .iter()
            .enumerate()
            .filter(|(_, w)| selected.iter().any(|id| w.units.contains(id)));
        let current = groups.next();
        if selected.is_empty() || groups.next().is_some() {
            return;
        }
        if let Some((index, w)) = current
            && selected.iter().all(|id| w.units.contains(id))
        {
            let label = if w.minimized {
                "Restore sub-flowsheet"
            } else {
                "Minimize sub-flowsheet"
            };
            if context_action(ui, label) {
                self.toggle_window(index);
            } else if context_action(ui, "Ungroup sub-flowsheet") {
                self.ungroup_window(index);
            }
            return;
        }
        if current.is_none() && selected.len() >= 2 && context_action(ui, "Create sub-flowsheet") {
            self.create_window();
            return;
        }
        if !self.subflowsheets.is_empty() {
            let mut destination = None;
            crate::menu_bar::submenu(ui, "Add to sub-flowsheet", |ui| {
                for (index, window) in self.subflowsheets.iter().enumerate() {
                    if current.is_some_and(|(i, _)| i != index) {
                        continue;
                    }
                    if context_action(ui, &window_title(window)) {
                        destination = Some(index);
                    }
                }
            });
            if let Some(index) = destination {
                self.add_to_window(index);
            }
        }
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
        Rect::from_min_size(self.rect.min, vec2(self.rect.width(), 26.0 / zoom))
    }

    fn endpoint(&self, id: StreamId, output: bool) -> Option<(Pos2, Vec2)> {
        let (side, ids, direction) = if output {
            (self.rect.right(), &self.outputs, 1.0)
        } else {
            (self.rect.left(), &self.inputs, -1.0)
        };
        let slot = ids.iter().position(|&s| s == id)? + 1;
        let y = self.rect.top() + self.rect.height() * slot as f32 / (ids.len() + 1) as f32;
        Some((pos2(side, y), vec2(direction, 0.0)))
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
                let ports = w.inputs.len().max(w.outputs.len());
                w.rect = Rect::from_center_size(
                    center,
                    vec2(148.0, 62.0_f32.max((ports + 1) as f32 * 15.0)) / z,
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

    pub(super) fn hit(&self, ed: &Editor, canvas: Rect, p: Pos2) -> Option<(usize, bool)> {
        let world = ed.viewport.to_world(canvas, p);
        self.windows.iter().enumerate().rev().find_map(|(i, w)| {
            let header = w.header(ed.viewport.zoom);
            (header.contains(world) || (w.minimized && w.rect.contains(world))).then_some((
                i,
                header.contains(world) && world.x >= header.right() - 28.0 / ed.viewport.zoom,
            ))
        })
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
            Some(&i) => self.windows[i].endpoint(s.id, true)?,
            None => port_world(ed, s.from)?,
        };
        let (b, entry) = match to {
            Some(&i) => self.windows[i].endpoint(s.id, false)?,
            None => port_world(ed, s.to)?,
        };
        Some(to_screen(ed, canvas, stream_route_into(a, exit, b, entry)))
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
            let r = Rect::from_min_max(
                ed.viewport.to_screen(canvas, w.rect.min),
                ed.viewport.to_screen(canvas, w.rect.max),
            );
            let selected = group
                .units
                .iter()
                .any(|&id| ed.selected(Selection::Unit(id)));
            let color = if selected { theme.select } else { theme.muted };
            let header = Rect::from_min_size(r.min, vec2(r.width(), 26.0));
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
            let title = window_title(group);
            painter.text(
                header.left_center() + vec2(10.0, 0.0),
                Align2::LEFT_CENTER,
                title,
                FontId::monospace(13.0),
                theme.line,
            );
            let at = header.right_center() - vec2(15.0, 0.0);
            let stroke = Stroke::new(1.6, theme.line);
            painter.line_segment([at - vec2(5.0, 0.0), at + vec2(5.0, 0.0)], stroke);
            if w.minimized {
                painter.line_segment([at - vec2(0.0, 5.0), at + vec2(0.0, 5.0)], stroke);
                let info = pos2(r.left() + 10.0, (header.bottom() + r.bottom()) * 0.5);
                painter.text(
                    info,
                    Align2::LEFT_CENTER,
                    format!("{} units", group.units.len()),
                    FontId::proportional(12.0),
                    theme.line,
                );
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
                if let Some(status) = status {
                    status_badge(
                        painter,
                        pos2(r.right() - 16.0, info.y),
                        BADGE_RADIUS,
                        status,
                        theme,
                    );
                }
            }
        }
    }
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
        let title = window_title(&original[1]);
        ed.replace_selection([ids[3], ids[2], ids[4]].map(Selection::Unit));
        ed.add_to_window(1);
        assert_eq!(ed.subflowsheets[0], original[0]);
        assert_eq!(window_title(&ed.subflowsheets[1]), title);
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
        assert!(
            ed.subflowsheets[1]
                .units
                .iter()
                .all(|id| !pair.contains(id))
        );
        assert!(ed.to_project().unwrap().to_json().is_ok());
        let mut invalid = saved;
        invalid.subflowsheets.push(invalid.subflowsheets[0].clone());
        assert!(invalid.to_json().is_err());
    }
}
