//! `BodyOp::PerimeterChamfer`: continuous 45° bevel along each shell's outer
//! top (or bottom) outline.
//!
//! The chamfer zone `[z_top - size, z_top]` (or `[z_bot, z_bot + size]`) is a
//! pinned band breakpoint. Inside it the outline of every region of the
//! extreme cap is replaced by its miter inset at `d(z)` (0 at the zone's inner
//! end, `size` at the cap), so each outline edge stays parallel to itself and
//! the bevel walls pair vertices one-to-one as frustum strips. Like the exact
//! kernel, the walls under the outline must stay vertical through the zone and
//! the bevel must not reach any hole of that region.

use std::rc::Rc;

use crate::bands::Band;
use crate::rings::{self, Ring};

type Target = (Vec<(i32, i32)>, Ring, Ring);

pub(crate) struct Chamfer {
    pub(crate) id: String,
    pub(crate) size: f64,
    pub(crate) top: bool,
}

/// Miter inset of a CCW `ring` by `d` mm: every edge moves inward by `d`,
/// staying parallel, so vertex `i` of the result pairs with vertex `i` of the
/// input. Fails when an edge would collapse (bevel larger than a corner
/// radius or a short edge) or a corner is too sharp to miter.
pub(crate) fn miter_inset(ring: &Ring, d: f64) -> Result<Ring, String> {
    if d == 0.0 {
        return Ok(ring.clone());
    }
    let n = ring.len();
    let pts: Vec<[f64; 2]> = ring.iter().map(|&p| rings::mm(p)).collect();
    let left = |a: [f64; 2], b: [f64; 2]| -> Option<[f64; 2]> {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        (len > 0.0).then(|| [-dy / len, dx / len])
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (prev, cur, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let (Some(n0), Some(n1)) = (left(prev, cur), left(cur, next)) else {
            return Err("chamfer outline has a zero-length edge".into());
        };
        let (mx, my) = (n0[0] + n1[0], n0[1] + n1[1]);
        let len = mx.hypot(my);
        let cos_half = if len > 0.0 {
            (mx * n0[0] + my * n0[1]) / len
        } else {
            0.0
        };
        if cos_half < 0.2 {
            return Err("chamfer outline corner is too sharp to bevel".into());
        }
        let k = d / cos_half / len;
        out.push(rings::grid_pt(cur[0] + mx * k, cur[1] + my * k)?);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b) = (ring[i], ring[j]);
        let (c, e) = (out[i], out[j]);
        let along = i64::from(b.x - a.x) * i64::from(e.x - c.x)
            + i64::from(b.y - a.y) * i64::from(e.y - c.y);
        if along <= 0 {
            return Err(format!(
                "chamfer size {d} mm exceeds a corner radius or edge of the outline"
            ));
        }
    }
    Ok(out)
}

/// Bevels the extreme cap outlines of `bands` (see the module docs).
pub(crate) fn apply(
    bands: &mut [Band],
    chamfer: &Chamfer,
    z_bot: f64,
    z_top: f64,
    eps: f64,
) -> Result<(), String> {
    let err = |what: &str| format!("PerimeterChamfer '{}': {what}", chamfer.id);
    let (zone_lo, zone_hi) = if chamfer.top {
        (z_top - chamfer.size, z_top)
    } else {
        (z_bot, z_bot + chamfer.size)
    };
    let extreme = if chamfer.top {
        bands.iter().rev().find(|b| !b.is_empty())
    } else {
        bands.iter().find(|b| !b.is_empty())
    };
    let Some(extreme) = extreme else {
        return Err(err("body is empty"));
    };
    let (cap_z, cap) = if chamfer.top {
        (extreme.high, &extreme.upper)
    } else {
        (extreme.low, &extreme.lower)
    };
    if (cap_z - if chamfer.top { z_top } else { z_bot }).abs() > eps {
        return Err(err("no exterior cap at the body's extreme height"));
    }
    // (outline key, outline, full-depth inset) per region of the extreme cap.
    let targets: Vec<Target> = cap
        .iter()
        .filter_map(|region| region.first())
        .map(|outer| {
            let full = miter_inset(outer, chamfer.size).map_err(|e| err(&e))?;
            Ok((rings::ring_key(outer), outer.clone(), full))
        })
        .collect::<Result<_, String>>()?;
    let depth = |z: f64| {
        if chamfer.top {
            (z - zone_lo).clamp(0.0, chamfer.size)
        } else {
            (zone_hi - z).clamp(0.0, chamfer.size)
        }
    };
    for band in bands
        .iter_mut()
        .filter(|b| b.low >= zone_lo - eps && b.high <= zone_hi + eps)
    {
        for (key, outer, full) in &targets {
            let low_ring = miter_inset(outer, depth(band.low)).map_err(|e| err(&e))?;
            let high_ring = miter_inset(outer, depth(band.high)).map_err(|e| err(&e))?;
            for (profile, ring) in [(&mut band.lower, &low_ring), (&mut band.upper, &high_ring)] {
                let profile = Rc::make_mut(profile);
                let region = profile
                    .iter_mut()
                    .find(|r| r.first().is_some_and(|o| rings::ring_key(o) == *key))
                    .ok_or_else(|| {
                        err("walls under the outline are not vertical through the chamfer")
                    })?;
                for hole in &region[1..] {
                    if hole.iter().any(|&p| !rings::contains(full, p)) {
                        return Err(err("chamfer encroaches on an interior cavity or opening"));
                    }
                }
                region[0] = ring.clone();
            }
            let wall = band
                .walls
                .iter_mut()
                .find(|w| w.upper.is_none() && rings::ring_key(&w.lower) == *key)
                .ok_or_else(|| {
                    err("walls under the outline are not vertical through the chamfer")
                })?;
            wall.feat_low = (band.low - zone_lo).abs() <= eps;
            wall.feat_high = (band.high - zone_hi).abs() <= eps;
            wall.lower = low_ring;
            wall.upper = Some(high_ring);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use boardstudio_contracts::{BodyOp, Pose3};

    use crate::bands::test_support::*;
    use crate::{PreviewOptions, mesh_body};

    fn chamfered(top: bool, size: f64) -> Vec<BodyOp> {
        vec![
            extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 5.0),
            BodyOp::PerimeterChamfer {
                id: "edge".into(),
                size,
                top,
                semantic: None,
            },
        ]
    }

    /// `∫_0^s (40 - 2t)(30 - 2t) dt`.
    fn bevel_band(s: f64) -> f64 {
        1200.0 * s - 70.0 * s * s + 4.0 * s * s * s / 3.0
    }

    #[test]
    fn top_and_bottom_chamfer_volumes() {
        for top in [true, false] {
            let m = mesh(chamfered(top, 1.0));
            assert_solid(&m, 1200.0 * 4.0 + bevel_band(1.0), 1e-5);
            assert_bbox(&m, [0.0, 0.0, 0.0], [40.0, 30.0, 5.0]);
            let faces = sweep_faces(&chamfered(top, 1.0));
            assert_face_conventions(&faces);
            // Two cap outlines + bevel/wall seam (4 edges each), four bevel
            // corner seams and four wall corner seams.
            assert_eq!(edge_count(&m), 4 * 3 + 4 + 4);
            let bevel = faces
                .faces
                .iter()
                .filter(|f| f.normal.z.abs() > 0.1 && f.normal.z.abs() < 0.9)
                .count();
            assert_eq!(bevel, 8, "four bevel quads as triangle pairs");
        }
    }

    #[test]
    fn rounded_shell_chamfer() {
        let pi = std::f64::consts::PI;
        let ops = vec![
            extrude(rounded_rect(0.0, 0.0, 80.0, 50.0, 4.0), vec![], 0.0, 10.0),
            BodyOp::SubtractPrism {
                id: "cavity".into(),
                ring: rounded_rect(3.0, 3.0, 77.0, 47.0, 2.0),
                z_min: 2.0,
                z_max: 10.0,
                semantic: None,
            },
            BodyOp::PerimeterChamfer {
                id: "edge".into(),
                size: 1.0,
                top: true,
                semantic: None,
            },
        ];
        let outer = |t: f64| (80.0 - 2.0 * t) * (50.0 - 2.0 * t) - (4.0 - pi) * (4.0 - t).powi(2);
        let inner = 74.0 * 44.0 - (4.0 - pi) * 4.0;
        let bevel = (outer(0.0) + 4.0 * outer(0.5) + outer(1.0)) / 6.0;
        let expected = outer(0.0) * 9.0 + bevel - inner * 8.0;
        let m = mesh(ops.clone());
        assert_solid(&m, expected, 5e-3);
        assert_bbox(&m, [0.0, 0.0, 0.0], [80.0, 50.0, 10.0]);
        assert_face_conventions(&sweep_faces(&ops));
    }

    #[test]
    fn oversized_chamfer_falls_back() {
        let encroach = vec![
            extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 5.0),
            BodyOp::SubtractPrism {
                id: "cavity".into(),
                ring: rect(1.0, 1.0, 39.0, 29.0),
                z_min: 1.0,
                z_max: 5.0,
                semantic: None,
            },
            BodyOp::PerimeterChamfer {
                id: "edge".into(),
                size: 2.0,
                top: true,
                semantic: None,
            },
        ];
        let options = PreviewOptions::default();
        assert!(mesh_body(&body(encroach, Pose3::IDENTITY), &options).is_err());
        assert!(mesh_body(&body(chamfered(true, 6.0), Pose3::IDENTITY), &options).is_err());
    }
}
