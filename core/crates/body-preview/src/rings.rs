//! Arc-aware `ExactRing` tessellation and fixed-scale `i_overlay` integer boolean/offset kernel.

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
/// Largest body-local coordinate magnitude the integer grid accepts, in mm (`2^29 / SCALE`).
pub(crate) const MAX_ABS_MM: f64 = 2048.0;

pub(crate) type Pt = IntPoint<i32>;
pub(crate) type Ring = Vec<Pt>;
pub(crate) type Region = Vec<Ring>;
pub(crate) type Profile = Vec<Region>;

pub(crate) fn to_grid(v: f64) -> Result<i32, String> {
    if !v.is_finite() || v.abs() > MAX_ABS_MM {
        return Err(format!(
            "coordinate {v} mm is outside the preview grid (±{MAX_ABS_MM} mm)"
        ));
    }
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

pub(crate) fn orient(ring: &mut Ring, ccw: bool) {
    if (area2(ring) > 0) != ccw {
        ring.reverse();
    }
}

/// Largest turning angle at a vertex still shaded smooth and left without a vertical crease edge.
pub(crate) fn crease_turn(options: &PreviewOptions) -> f64 {
    (TAU / f64::from(options.cylinder_segments.max(3)) * 1.05).min(PI / 3.0)
}

/// Tessellates an analytic ring onto the grid (orientation as authored).
pub(crate) fn tessellate(ring: &ExactRing, opts: &PreviewOptions) -> Result<Ring, String> {
    ring.validate()?;
    let (facet, tol) = (
        TAU / f64::from(opts.cylinder_segments.max(3)),
        opts.chord_tolerance_mm,
    );
    let (mut cur, mut out) = (ring.start, vec![grid_pt(ring.start.x, ring.start.y)?]);
    let push = |out: &mut Ring, x, y| -> Result<(), String> {
        let p = grid_pt(x, y)?;
        if out.last() != Some(&p) {
            out.push(p);
        }
        Ok(())
    };
    for seg in &ring.segments {
        match *seg {
            RingSegment::Line { end } => {
                push(&mut out, end.x, end.y)?;
                cur = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                let r = (cur.x - center.x).hypot(cur.y - center.y);
                let (a0, a1) = (
                    (cur.y - center.y).atan2(cur.x - center.x),
                    (end.y - center.y).atan2(end.x - center.x),
                );
                let mut sweep = a1 - a0;
                if ccw && sweep <= 0.0 {
                    sweep += TAU;
                }
                if !ccw && sweep >= 0.0 {
                    sweep -= TAU;
                }
                if ring.segments.len() == 1 && (end.x - cur.x).hypot(end.y - cur.y) <= 1e-9 {
                    sweep = if ccw { TAU } else { -TAU };
                }
                let step = if tol > 0.0 && tol < r {
                    (2.0 * (1.0 - tol / r).acos()).min(facet)
                } else {
                    facet
                };
                let steps = (sweep.abs() / step).ceil().max(1.0) as usize;
                for k in 1..steps {
                    let a = a0 + sweep * (k as f64) / (steps as f64);
                    push(&mut out, center.x + r * a.cos(), center.y + r * a.sin())?;
                }
                push(&mut out, end.x, end.y)?;
                cur = end;
            }
        }
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    (out.len() >= 3 && area2(&out) != 0)
        .then_some(out)
        .ok_or_else(|| "ring collapses on the preview grid".into())
}

pub(crate) fn circle(at: Vec2, r: f64, seg: u32) -> Result<Ring, String> {
    let n = seg.max(3);
    let mut out: Vec<_> = (0..n)
        .map(|k| {
            let (s, c) = (TAU * f64::from(k) / f64::from(n)).sin_cos();
            grid_pt(at.x + r * c, at.y + r * s)
        })
        .collect::<Result<_, _>>()?;
    out.dedup();
    (out.len() >= 3)
        .then_some(out)
        .ok_or_else(|| format!("circle of radius {r} mm collapses on the grid"))
}

pub(crate) fn boolean(subject: &[Region], clips: &[&[Region]], add: bool) -> Profile {
    if clips.iter().all(|c| c.is_empty()) {
        return subject.to_vec();
    }
    if subject.is_empty() && !add {
        return Vec::new();
    }
    let mut overlay = Overlay::new(64);
    overlay.add_source(subject, ShapeType::Subject);
    for c in clips {
        overlay.add_source(*c, ShapeType::Clip);
    }
    overlay.overlay(
        if add {
            OverlayRule::Union
        } else {
            OverlayRule::Difference
        },
        FillRule::NonZero,
    )
}

pub(crate) fn inset(ring: &Ring, dist: f64, opts: &PreviewOptions) -> Result<Profile, String> {
    let bits = (u64::from(u32::MAX) + 1) / u64::from(opts.cylinder_segments.max(3));
    let arc = ArcOptions {
        max_step: Angle::from_bits(u32::try_from(bits).unwrap_or(u32::MAX)),
        rotation_precision: 32,
    };
    let style = IntOutlineStyle::new(-to_grid(dist)?).line_join(IntLineJoin::Round(arc));
    let mut ccw = ring.clone();
    orient(&mut ccw, true);
    let src = vec![ccw];
    src.validate_outline(&style)
        .map_err(|e| format!("inset: {e}"))?;
    src.outline(&style).map_err(|e| format!("inset: {e}"))
}

pub(crate) fn ring_key(r: &[Pt]) -> Vec<(i32, i32)> {
    let s = (0..r.len()).min_by_key(|&i| (r[i].x, r[i].y)).unwrap_or(0);
    r[s..].iter().chain(&r[..s]).map(|p| (p.x, p.y)).collect()
}

pub(crate) fn profile_key(p: &[Region]) -> Vec<Vec<(i32, i32)>> {
    let mut keys: Vec<_> = p.iter().flatten().map(|r| ring_key(r)).collect();
    keys.sort_unstable();
    keys
}

pub(crate) fn contains(ring: &[Pt], p: Pt) -> bool {
    let (px, py, mut inside) = (i64::from(p.x), i64::from(p.y), false);
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let (ax, ay, bx, by) = (
            i64::from(a.x),
            i64::from(a.y),
            i64::from(b.x),
            i64::from(b.y),
        );
        if (ay > py) != (by > py) {
            let (lhs, rhs) = (
                i128::from(px - ax) * i128::from(by - ay),
                i128::from(bx - ax) * i128::from(py - ay),
            );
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

    #[test]
    fn circle_boolean_inset_and_bounds() {
        let opts = PreviewOptions::default();
        let c = ExactRing {
            start: Vec2 { x: 3.0, y: 2.0 },
            segments: vec![RingSegment::Arc {
                end: Vec2 { x: 3.0, y: 2.0 },
                center: Vec2 { x: 1.0, y: 2.0 },
                ccw: false,
            }],
        };
        let mut ring = tessellate(&c, &opts).unwrap();
        assert!(area2(&ring) < 0 && ring.len() >= 32);
        orient(&mut ring, true);
        assert!(area2(&ring) > 0);
        let sq = |x0, y0, s| {
            vec![vec![
                grid_pt(x0, y0).unwrap(),
                grid_pt(x0 + s, y0).unwrap(),
                grid_pt(x0 + s, y0 + s).unwrap(),
                grid_pt(x0, y0 + s).unwrap(),
            ]]
        };
        let a = vec![sq(0.0, 0.0, 10.0)];
        assert_eq!(boolean(&a, &[&[sq(2.0, 2.0, 2.0)]], false)[0].len(), 2);
        let area = area2(&inset(&a[0][0], 1.0, &opts).unwrap()[0][0]) as f64 / 2.0 / SCALE / SCALE;
        assert!((area - 64.0).abs() < 1e-6 && to_grid(5000.0).is_err());
    }
}
