//! Shared SVG `points` formatting for 2D board and footprint previews.
//!
//! Several presenters flatten `Vec2` outlines into the space-separated `x,y`
//! pairs an SVG `polygon` takes; they share this one helper so the formatting
//! cannot drift between workspaces.
use boardstudio_model::model::Vec2;
use std::fmt::Write;

/// Format `(x, y)` pairs joined by `separator` into a pre-sized SVG string.
pub fn join_xy_pairs(points: impl IntoIterator<Item = (f64, f64)>, separator: &str) -> String {
    let iter = points.into_iter();
    let (lower, _) = iter.size_hint();
    let mut out = String::with_capacity(lower * (13 + separator.len()));
    for (index, (x, y)) in iter.enumerate() {
        if index > 0 {
            out.push_str(separator);
        }
        let _ = write!(out, "{x},{y}");
    }
    out
}

/// Format `points` as the space-separated `x,y` pairs an SVG `polygon` takes.
pub fn polygon_points(points: &[Vec2]) -> String {
    polygon_points_joined(points, " ")
}

/// Format an iterator of `Vec2` points joined by `separator` (e.g., `" "` or `"L"`).
pub fn polygon_points_joined<'a>(
    points: impl IntoIterator<Item = &'a Vec2>,
    separator: &str,
) -> String {
    join_xy_pairs(
        points.into_iter().map(|point| (point.x, point.y)),
        separator,
    )
}

/// Format a 2D display polygon (such as a board outline contour) for SVG,
/// applying sub-pixel Douglas-Peucker simplification (0.05 mm tolerance) when
/// dense fillet tessellation produces > 24 vertices. Core/CAD geometry and
/// interactive outline handles remain untouched.
pub fn polygon_points_display(points: &[Vec2]) -> String {
    const DISPLAY_TOLERANCE_MM: f64 = 0.15;
    if points.len() <= 24 {
        return polygon_points(points);
    }
    let simplified = simplify_closed_ring(points, DISPLAY_TOLERANCE_MM);
    polygon_points(&simplified)
}

fn simplify_closed_ring(points: &[Vec2], epsilon: f64) -> Vec<Vec2> {
    let n = points.len();
    if n <= 4 {
        return points.to_vec();
    }
    let eps2 = epsilon * epsilon;
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0_usize, n - 1)];
    while let Some((start, end)) = stack.pop() {
        let a = points[start];
        let b = points[end];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len2 = dx * dx + dy * dy;
        let mut max_d2 = 0.0_f64;
        let mut split = None;
        for (index, p) in points.iter().enumerate().take(end).skip(start + 1) {
            let d2 = if len2 == 0.0 {
                (p.x - a.x).powi(2) + (p.y - a.y).powi(2)
            } else {
                let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
                let qx = a.x + t * dx;
                let qy = a.y + t * dy;
                (p.x - qx).powi(2) + (p.y - qy).powi(2)
            };
            if d2 > max_d2 {
                max_d2 = d2;
                split = Some(index);
            }
        }
        if max_d2 > eps2
            && let Some(mid) = split
        {
            keep[mid] = true;
            stack.push((start, mid));
            stack.push((mid, end));
        }
    }
    let simplified: Vec<Vec2> = points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| keep[i].then_some(*p))
        .collect();
    if simplified.len() >= 3 {
        simplified
    } else {
        points.to_vec()
    }
}

#[cfg(test)]
mod behavior_tests;
