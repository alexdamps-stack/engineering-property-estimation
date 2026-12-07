//! Drawing tokens for the internal User unit model builder.
//!
//! The caller lays out connection anchors, routes, port targets and labels.
//! These symbols have fixed screen dimensions so the types remain distinct
//! when the graph zoom changes. They are separate from the outer PFD artwork.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use crate::symbols::Theme;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PortKind {
    Scalar,
    Material,
    Energy,
}

impl PortKind {
    fn ink(self, theme: &Theme) -> Color32 {
        match self {
            Self::Scalar => theme.method_ink,
            Self::Material => theme.operating_ink,
            Self::Energy => theme.warning,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PortState {
    Normal,
    Compatible,
    Invalid,
    Focused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ModuleKind {
    Boundary,
    Correlation,
    Balance,
    Property,
    Authored,
}

impl ModuleKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Boundary => "Boundary",
            Self::Correlation => "Correlation",
            Self::Balance => "Balance",
            Self::Property => "Property calculation",
            Self::Authored => "User-authored",
        }
    }

    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Boundary => "I/O",
            Self::Correlation => "f",
            Self::Balance => "BAL",
            Self::Property => "TP",
            Self::Authored => "fx",
        }
    }
}

const PORT_RADIUS: f32 = 4.0;
const STATE_RADIUS: f32 = 8.0;
const WIRE_WIDTH: f32 = 2.0;
const CARD_RADIUS: u8 = 4;

pub(crate) fn draw_port(
    painter: &Painter,
    at: Pos2,
    kind: PortKind,
    state: PortState,
    theme: &Theme,
) {
    let ink = kind.ink(theme);
    match state {
        PortState::Normal | PortState::Invalid => {}
        PortState::Compatible => {
            painter.circle_stroke(at, STATE_RADIUS, Stroke::new(1.5, theme.select));
        }
        PortState::Focused => {
            painter.rect_stroke(
                Rect::from_center_size(at, vec2(2.0 * STATE_RADIUS, 2.0 * STATE_RADIUS)),
                2,
                Stroke::new(2.0, theme.focus),
                StrokeKind::Outside,
            );
        }
    }

    let stroke = Stroke::new(1.5, ink);
    let fill = theme.background;
    match kind {
        PortKind::Scalar => {
            painter.circle(at, PORT_RADIUS, fill, stroke);
        }
        PortKind::Material => {
            painter.rect(
                Rect::from_center_size(at, vec2(2.0 * PORT_RADIUS, 2.0 * PORT_RADIUS)),
                0,
                fill,
                stroke,
                StrokeKind::Middle,
            );
        }
        PortKind::Energy => {
            let radius = PORT_RADIUS + 1.0;
            painter.add(Shape::convex_polygon(
                vec![
                    at + vec2(0.0, -radius),
                    at + vec2(radius, 0.0),
                    at + vec2(0.0, radius),
                    at + vec2(-radius, 0.0),
                ],
                fill,
                stroke,
            ));
        }
    }

    if state == PortState::Invalid {
        draw_cross(painter, at, theme);
    }
}

/// Paint a directed route supplied in output-to-input order.
pub(crate) fn draw_wire(
    painter: &Painter,
    points: &[Pos2],
    kind: PortKind,
    invalid: bool,
    theme: &Theme,
) {
    if !painter.clip_rect().is_positive() {
        return;
    }
    let Some(end) = points.last().copied() else {
        return;
    };
    let Some(previous) = points.iter().rev().copied().find(|&point| point != end) else {
        return;
    };
    let ink = if invalid {
        theme.error
    } else {
        kind.ink(theme)
    };
    let stroke = Stroke::new(WIRE_WIDTH, ink);
    match kind {
        PortKind::Material => {
            painter.line(points.to_vec(), stroke);
        }
        PortKind::Scalar | PortKind::Energy => {
            // Project positions can be far off screen. Generate marks only for
            // visible runs so a long wire never allocates millions of shapes.
            let clip = painter.clip_rect().expand(12.0);
            let paint_run = |run: &[Pos2]| match kind {
                PortKind::Scalar => painter.extend(Shape::dotted_line(run, ink, 5.0, 1.15)),
                _ => painter.extend(Shape::dashed_line(run, stroke, 7.0, 4.0)),
            };
            if points.iter().all(|&point| clip.contains(point)) {
                paint_run(points);
            } else {
                for segment in points.windows(2) {
                    if clip.intersects(Rect::from_two_pos(segment[0], segment[1])) {
                        paint_run(&[clip.clamp(segment[0]), clip.clamp(segment[1])]);
                    }
                }
            }
        }
    }

    // Keep the open arrow just clear of the receiving port at the anchor.
    let segment = end - previous;
    let wing = (segment.length() - 7.0).clamp(0.0, 5.0);
    if wing >= 2.0 {
        let direction = segment.normalized();
        let tip = end - direction * 7.0;
        let back = tip - direction * wing;
        let side = vec2(-direction.y, direction.x) * (wing / 2.0);
        painter.line(vec![back + side, tip, back - side], stroke);
    }

    if invalid {
        let middle = previous.lerp(end, 0.5);
        painter.circle_filled(middle, 6.0, theme.background);
        draw_cross(painter, middle, theme);
    }
}

fn draw_cross(painter: &Painter, at: Pos2, theme: &Theme) {
    let stroke = Stroke::new(2.0, theme.error);
    for offset in [vec2(4.0, 4.0), vec2(4.0, -4.0)] {
        painter.line_segment([at - offset, at + offset], stroke);
    }
}

/// Paint below card labels and controls. Focus can coexist with selection.
pub(crate) fn draw_card(
    painter: &Painter,
    rect: Rect,
    selected: bool,
    focused: bool,
    theme: &Theme,
) {
    let (fill, stroke) = if selected {
        (theme.select_fill, Stroke::new(2.0, theme.select))
    } else {
        (theme.background, Stroke::new(1.0, theme.stale))
    };
    painter.rect(rect, CARD_RADIUS, fill, stroke, StrokeKind::Inside);
    if focused {
        painter.rect_stroke(
            rect.expand(3.0),
            CARD_RADIUS,
            Stroke::new(2.0, theme.focus),
            StrokeKind::Outside,
        );
    }
}
