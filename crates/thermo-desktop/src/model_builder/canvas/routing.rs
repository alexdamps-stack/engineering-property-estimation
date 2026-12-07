use std::cmp::Reverse;
use std::collections::BinaryHeap;

use eframe::egui::{Pos2, Rect, pos2, vec2};

use crate::view::line_crosses_rect;

/// The outer runs keep the source and receiving arrow aligned to their ports.
/// A narrower clearance lets routes through gaps left by hand-placed cards.
pub(super) fn around_cards(
    from: Pos2,
    to: Pos2,
    from_card: Rect,
    to_card: Rect,
    cards: &[Rect],
) -> Option<Vec<Pos2>> {
    for (clearance, stub) in [(7.0, 18.0), (2.0, 9.0), (0.25, 2.0)] {
        let start = from + vec2(stub, 0.0);
        let end = to - vec2(stub, 0.0);
        let clear_stub = |port, outer, owner| {
            cards
                .iter()
                .all(|&card| card == owner || !line_crosses_rect(&[port, outer], card.shrink(0.01)))
        };
        if !clear_stub(from, start, from_card) || !clear_stub(to, end, to_card) {
            continue;
        }
        let obstacles: Vec<_> = cards.iter().map(|card| card.expand(clearance)).collect();
        let clear = |a, b| {
            obstacles
                .iter()
                .all(|card| !line_crosses_rect(&[a, b], card.shrink(0.01)))
        };
        let corners = [pos2(start.x, end.y), pos2(end.x, start.y)];
        let middle = if start.x <= end.x && start.y == end.y && clear(start, end) {
            Some(vec![start, end])
        } else if start.x <= end.x
            && let Some(&via) = corners
                .iter()
                .find(|&&via| clear(start, via) && clear(via, end))
        {
            Some(vec![start, via, end])
        } else {
            search(start, end, &obstacles, clear)
        };
        if let Some(middle) = middle {
            return Some(remove_collinear(
                std::iter::once(from)
                    .chain(middle)
                    .chain(std::iter::once(to)),
            ));
        }
    }
    None
}

/// Search the intersections of the port coordinates and obstacle boundaries.
/// Charge for turns as well as length so equal-length paths have fewer jogs.
fn search(
    start: Pos2,
    end: Pos2,
    obstacles: &[Rect],
    clear: impl Fn(Pos2, Pos2) -> bool,
) -> Option<Vec<Pos2>> {
    let coordinates = |start, end, edge: fn(&Rect) -> [f32; 2]| {
        let mut lanes: Vec<_> = obstacles
            .iter()
            .flat_map(edge)
            .chain([start, end])
            .collect();
        lanes.sort_by(f32::total_cmp);
        lanes.dedup_by(|a, b| a.total_cmp(b).is_eq());
        lanes
    };
    let columns = coordinates(start.x, end.x, |rect| [rect.left(), rect.right()]);
    let rows = coordinates(start.y, end.y, |rect| [rect.top(), rect.bottom()]);
    let width = columns.len();
    let height = rows.len();
    let index = |point: Pos2| {
        let x = columns
            .binary_search_by(|value| value.total_cmp(&point.x))
            .ok()?;
        let y = rows
            .binary_search_by(|value| value.total_cmp(&point.y))
            .ok()?;
        Some(y * width + x)
    };
    let start_node = index(start)? * 2;
    let end_point = index(end)?;
    let node_count = width * height * 2;
    let mut previous = vec![None; node_count];
    let mut distance = vec![u64::MAX; node_count];
    let mut pending = BinaryHeap::new();
    let length = |a: Pos2, b: Pos2| {
        let delta = (a - b).abs();
        ((delta.x + delta.y) * 1024.0).ceil() as u64
    };
    distance[start_node] = 0;
    pending.push(Reverse((length(start, end), 0, start_node)));
    let mut goal = None;
    while let Some(Reverse((_, cost, node))) = pending.pop() {
        if cost != distance[node] {
            continue;
        }
        if node / 2 == end_point {
            goal = Some(node);
            break;
        }
        let x = (node / 2) % width;
        let y = (node / 2) / width;
        let here = pos2(columns[x], rows[y]);
        let neighbors = [
            (x.checked_sub(1), Some(y), 0),
            ((x + 1 < width).then_some(x + 1), Some(y), 0),
            (Some(x), y.checked_sub(1), 1),
            (Some(x), (y + 1 < height).then_some(y + 1), 1),
        ];
        for (x, y, axis) in neighbors {
            let (Some(x), Some(y)) = (x, y) else { continue };
            let point = pos2(columns[x], rows[y]);
            let next = (y * width + x) * 2 + axis;
            let turn = if axis == node % 2 { 0 } else { 12 * 1024 };
            let next_cost = cost + length(here, point) + turn;
            if next_cost < distance[next] && clear(here, point) {
                distance[next] = next_cost;
                previous[next] = Some(node);
                pending.push(Reverse((next_cost + length(point, end), next_cost, next)));
            }
        }
    }
    let mut node = goal?;
    let mut path = vec![end];
    while let Some(parent) = previous[node] {
        node = parent;
        let point = node / 2;
        path.push(pos2(columns[point % width], rows[point / width]));
    }
    path.reverse();
    Some(path)
}

fn remove_collinear(points: impl IntoIterator<Item = Pos2>) -> Vec<Pos2> {
    let mut path: Vec<Pos2> = Vec::new();
    for point in points {
        if path.last() == Some(&point) {
            continue;
        }
        if let [.., a, b] = path.as_slice() {
            let first = *b - *a;
            let next = point - *b;
            if (first.x == 0.0 && next.x == 0.0 || first.y == 0.0 && next.y == 0.0)
                && first.dot(next) > 0.0
            {
                path.pop();
            }
        }
        path.push(point);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlet_route_clears_the_balance_card_and_tracks_layout_changes() {
        for scale in [0.75, 1.0, 1.65] {
            let card = |x, y, height| {
                Rect::from_min_size(
                    pos2(x * scale, y * scale),
                    vec2(234.0 * scale, height * scale),
                )
            };
            let inlet = card(12.0, 150.0, 96.0);
            let law = card(286.0, 12.0, 122.0);
            let balance = card(563.0, 200.0, 122.0);
            let properties = card(286.0, 220.0, 122.0);
            let outlet = card(840.0, 150.0, 70.0);
            let from = pos2(properties.right(), properties.top() + 49.0 * scale);
            let to = pos2(outlet.left(), outlet.top() + 49.0 * scale);
            let route = around_cards(
                from,
                to,
                properties,
                outlet,
                &[inlet, law, balance, properties, outlet],
            )
            .unwrap();
            assert_eq!(route.first(), Some(&from));
            assert_eq!(route.last(), Some(&to));
            assert!(!line_crosses_rect(&route, balance));
            let approach = to - route[route.len() - 2];
            assert!(approach.x >= 16.0 && approach.y == 0.0);

            let moved_balance = balance.translate(vec2(0.0, 150.0 * scale));
            let new_route = around_cards(
                from,
                to,
                properties,
                outlet,
                &[inlet, law, moved_balance, properties, outlet],
            )
            .unwrap();
            assert_ne!(route, new_route);
            assert!(!line_crosses_rect(&new_route, moved_balance));
        }
    }
}
