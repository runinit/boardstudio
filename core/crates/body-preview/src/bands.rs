//! Z-band sweep of 2.5D `BodyOp`s into a [`TriMesh`].

use std::collections::HashMap;

use boardstudio_contracts::{BodyOp, ExactRing, Vec2};

use crate::PreviewOptions;
use crate::face::{
    TriMesh, V3, normalize, orthonormal_frame, polygon_normal, project_2d, v_add, v3,
};
use crate::rings::{self, Profile, Pt, Region, Ring};
use crate::triangulate;

const Z_EPS: f64 = 1e-7;

struct Band {
    low: f64,
    high: f64,
    lower: Profile,
    upper: Profile,
    walls: Vec<(Ring, Option<Ring>, [bool; 2])>,
}

struct Feature {
    id: String,
    span: [f64; 2],
    add: bool,
    shapes: Profile,
    cone: Option<(Vec2, [f64; 2])>,
}

struct Chamfer {
    id: String,
    size: f64,
    top: bool,
}

struct Pocket {
    id: String,
    ring: Ring,
    origin: V3,
    normal: V3,
    floor_min: f64,
    floor_top: f64,
}

fn floor_z(o: V3, n: V3, [x, y]: [f64; 2]) -> f64 {
    o[2] - (n[0] * (x - o[0]) + n[1] * (y - o[1])) / n[2]
}

fn cone_r(f: &Feature, [r0, r1]: [f64; 2], z: f64) -> f64 {
    let [z0, z1] = f.span;
    if z <= z0 {
        r0
    } else if z >= z1 {
        r1
    } else {
        r0 + (r1 - r0) * (z - z0) / (z1 - z0)
    }
}

/// Sweeps 2.5D ops plus `PerimeterChamfer`/`SubtractSlopedPocket` into a closed `TriMesh`.
pub(crate) fn sweep(ops: &[&BodyOp], opts: &PreviewOptions) -> Result<TriMesh, String> {
    if !(opts.chord_tolerance_mm.is_finite() && opts.chord_tolerance_mm > 0.0)
        || opts.cylinder_segments < 3
    {
        return Err("preview options need a positive chord tolerance and >= 3 segments".into());
    }
    for op in ops {
        op.validate()?;
    }
    let (mut features, chamfers, mut pockets) = lower(ops, opts)?;
    let (z_bot, z_top) = features
        .iter()
        .filter(|f| f.add)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), f| {
            (a.min(f.span[0]), b.max(f.span[1]))
        });
    if !z_bot.is_finite() || !z_top.is_finite() {
        return Err("no additive op (Extrude/UnionPrism/UnionCylinder) to sweep".into());
    }
    let mut pinned = Vec::with_capacity(chamfers.len());
    for c in &chamfers {
        if !(c.size.is_finite() && c.size > 0.0 && c.size < z_top - z_bot) {
            return Err(format!(
                "PerimeterChamfer '{}' size {} must be positive and below the body height",
                c.id, c.size
            ));
        }
        pinned.push(if c.top {
            z_top - c.size
        } else {
            z_bot + c.size
        });
    }
    let mut heights: Vec<f64> = features
        .iter()
        .flat_map(|f| f.span)
        .chain(pinned.iter().copied())
        .collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|a, b| (*a - *b).abs() <= Z_EPS);
    let snap = |z: f64| {
        heights
            .iter()
            .copied()
            .min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()))
            .unwrap_or(z)
    };
    features.iter_mut().for_each(|f| f.span = f.span.map(snap));
    pockets
        .iter_mut()
        .for_each(|p| p.floor_top = snap(p.floor_top));
    let pinned: Vec<f64> = pinned.into_iter().map(snap).collect();

    let mut bands = evaluate(&heights, &features, &pinned, opts.cylinder_segments)?;
    for c in &chamfers {
        apply_chamfer(&mut bands, c, snap(z_bot), snap(z_top))?;
    }
    for p in &pockets {
        let r = [vec![p.ring.clone()]];
        if bands
            .iter()
            .filter(|b| b.low < p.floor_top && b.high > p.floor_min)
            .any(|b| {
                !rings::boolean(&r, &[&b.lower], false).is_empty()
                    || !rings::boolean(&r, &[&b.upper], false).is_empty()
            })
        {
            return Err(format!(
                "SubtractSlopedPocket '{}' collides with existing shell geometry",
                p.id
            ));
        }
    }
    emit(&bands, &pockets, opts)
}

fn lower(
    ops: &[&BodyOp],
    opts: &PreviewOptions,
) -> Result<(Vec<Feature>, Vec<Chamfer>, Vec<Pocket>), String> {
    use BodyOp::*;
    let (seg, mut features, mut chamfers, mut pockets) = (
        opts.cylinder_segments,
        Vec::with_capacity(ops.len()),
        Vec::new(),
        Vec::new(),
    );
    let ring_ccw = |r: &ExactRing| -> Result<Ring, String> {
        let mut out = rings::tessellate(r, opts)?;
        rings::orient(&mut out, true);
        Ok(out)
    };
    for &op in ops {
        let id = op.id();
        if matches!(
            op,
            Extrude { .. } | UnionPrism { .. } | UnionCylinder { .. }
        ) && (!chamfers.is_empty() || !pockets.is_empty())
        {
            return Err(format!(
                "additive op {id} follows a PerimeterChamfer/SubtractSlopedPocket"
            ));
        }
        let (span, add, shapes, cone) = match op {
            Extrude {
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                let mut hs = Vec::with_capacity(holes.len());
                for h in holes {
                    hs.push(ring_ccw(h)?);
                }
                (
                    [*z_min, *z_max],
                    true,
                    rings::boolean(&[vec![ring_ccw(outer)?]], &[&[hs]], false),
                    None,
                )
            }
            UnionPrism {
                ring, z_min, z_max, ..
            } => ([*z_min, *z_max], true, vec![vec![ring_ccw(ring)?]], None),
            SubtractPrism {
                ring, z_min, z_max, ..
            } => ([*z_min, *z_max], false, vec![vec![ring_ccw(ring)?]], None),
            UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => (
                [*z_min, *z_max],
                true,
                vec![vec![rings::circle(*at, *radius, seg)?]],
                None,
            ),
            SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => (
                [*z_min, *z_max],
                false,
                vec![vec![rings::circle(*at, *radius, seg)?]],
                None,
            ),
            SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => (
                [*z_min, *z_max],
                false,
                Vec::new(),
                Some((*at, [*r_bottom, *r_top])),
            ),
            StepRabbet {
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                let outer = vec![vec![ring_ccw(ring)?]];
                let inner = rings::inset(&outer[0][0], inset.abs(), opts)?;
                if inner.is_empty() {
                    return Err(format!(
                        "StepRabbet '{id}' inset {inset} collapses the ring"
                    ));
                }
                (
                    [*z_min, *z_max],
                    false,
                    if *inset > 0.0 {
                        rings::boolean(&outer, &[&inner], false)
                    } else {
                        inner
                    },
                    None,
                )
            }
            PerimeterChamfer { size, top, .. } => {
                chamfers.push(Chamfer {
                    id: id.into(),
                    size: *size,
                    top: *top,
                });
                continue;
            }
            SubtractSlopedPocket {
                ring,
                z_max,
                floor_origin,
                floor_normal,
                ..
            } => {
                let err = |w: &str| format!("SubtractSlopedPocket '{id}': {w}");
                let normal = normalize(v3(*floor_normal))
                    .ok_or_else(|| err("floor normal must be finite and non-zero"))?;
                if normal[2] >= -1e-9 {
                    return Err(err("floor normal must point downward"));
                }
                let origin = v3(*floor_origin);
                if !origin.into_iter().chain([*z_max]).all(f64::is_finite) {
                    return Err(err("floor origin and z_max must be finite"));
                }
                let r = ring_ccw(ring).map_err(|e| err(&e))?;
                let (mut fmin, mut ftop) = (f64::INFINITY, f64::NEG_INFINITY);
                for &pt in &r {
                    let z = floor_z(origin, normal, rings::mm(pt));
                    (fmin, ftop) = (fmin.min(z), ftop.max(z));
                }
                if ftop >= *z_max {
                    return Err(err("floor reaches or exceeds the pocket top"));
                }
                let sh = vec![vec![r.clone()]];
                pockets.push(Pocket {
                    id: id.into(),
                    ring: r,
                    origin,
                    normal,
                    floor_min: fmin,
                    floor_top: ftop,
                });
                ([ftop, *z_max], false, sh, None)
            }
            ClipPlane { .. } | CrossBore { .. } => {
                return Err(format!("op {id} is a mesh-level cut, not a band op"));
            }
        };
        features.push(Feature {
            id: id.into(),
            span,
            add,
            shapes,
            cone,
        });
    }
    if features.len() > usize::from(u16::MAX) {
        return Err("too many BodyOps for one body".into());
    }
    Ok((features, chamfers, pockets))
}

fn eval_slice(
    mut prof: Profile,
    features: &[Feature],
    full: &[u16],
    base: usize,
    z: f64,
    seg: u32,
    mut cache: Option<&mut HashMap<Vec<u16>, Profile>>,
) -> Result<Profile, String> {
    let slice = &full[base..];
    let mut pos = 0;
    while pos < slice.len() {
        let add = features[usize::from(slice[pos])].add;
        let end = pos
            + slice[pos..]
                .iter()
                .position(|&i| features[usize::from(i)].add != add)
                .unwrap_or(slice.len() - pos);
        let (mut cones, mut batch): (_, Vec<&[Region]>) =
            (Vec::new(), Vec::with_capacity(end - pos + 1));
        for &i in &slice[pos..end] {
            let f = &features[usize::from(i)];
            match f.cone {
                Some((at, radii)) => cones.push(vec![rings::circle(at, cone_r(f, radii, z), seg)?]),
                None => batch.push(&f.shapes),
            }
        }
        batch.push(&cones);
        prof = rings::boolean(&prof, &batch, add);
        pos = end;
        if let Some(c) = cache.as_deref_mut() {
            c.insert(full[..base + pos].to_vec(), prof.clone());
        }
    }
    Ok(prof)
}

fn evaluate(
    heights: &[f64],
    features: &[Feature],
    pinned: &[f64],
    seg: u32,
) -> Result<Vec<Band>, String> {
    let (mut cache, mut bands): (HashMap<Vec<u16>, Profile>, Vec<Band>) =
        (HashMap::new(), Vec::with_capacity(heights.len()));
    for w in heights.windows(2) {
        let [low, high] = [w[0], w[1]];
        let active: Vec<u16> = (0..features.len())
            .filter(|&i| features[i].span[0] <= low + Z_EPS && high <= features[i].span[1] + Z_EPS)
            .filter_map(|i| u16::try_from(i).ok())
            .collect();
        let first_cone = active
            .iter()
            .position(|&i| features[usize::from(i)].cone.is_some());
        let p_len = first_cone.unwrap_or(active.len());
        let (pos, cached) = (0..=p_len)
            .rev()
            .find_map(|k| cache.get(&active[..k]).map(|p| (k, p.clone())))
            .unwrap_or_else(|| (0, Vec::new()));
        let prefix = eval_slice(
            cached,
            features,
            &active[..p_len],
            pos,
            0.0,
            seg,
            Some(&mut cache),
        )?;
        let Some(first) = first_cone else {
            if let Some(last) = bands.last_mut()
                && last.walls.iter().all(|w| w.1.is_none())
                && !pinned.iter().any(|z| (z - low).abs() <= Z_EPS)
                && rings::profile_key(&last.lower) == rings::profile_key(&prefix)
            {
                last.high = high;
                continue;
            }
            let walls = prefix
                .iter()
                .flatten()
                .map(|r| (r.clone(), None, [false, false]))
                .collect();
            bands.push(Band {
                low,
                high,
                lower: prefix.clone(),
                upper: prefix,
                walls,
            });
            continue;
        };
        let lower = eval_slice(prefix.clone(), features, &active, first, low, seg, None)?;
        let upper = eval_slice(prefix, features, &active, first, high, seg, None)?;
        let (mut low_r, mut high_r): (Vec<&Ring>, Vec<&Ring>) = (
            lower.iter().flatten().collect(),
            upper.iter().flatten().collect(),
        );
        let mut walls = Vec::new();
        for &i in &active[first..] {
            let f = &features[usize::from(i)];
            let Some((at, radii)) = f.cone else {
                continue;
            };
            let r_at = |z| -> Result<Ring, String> {
                let mut r = rings::circle(at, cone_r(f, radii, z), seg)?;
                r.reverse();
                Ok(r)
            };
            let (bot, top) = (r_at(low)?, r_at(high)?);
            for (pool, ring) in [(&mut low_r, &bot), (&mut high_r, &top)] {
                let k = rings::ring_key(ring);
                let idx = pool.iter().position(|r| r.len() == ring.len() && rings::ring_key(r) == k)
                    .ok_or_else(|| format!("SubtractCone '{}' intersects other features between z {low} and {high}", f.id))?;
                pool.swap_remove(idx);
            }
            walls.push((
                bot,
                Some(top),
                [
                    (low - f.span[0]).abs() <= Z_EPS,
                    (high - f.span[1]).abs() <= Z_EPS,
                ],
            ));
        }
        for r in &low_r {
            let k = rings::ring_key(r);
            let idx = high_r
                .iter()
                .position(|h| rings::ring_key(h) == k)
                .ok_or_else(|| {
                    format!("SubtractCone between z {low} and {high} overlaps a changing profile")
                })?;
            high_r.swap_remove(idx);
        }
        if !high_r.is_empty() {
            return Err(format!(
                "SubtractCone between z {low} and {high} overlaps a changing profile"
            ));
        }
        walls.extend(low_r.into_iter().map(|r| (r.clone(), None, [false, false])));
        bands.push(Band {
            low,
            high,
            lower,
            upper,
            walls,
        });
    }
    Ok(bands)
}

fn miter_inset(ring: &Ring, d: f64) -> Result<Ring, String> {
    if d == 0.0 {
        return Ok(ring.clone());
    }
    let (n, pts): (_, Vec<_>) = (ring.len(), ring.iter().map(|&p| rings::mm(p)).collect());
    let left = |a: [f64; 2], b: [f64; 2]| -> Result<[f64; 2], String> {
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        (l > 0.0)
            .then(|| [-(b[1] - a[1]) / l, (b[0] - a[0]) / l])
            .ok_or_else(|| "chamfer outline has a zero-length edge".into())
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (n0, n1) = (
            left(pts[(i + n - 1) % n], pts[i])?,
            left(pts[i], pts[(i + 1) % n])?,
        );
        let (mx, my) = (n0[0] + n1[0], n0[1] + n1[1]);
        let len = mx.hypot(my);
        let cos_h = if len > 0.0 {
            (mx * n0[0] + my * n0[1]) / len
        } else {
            0.0
        };
        if cos_h < 0.2 {
            return Err("chamfer outline corner is too sharp to bevel".into());
        }
        let k = d / cos_h / len;
        out.push(rings::grid_pt(pts[i][0] + mx * k, pts[i][1] + my * k)?);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, e) = (ring[i], ring[j], out[i], out[j]);
        if i64::from(b.x - a.x) * i64::from(e.x - c.x) + i64::from(b.y - a.y) * i64::from(e.y - c.y)
            <= 0
        {
            return Err(format!(
                "chamfer size {d} mm exceeds a corner radius or edge of the outline"
            ));
        }
    }
    Ok(out)
}

fn apply_chamfer(bands: &mut [Band], ch: &Chamfer, z_bot: f64, z_top: f64) -> Result<(), String> {
    let err = |w: &str| format!("PerimeterChamfer '{}': {w}", ch.id);
    let (zlo, zhi, z_ext) = if ch.top {
        (z_top - ch.size, z_top, z_top)
    } else {
        (z_bot, z_bot + ch.size, z_bot)
    };
    let empty = |b: &&Band| !b.lower.is_empty() || !b.upper.is_empty();
    let ext = if ch.top {
        bands.iter().rev().find(empty)
    } else {
        bands.iter().find(empty)
    }
    .ok_or_else(|| err("body is empty"))?;
    let (cap_z, cap) = if ch.top {
        (ext.high, &ext.upper)
    } else {
        (ext.low, &ext.lower)
    };
    if (cap_z - z_ext).abs() > Z_EPS {
        return Err(err("no exterior cap at the body's extreme height"));
    }
    let mut targets = Vec::new();
    for o in cap.iter().filter_map(|r| r.first()) {
        targets.push((
            rings::ring_key(o),
            o.clone(),
            miter_inset(o, ch.size).map_err(|e| err(&e))?,
        ));
    }
    let depth = |z: f64| (if ch.top { z - zlo } else { zhi - z }).clamp(0.0, ch.size);
    let vert = || err("walls under the outline are not vertical through the chamfer");
    for band in bands
        .iter_mut()
        .filter(|b| b.low >= zlo - Z_EPS && b.high <= zhi + Z_EPS)
    {
        for (key, outer, full) in &targets {
            let (lo_r, hi_r) = (
                miter_inset(outer, depth(band.low)).map_err(|e| err(&e))?,
                miter_inset(outer, depth(band.high)).map_err(|e| err(&e))?,
            );
            for (prof, ring) in [(&mut band.lower, &lo_r), (&mut band.upper, &hi_r)] {
                let reg = prof
                    .iter_mut()
                    .find(|r| r.first().is_some_and(|o| rings::ring_key(o) == *key))
                    .ok_or_else(&vert)?;
                if reg[1..]
                    .iter()
                    .any(|h| h.iter().any(|&p| !rings::contains(full, p)))
                {
                    return Err(err("chamfer encroaches on an interior cavity or opening"));
                }
                reg[0] = ring.clone();
            }
            let w = band
                .walls
                .iter_mut()
                .find(|w| w.1.is_none() && rings::ring_key(&w.0) == *key)
                .ok_or_else(&vert)?;
            *w = (
                lo_r,
                Some(hi_r),
                [
                    (band.low - zlo).abs() <= Z_EPS,
                    (band.high - zhi).abs() <= Z_EPS,
                ],
            );
        }
    }
    Ok(())
}

fn emit(bands: &[Band], pockets: &[Pocket], options: &PreviewOptions) -> Result<TriMesh, String> {
    let (mut mesh, empty): (TriMesh, Profile) = (TriMesh::default(), Vec::new());
    for i in 0..=bands.len() {
        let (below, above) = (
            if i > 0 { &bands[i - 1].upper } else { &empty },
            if i < bands.len() {
                &bands[i].lower
            } else {
                &empty
            },
        );
        let Some(z) = bands
            .get(i)
            .map(|b| b.low)
            .or_else(|| i.checked_sub(1).and_then(|j| bands.get(j)).map(|b| b.high))
        else {
            break;
        };
        let floors: Vec<Region> = pockets
            .iter()
            .filter(|p| (p.floor_top - z).abs() <= Z_EPS)
            .map(|p| vec![p.ring.clone()])
            .collect();
        if floors.is_empty()
            && !below.is_empty()
            && !above.is_empty()
            && rings::profile_key(below) == rings::profile_key(above)
        {
            continue;
        }
        triangulate::emit_profile(
            &rings::boolean(below, &[above, &floors], false),
            z,
            true,
            &mut mesh,
        )?;
        triangulate::emit_profile(&rings::boolean(above, &[below], false), z, false, &mut mesh)?;
    }
    let crease = rings::crease_turn(options);
    let lift = |ring: &Ring, z: f64| -> Vec<V3> {
        ring.iter()
            .map(|&p| {
                let [x, y] = rings::mm(p);
                [x, y, z]
            })
            .collect()
    };
    for b in bands {
        for (low_r, up_r, feat) in &b.walls {
            wall_strip(
                &lift(low_r, b.low),
                &lift(up_r.as_ref().unwrap_or(low_r), b.high),
                &smooth_flags(low_r, crease),
                *feat,
                &mut mesh,
            );
        }
    }
    for p in pockets {
        let mut floor: Vec<V3> = p
            .ring
            .iter()
            .map(|&pt| {
                let [x, y] = rings::mm(pt);
                [x, y, floor_z(p.origin, p.normal, [x, y]).min(p.floor_top)]
            })
            .collect();
        let (fnm, o) = ([-p.normal[0], -p.normal[1], -p.normal[2]], floor[0]);
        let (u, v) = orthonormal_frame(fnm);
        triangulate::emit_planar_loops(
            &[floor.iter().map(|&pt| project_2d(pt, o, u, v)).collect()],
            o,
            u,
            v,
            fnm,
            &mut mesh,
        )?;
        mesh.push_loop_edges(&floor, fnm);
        floor.reverse();
        let top: Vec<V3> = floor
            .iter()
            .map(|&[x, y, z]| {
                [
                    x,
                    y,
                    if p.floor_top - z <= 1e-9 {
                        z
                    } else {
                        p.floor_top
                    },
                ]
            })
            .collect();
        let mut hole = p.ring.clone();
        hole.reverse();
        wall_strip(
            &floor,
            &top,
            &smooth_flags(&hole, crease),
            [true, false],
            &mut mesh,
        );
    }
    Ok(mesh)
}

fn smooth_flags(ring: &[Pt], crease: f64) -> Vec<bool> {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let ([px, py], [cx, cy], [nx, ny]) = (
                rings::mm(ring[(i + n - 1) % n]),
                rings::mm(ring[i]),
                rings::mm(ring[(i + 1) % n]),
            );
            let (ax, ay, bx, by) = (cx - px, cy - py, nx - cx, ny - cy);
            (ax * by - ay * bx).atan2(ax * bx + ay * by).abs() <= crease
        })
        .collect()
}

fn wall_strip(
    bottom: &[V3],
    top: &[V3],
    smooth: &[bool],
    [feat_low, feat_high]: [bool; 2],
    out: &mut TriMesh,
) {
    let n = bottom.len();
    let seg_n: Vec<_> = (0..n)
        .map(|i| polygon_normal(&[bottom[i], bottom[(i + 1) % n], top[(i + 1) % n], top[i]]))
        .collect();
    let vn: Vec<_> = (0..n)
        .map(|i| {
            smooth[i]
                .then(|| normalize(v_add(seg_n[(i + n - 1) % n]?, seg_n[i]?)))
                .flatten()
        })
        .collect();
    for i in 0..n {
        let Some(face_n) = seg_n[i] else {
            continue;
        };
        let j = (i + 1) % n;
        let (ni, nj) = (vn[i].unwrap_or(face_n), vn[j].unwrap_or(face_n));
        out.push_tri([bottom[i], bottom[j], top[j]], [ni, nj, nj], face_n);
        out.push_tri([bottom[i], top[j], top[i]], [ni, nj, ni], face_n);
        for (a, b, feat) in [
            (bottom[i], bottom[j], feat_low),
            (bottom[j], top[j], !smooth[j]),
            (top[j], top[i], feat_high),
            (top[i], bottom[i], !smooth[i]),
        ] {
            if feat {
                out.edges.push(crate::face::Edge { a, b, face_n });
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::face::{v_cross, v_dot, v_sub};
    use crate::{PreviewMesh, PreviewOptions, mesh_body};
    use boardstudio_contracts::{BodyOp, CaseBody, ExactRing, Pose3, RingSegment, Vec2};
    use std::f64::consts::TAU;

    pub(crate) fn v2(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }
    pub(crate) fn body(ops: Vec<BodyOp>, pose: Pose3) -> CaseBody {
        CaseBody {
            role: Default::default(),
            explosion_group: None,
            pose,
            ops,
            allow_multi_shell: false,
            id: "b".into(),
            name: "b".into(),
            board_id: "b".into(),
            thickness: 1.0,
            material_id: None,
            z: None,
            wall_height: None,
            wall_thickness: None,
            pcb_source: None,
        }
    }
    pub(crate) fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> ExactRing {
        ExactRing::from_polygon(&[v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)])
    }
    pub(crate) fn rounded_rect(x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> ExactRing {
        let arc = |end, center| RingSegment::Arc {
            end,
            center,
            ccw: true,
        };
        let line = |end| RingSegment::Line { end };
        ExactRing {
            start: v2(x0 + r, y0),
            segments: vec![
                line(v2(x1 - r, y0)),
                arc(v2(x1, y0 + r), v2(x1 - r, y0 + r)),
                line(v2(x1, y1 - r)),
                arc(v2(x1 - r, y1), v2(x1 - r, y1 - r)),
                line(v2(x0 + r, y1)),
                arc(v2(x0, y1 - r), v2(x0 + r, y1 - r)),
                line(v2(x0, y0 + r)),
                arc(v2(x0 + r, y0), v2(x0 + r, y0 + r)),
            ],
        }
    }
    pub(crate) fn ngon_area(r: f64) -> f64 {
        let n = f64::from(PreviewOptions::default().cylinder_segments);
        n / 2.0 * r * r * (TAU / n).sin()
    }
    pub(crate) fn extrude(
        outer: ExactRing,
        holes: Vec<ExactRing>,
        z_min: f64,
        z_max: f64,
    ) -> BodyOp {
        BodyOp::Extrude {
            id: "e".into(),
            outer,
            holes,
            z_min,
            z_max,
            semantic: None,
        }
    }
    pub(crate) fn mesh(ops: Vec<BodyOp>) -> PreviewMesh {
        mesh_body(&body(ops, Pose3::IDENTITY), &PreviewOptions::default()).unwrap()
    }
    pub(crate) fn assert_solid(m: &PreviewMesh, expected: f64, tol: f64) {
        let vol = |o: [f64; 3]| -> f64 {
            (0..m.positions.len() / 9)
                .map(|t| {
                    let [a, b, c] = [0, 1, 2]
                        .map(|k| [0, 1, 2].map(|i| f64::from(m.positions[t * 9 + k * 3 + i])))
                        .map(|p| v_sub(p, o));
                    v_dot(a, v_cross(b, c)) / 6.0
                })
                .sum()
        };
        let (v0, v1) = (vol([0.0; 3]), vol([137.0, -71.0, 43.0]));
        assert!(
            v0 > 0.0
                && (v0 - v1).abs() <= 1e-4 * v0.max(1.0)
                && (v0 - expected).abs() <= tol * expected,
            "vol {v0} vs {expected}"
        );
    }
    pub(crate) fn assert_bbox(m: &PreviewMesh, lo: [f64; 3], hi: [f64; 3]) {
        let (mut l, mut h) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in m.positions.chunks(3) {
            for k in 0..3 {
                (l[k], h[k]) = (l[k].min(f64::from(p[k])), h[k].max(f64::from(p[k])));
            }
        }
        for k in 0..3 {
            assert!((l[k] - lo[k]).abs() < 1e-4 && (h[k] - hi[k]).abs() < 1e-4);
        }
    }
    pub(crate) fn edge_count(m: &PreviewMesh) -> usize {
        m.edge_starts.len() / 3
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use crate::{PreviewOptions, mesh_body};
    use boardstudio_contracts::{BodyOp::*, Pose3, Vec3};

    #[test]
    fn bands_pocket_and_pose() {
        let pi = std::f64::consts::PI;
        let ops = vec![
            extrude(rounded_rect(0.0, 0.0, 120.0, 80.0, 6.0), vec![], 0.0, 12.0),
            SubtractPrism {
                id: "c".into(),
                ring: rounded_rect(3.0, 3.0, 117.0, 77.0, 3.0),
                z_min: 2.5,
                z_max: 12.0,
                semantic: None,
            },
            UnionCylinder {
                id: "b".into(),
                at: v2(15.0, 15.0),
                radius: 2.5,
                z_min: 2.5,
                z_max: 7.0,
                semantic: None,
            },
            SubtractCylinder {
                id: "h".into(),
                at: v2(15.0, 15.0),
                radius: 1.0,
                z_min: 0.0,
                z_max: 7.0,
                semantic: None,
            },
            SubtractCone {
                id: "s".into(),
                at: v2(15.0, 15.0),
                r_bottom: 2.0,
                r_top: 1.0,
                z_min: 0.0,
                z_max: 1.0,
                semantic: None,
            },
            StepRabbet {
                id: "l".into(),
                ring: rounded_rect(0.0, 0.0, 120.0, 80.0, 6.0),
                z_min: 11.0,
                z_max: 12.0,
                inset: 1.0,
                semantic: None,
            },
            PerimeterChamfer {
                id: "ch".into(),
                size: 0.5,
                top: true,
                semantic: None,
            },
        ];
        let (m, posed) = (
            mesh(ops.clone()),
            mesh_body(
                &body(ops, Pose3::translation(5.0, -2.0, 3.0)),
                &PreviewOptions::default(),
            )
            .unwrap(),
        );
        let (outer, inner, lip_outer) = (
            120.0 * 80.0 - (4.0 - pi) * 36.0,
            114.0 * 74.0 - (4.0 - pi) * 9.0,
            118.0 * 78.0 - (4.0 - pi) * 25.0,
        );
        let (a1, a2) = (ngon_area(1.0), ngon_area(2.0));
        let lip = |t: f64| (118.0 - 2.0 * t) * (78.0 - 2.0 * t) - (4.0 - pi) * (5.0 - t).powi(2);
        let chamfer = 0.5 * lip(0.0) - 0.5 / 6.0 * (lip(0.0) + 4.0 * lip(0.25) + lip(0.5));
        assert_solid(
            &m,
            outer * 2.5 - a1 * 1.5 - (a1 + a2 + (a1 * a2).sqrt()) / 3.0 + (outer - inner) * 9.5
                - (outer - lip_outer)
                + (ngon_area(2.5) - a1) * 4.5
                - chamfer,
            5e-3,
        );
        assert_bbox(&m, [0.0, 0.0, 0.0], [120.0, 80.0, 12.0]);
        assert!(edge_count(&m) > 0);
        assert_bbox(&posed, [5.0, -2.0, 3.0], [125.0, 78.0, 15.0]);
        let mut p_ops = vec![
            extrude(rect(0.0, 0.0, 40.0, 40.0), vec![], 0.0, 10.0),
            SubtractSlopedPocket {
                id: "p".into(),
                ring: rect(10.0, 10.0, 30.0, 30.0),
                z_max: 10.0,
                floor_origin: Vec3 {
                    x: 20.0,
                    y: 20.0,
                    z: 5.0,
                },
                floor_normal: Vec3 {
                    x: 0.2,
                    y: 0.0,
                    z: -1.0,
                },
                semantic: None,
            },
        ];
        let pm = mesh(p_ops.clone());
        assert_solid(&pm, 14000.0, 1e-5);
        assert_eq!(edge_count(&pm), 30);
        p_ops.insert(
            1,
            SubtractCylinder {
                id: "x".into(),
                at: v2(12.0, 20.0),
                radius: 1.0,
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
        );
        assert!(mesh_body(&body(p_ops, Pose3::IDENTITY), &PreviewOptions::default()).is_err());
        for top in [true, false] {
            let cm = mesh(vec![
                extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 5.0),
                PerimeterChamfer {
                    id: "e".into(),
                    size: 1.0,
                    top,
                    semantic: None,
                },
            ]);
            assert_solid(&cm, 1200.0 * 4.0 + 1200.0 - 70.0 + 4.0 / 3.0, 1e-5);
            assert_eq!(edge_count(&cm), 20);
        }
        assert!(
            mesh_body(
                &body(
                    vec![
                        extrude(rect(0.0, 0.0, 40.0, 30.0), vec![], 0.0, 5.0),
                        SubtractPrism {
                            id: "c".into(),
                            ring: rect(1.0, 1.0, 39.0, 29.0),
                            z_min: 1.0,
                            z_max: 5.0,
                            semantic: None
                        },
                        PerimeterChamfer {
                            id: "e".into(),
                            size: 2.0,
                            top: true,
                            semantic: None
                        },
                    ],
                    Pose3::IDENTITY
                ),
                &PreviewOptions::default()
            )
            .is_err()
        );
    }
}
