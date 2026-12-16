//! Canvas windows are a projection of the existing graph. Never create proxy
//! units or reconnect real ports when folding a window.
use super::*;
use crate::units::{Quantity, format_quantity};
use flowsheet_core::{UnitSpec, units::HeatTransportSpec};
use flowsheet_project::{MAX_SUBFLOWSHEET_DEPTH, Subflowsheet, SubflowsheetTree};
use std::collections::BTreeSet;

const HEADER_HEIGHT: f32 = 26.0;
const CONTROL_WIDTH: f32 = 28.0;
const PORT_SPACING: f32 = 26.0;
const MINIMIZED_WIDTH: f32 = 222.0;
const MINIMIZED_HEIGHT: f32 = 106.0;

impl Editor {
    pub(crate) fn create_window(&mut self) {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let selection = self.window_selection();
        let Some(parent) = selection.creation_parent(&tree) else {
            return;
        };
        let parent = parent.map(|i| self.subflowsheets[i].tag);
        self.edit_infallible("create sub-flowsheet".into(), None, |inputs| {
            let tag = Subflowsheet::next_tag(&inputs.subflowsheets);
            for window in &mut inputs.subflowsheets {
                window.units.retain(|id| !selection.units.contains(id));
            }
            for child in selection.windows {
                inputs.subflowsheets[child].parent = Some(tag);
            }
            inputs.subflowsheets.push(Subflowsheet {
                units: selection.units.into_iter().collect(),
                minimized: false,
                tag,
                name: None,
                parent,
                solve_as_block: None,
                package: None,
            });
            inputs.prune_subflowsheets();
        });
        self.select_window(self.subflowsheets.len() - 1);
    }

    pub(crate) fn select_window(&mut self, index: usize) {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let units: Vec<_> = tree.units(index).collect();
        self.replace_selection(units.into_iter().map(Selection::Unit));
        self.selected_window_tags
            .insert(self.subflowsheets[index].tag);
    }

    pub(super) fn toggle_window_selection(&mut self, index: usize) {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let units: Vec<_> = tree.units(index).map(Selection::Unit).collect();
        let tag = self.subflowsheets[index].tag;
        if units.iter().all(|&item| self.selected(item)) {
            for item in units {
                self.toggle_selection(item);
            }
            self.selected_window_tags.remove(&tag);
        } else {
            for item in units {
                if !self.selected(item) {
                    self.toggle_selection(item);
                }
            }
            self.selected_window_tags.insert(tag);
        }
    }

    pub(crate) fn selected_window(&self) -> Option<&Subflowsheet> {
        self.window_for_selection().map(|i| &self.subflowsheets[i])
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
            let window = inputs.subflowsheets.remove(index);
            for other in &mut inputs.subflowsheets {
                if other.parent == Some(window.tag) {
                    other.parent = window.parent;
                }
                if Some(other.tag) == window.parent {
                    other.units.extend(window.units.iter().copied());
                }
            }
        });
        self.selected_window_tags.clear();
    }

    pub(crate) fn add_to_window(&mut self, index: usize) {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let selection = self.window_selection();
        if !selection.can_add_to(&tree, index) {
            return;
        }
        let destination = self.subflowsheets[index].tag;
        let additions: Vec<_> = selection
            .units
            .iter()
            .copied()
            .filter(|&id| tree.innermost(id) != Some(index))
            .collect();
        self.edit_infallible("add to sub-flowsheet".into(), None, |inputs| {
            for (i, window) in inputs.subflowsheets.iter_mut().enumerate() {
                if i == index {
                    continue;
                }
                window.units.retain(|id| !selection.units.contains(id));
                if selection.windows.contains(&i) {
                    window.parent = Some(destination);
                }
            }
            inputs.subflowsheets[index].units.extend(additions);
            inputs.prune_subflowsheets();
        });
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let index = tree
            .by_tag(destination)
            .expect("destination remains in the tree");
        let visible_block = std::iter::once(index)
            .chain(tree.ancestors(index))
            .filter(|&i| self.subflowsheets[i].minimized)
            .last();
        if let Some(i) = visible_block {
            self.select_window(i);
        }
    }

    pub(crate) fn window_selection(&self) -> WindowSelection {
        WindowSelection::new(self, self.selected_units().collect())
    }

    pub(crate) fn can_create_window(&self) -> bool {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        self.window_selection().creation_parent(&tree).is_some()
    }

    pub(crate) fn window_for_selection(&self) -> Option<usize> {
        if self.selection_count() < 2 {
            return None;
        }
        let selected: BTreeSet<_> = self.selected_units().collect();
        if selected.len() != self.selection_count() {
            return None;
        }
        WindowSelection::new(self, selected).single_window()
    }

    pub(crate) fn window_for_command(&self) -> Option<usize> {
        self.window_selection().single_window().or_else(|| {
            let tree = SubflowsheetTree::new(&self.subflowsheets);
            let mut owners = self.selected_units().map(|id| tree.innermost(id));
            let owner = owners.next()??;
            owners.all(|i| i == Some(owner)).then_some(owner)
        })
    }

    pub(crate) fn window_destinations(&self) -> impl Iterator<Item = (usize, String)> + '_ {
        let selection = self.window_selection();
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        (0..self.subflowsheets.len()).filter_map(move |i| {
            if selection.can_add_to(&tree, i) {
                Some((i, tree.path(i)))
            } else {
                None
            }
        })
    }
}

/// Whole selected windows and individual units outside those windows.
pub(crate) struct WindowSelection {
    pub(crate) windows: BTreeSet<usize>,
    units: BTreeSet<UnitId>,
}

impl WindowSelection {
    pub(super) fn new(ed: &Editor, mut units: BTreeSet<UnitId>) -> Self {
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        // A parent whose only child is selected can have the same unit set.
        // Respect explicit window clicks before inferring groups from units.
        let excluded: BTreeSet<_> = ed
            .selected_window_tags
            .iter()
            .filter_map(|&tag| tree.by_tag(tag))
            .filter(|&i| tree.units(i).all(|id| units.contains(&id)))
            .flat_map(|i| tree.ancestors(i))
            .collect();
        let whole: BTreeSet<_> = (0..ed.subflowsheets.len())
            .filter(|i| !excluded.contains(i))
            .filter(|&i| tree.units(i).all(|id| units.contains(&id)))
            .collect();
        let windows: BTreeSet<_> = whole
            .iter()
            .copied()
            .filter(|&i| !tree.ancestors(i).any(|p| whole.contains(&p)))
            .collect();
        for id in windows.iter().flat_map(|&i| tree.units(i)) {
            units.remove(&id);
        }
        Self { windows, units }
    }

    pub(super) fn single_window(&self) -> Option<usize> {
        self.windows
            .first()
            .copied()
            .filter(|_| self.windows.len() == 1 && self.units.is_empty())
    }

    fn creation_parent(&self, tree: &SubflowsheetTree<'_>) -> Option<Option<usize>> {
        if self.windows.is_empty() && self.units.len() < 2 {
            return None;
        }
        let parents = self
            .windows
            .iter()
            .map(|&i| tree.parent(i))
            .chain(self.units.iter().map(|&id| tree.innermost(id)));
        let parent = parents.reduce(|first, second| tree.common_scope(first?, second?))?;
        let depth = parent.map_or(0, |i| tree.depth(i));
        let height = self
            .windows
            .iter()
            .map(|&i| subtree_height(tree, i))
            .max()
            .unwrap_or(0);
        (depth + 1 + height <= MAX_SUBFLOWSHEET_DEPTH).then_some(parent)
    }

    fn can_add_to(&self, tree: &SubflowsheetTree<'_>, destination: usize) -> bool {
        let owner = |id| tree.innermost(id);
        let parent = tree.parent(destination);
        let moves_unit = self.units.iter().any(|&id| owner(id) != Some(destination));
        if self
            .units
            .iter()
            .any(|&id| owner(id).is_some_and(|i| i != destination && Some(i) != parent))
        {
            return false;
        }
        let mut moved_windows = self.windows.iter().copied().filter(|&i| i != destination);
        let depth = tree.depth(destination);
        (moves_unit
            || moved_windows
                .clone()
                .any(|i| tree.parent(i) != Some(destination)))
            && moved_windows.all(|i| {
                !tree.ancestors(destination).any(|ancestor| ancestor == i)
                    && depth + subtree_height(tree, i) <= MAX_SUBFLOWSHEET_DEPTH
            })
    }
}

fn subtree_height(tree: &SubflowsheetTree<'_>, index: usize) -> usize {
    tree.subtree(index)
        .map(|child| tree.depth(child))
        .max()
        .unwrap_or(0)
        + 1
        - tree.depth(index)
}

pub(super) struct Window {
    pub(super) rect: Rect,
    pub(super) units: Vec<UnitId>,
    minimized: bool,
    inputs: Vec<StreamId>,
    outputs: Vec<StreamId>,
}

impl Window {
    pub(super) fn header(&self, zoom: f32) -> Rect {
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
    visible: Vec<usize>,
}

impl Windows {
    pub(super) fn is_visible(&self, index: usize) -> bool {
        self.windows[index].rect.is_positive()
    }

    pub(super) fn contained_windows(&self, ed: &Editor, bounds: Rect) -> BTreeSet<u64> {
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        let enclosed = |i: usize| bounds.contains_rect(self.windows[i].rect);
        self.visible
            .iter()
            .copied()
            .filter(|&i| enclosed(i) && !tree.ancestors(i).any(enclosed))
            .map(|i| ed.subflowsheets[i].tag)
            .collect()
    }

    pub(crate) fn new(ed: &Editor) -> Self {
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        let mut view = Self::default();
        for (i, w) in ed.subflowsheets.iter().enumerate() {
            view.windows.push(Window {
                rect: Rect::NOTHING,
                units: tree.units(i).collect(),
                minimized: w.minimized,
                inputs: vec![],
                outputs: vec![],
            });
        }
        view.visible = (0..view.windows.len())
            .filter(|&i| !tree.ancestors(i).any(|p| ed.subflowsheets[p].minimized))
            .collect();
        view.visible.sort_by_key(|&i| tree.depth(i));
        for &i in &view.visible {
            let w = &view.windows[i];
            if w.minimized {
                view.hidden.extend(w.units.iter().map(|&id| (id, i)));
            }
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
        // Compute child rectangles first so an open frame encloses its visible
        // children. A folded block stays centered on the equipment it represents.
        for &i in view.visible.iter().rev() {
            let unit_bounds = |id| Some(unit_block_rect(ed.fs.unit(id)?, ed.unit_center(id)?));
            let w = &view.windows[i];
            let bounds = if w.minimized {
                w.units
                    .iter()
                    .copied()
                    .filter_map(unit_bounds)
                    .reduce(Rect::union)
            } else {
                ed.subflowsheets[i]
                    .units
                    .iter()
                    .copied()
                    .filter_map(unit_bounds)
                    .chain(
                        tree.children(i)
                            .iter()
                            .map(|&child| view.windows[child].rect),
                    )
                    .reduce(Rect::union)
            }
            .unwrap_or(Rect::ZERO);
            let center = bounds.center();
            let w = &mut view.windows[i];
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
                w.rect = bounds.expand(28.0 / z);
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
            .chain(self.visible.iter().map(|&i| self.windows[i].rect))
    }

    pub(super) fn hit(&self, ed: &Editor, canvas: Rect, p: Pos2) -> Option<usize> {
        let world = ed.viewport.to_world(canvas, p);
        self.visible.iter().rev().copied().find(|&i| {
            let w = &self.windows[i];
            let header = w.header(ed.viewport.zoom);
            header.contains(world) || (w.minimized && w.rect.contains(world))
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
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        self.visible
            .iter()
            .filter_map(|&i| {
                let window = &self.windows[i];
                let group = &ed.subflowsheets[i];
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
                        format!("{action} {}", tree.path(i)),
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
        self.visible
            .iter()
            .map(|&i| {
                let w = &self.windows[i];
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
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        for &i in &self.visible {
            let w = &self.windows[i];
            let r = Window::screen_rect(w.rect, ed, canvas);
            if !canvas.intersects(r) {
                continue;
            }
            let selected = w.units.iter().any(|&id| ed.selected(Selection::Unit(id)));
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
            let mut title: Vec<_> = tree
                .ancestors(i)
                .map(|p| ed.subflowsheets[p].tag_label())
                .collect();
            title.reverse();
            title.push(ed.subflowsheets[i].title());
            let title = single_line(
                painter,
                title.join(" › "),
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
                draw_summary(painter, ed, header, &w.units, statuses, theme);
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
    units: &[UnitId],
    statuses: &HashMap<UnitId, ItemStatus>,
    theme: &Theme,
) {
    let (info, status) = summary_lines(ed, units, statuses, theme);
    for (row, mut line) in info.into_iter().take(4).enumerate() {
        // Preserve both qualifiers and the value within the folded header.
        if line.contains("(partial") || line.contains("(stale") {
            line = line
                .replace("Net heat duty", "Heat")
                .replace("Net shaft power", "Power");
        }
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

pub(crate) fn summary_lines(
    ed: &Editor,
    members: &[UnitId],
    statuses: &HashMap<UnitId, ItemStatus>,
    theme: &Theme,
) -> (Vec<String>, Option<ItemStatus>) {
    let status = members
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
    let mut info = vec![format!("{} units", members.len())];
    if let Some(status) = status {
        info.push(status_style(status, theme).1.into());
    }

    let mut heat = Balance::default();
    let mut power = Balance::default();
    let mut any = false;
    for &id in members {
        let Some(unit) = ed.fs.unit(id) else { continue };
        let status = statuses.get(&id).copied();
        let Some(result) = status.and_then(|s| ed.unit_result_values(id, s)) else {
            heat.missing.push(&unit.name);
            power.missing.push(&unit.name);
            continue;
        };
        any = true;
        let stale = status == Some(ItemStatus::Stale);
        let (no_heat, no_power) = crate::panels::solids_method::unavailable_loads(unit.kind);
        let shaft = result.rotating.as_ref().map(|m| m.power_w());
        let missing_shaft = matches!(unit.spec, UnitSpec::Rotating(_)) && shaft.is_none();
        if no_heat || missing_shaft {
            heat.missing.push(&unit.name);
        } else {
            // The rotating result's shaft work is included in the unit balance.
            heat.add(result.duty_w - shaft.unwrap_or_default(), stale);
        }
        if no_power || missing_shaft {
            power.missing.push(&unit.name);
        } else if let Some(shaft) = shaft {
            power.add(shaft, stale);
        } else if let UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(spec)) = &unit.spec {
            if !stale && let Ok(air) = spec.air_operating_point() {
                power.add(air.fan_power_w, false);
            } else {
                power.missing.push(&unit.name);
            }
        }
    }
    if any {
        for (label, balance) in [("Net heat duty", &heat), ("Net shaft power", &power)] {
            info.push(balance.line(ed, label));
        }
        for (label, balance) in [("Heat", &heat), ("Power", &power)] {
            if !balance.missing.is_empty() {
                info.push(format!(
                    "{label} omitted for {}",
                    balance.missing.join(", ")
                ));
            }
        }
    }
    (info, status)
}

#[derive(Default)]
struct Balance<'a> {
    subtotal: Option<f64>,
    stale: bool,
    missing: Vec<&'a str>,
}

impl Balance<'_> {
    fn add(&mut self, value: f64, stale: bool) {
        *self.subtotal.get_or_insert(0.0) += value;
        self.stale |= stale;
    }

    fn line(&self, ed: &Editor, label: &str) -> String {
        let partial = !self.missing.is_empty();
        if partial && self.subtotal.is_none() {
            return format!("{label} · Unavailable");
        }
        let qualifier = match (partial, self.stale) {
            (true, true) => " (partial, stale)",
            (true, false) => " (partial)",
            (false, true) => " (stale)",
            _ => "",
        };
        let value = format_quantity(
            ed.display(),
            Quantity::Duty,
            self.subtotal.unwrap_or_default(),
        );
        format!("{label}{qualifier} · {value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowsheet_project::Project;

    #[test]
    fn scope_energy_preserves_partial_and_stale_together() {
        let ed = Editor::default();
        let mut power = Balance::default();
        power.missing.push("Crusher");
        assert_eq!(power.line(&ed, "Power"), "Power · Unavailable");
        power.add(1500.0, true);
        assert!(
            power
                .line(&ed, "Power")
                .starts_with("Power (partial, stale) · ")
        );
        for kind in [
            UnitKind::Crusher,
            UnitKind::Centrifuge,
            UnitKind::Baghouse,
            UnitKind::ElectrostaticPrecipitator,
            UnitKind::Granulator,
        ] {
            assert_eq!(
                crate::panels::solids_method::unavailable_loads(kind),
                (kind == UnitKind::Granulator, true)
            );
        }
    }

    #[test]
    fn create_window_uses_the_shared_scope_of_selected_subtrees() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let ids: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        for pair in [[ids[0], ids[1]], [ids[2], ids[3]]] {
            ed.replace_selection(pair.map(Selection::Unit));
            ed.create_window();
        }
        ed.select_window(0);
        ed.create_window();
        assert_eq!(ed.subflowsheets[0].parent, Some(3));
        ed.select_window(0);
        ed.toggle_window_selection(1);
        ed.create_window();
        let tree = SubflowsheetTree::new(&ed.subflowsheets);
        assert!(tree.by_tag(3).is_none());
        let parent = tree.by_tag(4).unwrap();
        assert_eq!(tree.children(parent), [0, 1]);
        assert_eq!(ed.selected_window().unwrap().tag, 4);
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets[0].parent, Some(3));
        assert_eq!(ed.subflowsheets[1].parent, None);
    }

    #[test]
    fn nested_windows_fold_and_route_at_the_outermost_visible_block() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let original = ed.to_project().unwrap();
        let stream = ed.fs.streams().next().unwrap().clone();
        let units: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        let other = units
            .into_iter()
            .find(|&id| id != stream.from.unit && id != stream.to.unit)
            .unwrap();
        ed.replace_selection([stream.from.unit, other].map(Selection::Unit));
        ed.create_window();
        ed.toggle_window(0);
        ed.toggle_selection(Selection::Unit(stream.to.unit));
        ed.create_window();
        assert_eq!(ed.subflowsheets[0].parent, Some(2));
        assert_eq!(ed.subflowsheets[1].units, [stream.to.unit]);
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let expanded = Windows::new(&ed);
        assert!(
            expanded.windows[1]
                .rect
                .contains_rect(expanded.windows[0].rect)
        );
        assert!(expanded.route(&ed, canvas, &stream).is_some());
        assert_eq!(expanded.hidden[&stream.from.unit], 0);

        ed.toggle_window(1);
        let folded = Windows::new(&ed);
        assert_eq!(folded.visible, [1]);
        assert_eq!(folded.hidden[&stream.from.unit], 1);
        assert!(folded.route(&ed, canvas, &stream).is_none());
        let outside = SubflowsheetTree::new(&ed.subflowsheets)
            .boundary_streams(1, &ed.fs)
            .next()
            .unwrap();
        let (port, _) = folded
            .boundary_anchors(&ed, canvas, outside)
            .next()
            .unwrap();
        assert!(
            folded.windows[1]
                .rect
                .expand(0.01)
                .contains(ed.viewport.to_world(canvas, port))
        );
        assert!(original.flowsheet.same_calculation_inputs(&ed.fs));
        assert_eq!(original.layout, ed.to_project().unwrap().layout);
    }

    #[test]
    fn nested_windows_copy_reparent_ungroup_and_delete_as_subtrees() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let ids: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        for pair in [[ids[0], ids[1]], [ids[2], ids[3]]] {
            ed.replace_selection(pair.map(Selection::Unit));
            ed.create_window();
        }
        ed.add_to_window(0);
        assert_eq!(ed.subflowsheets[1].parent, Some(1));
        ed.select_window(0);
        assert!(!ed.window_destinations().any(|(i, _)| i == 1));
        ed.create_window();
        let original = ed.subflowsheets.clone();
        assert_eq!(original[0].parent, Some(3));
        ed.duplicate().unwrap();
        assert_eq!(ed.subflowsheets.len(), 6);
        assert_eq!(ed.subflowsheets[3].parent, Some(6));
        assert_eq!(ed.subflowsheets[4].parent, Some(4));
        assert_eq!(ed.subflowsheets[5].parent, None);
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets, original);
        assert!(ed.redo());
        assert_eq!(ed.subflowsheets.len(), 6);
        assert!(ed.undo());

        ed.select_window(0);
        ed.copy().unwrap();
        ed.ungroup_window(0);
        assert_eq!(ed.subflowsheets[0].parent, Some(3));
        assert_eq!(ed.subflowsheets[1].units, [ids[0], ids[1]]);
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets, original);
        ed.select_window(0);
        ed.delete_selection();
        assert!(ed.subflowsheets.is_empty());
        assert!(ed.undo());
        assert_eq!(ed.subflowsheets, original);
        assert!(ed.redo());
        ed.paste().unwrap();
        assert_eq!(ed.subflowsheets.len(), 2);
        assert_eq!(ed.subflowsheets[0].parent, None);
        assert_eq!(ed.subflowsheets[1].parent, Some(3));
        assert!(ed.to_project().unwrap().to_json().is_ok());
    }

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
