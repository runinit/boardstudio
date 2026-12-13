//! Arc-aware `ExactRing` tessellation and the fixed-scale `i_overlay` integer
//! boolean / offset kernel shared by the band sweep.
//!
//! All 2D profile geometry lives on one integer grid: [`SCALE`] units per
//! millimetre (`2^18`, ~3.8 nm). Every ring, boolean result and cap is derived
//! from the same snapped coordinates, so caps and walls agree exactly and the
//! swept [`crate::face::FaceMesh`] closes up to T-junctions. `i_overlay`'s
//! conservative `i32` budget (`|v| <= 2^29`) bounds body-local coordinates to
//! ±[`MAX_ABS_MM`] mm; inputs outside it are rejected, never clamped.

use std::f64::consts::{PI, TAU};

use boardstudio_contracts::{ExactRing, RingSegment, Vec2};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::angle::Angle;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::mesh::int::arc::ArcOptions;
use i_overlay::mesh::int::outline::offset::IntOutlineOffset;
use i_overlay::mesh::int::style::{IntLineJoin, IntOutlineStyle};

use crate::PreviewOptions;

/// Integer grid units per millimetre (`2^18`, exact in binary).
pub(crate) const SCALE: f64 = 262_144.0;
/// Largest body-local coordinate magnitude the integer grid accepts, in mm
/// (`2^29 / SCALE`).
pub(crate) const MAX_ABS_MM: f64 = 2048.0;

pub(crate) type Pt = IntPoint<i32>;
/// Closed ring without a repeated end point.
pub(crate) type Ring = Vec<Pt>;
/// `[outer (CCW), holes (CW)...]`, `i_overlay`'s `IntShape` layout.
pub(crate) type Region = Vec<Ring>;
/// Disjoint regions, `i_overlay`'s `IntShapes` layout.
pub(crate) type Profile = Vec<Region>;

pub(crate) fn to_grid(v: f64) -> Result<i32, String> {
    if !v.is_finite() || v.abs() > MAX_ABS_MM {
        return Err(format!(
            "coordinate {v} mm is outside the preview grid (±{MAX_ABS_MM} mm)"
        ));
    }
    // In range by the check above: |v * SCALE| <= 2^29.
    Ok((v * SCALE).round() as i32)
}

pub(crate) fn grid_pt(x: f64, y: f64) -> Result<Pt, String> {
    Ok(IntPoint::new(to_grid(x)?, to_grid(y)?))
}

pub(crate) fn mm(p: Pt) -> [f64; 2] {
    [f64::from(p.x) / SCALE, f64::from(p.y) / SCALE]
}

/// Twice the signed area in grid units² (positive = CCW).
pub(crate) fn area2(ring: &[Pt]) -> i128 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y)
        })
        .sum()
}

/// Reorients `ring` to counter-clockwise (`ccw`) or clockwise.
pub(crate) fn orient(ring: &mut Ring, ccw: bool) {
    if (area2(ring) > 0) != ccw {
        ring.reverse();
    }
}

/// Angular step that keeps arc chords within `chord_tolerance_mm` and never
/// coarser than one cylinder facet, so every arc facet turns by at most
/// `TAU / cylinder_segments` (the crease threshold relies on it).
fn arc_step(radius: f64, options: &PreviewOptions) -> f64 {
    let facet = TAU / f64::from(options.cylinder_segments.max(3));
    let tol = options.chord_tolerance_mm;
    if tol > 0.0 && tol < radius {
        (2.0 * (1.0 - tol / radius).acos()).min(facet)
    } else {
        facet
    }
}

/// Largest turning angle at a vertex still shaded smooth and left without a
/// vertical crease edge: one cylinder facet plus margin, capped at 60°.
pub(crate) fn crease_turn(options: &PreviewOptions) -> f64 {
    (TAU / f64::from(options.cylinder_segments.max(3)) * 1.05).min(PI / 3.0)
}

/// Tessellates an analytic ring onto the grid (orientation as authored).
pub(crate) fn tessellate(ring: &ExactRing, options: &PreviewOptions) -> Result<Ring, String> {
    ring.validate()?;
    let mut pts: Vec<[f64; 2]> = vec![[ring.start.x, ring.start.y]];
    let mut cur = ring.start;
    let single = ring.segments.len() == 1;
    for seg in &ring.segments {
        match *seg {
            RingSegment::Line { end } => {
                pts.push([end.x, end.y]);
                cur = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                let r = (cur.x - center.x).hypot(cur.y - center.y);
                let a0 = (cur.y - center.y).atan2(cur.x - center.x);
                let a1 = (end.y - center.y).atan2(end.x - center.x);
                let mut sweep = a1 - a0;
                if ccw {
                    while sweep <= 0.0 {
                        sweep += TAU;
                    }
                } else {
                    while sweep >= 0.0 {
                        sweep -= TAU;
                    }
                }
                let closed = (end.x - cur.x).hypot(end.y - cur.y) <= 1e-9;
                if single && closed {
                    sweep = if ccw { TAU } else { -TAU };
                }
                let steps = (sweep.abs() / arc_step(r, options)).ceil().max(1.0) as usize;
                for k in 1..steps {
                    let a = a0 + sweep * (k as f64) / (steps as f64);
                    pts.push([center.x + r * a.cos(), center.y + r * a.sin()]);
                }
                pts.push([end.x, end.y]);
                cur = end;
            }
        }
    }
    let mut out: Ring = Vec::with_capacity(pts.len());
    for [x, y] in pts {
        let p = grid_pt(x, y)?;
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    if out.len() < 3 || area2(&out) == 0 {
        return Err("ring collapses on the preview grid".into());
    }
    Ok(out)
}

/// Counter-clockwise `segments`-gon (vertex 0 at angle 0) on the grid.
pub(crate) fn circle(at: Vec2, radius: f64, segments: u32) -> Result<Ring, String> {
    let n = segments.max(3);
    let mut out = Vec::with_capacity(n as usize);
    for k in 0..n {
        let a = TAU * f64::from(k) / f64::from(n);
        out.push(grid_pt(at.x + radius * a.cos(), at.y + radius * a.sin())?);
    }
    out.dedup();
    if out.len() < 3 {
        return Err(format!(
            "circle of radius {radius} mm collapses on the grid"
        ));
    }
    Ok(out)
}

/// A filled region (outer CCW, holes CW) from authored rings.
pub(crate) fn region(mut outer: Ring, holes: Vec<Ring>) -> Region {
    orient(&mut outer, true);
    let mut region = Vec::with_capacity(holes.len() + 1);
    region.push(outer);
    for mut hole in holes {
        orient(&mut hole, false);
        region.push(hole);
    }
    region
}

fn edge_count(regions: &[Region]) -> usize {
    regions.iter().flatten().map(Vec::len).sum()
}

/// `subject ∪ clips` (`add`) or `subject \ clips`, `FillRule::NonZero`, so a
/// batch of overlapping same-polarity operands needs one overlay call.
pub(crate) fn boolean(subject: &[Region], clips: &[&[Region]], add: bool) -> Profile {
    if clips.iter().all(|c| c.is_empty()) {
        return subject.to_vec();
    }
    if subject.is_empty() && !add {
        return Vec::new();
    }
    let edges = edge_count(subject) + clips.iter().map(|c| edge_count(c)).sum::<usize>();
    let mut overlay = Overlay::new(edges);
    overlay.add_source(subject, ShapeType::Subject);
    for clip in clips {
        overlay.add_source(*clip, ShapeType::Clip);
    }
    let rule = if add {
        OverlayRule::Union
    } else {
        OverlayRule::Difference
    };
    overlay.overlay(rule, FillRule::NonZero)
}

/// Inward offset of a CCW `ring` by `distance_mm` (> 0), with round joins at
/// reflex corners (`TAU / cylinder_segments` steps), matching the exact
/// kernel's arc-joined inward offset.
pub(crate) fn inset(
    ring: &Ring,
    distance_mm: f64,
    options: &PreviewOptions,
) -> Result<Profile, String> {
    let d = to_grid(distance_mm)?;
    let step_bits = (u64::from(u32::MAX) + 1) / u64::from(options.cylinder_segments.max(3));
    let arc = ArcOptions {
        max_step: Angle::from_bits(u32::try_from(step_bits).unwrap_or(u32::MAX)),
        rotation_precision: 32,
    };
    let style = IntOutlineStyle::new(-d).line_join(IntLineJoin::Round(arc));
    let mut ccw = ring.clone();
    orient(&mut ccw, true);
    let source = vec![ccw];
    source
        .validate_outline(&style)
        .map_err(|err| format!("inset: {err}"))?;
    source
        .outline(&style)
        .map_err(|err| format!("inset: {err}"))
}

/// Rotation-invariant comparable form of a ring (starts at its least point).
pub(crate) fn ring_key(ring: &[Pt]) -> Vec<(i32, i32)> {
    let start = (0..ring.len())
        .min_by_key(|&i| (ring[i].x, ring[i].y))
        .unwrap_or(0);
    ring[start..]
        .iter()
        .chain(&ring[..start])
        .map(|p| (p.x, p.y))
        .collect()
}

/// Order-independent comparable form of a profile.
pub(crate) fn profile_key(profile: &[Region]) -> Vec<Vec<(i32, i32)>> {
    let mut keys: Vec<_> = profile.iter().flatten().map(|r| ring_key(r)).collect();
    keys.sort_unstable();
    keys
}

/// Even-odd point-in-ring test in grid units.
pub(crate) fn contains(ring: &[Pt], p: Pt) -> bool {
    let n = ring.len();
    let (px, py) = (i64::from(p.x), i64::from(p.y));
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (ax, ay, bx, by) = (
            i64::from(a.x),
            i64::from(a.y),
            i64::from(b.x),
            i64::from(b.y),
        );
        if (ay > py) != (by > py) {
            // x of the crossing compared to px without division.
            let lhs = i128::from(px - ax) * i128::from(by - ay);
            let rhs = i128::from(bx - ax) * i128::from(py - ay);
            if (by > ay && lhs < rhs) || (by < ay && lhs > rhs) {
                inside = !inside;
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounded_square(size: f64, r: f64) -> ExactRing {
        let v = |x, y| Vec2 { x, y };
        let s = size;
        ExactRing {
            start: v(r, 0.0),
            segments: vec![
                RingSegment::Line { end: v(s - r, 0.0) },
                RingSegment::Arc {
                    end: v(s, r),
                    center: v(s - r, r),
                    ccw: true,
                },
                RingSegment::Line { end: v(s, s - r) },
                RingSegment::Arc {
                    end: v(s - r, s),
                    center: v(s - r, s - r),
                    ccw: true,
                },
                RingSegment::Line { end: v(r, s) },
                RingSegment::Arc {
                    end: v(0.0, s - r),
                    center: v(r, s - r),
                    ccw: true,
                },
                RingSegment::Line { end: v(0.0, r) },
                RingSegment::Arc {
                    end: v(r, 0.0),
                    center: v(r, r),
                    ccw: true,
                },
            ],
        }
    }

    #[test]
    fn arcs_meet_chord_tolerance_and_facet_bound() {
        let options = PreviewOptions::default();
        let ring = tessellate(&rounded_square(20.0, 3.0), &options).unwrap();
        assert!(area2(&ring) > 0);
        let [cx, cy] = [17.0, 17.0];
        for w in ring.windows(2) {
            let ([ax, ay], [bx, by]) = (mm(w[0]), mm(w[1]));
            let (mx, my) = ((ax + bx) / 2.0, (ay + by) / 2.0);
            if ax > 17.0 && ay > 17.0 && bx >= 17.0 && by >= 17.0 {
                let sag = 3.0 - (mx - cx).hypot(my - cy);
                assert!(sag <= options.chord_tolerance_mm + 1e-6, "sag {sag}");
            }
        }
        // Four quarter arcs at the 32-facet bound form an inscribed 32-gon.
        let ngon = 16.0 * 9.0 * (TAU / 32.0).sin();
        let expected = 400.0 - 36.0 + ngon;
        let area = area2(&ring) as f64 / 2.0 / SCALE / SCALE;
        assert!((area - expected).abs() < 1e-4, "{area} vs {expected}");
    }

    #[test]
    fn full_circle_ring_and_orientation() {
        let options = PreviewOptions::default();
        let c = Vec2 { x: 1.0, y: 2.0 };
        let ring = ExactRing {
            start: Vec2 { x: 3.0, y: 2.0 },
            segments: vec![RingSegment::Arc {
                end: Vec2 { x: 3.0, y: 2.0 },
                center: c,
                ccw: false,
            }],
        };
        let mut t = tessellate(&ring, &options).unwrap();
        assert!(area2(&t) < 0, "authored clockwise");
        orient(&mut t, true);
        assert!(area2(&t) > 0);
        assert!(t.len() >= 32);
    }

    #[test]
    fn boolean_and_inset() {
        let options = PreviewOptions::default();
        let square = |x0: f64, y0: f64, s: f64| {
            region(
                vec![
                    grid_pt(x0, y0).unwrap(),
                    grid_pt(x0 + s, y0).unwrap(),
                    grid_pt(x0 + s, y0 + s).unwrap(),
                    grid_pt(x0, y0 + s).unwrap(),
                ],
                vec![],
            )
        };
        let a = vec![square(0.0, 0.0, 10.0)];
        let clips = [square(5.0, 5.0, 10.0), square(8.0, 8.0, 10.0)];
        let both = boolean(&a, &[&clips], true);
        assert_eq!(both.len(), 1);
        let cut = boolean(&a, &[&[square(2.0, 2.0, 2.0)]], false);
        assert_eq!(cut[0].len(), 2, "outer + hole");
        assert!(area2(&cut[0][1]) < 0, "hole is clockwise");
        let inner = inset(&a[0][0], 1.0, &options).unwrap();
        let area = area2(&inner[0][0]) as f64 / 2.0 / SCALE / SCALE;
        assert!((area - 64.0).abs() < 1e-6, "{area}");
        assert!(to_grid(5000.0).is_err());
    }
}
