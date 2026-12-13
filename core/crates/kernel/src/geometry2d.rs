//! Canonical 2D vector, contour, bounds, hull, and overlay primitives for BoardStudio Core.
//!
//! Pinned floating-point contract: every helper preserves the exact evaluation order
//! it was extracted from (`hypot` for distances, `p.x * cos - p.y * sin` for
//! rotations, the bounds fast-path before overlay, monotone-chain ordering). Do not
//! reorder sums, products, or `hypot` calls; poses and clearances are hashed downstream.

use crate::model::{Contour, Pose2, Side, Vec2};
use boardstudio_contracts::{path_signed_area, polygon_contains, polygon_signed_area};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::i_shape::source::float::resource::ShapeResource;
use std::f64::consts::TAU;

// Millimetre coordinates are quantized to a micrometre before clipping.
pub(crate) const SCALE: f64 = 1_000.0;
pub(crate) const MAX_CHORD_ERROR_MM: f64 = 0.05;
pub(crate) const MAX_ARC_SEGMENTS: usize = 1024;
pub(crate) const MAX_PERSISTED_OUTLINE_POINTS: usize = 1024;

/// Tolerance (mm) for the exact Jordan-curve fast paths in [`overlaps`] and
/// [`polygon_within_contours`]: geometry separated by more than this cannot
/// touch, so containment answers are exact and only nearer geometry falls back
/// to `i_overlay`. Far below the 1 µm integer grid used by case preparation.
const CONTAINMENT_EPS: f64 = 1e-6;

pub type FloatPath = Vec<[f64; 2]>;
pub type FloatShapes = Vec<Vec<FloatPath>>;

/// Boolean operations supported by the shared contour geometry operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOverlayRule {
    Union,
    Difference,
    Intersect,
}

impl From<BooleanOverlayRule> for OverlayRule {
    fn from(rule: BooleanOverlayRule) -> Self {
        match rule {
            BooleanOverlayRule::Union => OverlayRule::Union,
            BooleanOverlayRule::Difference => OverlayRule::Difference,
            BooleanOverlayRule::Intersect => OverlayRule::Intersect,
        }
    }
}

/// Even-odd boolean overlay between any two geometric resources: single
/// contours, contour collections or shape collections.
pub fn overlay(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: BooleanOverlayRule,
) -> Vec<Vec<Vec<[f64; 2]>>> {
    subject.overlay(clip, rule.into(), FillRule::EvenOdd)
}

/// Working buffers for a sequence of outline operations.
pub struct OutlineClipper(FloatOverlay<[f64; 2]>);

impl Default for OutlineClipper {
    fn default() -> Self {
        Self(FloatOverlay::new_empty(
            Default::default(),
            Default::default(),
            0,
        ))
    }
}

impl OutlineClipper {
    pub(crate) fn overlay(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
        rule: OverlayRule,
        fill: FillRule,
    ) -> FloatShapes {
        // Recompute the adapter from exactly these inputs, as SingleFloatOverlay
        // does. Reusing the buffers preserves ordered clipping and rounding.
        self.0.reinit_with_subj_and_clip(subject, clip);
        self.0.overlay(rule, fill)
    }

    /// Non-zero overlay reusing this clipper's buffers. Same orientation
    /// invariant as `overlay_non_zero`: every subject and clip shape must be
    /// CCW outer / CW hole so winding stays in `{0, 1}` per shape.
    pub fn overlay_non_zero(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
        rule: BooleanOverlayRule,
    ) -> FloatShapes {
        self.overlay(subject, clip, rule.into(), FillRule::NonZero)
    }

    /// Even-odd union reusing this clipper's buffers (bit-identical to a
    /// fresh [`overlay`] call on the same inputs; see `overlay`).
    pub fn union(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> FloatShapes {
        self.overlay(subject, clip, OverlayRule::Union, FillRule::EvenOdd)
    }

    /// Even-odd intersection reusing this clipper's buffers (bit-identical
    /// to a fresh [`overlay`] call on the same inputs; see `overlay`).
    pub fn intersect(
        &mut self,
        subject: &(impl ShapeResource<[f64; 2]> + ?Sized),
        clip: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> FloatShapes {
        self.overlay(subject, clip, OverlayRule::Intersect, FillRule::EvenOdd)
    }

    /// Even-odd difference from the current board's material contours.
    pub fn difference(
        &mut self,
        required: &(impl ShapeResource<[f64; 2]> + ?Sized),
        material: &(impl ShapeResource<[f64; 2]> + ?Sized),
    ) -> FloatShapes {
        self.overlay(
            required,
            material,
            OverlayRule::Difference,
            FillRule::EvenOdd,
        )
    }
}

/// Transform a part-local 2D point into world coordinates: mirror across X on the back side,
/// rotate and translate by the pose.
///
/// This is the single shared part-to-world 2D transform. Its floating-point
/// evaluation order is pinned (poses are persisted and hashed): keep
/// `pose.at.x + x * cos - point.y * sin` /
/// `pose.at.y + x * sin + point.y * cos` with
/// `(pose.rotation.to_radians()).sin_cos()`, as `part_to_world_bit_order` pins.
pub fn part_to_world(point: Vec2, pose: &Pose2, side: Side) -> Vec2 {
    let x = if side == Side::Back {
        -point.x
    } else {
        point.x
    };
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    Vec2 {
        x: pose.at.x + x * cos - point.y * sin,
        y: pose.at.y + x * sin + point.y * cos,
    }
}

pub(crate) fn snap(value: f64) -> f64 {
    (value * SCALE).round() / SCALE
}

pub(crate) fn snap_path(path: &mut FloatPath) {
    for p in path.iter_mut() {
        *p = [snap(p[0]), snap(p[1])];
    }
    path.dedup();
    if path.len() > 1 && path.first() == path.last() {
        path.pop();
    }
}

pub(crate) fn quantize_point(p: Vec2) -> [f64; 2] {
    [snap(p.x), snap(p.y)]
}

pub(crate) fn rounded_rect_path(center: Vec2, size: Vec2, radius: f64) -> FloatPath {
    let hx = size.x / 2.0;
    let hy = size.y / 2.0;
    let r = radius.max(0.0).min(hx).min(hy);
    if r == 0.0 {
        return vec![
            quantize_point(Vec2 {
                x: center.x - hx,
                y: center.y - hy,
            }),
            quantize_point(Vec2 {
                x: center.x + hx,
                y: center.y - hy,
            }),
            quantize_point(Vec2 {
                x: center.x + hx,
                y: center.y + hy,
            }),
            quantize_point(Vec2 {
                x: center.x - hx,
                y: center.y + hy,
            }),
        ];
    }
    let corners = [
        (center.x + hx - r, center.y + hy - r, 0.0),
        (center.x - hx + r, center.y + hy - r, 90.0),
        (center.x - hx + r, center.y - hy + r, 180.0),
        (center.x + hx - r, center.y - hy + r, 270.0),
    ];
    let max_angle = 2.0 * (1.0 - MAX_CHORD_ERROR_MM / r).clamp(-1.0, 1.0).acos();
    let segments =
        ((std::f64::consts::FRAC_PI_2 / max_angle).ceil() as usize).clamp(1, MAX_ARC_SEGMENTS);
    let mut path = Vec::with_capacity((segments + 1) * 4);
    for (cx, cy, start) in corners {
        for step in 0..=segments {
            let angle = (start + step as f64 * 90.0 / segments as f64).to_radians();
            path.push([snap(cx + r * angle.cos()), snap(cy + r * angle.sin())]);
        }
    }
    path
}

pub(crate) fn path_cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub(crate) fn path_sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

type GridPoint = [i64; 2];

fn grid_point(point: [f64; 2]) -> Option<GridPoint> {
    let [x, y] = point.map(|value| value * SCALE);
    let limit = (1_i64 << 61) as f64;
    (x.is_finite() && y.is_finite() && x.abs() <= limit && y.abs() <= limit)
        .then(|| [x.round() as i64, y.round() as i64])
}

fn orient(a: GridPoint, b: GridPoint, c: GridPoint) -> Option<i128> {
    let ab_x = b[0] as i128 - a[0] as i128;
    let ab_y = b[1] as i128 - a[1] as i128;
    let ac_x = c[0] as i128 - a[0] as i128;
    let ac_y = c[1] as i128 - a[1] as i128;
    ab_x.checked_mul(ac_y)?.checked_sub(ab_y.checked_mul(ac_x)?)
}

fn grid_on_segment(a: GridPoint, b: GridPoint, p: GridPoint) -> bool {
    orient(a, b, p) == Some(0)
        && (0..2).all(|axis| p[axis] >= a[axis].min(b[axis]) && p[axis] <= a[axis].max(b[axis]))
}

fn segments_intersect(a: GridPoint, b: GridPoint, c: GridPoint, d: GridPoint) -> bool {
    let (Some(ab_c), Some(ab_d), Some(cd_a), Some(cd_b)) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    ) else {
        return true;
    };
    ((ab_c < 0 && ab_d > 0 || ab_c > 0 && ab_d < 0)
        && (cd_a < 0 && cd_b > 0 || cd_a > 0 && cd_b < 0))
        || grid_on_segment(a, b, c)
        || grid_on_segment(a, b, d)
        || grid_on_segment(c, d, a)
        || grid_on_segment(c, d, b)
}

fn adjacent_edges_meet_only_at(
    a: GridPoint,
    b: GridPoint,
    c: GridPoint,
    d: GridPoint,
    shared: GridPoint,
) -> bool {
    let other_a = if a == shared { b } else { a };
    let other_b = if c == shared { d } else { c };
    !grid_on_segment(a, b, other_b) && !grid_on_segment(c, d, other_a)
}

// shortcut: x-overlapping boxes can still produce quadratic candidate work; persisted rings stop at 1024 points, upgrade if generated outlines profile too slowly.
pub(crate) fn simple(p: &FloatPath) -> bool {
    if p.len() < 3 || p.iter().flatten().any(|x| !x.is_finite()) || path_signed_area(p).abs() < 1e-6
    {
        return false;
    }
    let Some(points): Option<Vec<_>> = p.iter().copied().map(grid_point).collect() else {
        return false;
    };
    let mut edges: Vec<_> = (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            (
                i,
                a,
                b,
                a[0].min(b[0]),
                a[0].max(b[0]),
                a[1].min(b[1]),
                a[1].max(b[1]),
            )
        })
        .collect();
    edges.sort_unstable_by_key(|edge| (edge.3, edge.5, edge.0));
    for i in 0..edges.len() {
        let (edge_i, a, b, _, max_x, min_y, max_y) = edges[i];
        if a == b {
            return false;
        }
        for &(edge_j, c, d, min_x, _, other_min_y, other_max_y) in edges.iter().skip(i + 1) {
            if min_x > max_x {
                break;
            }
            if other_min_y > max_y || other_max_y < min_y {
                continue;
            }
            if !segments_intersect(a, b, c, d) {
                continue;
            }
            let adjacent =
                (edge_i + 1) % points.len() == edge_j || (edge_j + 1) % points.len() == edge_i;
            if !adjacent {
                return false;
            }
            let shared = if (edge_i + 1) % points.len() == edge_j {
                b
            } else {
                a
            };
            if !adjacent_edges_meet_only_at(a, b, c, d, shared) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn check_persisted_path_size(point_count: usize) -> Result<(), String> {
    if point_count > MAX_PERSISTED_OUTLINE_POINTS {
        return Err(format!(
            "Outline paths are limited to {MAX_PERSISTED_OUTLINE_POINTS} points for validation"
        ));
    }
    Ok(())
}

pub(crate) fn persisted_simple(p: &FloatPath) -> Result<bool, String> {
    check_persisted_path_size(p.len())?;
    Ok(simple(p))
}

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
    if let Some(fast) = overlaps_fast(a, b, (amin, amax), (bmin, bmax)) {
        return fast;
    }
    !overlay(
        &polygon_path(a),
        &polygon_path(b),
        BooleanOverlayRule::Intersect,
    )
    .is_empty()
}

/// Edge-filter fast path for [`overlaps`]: when the smaller polygon has at most
/// 8 vertices (every rect-vs-700-vert-ring check in planning/keepouts), only
/// the larger polygon's edges whose AABB overlaps the smaller AABB (+eps) can
/// interact. A proper segment crossing proves overlap; with zero crossings and
/// no edge pair within `CONTAINMENT_EPS`, containment of either first vertex
/// decides by the Jordan Curve Theorem. Returns `None` when boundary-touching
/// geometry (or degenerate/small input) requires the `i_overlay` fallback.
fn overlaps_fast(
    a: &[Vec2],
    b: &[Vec2],
    a_bounds: (Vec2, Vec2),
    b_bounds: (Vec2, Vec2),
) -> Option<bool> {
    if a.len() < 3 || b.len() < 3 || a.len().min(b.len()) > 8 {
        return None;
    }
    if polygon_signed_area(a) == 0.0 || polygon_signed_area(b) == 0.0 {
        return None;
    }
    if !a
        .iter()
        .chain(b.iter())
        .all(|p| p.x.is_finite() && p.y.is_finite())
    {
        return None;
    }
    let ((smin, smax), small, large) = if a.len() <= b.len() {
        (a_bounds, a, b)
    } else {
        (b_bounds, b, a)
    };
    let mut near = false;
    for (index, &l0) in large.iter().enumerate() {
        let l1 = large[(index + 1) % large.len()];
        let (emin, emax) = (
            Vec2 {
                x: l0.x.min(l1.x),
                y: l0.y.min(l1.y),
            },
            Vec2 {
                x: l0.x.max(l1.x),
                y: l0.y.max(l1.y),
            },
        );
        if !aabbs_overlap(emin, emax, smin, smax, CONTAINMENT_EPS) {
            continue;
        }
        for (j, &s0) in small.iter().enumerate() {
            let s1 = small[(j + 1) % small.len()];
            if segments_cross(l0, l1, s0, s1) {
                return Some(true);
            }
            if segments_distance(l0, l1, s0, s1) <= CONTAINMENT_EPS {
                near = true;
            }
        }
    }
    if near {
        return None;
    }
    Some(polygon_contains(large, small[0]) || polygon_contains(small, large[0]))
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
    shapes_ref_to_contours(&overlay(
        &paths(a),
        &paths(b),
        BooleanOverlayRule::Intersect,
    ))
}

/// Checks the full occupied area against the material, including concavities and holes.
///
/// Exact Jordan-curve fast paths avoid `i_overlay` whenever the geometry is
/// decisive: a single AABB-enclosing outer with all vertices strictly inside
/// (> 1e-6 from its edges), no edge crossings or near-touches, and no
/// AABB-overlapping hole already decides containment. Doubtful configurations
/// (boundary touches within 1e-6, several enclosing outers, seam-straddling
/// polygons, degenerate or zero-area input) fall back to the overlay code
/// path, so the result always matches a direct `i_overlay` call.
pub fn polygon_within_contours(points: &[Vec2], contours: &[Contour]) -> bool {
    if !is_finite_polygon(points) {
        return false;
    }
    if polygon_signed_area(points) == 0.0 {
        return polygon_within_contours_overlay(points, contours);
    }
    let (pmin, pmax) = points_bounds(points);
    let mut outers: Vec<(&[Vec2], Vec2, Vec2)> = Vec::new();
    let mut holes: Vec<(&[Vec2], Vec2, Vec2)> = Vec::new();
    for contour in contours {
        if contour.points.len() < 3 {
            return polygon_within_contours_overlay(points, contours);
        }
        let (cmin, cmax) = points_bounds(&contour.points);
        if contour.hole {
            holes.push((contour.points.as_slice(), cmin, cmax));
        } else {
            outers.push((contour.points.as_slice(), cmin, cmax));
        }
    }
    if outers.is_empty() {
        return polygon_within_contours_overlay(points, contours);
    }
    let enclosing: Vec<usize> = outers
        .iter()
        .enumerate()
        .filter(|(_, (_, omin, omax))| aabb_encloses(*omin, *omax, pmin, pmax))
        .map(|(index, _)| index)
        .collect();
    if enclosing.len() != 1 {
        if enclosing.is_empty()
            && outers
                .iter()
                .all(|(_, omin, omax)| !aabbs_overlap(*omin, *omax, pmin, pmax, CONTAINMENT_EPS))
        {
            // No material within reach of nonzero-area points: the difference
            // keeps the full area without consulting `i_overlay`.
            return false;
        }
        // Seam-straddling or multi-outer polygons: overlay only the rings
        // whose AABB can interact (removed rings are strictly disjoint from
        // `points`, so the pruned result is exact).
        return polygon_within_contours_pruned(points, &outers, &holes, pmin, pmax);
    }
    let selected = enclosing[0];
    let (outer, _, _) = outers[selected];
    for &vertex in points {
        if point_ring_distance(vertex, outer) <= CONTAINMENT_EPS {
            return polygon_within_contours_pruned(points, &outers, &holes, pmin, pmax);
        }
        if !polygon_contains(outer, vertex) {
            // Strictly outside the enclosing outer. A second outer can only
            // rescue containment by reaching this vertex; without AABB reach
            // the nearby area is outside all material.
            let rescued = outers.iter().enumerate().any(|(index, (_, omin, omax))| {
                index != selected && point_near_aabb(vertex, *omin, *omax, CONTAINMENT_EPS)
            });
            if rescued {
                return polygon_within_contours_pruned(points, &outers, &holes, pmin, pmax);
            }
            return false;
        }
    }
    for (index, &o0) in outer.iter().enumerate() {
        let o1 = outer[(index + 1) % outer.len()];
        let (emin, emax) = (
            Vec2 {
                x: o0.x.min(o1.x),
                y: o0.y.min(o1.y),
            },
            Vec2 {
                x: o0.x.max(o1.x),
                y: o0.y.max(o1.y),
            },
        );
        if !aabbs_overlap(emin, emax, pmin, pmax, CONTAINMENT_EPS) {
            continue;
        }
        for (j, &s0) in points.iter().enumerate() {
            let s1 = points[(j + 1) % points.len()];
            if segments_cross(o0, o1, s0, s1) {
                // An exited lobe is only covered when another outer reaches
                // this edge; otherwise the lobe area decides `false`.
                let (gmin, gmax) = (
                    Vec2 {
                        x: s0.x.min(s1.x),
                        y: s0.y.min(s1.y),
                    },
                    Vec2 {
                        x: s0.x.max(s1.x),
                        y: s0.y.max(s1.y),
                    },
                );
                let rescued = outers.iter().enumerate().any(|(oi, (_, omin, omax))| {
                    oi != selected && aabbs_overlap(*omin, *omax, gmin, gmax, CONTAINMENT_EPS)
                });
                if rescued {
                    return polygon_within_contours_pruned(points, &outers, &holes, pmin, pmax);
                }
                return false;
            }
            if segments_distance(o0, o1, s0, s1) <= CONTAINMENT_EPS {
                return polygon_within_contours_pruned(points, &outers, &holes, pmin, pmax);
            }
        }
    }
    for (hole, hmin, hmax) in &holes {
        if !aabbs_overlap(*hmin, *hmax, pmin, pmax, CONTAINMENT_EPS) {
            continue;
        }
        // `overlaps` is exact (own fast path + overlay fallback): any shared
        // area with a hole leaves the difference non-empty.
        if overlaps(points, hole) {
            return false;
        }
    }
    // All vertices strictly inside one outer, no boundary interaction, no
    // hole overlap: contained by the Jordan Curve Theorem. Other outers only
    // add material, so they cannot change this answer.
    true
}

/// Direct `i_overlay` containment, byte-for-byte the previous implementation.
/// Used whenever the fast path cannot decide exactly.
fn polygon_within_contours_overlay(points: &[Vec2], contours: &[Contour]) -> bool {
    overlay(
        &polygon_path(points),
        &paths(contours),
        BooleanOverlayRule::Difference,
    )
    .is_empty()
}

/// Exact pruned fallback: only rings whose AABB overlaps the query AABB
/// (+eps) can interact, so overlaying the pruned clip matches the full clip.
fn polygon_within_contours_pruned(
    points: &[Vec2],
    outers: &[(&[Vec2], Vec2, Vec2)],
    holes: &[(&[Vec2], Vec2, Vec2)],
    pmin: Vec2,
    pmax: Vec2,
) -> bool {
    let mut clip: Vec<FloatPath> = Vec::new();
    for (ring, rmin, rmax) in outers.iter().chain(holes.iter()) {
        if aabbs_overlap(*rmin, *rmax, pmin, pmax, CONTAINMENT_EPS) {
            clip.push(ring.iter().map(|p| [p.x, p.y]).collect());
        }
    }
    if clip.is_empty() {
        return false;
    }
    overlay(&polygon_path(points), &clip, BooleanOverlayRule::Difference).is_empty()
}

/// Whether `outer`'s AABB encloses `inner`'s AABB, lenient by
/// `CONTAINMENT_EPS` so boundary-touching queries fall through to the strict
/// checks (and from there to the overlay fallback) instead of answering early.
fn aabb_encloses(outer_min: Vec2, outer_max: Vec2, inner_min: Vec2, inner_max: Vec2) -> bool {
    outer_min.x <= inner_min.x + CONTAINMENT_EPS
        && inner_max.x - CONTAINMENT_EPS <= outer_max.x
        && outer_min.y <= inner_min.y + CONTAINMENT_EPS
        && inner_max.y - CONTAINMENT_EPS <= outer_max.y
}

/// Whether two AABBs overlap when both are grown by `eps`.
pub fn aabbs_overlap(a_min: Vec2, a_max: Vec2, b_min: Vec2, b_max: Vec2, eps: f64) -> bool {
    a_min.x <= b_max.x + eps
        && b_min.x <= a_max.x + eps
        && a_min.y <= b_max.y + eps
        && b_min.y <= a_max.y + eps
}

/// Whether `point` lies within `eps` of an AABB.
fn point_near_aabb(point: Vec2, a_min: Vec2, a_max: Vec2, eps: f64) -> bool {
    a_min.x - eps <= point.x
        && point.x <= a_max.x + eps
        && a_min.y - eps <= point.y
        && point.y <= a_max.y + eps
}

/// Minimum distance from `point` to any edge of `ring` (`INFINITY` when empty).
pub fn point_ring_distance(point: Vec2, ring: &[Vec2]) -> f64 {
    let mut best = f64::INFINITY;
    for (index, &a) in ring.iter().enumerate() {
        let b = ring[(index + 1) % ring.len()];
        best = best.min(point_segment_distance(point, a, b));
    }
    best
}

/// Closest point on segment `from`-`to` to `point`.
pub fn closest_point_on_segment(point: Vec2, from: Vec2, to: Vec2) -> Vec2 {
    let edge = sub(to, from);
    let length_sq = edge.x * edge.x + edge.y * edge.y;
    if length_sq <= 0.0 {
        return from;
    }
    let t =
        (((point.x - from.x) * edge.x + (point.y - from.y) * edge.y) / length_sq).clamp(0.0, 1.0);
    add(from, scale(edge, t))
}

/// Closest point on a closed `ring` to `point`, with its distance.
pub fn closest_point_on_ring(ring: &[Vec2], point: Vec2) -> (Vec2, f64) {
    let mut best = (point, f64::INFINITY);
    for (from, to) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let candidate = closest_point_on_segment(point, *from, *to);
        let gap = distance(point, candidate);
        if gap < best.1 {
            best = (candidate, gap);
        }
    }
    best
}

/// Minimum distance between segments `a`-`b` and `c`-`d` (zero on crossing).
fn segments_distance(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    if segments_cross(a, b, c, d) {
        0.0
    } else {
        point_segment_distance(a, c, d)
            .min(point_segment_distance(b, c, d))
            .min(point_segment_distance(c, a, b))
            .min(point_segment_distance(d, a, b))
    }
}

pub fn subtract_polygon(contours: &[Contour], cutter: &[Vec2]) -> Vec<Contour> {
    shapes_ref_to_contours(&overlay(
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
    a.hole == b.hole && same_ring_points(&a.points, &b.points)
}

pub(crate) fn same_ring_points(a: &[Vec2], b: &[Vec2]) -> bool {
    fn without_closing_point(points: &[Vec2]) -> &[Vec2] {
        if points.len() > 1 && points.first() == points.last() {
            &points[..points.len() - 1]
        } else {
            points
        }
    }
    let (a, b) = (without_closing_point(a), without_closing_point(b));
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
/// or degenerate edges. The result is always counter-clockwise (clockwise
/// input is reversed), matching the mechanical fast path it ports, whose
/// exact evaluation order it preserves (`hypot` edge lengths, outward
/// normals from the signed area, `tolerance * (prev + curr)` per vertex).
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

/// Return all non-hole contours cloned in their original order.
pub fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours.iter().filter(|ring| !ring.hole).cloned().collect()
}

/// Normalize a 2D ring to counter-clockwise winding.
pub fn as_ccw(mut points: Vec<Vec2>) -> Vec<Vec2> {
    if polygon_signed_area(&points) < 0.0 {
        points.reverse();
    }
    points
}

fn orient_contour_paths(contours: &[Contour]) -> Vec<FloatPath> {
    contours
        .iter()
        .map(|contour| {
            let path = polygon_path(&contour.points);
            if contour.hole {
                crate::geometry::ensure_cw(&path)
            } else {
                crate::geometry::ensure_ccw(&path)
            }
        })
        .collect()
}

/// Union `extras` (each a simple ring) into `contours` under `FillRule::NonZero`.
///
/// Preserves the CCW-outer / CW-hole orientation invariant so overlapping extras
/// never invert into holes (as they would under `FillRule::EvenOdd`).
pub fn non_zero_union(contours: &[Contour], extras: &[Vec<Vec2>]) -> Vec<Contour> {
    if extras.is_empty() {
        return contours.to_vec();
    }
    let subject = orient_contour_paths(contours);
    let clips: Vec<Vec<FloatPath>> = extras
        .iter()
        .map(|extra| vec![crate::geometry::ensure_ccw(&polygon_path(extra))])
        .collect();
    let shapes = crate::geometry::overlay_non_zero(&subject, &clips, BooleanOverlayRule::Union);
    shapes_ref_to_contours(&shapes)
}

/// Union two contour sets under `FillRule::NonZero`, preserving CCW-outer / CW-hole orientation.
pub fn non_zero_union_contours(subject: &[Contour], clip: &[Contour]) -> Vec<Contour> {
    if subject.is_empty() {
        return clip.to_vec();
    }
    if clip.is_empty() {
        return subject.to_vec();
    }
    let subject_paths = orient_contour_paths(subject);
    let clip_paths = orient_contour_paths(clip);
    let shapes =
        crate::geometry::overlay_non_zero(&subject_paths, &clip_paths, BooleanOverlayRule::Union);
    shapes_ref_to_contours(&shapes)
}

/// Subtract `clip` contours from `subject` contours under `FillRule::NonZero`.
///
/// Preserves CCW-outer / CW-hole orientation on both subject and clip rings.
pub fn non_zero_difference(subject: &[Contour], clip: &[Contour]) -> Vec<Contour> {
    if clip.is_empty() {
        return subject.to_vec();
    }
    let subject_paths = orient_contour_paths(subject);
    let clip_paths = orient_contour_paths(clip);
    let shapes = crate::geometry::overlay_non_zero(
        &subject_paths,
        &clip_paths,
        BooleanOverlayRule::Difference,
    );
    shapes_ref_to_contours(&shapes)
}

/// Fixed-scale boolean overlay between two contour sets.
pub fn overlay_contours(
    subject: &[Contour],
    clip: &[Contour],
    rule: BooleanOverlayRule,
) -> Result<Vec<Contour>, String> {
    let shapes = crate::geometry::overlay_fixed_scale(&paths(subject), &paths(clip), rule)?;
    Ok(shapes_ref_to_contours(&shapes))
}

/// Clip a 2D `(s, n)` polygon against the half-plane `n >= bound` (or `n <= bound`).
pub fn clip_half_plane(pts: Vec<(f64, f64)>, bound: f64, keep_ge: bool) -> Vec<(f64, f64)> {
    let inside = |y: f64| if keep_ge { y >= bound } else { y <= bound };
    let mut out = Vec::with_capacity(pts.len() + 2);
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let a_in = inside(a.1);
        let b_in = inside(b.1);
        let interp = || {
            let denom = b.1 - a.1;
            let frac = if denom.abs() > 1e-12 {
                (bound - a.1) / denom
            } else {
                0.0
            };
            (a.0 + frac * (b.0 - a.0), bound)
        };
        match (a_in, b_in) {
            (true, true) => out.push(b),
            (true, false) => out.push(interp()),
            (false, true) => {
                out.push(interp());
                out.push(b);
            }
            (false, false) => {}
        }
    }
    out
}

/// Classify a 2D normal into one of the four compass quadrants (`0=+X, 1=-X, 2=+Y, 3=-Y`).
pub fn compass_side(normal: Vec2) -> usize {
    if normal.x.abs() > normal.y.abs() {
        if normal.x > 0.0 { 0 } else { 1 }
    } else if normal.y > 0.0 {
        2
    } else {
        3
    }
}

/// Per-edge lengths and total perimeter of a closed contour ring.
pub fn ring_edge_lengths(ring: &Contour) -> (Vec<f64>, f64) {
    let lengths: Vec<f64> = ring
        .points
        .iter()
        .enumerate()
        .map(|(i, a)| distance(*a, ring.points[(i + 1) % ring.points.len()]))
        .collect();
    let perimeter = lengths.iter().sum::<f64>();
    (lengths, perimeter)
}

/// Iterate directed `(from, to)` edge segments of a closed polygon ring.
pub fn ring_edge_segments(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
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
        // Clockwise input is normalized to counter-clockwise output (same
        // corner set, reversed order).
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
        assert!(offset_convex_rectangle(&rect[..3], 0.5).is_none());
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
    fn overlaps_fast_path_matches_overlay_on_adversarial_pairs() {
        fn reference(a: &[Vec2], b: &[Vec2]) -> bool {
            !overlay(
                &polygon_path(a),
                &polygon_path(b),
                BooleanOverlayRule::Intersect,
            )
            .is_empty()
        }
        fn v(points: &[[f64; 2]]) -> Vec<Vec2> {
            points.iter().map(|&[x, y]| Vec2 { x, y }).collect()
        }
        // Concave U-shape opening upward (notch x∈[2,4], y∈[2,5]).
        let u_shape = v(&[
            [0., 0.],
            [6., 0.],
            [6., 5.],
            [4., 5.],
            [4., 2.],
            [2., 2.],
            [2., 5.],
            [0., 5.],
        ]);
        let rect =
            |x0: f64, y0: f64, x1: f64, y1: f64| v(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        // Dense 700-vert ring approximating a circle of radius 10.
        let dense: Vec<Vec2> = (0..700)
            .map(|i| {
                let a = i as f64 * TAU / 700.0;
                Vec2 {
                    x: 50.0 + 10.0 * a.cos(),
                    y: 50.0 + 10.0 * a.sin(),
                }
            })
            .collect();
        let cases: Vec<(Vec<Vec2>, Vec<Vec2>, &str)> = vec![
            // Rect fully inside the notch: disjoint despite AABB overlap.
            (rect(2.5, 2.5, 3.5, 4.0), u_shape.clone(), "notch disjoint"),
            // Rect overlapping one leg of the U.
            (rect(3.0, 1.0, 5.0, 3.0), u_shape.clone(), "leg overlap"),
            // Nesting either way.
            (rect(0.5, 0.5, 1.5, 1.5), u_shape.clone(), "small inside U"),
            (u_shape.clone(), rect(-1., -1., 7., 6.), "U inside rect"),
            // Far disjoint.
            (rect(20., 20., 21., 21.), u_shape.clone(), "far disjoint"),
            // Grazing edges: 1e-5 apart (fast false) vs 1e-7 (fallback).
            (rect(6.0 + 1e-5, 0., 7., 1.), u_shape.clone(), "graze 1e-5"),
            (rect(6.0 + 1e-7, 0., 7., 1.), u_shape.clone(), "graze 1e-7"),
            (rect(6.0 - 1e-5, 0., 7., 1.), u_shape.clone(), "touch 1e-5"),
            (rect(6.0 - 1e-7, 0., 7., 1.), u_shape.clone(), "touch 1e-7"),
            // Vertex exactly on an edge, and edge-on-edge collinear touch.
            (
                v(&[[6., 2.], [8., 2.], [8., 4.]]),
                u_shape.clone(),
                "vertex on edge",
            ),
            (
                rect(6., 1., 8., 3.),
                u_shape.clone(),
                "collinear edge touch",
            ),
            // Dense ring vs small rect: inside, outside, crossing.
            (rect(49., 49., 51., 51.), dense.clone(), "rect inside dense"),
            (
                rect(70., 70., 71., 71.),
                dense.clone(),
                "rect outside dense",
            ),
            (
                rect(58., 49., 62., 51.),
                dense.clone(),
                "rect crosses dense",
            ),
            // Degenerate inputs fall back to the overlay path.
            (v(&[[0., 0.], [1., 1.]]), u_shape.clone(), "segment vs U"),
            (
                v(&[[3., 3.], [3., 3.], [3., 3.]]),
                u_shape.clone(),
                "point triple vs U",
            ),
            // Thin sliver vs rect.
            (
                v(&[[10., 10.], [20., 10.000_000_1], [20., 10.000_000_2]]),
                rect(0., 0., 30., 30.),
                "thin sliver inside",
            ),
        ];
        for (a, b, label) in &cases {
            assert_eq!(overlaps(a, b), reference(a, b), "{label} (a,b)");
            assert_eq!(overlaps(b, a), reference(b, a), "{label} (b,a)");
        }
    }

    #[test]
    fn within_contours_fast_path_matches_overlay_on_adversarial_contours() {
        fn reference(points: &[Vec2], contours: &[Contour]) -> bool {
            // Mirrors the public contract: non-finite polygons never reach the overlay.
            is_finite_polygon(points)
                && overlay(
                    &polygon_path(points),
                    &paths(contours),
                    BooleanOverlayRule::Difference,
                )
                .is_empty()
        }
        fn ring(points: &[[f64; 2]], hole: bool) -> Contour {
            Contour {
                points: points.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
                hole,
            }
        }
        fn poly(points: &[[f64; 2]]) -> Vec<Vec2> {
            points.iter().map(|&[x, y]| Vec2 { x, y }).collect()
        }
        let outer = ring(&[[0., 0.], [10., 0.], [10., 10.], [0., 10.]], false);
        let hole = ring(&[[4., 4.], [6., 4.], [6., 6.], [4., 6.]], true);
        // Concave U outer opening upward.
        let u_outer = ring(
            &[
                [0., 0.],
                [6., 0.],
                [6., 5.],
                [4., 5.],
                [4., 2.],
                [2., 2.],
                [2., 5.],
                [0., 5.],
            ],
            false,
        );
        let half_a = ring(&[[0., 0.], [10., 0.], [10., 10.], [0., 10.]], false);
        let half_b = ring(&[[9., 0.], [20., 0.], [20., 10.], [9., 10.]], false);
        let island = ring(&[[30., 30.], [34., 30.], [34., 34.], [30., 34.]], false);
        let rect =
            |x0: f64, y0: f64, x1: f64, y1: f64| poly(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        let donut = vec![outer.clone(), hole.clone()];
        let cases: Vec<(Vec<Vec2>, Vec<Contour>, &str)> = vec![
            // Basic inside / outside / straddling.
            (rect(1., 1., 2., 2.), vec![outer.clone()], "inside"),
            (rect(20., 20., 21., 21.), vec![outer.clone()], "far outside"),
            (
                rect(9., 9., 11., 11.),
                vec![outer.clone()],
                "straddles edge",
            ),
            // Grazing the boundary from inside and outside.
            (
                rect(1., 1., 10. - 1e-5, 2.),
                vec![outer.clone()],
                "graze inside 1e-5",
            ),
            (
                rect(1., 1., 10. - 1e-7, 2.),
                vec![outer.clone()],
                "graze inside 1e-7",
            ),
            (
                rect(1., 1., 10. + 1e-5, 2.),
                vec![outer.clone()],
                "graze outside 1e-5",
            ),
            (
                rect(1., 1., 10. + 1e-7, 2.),
                vec![outer.clone()],
                "graze outside 1e-7",
            ),
            // Vertex exactly on the boundary.
            (
                poly(&[[10., 5.], [12., 5.], [12., 7.]]),
                vec![outer.clone()],
                "vertex on edge",
            ),
            // Donut: material, hole interior, spanning the hole, ring around it.
            (rect(1., 1., 3., 3.), donut.clone(), "donut material"),
            (rect(4.5, 4.5, 5.5, 5.5), donut.clone(), "inside hole"),
            (rect(3., 3., 7., 7.), donut.clone(), "spans hole"),
            (rect(1., 1., 9., 9.), donut.clone(), "covers hole"),
            (
                rect(4. + 1e-7, 4., 5., 5.),
                donut.clone(),
                "hole graze 1e-7",
            ),
            // Concave U: leg, notch (outside), straddling the notch wall.
            (rect(0.5, 0.5, 1.5, 4.5), vec![u_outer.clone()], "U leg"),
            (rect(2.5, 2.5, 3.5, 4.5), vec![u_outer.clone()], "U notch"),
            (
                rect(3.5, 1., 4.5, 3.),
                vec![u_outer.clone()],
                "U wall straddle",
            ),
            // Multi-half: inside one disjoint outer, and seam-straddling two
            // overlapping outers (must match the overlay fallback).
            (
                rect(1., 1., 2., 2.),
                vec![half_a.clone(), island.clone()],
                "multi disjoint inside",
            ),
            (
                rect(20., 20., 21., 21.),
                vec![half_a.clone(), island.clone()],
                "multi disjoint outside",
            ),
            (
                rect(8., 4., 11., 6.),
                vec![half_a.clone(), half_b.clone()],
                "seam straddle",
            ),
            (
                rect(9.5, 4., 9.6, 6.),
                vec![half_a.clone(), half_b.clone()],
                "seam sliver",
            ),
            // Degenerate and empty inputs follow the overlay path exactly.
            (
                poly(&[[0., 0.], [5., 5.]]),
                vec![outer.clone()],
                "segment query",
            ),
            (
                poly(&[[1., 1.], [2., 2.], [3., 3.]]),
                vec![outer.clone()],
                "collinear query",
            ),
            (rect(1., 1., 2., 2.), vec![], "empty contours"),
            (rect(1., 1., 2., 2.), vec![hole.clone()], "holes only"),
        ];
        for (points, contours, label) in &cases {
            assert_eq!(
                polygon_within_contours(points, contours),
                reference(points, contours),
                "{label}"
            );
        }
        // Non-finite queries never reach the overlay.
        assert!(!polygon_within_contours(
            &poly(&[[f64::NAN, 0.], [1., 0.], [1., 1.]]),
            std::slice::from_ref(&outer)
        ));
    }

    #[test]
    fn bounds_distance_is_exact_and_feeds_ring_distance() {
        let a = (Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2.0, y: 2.0 });
        let b = (Vec2 { x: 5.0, y: 1.0 }, Vec2 { x: 6.0, y: 3.0 });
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
        assert!(
            bounds_min_distance(points_bounds(&r1), points_bounds(&r2)) <= ring_distance(&r1, &r2)
        );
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
