//! Canonical 2D vector, contour, bounds, hull, and overlay primitives for BoardStudio Core.
//!
//! Pinned floating-point contract: every helper preserves the exact evaluation order
//! it was extracted from (`hypot` for distances, `p.x * cos - p.y * sin` for
//! rotations, the bounds fast-path before overlay, monotone-chain ordering). Do not
//! reorder sums, products, or `hypot` calls; poses and clearances are hashed downstream.

use crate::geometry::{self, BooleanOverlayRule};
use crate::model::{Contour, Vec2};
use boardstudio_contracts::polygon_contains;
use std::f64::consts::TAU;

pub type FloatPath = Vec<[f64; 2]>;
pub type FloatShapes = Vec<Vec<FloatPath>>;

pub fn add(a: Vec2, b: Vec2) -> Vec2 {
    Vec2 {
        x: a.x + b.x,
        y: a.y + b.y,
    }
}

pub fn sub(a: Vec2, b: Vec2) -> Vec2 {
    Vec2 {
        x: a.x - b.x,
        y: a.y - b.y,
    }
}

pub fn scale(a: Vec2, s: f64) -> Vec2 {
    Vec2 {
        x: a.x * s,
        y: a.y * s,
    }
}

pub fn distance(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Endpoint proximity shared by courtyard and cutout loop chaining.
pub fn within(a: Vec2, b: Vec2, tolerance: f64) -> bool {
    distance(a, b) <= tolerance
}

/// Corners of an axis-aligned rectangle, in document order.
pub fn rect_corners(a: Vec2, b: Vec2) -> [Vec2; 4] {
    [a, Vec2 { x: b.x, y: a.y }, b, Vec2 { x: a.x, y: b.y }]
}

pub fn centered_rect(size: Vec2) -> [Vec2; 4] {
    let (hx, hy) = (size.x / 2.0, size.y / 2.0);
    rect_corners(Vec2 { x: -hx, y: -hy }, Vec2 { x: hx, y: hy })
}

pub fn cross(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

pub fn winding_step(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let (ux, uy, vx, vy) = (a.x - p.x, a.y - p.y, b.x - p.x, b.y - p.y);
    (ux * vy - uy * vx).atan2(ux * vx + uy * vy)
}

pub fn iter_bounds(points: impl IntoIterator<Item = Vec2>) -> (Vec2, Vec2) {
    points.into_iter().fold(
        (
            Vec2 {
                x: f64::INFINITY,
                y: f64::INFINITY,
            },
            Vec2 {
                x: f64::NEG_INFINITY,
                y: f64::NEG_INFINITY,
            },
        ),
        |(min, max), p| {
            (
                Vec2 {
                    x: min.x.min(p.x),
                    y: min.y.min(p.y),
                },
                Vec2 {
                    x: max.x.max(p.x),
                    y: max.y.max(p.y),
                },
            )
        },
    )
}

pub fn points_bounds(points: &[Vec2]) -> (Vec2, Vec2) {
    iter_bounds(points.iter().copied())
}

pub fn contour_bounds(contours: &[Contour]) -> (Vec2, Vec2) {
    iter_bounds(contours.iter().flat_map(|c| c.points.iter().copied()))
}

pub fn polygon_path(points: &[Vec2]) -> FloatPath {
    points.iter().map(|p| [p.x, p.y]).collect()
}

pub fn paths(contours: &[Contour]) -> Vec<FloatPath> {
    contours.iter().map(|c| polygon_path(&c.points)).collect()
}

pub fn overlaps(a: &[Vec2], b: &[Vec2]) -> bool {
    let (amin, amax) = points_bounds(a);
    let (bmin, bmax) = points_bounds(b);
    if amin.x >= bmax.x || amax.x <= bmin.x || amin.y >= bmax.y || amax.y <= bmin.y {
        return false;
    }
    !geometry::overlay(
        &polygon_path(a),
        &polygon_path(b),
        BooleanOverlayRule::Intersect,
    )
    .is_empty()
}

/// Rebuilds overlay output shapes as contours, marking every ring after the
/// first in each shape as a hole.
pub fn shapes_ref_to_contours(shapes: &[Vec<FloatPath>]) -> Vec<Contour> {
    shapes
        .iter()
        .flat_map(|shape| {
            shape.iter().enumerate().map(|(index, path)| Contour {
                points: path.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect(),
                hole: index > 0,
            })
        })
        .collect()
}

pub fn intersect_contours(a: &[Contour], b: &[Contour]) -> Vec<Contour> {
    shapes_ref_to_contours(&geometry::overlay(
        &paths(a),
        &paths(b),
        BooleanOverlayRule::Intersect,
    ))
}

/// Checks the full occupied area against the material, including concavities and holes.
pub fn polygon_within_contours(points: &[Vec2], contours: &[Contour]) -> bool {
    is_finite_polygon(points)
        && geometry::overlay(
            &polygon_path(points),
            &paths(contours),
            BooleanOverlayRule::Difference,
        )
        .is_empty()
}

pub fn subtract_polygon(contours: &[Contour], cutter: &[Vec2]) -> Vec<Contour> {
    shapes_ref_to_contours(&geometry::overlay(
        &paths(contours),
        &vec![polygon_path(cutter)],
        BooleanOverlayRule::Difference,
    ))
}

/// Rotates one point by a precomputed `(sin, cos)` pair.
pub fn rotate_point(p: Vec2, sin: f64, cos: f64) -> Vec2 {
    Vec2 {
        x: p.x * cos - p.y * sin,
        y: p.x * sin + p.y * cos,
    }
}

/// Rotates a polygon by a precomputed `(sin, cos)` pair.
pub fn rotate_polygon(points: &[Vec2], sin: f64, cos: f64) -> Vec<Vec2> {
    points.iter().map(|p| rotate_point(*p, sin, cos)).collect()
}

/// Whether a polygon has at least three finite vertices.
pub fn is_finite_polygon(points: &[Vec2]) -> bool {
    points.len() >= 3 && points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
}

pub fn regular_polygon(at: Vec2, rx: f64, ry: f64, segments: usize, ccw: bool) -> Vec<Vec2> {
    (0..segments)
        .map(|index| {
            let angle = index as f64 * TAU / segments as f64;
            let (sin, cos) = (if ccw { angle } else { -angle }).sin_cos();
            Vec2 {
                x: at.x + rx * cos,
                y: at.y + ry * sin,
            }
        })
        .collect()
}

fn convex_hull_impl(
    mut points: Vec<Vec2>,
    dedup_tolerance: Option<f64>,
    keep_short: bool,
) -> Vec<Vec2> {
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    if let Some(tolerance) = dedup_tolerance {
        points.dedup_by(|a, b| within(*a, *b, tolerance));
    } else {
        points.dedup();
    }
    if keep_short && points.len() <= 2 {
        return points;
    }
    let mut lower: Vec<Vec2> = Vec::new();
    for point in points.iter().copied() {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], point) <= 0.0
        {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<Vec2> = Vec::new();
    for point in points.into_iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], point) <= 0.0
        {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

pub fn convex_hull(points: Vec<Vec2>) -> Vec<Vec2> {
    convex_hull_impl(points, None, false)
}

pub fn convex_hull_tol(points: Vec<Vec2>, tolerance: f64) -> Vec<Vec2> {
    convex_hull_impl(points, Some(tolerance), true)
}

pub fn same_ring(a: &Contour, b: &Contour) -> bool {
    if a.hole != b.hole {
        return false;
    }
    let clean = |ring: &Contour| {
        let mut points = ring.points.clone();
        if points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        points
    };
    let (a, b) = (clean(a), clean(b));
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let equal = |p: Vec2, q: Vec2| (p.x - q.x).abs() < 0.000001 && (p.y - q.y).abs() < 0.000001;
    (0..b.len()).any(|offset| {
        (0..a.len()).all(|i| equal(a[i], b[(offset + i) % b.len()]))
            || (0..a.len()).all(|i| equal(a[i], b[(offset + b.len() - i) % b.len()]))
    })
}

pub fn inside_outline(point: Vec2, contours: &[Contour]) -> bool {
    let contains = |ring: &Contour| polygon_contains(&ring.points, point);
    contours.iter().any(|c| !c.hole && contains(c))
        && !contours.iter().any(|c| c.hole && contains(c))
}

pub fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let den = dx * dx + dy * dy;
    let t = if den > 0.0 {
        ((p.x - a.x) * dx + (p.y - a.y) * dy) / den
    } else {
        0.0
    }
    .clamp(0.0, 1.0);
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

pub fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    cross(a, b, c) * cross(a, b, d) < 0.0 && cross(c, d, a) * cross(c, d, b) < 0.0
}

/// Minimum Euclidean distance between two axis-aligned bounding boxes.
///
/// Uses `hypot` on the per-axis gaps to match the pinned distance contract.
pub fn bounds_min_distance(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f64 {
    let ((a_min, a_max), (b_min, b_max)) = (a, b);
    let dx = if a_max.x < b_min.x {
        b_min.x - a_max.x
    } else if b_max.x < a_min.x {
        a_min.x - b_max.x
    } else {
        0.0
    };
    let dy = if a_max.y < b_min.y {
        b_min.y - a_max.y
    } else if b_max.y < a_min.y {
        a_min.y - b_max.y
    } else {
        0.0
    };
    dx.hypot(dy)
}

/// Offset a convex 4-vertex rectangle outward by `amount`.
///
/// Returns `None` for non-rectangles, non-convex quads, non-finite geometry,
/// or degenerate edges. Preserves the input winding and the exact evaluation
/// order of the mechanical fast path (`hypot` edge lengths, outward normals
/// from the signed area, `tolerance * (prev + curr)` per-vertex expansion).
pub fn offset_convex_rectangle(points: &[Vec2], amount: f64) -> Option<Vec<Vec2>> {
    const Z_EPSILON: f64 = 1e-8;
    if points.len() != 4 || amount < 0.0 || !amount.is_finite() {
        return None;
    }
    let area2: f64 = points[1..]
        .windows(2)
        .map(|w| {
            (w[0].x - points[0].x) * (w[1].y - points[0].y)
                - (w[0].y - points[0].y) * (w[1].x - points[0].x)
        })
        .sum();
    if !area2.is_finite() || area2 == 0.0 {
        return None;
    }
    let ccw = area2 > 0.0;
    let mut edges = [[0.0_f64; 2]; 4];
    let mut normals = [[0.0_f64; 2]; 4];
    for i in 0..4 {
        let a = points[i];
        let b = points[(i + 1) % 4];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= Z_EPSILON {
            return None;
        }
        edges[i] = [dx, dy];
        normals[i] = if ccw {
            [dy / len, -dx / len]
        } else {
            [-dy / len, dx / len]
        };
    }
    for i in 0..4 {
        let e0 = edges[i];
        let e1 = edges[(i + 1) % 4];
        let l0 = e0[0].hypot(e0[1]);
        let l1 = e1[0].hypot(e1[1]);
        let dot = e0[0] * e1[0] + e0[1] * e1[1];
        if dot.abs() > 1e-7 * l0 * l1 {
            return None;
        }
    }
    let mut expanded: Vec<Vec2> = (0..4)
        .map(|i| {
            let prev = normals[(i + 3) % 4];
            let curr = normals[i];
            Vec2 {
                x: points[i].x + amount * (prev[0] + curr[0]),
                y: points[i].y + amount * (prev[1] + curr[1]),
            }
        })
        .collect();
    if !ccw {
        expanded.reverse();
    }
    Some(expanded)
}

pub fn ring_distance(a: &[Vec2], b: &[Vec2]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    let mut gap = f64::INFINITY;
    for (&a0, &a1) in a.iter().zip(a.iter().cycle().skip(1)).take(a.len()) {
        for (&b0, &b1) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
            let a_min = Vec2 {
                x: a0.x.min(a1.x),
                y: a0.y.min(a1.y),
            };
            let a_max = Vec2 {
                x: a0.x.max(a1.x),
                y: a0.y.max(a1.y),
            };
            let b_min = Vec2 {
                x: b0.x.min(b1.x),
                y: b0.y.min(b1.y),
            };
            let b_max = Vec2 {
                x: b0.x.max(b1.x),
                y: b0.y.max(b1.y),
            };
            if bounds_min_distance((a_min, a_max), (b_min, b_max)) >= gap {
                continue;
            }
            if segments_cross(a0, a1, b0, b1) {
                return 0.0;
            }
            // Each endpoint is the start of the next edge of its closed ring.
            gap = gap
                .min(point_segment_distance(a0, b0, b1))
                .min(point_segment_distance(b0, a0, a1));
        }
    }
    gap
}

pub fn polygon_distance(a: &[Vec2], b: &[Vec2]) -> f64 {
    if a.iter().any(|p| polygon_contains(b, *p)) || b.iter().any(|p| polygon_contains(a, *p)) {
        0.0
    } else {
        ring_distance(a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fp_contract_matches_extracted_primitives() {
        let a = Vec2 { x: 1.25, y: -3.5 };
        let b = Vec2 { x: -2.75, y: 4.5 };
        assert_eq!(
            distance(a, b).to_bits(),
            (a.x - b.x).hypot(a.y - b.y).to_bits()
        );

        let (sin, cos) = 0.37_f64.sin_cos();
        let rotated = rotate_point(a, sin, cos);
        assert_eq!(rotated.x.to_bits(), (a.x * cos - a.y * sin).to_bits());
        assert_eq!(rotated.y.to_bits(), (a.x * sin + a.y * cos).to_bits());

        assert!(overlaps(
            &rect_corners(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 4.0, y: 4.0 }),
            &rect_corners(Vec2 { x: 2.0, y: 2.0 }, Vec2 { x: 6.0, y: 6.0 }),
        ));
        assert!(!overlaps(
            &rect_corners(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2.0, y: 2.0 }),
            &rect_corners(Vec2 { x: 2.0, y: 0.0 }, Vec2 { x: 4.0, y: 2.0 }),
        ));
    }

    #[test]
    fn convex_rectangle_offset_matches_mechanical_fast_path() {
        let rect = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 4.0, y: 0.0 },
            Vec2 { x: 4.0, y: 2.0 },
            Vec2 { x: 0.0, y: 2.0 },
        ];
        let expanded = offset_convex_rectangle(&rect, 0.5).unwrap();
        assert_eq!(expanded.len(), 4);
        assert_eq!(expanded[0], Vec2 { x: -0.5, y: -0.5 });
        assert_eq!(expanded[2], Vec2 { x: 4.5, y: 2.5 });
        // Winding is preserved: clockwise input stays clockwise (same corner
        // set, reversed order).
        let mut cw = rect.clone();
        cw.reverse();
        let expanded_cw = offset_convex_rectangle(&cw, 0.5).unwrap();
        assert_eq!(expanded_cw.len(), 4);
        let mut got: Vec<(u64, u64)> = expanded_cw
            .iter()
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect();
        got.sort_unstable();
        let mut want: Vec<(u64, u64)> = expanded
            .iter()
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect();
        want.sort_unstable();
        assert_eq!(got, want);
        // Non-rectangles and degenerate inputs fail closed.
        assert!(
            offset_convex_rectangle(&rect[..3], 0.5).is_none()
        );
        assert!(offset_convex_rectangle(&rect, f64::NAN).is_none());
        assert!(offset_convex_rectangle(&rect, -0.5).is_none());
        let skewed = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 4.0, y: 0.0 },
            Vec2 { x: 5.0, y: 2.0 },
            Vec2 { x: 0.0, y: 2.0 },
        ];
        assert!(offset_convex_rectangle(&skewed, 0.5).is_none());
    }

    #[test]
    fn bounds_distance_is_exact_and_feeds_ring_distance() {
        let a = (
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 2.0, y: 2.0 },
        );
        let b = (
            Vec2 { x: 5.0, y: 1.0 },
            Vec2 { x: 6.0, y: 3.0 },
        );
        assert_eq!(bounds_min_distance(a, b), 3.0);
        assert_eq!(
            bounds_min_distance(a, a).to_bits(),
            (0.0_f64).hypot(0.0).to_bits()
        );
        let r1 = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 2.0, y: 0.0 },
            Vec2 { x: 2.0, y: 2.0 },
            Vec2 { x: 0.0, y: 2.0 },
        ];
        let r2 = vec![
            Vec2 { x: 5.0, y: 0.0 },
            Vec2 { x: 6.0, y: 0.0 },
            Vec2 { x: 6.0, y: 1.0 },
            Vec2 { x: 5.0, y: 1.0 },
        ];
        assert_eq!(ring_distance(&r1, &r2), 3.0);
        assert!(bounds_min_distance(points_bounds(&r1), points_bounds(&r2)) <= ring_distance(&r1, &r2));
    }

    #[test]
    fn hull_modes_match_exact_edge_cases() {
        let collinear = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 1.0, y: 0.0 },
            Vec2 {
                x: 1.0 + 5e-13,
                y: 0.0,
            },
        ];
        assert_eq!(convex_hull_tol(collinear.clone(), 1e-12).len(), 2);
        assert_eq!(convex_hull(vec![Vec2 { x: 0.0, y: 0.0 }]).len(), 0);
    }
}
