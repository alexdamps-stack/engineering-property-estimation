//! Canvas geometry: world/screen transform, block shapes, ports, and
//! orthogonal stream routing.
//!
//! World coordinates are unscaled drawing units (1 unit ≈ 1 px at 100 %);
//! the [`Viewport`] maps them to screen points with a uniform scale, so
//! horizontal and vertical segments stay axis-aligned. Everything here is
//! pure geometry so it can be unit-tested without a running GUI.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use flowsheet_core::{PaletteCategory, PortDirection, PortMedium, PortSpec, Unit, UnitKind};

/// Minimum and maximum zoom factors.
pub const ZOOM_RANGE: (f32, f32) = (0.25, 4.0);

/// Snap increment for block positions and route bends (world units).
pub const SNAP: f32 = 10.0;

/// Straight lead-out of a stream from a nozzle before its first bend.
const STUB: f32 = 20.0;

/// Pan and zoom state of the flowsheet canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Screen-space offset of the world origin from the canvas' top-left corner.
    pub pan: Vec2,
    /// Screen points per world unit.
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: vec2(40.0, 40.0),
            zoom: 1.0,
        }
    }
}

impl Viewport {
    /// Maps a world position to a screen position.
    pub fn to_screen(self, canvas: Rect, world: Pos2) -> Pos2 {
        canvas.min + self.pan + world.to_vec2() * self.zoom
    }

    /// Maps a screen position to a world position.
    pub fn to_world(self, canvas: Rect, screen: Pos2) -> Pos2 {
        ((screen - canvas.min - self.pan) / self.zoom).to_pos2()
    }

    /// Multiplies the zoom by `factor`, keeping the world point under
    /// `anchor` (screen) fixed.
    pub fn zoom_about(&mut self, canvas: Rect, anchor: Pos2, factor: f32) {
        self.set_zoom_about(canvas, anchor, self.zoom * factor);
    }

    pub(crate) fn set_zoom_about(&mut self, canvas: Rect, anchor: Pos2, zoom: f32) {
        let zoom = zoom.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        if zoom == self.zoom {
            return;
        }
        let world = self.to_world(canvas, anchor);
        self.zoom = zoom;
        self.pan = anchor - canvas.min - world.to_vec2() * self.zoom;
    }

    /// Fits a world-space rectangle into the canvas with a margin.
    pub fn fit(&mut self, canvas: Rect, world: Rect) {
        // Keep the usual drawing margins when there is room. Scale them
        // down on small canvases so they leave room for the equipment.
        let margin = (canvas.size() * 0.145).min(Vec2::splat(60.0));
        let avail = (canvas.size() - 2.0 * margin).max(Vec2::splat(1.0));
        let size = world.size().max(Vec2::splat(1.0));
        self.zoom = (avail.x / size.x)
            .min(avail.y / size.y)
            .clamp(ZOOM_RANGE.0, 1.5);
        self.pan = canvas.size() / 2.0 - world.center().to_vec2() * self.zoom;
    }
}

/// Rounds a world position to the snap grid.
pub fn snap(p: Pos2) -> Pos2 {
    pos2((p.x / SNAP).round() * SNAP, (p.y / SNAP).round() * SNAP)
}

/// World-space size of a unit symbol.
///
/// Traced symbols (see [`crate::symbols::TRACED`]) are scaled uniformly,
/// so each block has the proportions of its reference drawing; a test in
/// `symbols.rs` checks this. The nozzles below are defined here, apart
/// from the drawings, and are checked to lie on the traced line work.
pub fn block_size(kind: UnitKind) -> Vec2 {
    match kind {
        UnitKind::Feed | UnitKind::Product => vec2(70.0, 30.0),
        UnitKind::EnergySource | UnitKind::EnergySink => vec2(60.0, 26.0),
        UnitKind::Mixer => vec2(60.0, 60.0),
        // Circle of 40, then a gap and the medium nozzle above and below
        // (reference 20 by 35).
        UnitKind::Heater | UnitKind::Cooler => vec2(40.0, 70.0),
        // Reference proportions: valve 2:1, shell-and-tube 3.5:1, turbine
        // 2:3 (length to outlet height), vessel with dished ends 2:3.
        UnitKind::Valve => vec2(40.0, 20.0),
        UnitKind::Separator => vec2(50.0, 75.0),
        // Fixed- and fluidized-bed columns: the same 2:3 body as the vessel.
        UnitKind::ConversionReactor | UnitKind::YieldReactor => vec2(50.0, 75.0),
        // Jacketed vessel 25:30, sphere 1:1, agitated jacketed vessel 17.5:31.25
        // (motor on top), jacketed pipeline 32.5:5, coil vessel 30:30.
        UnitKind::EquilibriumReactor => vec2(50.0, 60.0),
        UnitKind::GibbsReactor => vec2(50.0, 50.0),
        UnitKind::Cstr => vec2(42.0, 75.0),
        UnitKind::PlugFlowReactor => vec2(130.0, 20.0),
        UnitKind::BatchReactor => vec2(60.0, 60.0),
        UnitKind::Splitter => vec2(40.0, 60.0),
        UnitKind::HeatExchanger => vec2(140.0, 40.0),
        UnitKind::Pump => vec2(50.0, 50.0),
        UnitKind::Compressor => vec2(60.0, 60.0),
        UnitKind::Expander => vec2(40.0, 60.0),
        // A17 kinds: the traced symbol's proportions fitted into a box per
        // palette category; logical blocks without a symbol are plain boxes.
        _ => {
            let (w, h) = match kind.category() {
                PaletteCategory::Columns => (70.0, 150.0),
                PaletteCategory::Reactors => (70.0, 90.0),
                _ => (90.0, 70.0),
            };
            match crate::symbols::outline(kind) {
                Some(o) if o.aspect > w / h => vec2(w, w / o.aspect),
                Some(o) => vec2(h * o.aspect, h),
                None => vec2(60.0, 40.0),
            }
        }
    }
}

/// World-space rectangle of a unit symbol centred at `center`.
pub fn block_rect(kind: UnitKind, center: Pos2) -> Rect {
    Rect::from_center_size(center, block_size(kind))
}

/// World-space symbol bounds, including space for variable Virtual Stream ports.
pub fn unit_block_rect(unit: &Unit, center: Pos2) -> Rect {
    if unit.kind == UnitKind::VirtualStream {
        block_rect_with_ports(unit.kind, &unit.ports(), center)
    } else {
        block_rect(unit.kind, center)
    }
}

fn block_rect_with_ports(kind: UnitKind, ports: &[PortSpec], center: Pos2) -> Rect {
    let mut rect = block_rect(kind, center);
    if kind == UnitKind::VirtualStream {
        let inlets = ports
            .iter()
            .filter(|p| p.direction == PortDirection::Inlet)
            .count();
        let most_ports = inlets.max(ports.len() - inlets);
        let size = vec2(
            rect.width(),
            rect.height().max((most_ports + 1) as f32 * 20.0),
        );
        rect = Rect::from_center_size(center, size);
    }
    rect
}

/// Direction in which a stream leaves (outlet) or arrives at (inlet,
/// reversed) a nozzle. Inlets are entered from the left; separator vapor
/// leaves through the top head and liquid through the bottom head, as on a
/// process flow diagram.
///
/// Energy ports (#171) sit on the top edge (energy in, as the heating
/// medium of a heater) and the bottom edge (energy out, as the cooling
/// medium of a cooler). Uses the ports of a new unit of `kind`; see
/// [`unit_port_exit`] for units with variable ports.
pub fn port_exit(kind: UnitKind, index: usize) -> Vec2 {
    port_exit_in(kind, &kind.default_ports(), index)
}

/// [`port_exit`] for the ports of an actual unit.
pub fn unit_port_exit(unit: &Unit, index: usize) -> Vec2 {
    port_exit_in(unit.kind, &unit.ports(), index)
}

fn port_exit_in(kind: UnitKind, ports: &[PortSpec], index: usize) -> Vec2 {
    let port = ports.get(index);
    match (kind, port.map(|p| (p.medium, p.direction))) {
        (UnitKind::Carbonator, Some((PortMedium::Energy, PortDirection::Outlet))) if index == 5 => {
            vec2(0.0, -1.0)
        }
        (_, Some((PortMedium::Energy, PortDirection::Inlet))) => vec2(0.0, -1.0),
        (_, Some((PortMedium::Energy, PortDirection::Outlet))) => vec2(0.0, 1.0),
        (UnitKind::Separator, Some((_, PortDirection::Outlet))) if index == 1 => vec2(0.0, -1.0),
        (UnitKind::Separator, Some((_, PortDirection::Outlet))) => vec2(0.0, 1.0),
        (_, Some((_, PortDirection::Inlet))) => vec2(-1.0, 0.0),
        _ => vec2(1.0, 0.0),
    }
}

/// Fraction of the block width between the block edge and the vessel wall
/// that carries the side nozzles, for symbols with a jacket or coil drawn
/// outside the wall (from the traced geometry: CSTR wall 1.25 of 17.5,
/// coil vessel wall 5 of 30).
fn side_inset(kind: UnitKind) -> f32 {
    match kind {
        UnitKind::Cstr => 1.25 / 17.5,
        UnitKind::BatchReactor => 5.0 / 30.0,
        _ => 0.0,
    }
}

/// World-space position of nozzle `index` of a unit of `kind` centred at
/// `center` (ports of a new unit; see [`unit_port_pos`]).
pub fn port_pos(kind: UnitKind, center: Pos2, index: usize) -> Pos2 {
    port_pos_in(kind, &kind.default_ports(), center, index)
}

/// [`port_pos`] for the ports of an actual unit, including variable ports.
pub fn unit_port_pos(unit: &Unit, center: Pos2, index: usize) -> Pos2 {
    port_pos_in(unit.kind, &unit.ports(), center, index)
}

/// Nozzles on the same edge are spread evenly along it, in port order.
fn port_pos_in(kind: UnitKind, ports: &[PortSpec], center: Pos2, index: usize) -> Pos2 {
    let rect = block_rect_with_ports(kind, ports, center);
    if index >= ports.len() {
        return center;
    }
    let exit = port_exit_in(kind, ports, index);
    let same_side: Vec<usize> = (0..ports.len())
        .filter(|&i| port_exit_in(kind, ports, i) == exit)
        .collect();
    let rank = same_side.iter().position(|&i| i == index).unwrap_or(0);
    let inset = side_inset(kind) * rect.width();
    let t = (rank as f32 + 1.0) / (same_side.len() as f32 + 1.0);
    if exit.y != 0.0 {
        let y = if exit.y < 0.0 {
            rect.top()
        } else {
            rect.bottom()
        };
        return pos2(rect.left() + rect.width() * t, y);
    }
    let x = if exit.x < 0.0 {
        rect.left() + inset
    } else {
        rect.right() - inset
    };
    pos2(x, rect.top() + rect.height() * t)
}

/// Orthogonal route of a stream from a nozzle at `from` leaving in direction
/// `exit` to an inlet nozzle at `to` that is entered from the left.
///
/// Every segment is horizontal or vertical; bends lie on the snap grid where
/// possible. The route always ends with a horizontal segment pointing in +x
/// so the arrowhead enters the inlet correctly.
pub fn stream_route(from: Pos2, exit: Vec2, to: Pos2) -> Vec<Pos2> {
    let lead_in = to - vec2(STUB, 0.0);
    let mut pts = vec![from];
    if exit.y != 0.0 {
        let lead_out = from + exit * STUB;
        let same_way = (to.y - lead_out.y) * exit.y >= 0.0;
        if same_way && to.x >= from.x + STUB {
            pts.push(pos2(from.x, to.y));
        } else {
            pts.push(lead_out);
            pts.push(pos2(lead_in.x, lead_out.y));
            pts.push(pos2(lead_in.x, to.y));
        }
    } else {
        let lead_out = from + vec2(STUB, 0.0);
        if lead_in.x >= lead_out.x {
            let mid = ((from.x + to.x) / 2.0 / SNAP).round() * SNAP;
            let mid = mid.clamp(lead_out.x, lead_in.x);
            pts.push(pos2(mid, from.y));
            pts.push(pos2(mid, to.y));
        } else {
            // Backward run (for example a recycle): go round below both nozzles,
            // or between them when they are far enough apart vertically.
            let dy = (to.y - from.y).abs();
            let y = if dy >= 4.0 * STUB {
                ((from.y + to.y) / 2.0 / SNAP).round() * SNAP
            } else {
                from.y.max(to.y) + 4.0 * STUB
            };
            pts.extend([lead_out, pos2(lead_out.x, y), pos2(lead_in.x, y), lead_in]);
        }
    }
    pts.push(to);
    simplify(pts)
}

/// [`stream_route`] to an inlet nozzle whose [`port_exit`] is `entry`: an
/// inlet on the top or bottom edge (an energy inlet) is entered vertically
/// after a straight lead-in; any other inlet from the left.
pub fn stream_route_into(from: Pos2, exit: Vec2, to: Pos2, entry: Vec2) -> Vec<Pos2> {
    if entry.y == 0.0 {
        return stream_route(from, exit, to);
    }
    let lead_in = to + entry * STUB;
    let mut pts = stream_route(from, exit, lead_in);
    pts.push(to);
    simplify(pts)
}

/// Removes repeated points and merges collinear segments.
fn simplify(pts: Vec<Pos2>) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::with_capacity(pts.len());
    for p in pts {
        if out.last().is_some_and(|q| q.distance(p) < 1e-3) {
            continue;
        }
        if out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let collinear = (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y);
            if collinear {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// Anchor for a stream number: the middle of the longest horizontal run,
/// falling back to the longest run. The last `arrow_clearance` of the route
/// is kept free for the arrowhead, and earlier runs win ties so tags sit
/// near the source, as is usual on a PFD.
///
/// Returns the anchor on the line and whether its run is horizontal.
pub fn route_label_anchor(route: &[Pos2], arrow_clearance: f32) -> Option<(Pos2, bool)> {
    route_label_candidates(route, arrow_clearance)
        .into_iter()
        .next()
}

/// Midpoint anchors for a stream number in order of preference: horizontal runs
/// before vertical ones, longer runs first, earlier runs first on ties.
pub fn route_label_candidates(route: &[Pos2], arrow_clearance: f32) -> Vec<(Pos2, bool)> {
    route_label_runs(route, arrow_clearance)
        .into_iter()
        .map(|(a, b, horizontal)| (a + (b - a) * 0.5, horizontal))
        .collect()
}

fn route_label_runs(route: &[Pos2], arrow_clearance: f32) -> Vec<(Pos2, Pos2, bool)> {
    let Some(last) = route.len().checked_sub(2) else {
        return Vec::new();
    };
    let mut runs: Vec<_> = route
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| {
            let (a, mut b) = (w[0], w[1]);
            if i == last {
                let len = a.distance(b);
                b = a + (b - a) * ((len - arrow_clearance).max(0.0) / len.max(1e-6));
            }
            let len = a.distance(b);
            (len >= 1.0).then_some((w[0].y == w[1].y, len, i, a, b))
        })
        .collect();
    // Lengths within half a point count as equal so earlier runs win ties.
    runs.sort_by(|x, y| {
        y.0.cmp(&x.0)
            .then_with(|| (y.1 * 2.0).round().total_cmp(&(x.1 * 2.0).round()))
            .then(x.2.cmp(&y.2))
    });
    runs.into_iter().map(|(h, _, _, a, b)| (a, b, h)).collect()
}

/// Centre of a stream tag with half extents `half` placed beside the line at
/// `anchor`, leaving `gap` between tag and line. A horizontal run puts the
/// tag above (`flip`: below), a vertical run to the right (`flip`: left).
/// The tag never covers the line it labels.
pub fn tag_center(anchor: Pos2, horizontal: bool, half: Vec2, gap: f32, flip: bool) -> Pos2 {
    let sign = if flip { -1.0 } else { 1.0 };
    if horizontal {
        anchor - vec2(0.0, (half.y + gap) * sign)
    } else {
        anchor + vec2((half.x + gap) * sign, 0.0)
    }
}

/// Whether any segment of `line` passes through `rect`.
pub fn line_crosses_rect(line: &[Pos2], rect: Rect) -> bool {
    line.windows(2).any(|w| {
        let (a, b) = (w[0], w[1]);
        if a.y == b.y {
            rect.y_range().contains(a.y)
                && a.x.min(b.x) <= rect.right()
                && a.x.max(b.x) >= rect.left()
        } else if a.x == b.x {
            rect.x_range().contains(a.x)
                && a.y.min(b.y) <= rect.bottom()
                && a.y.max(b.y) >= rect.top()
        } else {
            (0..=16).any(|i| rect.contains(a + (b - a) * (i as f32 / 16.0)))
        }
    })
}

/// Chooses the centre of a stream tag with half extents `half` for `route`.
///
/// For each gap, try the preferred midpoints, then positions along the same
/// runs, on both sides of the line. Leave a clear path between the route and
/// the tag so a larger gap cannot put the tag beyond a neighbouring stream.
/// Omit the tag when every candidate collides or falls outside the viewport.
pub fn place_tag(
    route: &[Pos2],
    half: Vec2,
    gaps: &[f32],
    arrow_clearance: f32,
    obstacles: &[Rect],
    lines: &[&[Pos2]],
    viewport: Rect,
) -> Option<Pos2> {
    let runs = route_label_runs(route, arrow_clearance);
    for (index, &gap) in gaps.iter().enumerate() {
        for fraction in [0.5, 0.375, 0.625, 0.25, 0.75, 0.125, 0.875] {
            for &(a, b, horizontal) in &runs {
                let anchor = a + (b - a) * fraction;
                for flip in [false, true] {
                    let center = tag_center(anchor, horizontal, half, gap, flip);
                    let rect = Rect::from_center_size(center, half * 2.0);
                    let free = viewport.contains_rect(rect)
                        && !obstacles.iter().any(|o| o.intersects(rect))
                        && !lines.iter().any(|l| line_crosses_rect(l, rect));
                    if free
                        && (index == 0 || clear_label_gap(anchor, center, gap, obstacles, lines))
                    {
                        return Some(center);
                    }
                }
            }
        }
    }
    None
}

fn clear_label_gap(
    anchor: Pos2,
    center: Pos2,
    gap: f32,
    obstacles: &[Rect],
    lines: &[&[Pos2]],
) -> bool {
    let direction = (center - anchor).normalized();
    let path = Rect::from_two_pos(anchor + direction * 0.5, anchor + direction * gap);
    !obstacles.iter().any(|r| r.intersects(path))
        && !lines.iter().any(|line| line_crosses_rect(line, path))
}

/// Shortest distance from `p` to a polyline.
pub fn distance_to_polyline(p: Pos2, line: &[Pos2]) -> f32 {
    line.windows(2)
        .map(|w| distance_to_segment(p, w[0], w[1]))
        .fold(f32::INFINITY, f32::min)
}

fn distance_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_stream_fits_all_numbered_ports_on_the_block_edges() {
        use flowsheet_core::units::SimpleLogicalSpec;
        use flowsheet_core::units::simple_logical::{MAX_VIRTUAL_STREAM_PORTS, VirtualStreamSpec};
        use flowsheet_core::{Flowsheet, UnitSpec};

        let mut flowsheet = Flowsheet::new();
        let id = flowsheet.add_unit(UnitKind::VirtualStream);
        let count = MAX_VIRTUAL_STREAM_PORTS;
        flowsheet
            .try_set_spec(
                id,
                UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
                    inlets: count,
                    selected_inlet: Some(1),
                    outlet_factors: vec![1.0; usize::from(count)],
                })),
            )
            .unwrap();
        let unit = flowsheet.unit(id).unwrap();
        let rect = unit_block_rect(unit, Pos2::ZERO);
        for (direction, x) in [
            (PortDirection::Inlet, rect.left()),
            (PortDirection::Outlet, rect.right()),
        ] {
            let mut y = rect.top();
            for (index, _) in unit
                .ports()
                .iter()
                .enumerate()
                .filter(|(_, port)| port.direction == direction)
            {
                let p = unit_port_pos(unit, Pos2::ZERO, index);
                assert_eq!(p.x, x);
                assert!(p.y - y >= 19.0 && p.y < rect.bottom());
                y = p.y;
            }
        }
    }

    fn canvas() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0))
    }

    fn assert_orthogonal_into_inlet(route: &[Pos2], from: Pos2, to: Pos2) {
        assert_eq!(route.first().copied(), Some(from));
        assert_eq!(route.last().copied(), Some(to));
        for w in route.windows(2) {
            assert!(
                w[0].x == w[1].x || w[0].y == w[1].y,
                "diagonal segment {w:?} in {route:?}"
            );
        }
        let n = route.len();
        let last = route[n - 1] - route[n - 2];
        assert!(
            last.x > 0.0 && last.y == 0.0,
            "must enter from the left: {route:?}"
        );
    }

    #[test]
    fn screen_world_round_trip() {
        let v = Viewport {
            pan: vec2(13.0, -7.0),
            zoom: 1.7,
        };
        let w = pos2(42.0, -3.5);
        let back = v.to_world(canvas(), v.to_screen(canvas(), w));
        assert!(back.distance(w) < 1e-4);
    }

    #[test]
    fn zoom_keeps_anchor_fixed_and_respects_limits() {
        let mut v = Viewport::default();
        let anchor = pos2(400.0, 300.0);
        let before = v.to_world(canvas(), anchor);
        v.zoom_about(canvas(), anchor, 1.5);
        assert!(v.to_world(canvas(), anchor).distance(before) < 1e-3);
        v.zoom_about(canvas(), anchor, 1000.0);
        assert_eq!(v.zoom, ZOOM_RANGE.1);
        v.zoom_about(canvas(), anchor, 1e-6);
        assert_eq!(v.zoom, ZOOM_RANGE.0);
    }

    #[test]
    fn fit_centres_the_world_rect() {
        let mut v = Viewport::default();
        let world = Rect::from_min_max(pos2(-200.0, 0.0), pos2(600.0, 300.0));
        v.fit(canvas(), world);
        let c = v.to_screen(canvas(), world.center());
        assert!(c.distance(canvas().center()) < 1e-3);
    }

    #[test]
    fn nozzles_lie_on_the_symbol_boundary_facing_their_exit() {
        for kind in UnitKind::ALL {
            // Side nozzles of jacketed or coiled vessels sit on the vessel wall,
            // inside the block by the documented inset.
            let rect = block_rect(kind, Pos2::ZERO)
                .shrink2(vec2(side_inset(kind) * block_size(kind).x, 0.0));
            for i in 0..kind.ports().len() {
                let p = port_pos(kind, Pos2::ZERO, i);
                let exit = port_exit(kind, i);
                let on_edge = match (exit.x, exit.y) {
                    (x, _) if x < 0.0 => p.x == rect.left(),
                    (x, _) if x > 0.0 => p.x == rect.right(),
                    (_, y) if y < 0.0 => p.y == rect.top(),
                    _ => p.y == rect.bottom(),
                };
                assert!(on_edge, "{kind} nozzle {i} at {p:?}");
            }
        }
    }

    #[test]
    fn energy_ports_sit_on_the_top_and_bottom_edges() {
        // Heater: energy in at the top; cooler: energy out at the bottom.
        let rect = block_rect(UnitKind::Heater, Pos2::ZERO);
        assert_eq!(port_exit(UnitKind::Heater, 2), vec2(0.0, -1.0));
        assert_eq!(port_pos(UnitKind::Heater, Pos2::ZERO, 2), rect.center_top());
        assert_eq!(port_exit(UnitKind::Cooler, 2), vec2(0.0, 1.0));
        // Two energy ports on the same edge are spread along it.
        let column = UnitKind::DistillationColumn;
        let ports = column.default_ports();
        let all: Vec<_> = (0..ports.len())
            .map(|i| port_pos(column, Pos2::ZERO, i))
            .collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(a.distance(*b) > 1.0, "{column}: overlapping nozzles");
            }
        }
        for kind in UnitKind::ALL {
            let rect = block_rect(kind, Pos2::ZERO);
            for (i, port) in kind.default_ports().iter().enumerate() {
                if port.medium != PortMedium::Energy {
                    continue;
                }
                let p = port_pos(kind, Pos2::ZERO, i);
                let expected_y = match (kind, port.direction, port.name) {
                    // The carbonator exposes vessel heat and gas conditioning on opposite ends.
                    (UnitKind::Carbonator, PortDirection::Outlet, "vessel heat")
                    | (_, PortDirection::Inlet, _) => rect.top(),
                    (_, PortDirection::Outlet, _) => rect.bottom(),
                };
                assert_eq!(p.y, expected_y, "{kind} energy port {i}");
                assert!(
                    rect.x_range().contains(p.x),
                    "{kind} energy port {i} at {p:?}"
                );
            }
        }
    }

    #[test]
    fn energy_inlets_are_entered_vertically() {
        let to = pos2(200.0, 0.0);
        let r = stream_route_into(pos2(0.0, 100.0), vec2(1.0, 0.0), to, vec2(0.0, -1.0));
        let n = r.len();
        assert_eq!(r[n - 1], to);
        assert_eq!(r[n - 2], pos2(200.0, -STUB));
        for w in r.windows(2) {
            assert!(w[0].x == w[1].x || w[0].y == w[1].y, "{r:?}");
        }
        // Side inlets keep the ordinary route.
        let a = pos2(0.0, 0.0);
        assert_eq!(
            stream_route_into(a, vec2(1.0, 0.0), to, vec2(-1.0, 0.0)),
            stream_route(a, vec2(1.0, 0.0), to)
        );
    }

    #[test]
    fn separator_vapor_leaves_top_and_liquid_leaves_bottom() {
        let vapor = port_pos(UnitKind::Separator, Pos2::ZERO, 1);
        let liquid = port_pos(UnitKind::Separator, Pos2::ZERO, 2);
        assert_eq!(port_exit(UnitKind::Separator, 1), vec2(0.0, -1.0));
        assert_eq!(port_exit(UnitKind::Separator, 2), vec2(0.0, 1.0));
        assert!(vapor.y < liquid.y);
        assert_eq!(vapor.x, 0.0);
        let a = port_pos(UnitKind::Mixer, Pos2::ZERO, 0);
        let b = port_pos(UnitKind::Mixer, Pos2::ZERO, 1);
        assert!(a.y < b.y);
    }

    #[test]
    fn straight_and_forward_routes() {
        let right = vec2(1.0, 0.0);
        let (a, b) = (pos2(0.0, 0.0), pos2(200.0, 0.0));
        assert_eq!(stream_route(a, right, b), vec![a, b]);
        let (a, b) = (pos2(0.0, 0.0), pos2(200.0, 80.0));
        let r = stream_route(a, right, b);
        assert_orthogonal_into_inlet(&r, a, b);
        assert_eq!(r.len(), 4);
        assert_eq!(r[1], pos2(100.0, 0.0));
    }

    #[test]
    fn backward_routes_stay_orthogonal() {
        let right = vec2(1.0, 0.0);
        for (a, b) in [
            (pos2(300.0, 0.0), pos2(0.0, 0.0)),
            (pos2(300.0, 0.0), pos2(0.0, 200.0)),
            (pos2(10.0, 0.0), pos2(15.0, 5.0)),
        ] {
            let r = stream_route(a, right, b);
            assert_orthogonal_into_inlet(&r, a, b);
        }
    }

    #[test]
    fn vertical_nozzle_routes() {
        let up = vec2(0.0, -1.0);
        let down = vec2(0.0, 1.0);
        // Vapor up and over to a product above-right: one bend.
        let (a, b) = (pos2(0.0, 0.0), pos2(150.0, -60.0));
        let r = stream_route(a, up, b);
        assert_orthogonal_into_inlet(&r, a, b);
        assert_eq!(r, vec![a, pos2(0.0, -60.0), b]);
        // Target on the "wrong" side or to the left: still orthogonal.
        for b in [pos2(150.0, 60.0), pos2(-150.0, -60.0), pos2(-150.0, 60.0)] {
            assert_orthogonal_into_inlet(&stream_route(a, up, b), a, b);
            assert_orthogonal_into_inlet(&stream_route(a, down, b), a, b);
        }
    }

    #[test]
    fn label_sits_on_the_longest_horizontal_run() {
        let r = vec![
            pos2(0.0, 0.0),
            pos2(20.0, 0.0),
            pos2(20.0, 100.0),
            pos2(120.0, 100.0),
        ];
        assert_eq!(route_label_anchor(&r, 0.0), Some((pos2(70.0, 100.0), true)));
        // The arrowhead zone is excluded, and earlier runs win ties.
        assert_eq!(
            route_label_anchor(&r, 20.0),
            Some((pos2(60.0, 100.0), true))
        );
        let tie = [
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 50.0),
            pos2(220.0, 50.0),
        ];
        assert_eq!(
            route_label_anchor(&tie, 20.0),
            Some((pos2(50.0, 0.0), true))
        );
        let vertical = [pos2(0.0, 0.0), pos2(0.0, 100.0)];
        assert_eq!(
            route_label_anchor(&vertical, 0.0),
            Some((pos2(0.0, 50.0), false))
        );
        assert!(distance_to_polyline(pos2(70.0, 100.0), &r) < 1e-3);
        assert!(distance_to_polyline(pos2(70.0, 40.0), &r) > 40.0);
    }

    #[test]
    fn tags_sit_beside_the_line_without_covering_it() {
        let half = vec2(18.0, 10.0);
        let gap = 3.0;
        // Horizontal run: tag above, its bottom corner `gap` above the line.
        let c = tag_center(pos2(50.0, 0.0), true, half, gap, false);
        assert_eq!(c, pos2(50.0, -13.0));
        assert!(c.y + half.y < 0.0);
        // Vertical run: tag to the right, its left corner `gap` right of the line.
        let c = tag_center(pos2(0.0, 50.0), false, half, gap, false);
        assert_eq!(c, pos2(21.0, 50.0));
        assert!(c.x - half.x > 0.0);
        // Flipped: below a horizontal run, left of a vertical run.
        assert_eq!(
            tag_center(pos2(50.0, 0.0), true, half, gap, true),
            pos2(50.0, 13.0)
        );
        assert_eq!(
            tag_center(pos2(0.0, 50.0), false, half, gap, true),
            pos2(-21.0, 50.0)
        );
    }

    #[test]
    fn line_crossing_detection() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0));
        assert!(line_crosses_rect(&[pos2(-5.0, 5.0), pos2(20.0, 5.0)], rect));
        assert!(line_crosses_rect(&[pos2(5.0, -5.0), pos2(5.0, 20.0)], rect));
        assert!(!line_crosses_rect(
            &[pos2(-5.0, 15.0), pos2(20.0, 15.0)],
            rect
        ));
        assert!(!line_crosses_rect(
            &[pos2(15.0, -5.0), pos2(15.0, 20.0)],
            rect
        ));
    }

    #[test]
    fn tags_of_parallel_streams_do_not_overlap() {
        // Two outlets 20 apart running in parallel, like a splitter's.
        let a = vec![pos2(0.0, 0.0), pos2(100.0, 0.0)];
        let b = vec![pos2(0.0, 20.0), pos2(100.0, 20.0)];
        let lines: Vec<&[Pos2]> = vec![&a, &b];
        let half = vec2(16.0, 9.0);
        let first = place_tag(&a, half, &[3.0], 0.0, &[], &lines, Rect::EVERYTHING).unwrap();
        let first_rect = Rect::from_center_size(first, half * 2.0);
        let second = place_tag(
            &b,
            half,
            &[3.0],
            0.0,
            &[first_rect],
            &lines,
            Rect::EVERYTHING,
        )
        .unwrap();
        let second_rect = Rect::from_center_size(second, half * 2.0);
        assert!(!first_rect.intersects(second_rect), "{first:?} {second:?}");
        // Neither tag covers either line.
        for r in [first_rect, second_rect] {
            assert!(!line_crosses_rect(&a, r) && !line_crosses_rect(&b, r));
        }
    }

    #[test]
    fn tag_avoids_equipment_and_is_omitted_when_boxed_in() {
        let route = vec![pos2(0.0, 0.0), pos2(100.0, 0.0)];
        let lines: Vec<&[Pos2]> = vec![&route];
        let half = vec2(16.0, 9.0);
        let above = Rect::from_min_max(pos2(-50.0, -40.0), pos2(150.0, -1.0));
        let c = place_tag(
            &route,
            half,
            &[3.0],
            0.0,
            &[above],
            &lines,
            Rect::EVERYTHING,
        )
        .unwrap();
        assert!(c.y > 0.0, "should move below the line: {c:?}");
        let middle = Rect::from_min_max(pos2(45.0, -22.0), pos2(55.0, 22.0));
        let shifted = place_tag(
            &route,
            half,
            &[3.0],
            0.0,
            &[middle],
            &lines,
            Rect::EVERYTHING,
        )
        .unwrap();
        assert_eq!(shifted.x, 25.0);
        let below = Rect::from_min_max(pos2(-50.0, 1.0), pos2(150.0, 40.0));
        assert!(
            place_tag(
                &route,
                half,
                &[3.0],
                0.0,
                &[above, below],
                &lines,
                Rect::EVERYTHING
            )
            .is_none()
        );
    }

    #[test]
    fn tag_uses_a_larger_gap_only_with_a_clear_path_to_its_stream() {
        let route = [pos2(0.0, 0.0), pos2(100.0, 0.0)];
        let neighbour = [pos2(0.0, -10.0), pos2(100.0, -10.0)];
        let obstacle = Rect::from_min_max(pos2(40.0, -14.0), pos2(45.0, -7.0));
        let viewport = Rect::from_min_max(pos2(41.0, -45.0), pos2(59.0, 12.0));
        let place = |lines: &[&[Pos2]]| {
            place_tag(
                &route,
                vec2(9.0, 5.0),
                &[3.0, 15.0],
                0.0,
                &[obstacle],
                lines,
                viewport,
            )
        };
        assert_eq!(place(&[&route]), Some(pos2(50.0, -20.0)));
        assert_eq!(place(&[&route, &neighbour]), None);
    }
}
