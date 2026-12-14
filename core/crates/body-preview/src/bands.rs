//! Z-band sweep of 2.5D `BodyOp`s into a [`TriMesh`].

use std::collections::HashMap;

use boardstudio_contracts::{BodyOp, ExactRing, Vec2};

use crate::PreviewOptions;
use crate::face::{
    Edge, TriMesh, V3, normalize, orthonormal_frame, polygon_normal, project_2d, v_add, v3,
};
use crate::rings::{self, Profile, Region, Ring};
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

fn cone_r(span: [f64; 2], [r0, r1]: [f64; 2], z: f64) -> f64 {
    r0 + (r1 - r0) * ((z - span[0]) / (span[1] - span[0])).clamp(0.0, 1.0)
}

fn ring_ccw(r: &ExactRing, opts: &PreviewOptions) -> Result<Ring, String> {
    let mut out = rings::tessellate(r, opts)?;
    rings::orient(&mut out, true);
    Ok(out)
}

fn take_ring(pool: &mut Vec<&Ring>, ring: &Ring) -> bool {
    let k = rings::ring_key(ring);
    let Some(i) = pool
        .iter()
        .position(|r| r.len() == ring.len() && rings::ring_key(r) == k)
    else {
        return false;
    };
    pool.swap_remove(i);
    true
}

/// Whether two material regions share positive-area overlap (exact integer grid).
/// Computes `A ∩ B` as `A - (A - B)`; a fast outer-bbox reject handles disjoint
/// and edge-touching pairs (touching has zero area, hence disconnected).
fn regions_overlap(a: &Region, b: &Region) -> bool {
    let bbox = |r: &Region| {
        r[0].iter().fold(
            ([i32::MAX, i32::MAX], [i32::MIN, i32::MIN]),
            |(mut lo, mut hi), p| {
                lo[0] = lo[0].min(p.x);
                lo[1] = lo[1].min(p.y);
                hi[0] = hi[0].max(p.x);
                hi[1] = hi[1].max(p.y);
                (lo, hi)
            },
        )
    };
    let ((alo, ahi), (blo, bhi)) = (bbox(a), bbox(b));
    if ahi[0] <= blo[0] || bhi[0] <= alo[0] || ahi[1] <= blo[1] || bhi[1] <= alo[1] {
        return false;
    }
    let a_minus_b = rings::boolean(std::slice::from_ref(a), &[std::slice::from_ref(b)], false);
    if a_minus_b.is_empty() {
        // A ⊆ B, hence A ∩ B = A (regions from band profiles are non-degenerate).
        return true;
    }
    !rings::boolean(std::slice::from_ref(a), &[&a_minus_b], false).is_empty()
}

/// Counts 3D shells via 2D material overlap across the Z-band stack (exact
/// integer booleans, no triangle welding). Within each band, lower regions join
/// upper regions by overlap (walls); across contiguous bands, upper regions join
/// the next lower regions by overlap (shared cap area). Edge/point touches have
/// zero area and stay disconnected, as in exact CAD. Empty stacks have zero shells.
fn count_band_shells(bands: &[Band]) -> usize {
    let mut lower_start = Vec::with_capacity(bands.len());
    let mut upper_start = Vec::with_capacity(bands.len());
    let mut node_count = 0;
    for b in bands {
        lower_start.push(node_count);
        node_count += b.lower.len();
        upper_start.push(node_count);
        node_count += b.upper.len();
    }
    if node_count == 0 {
        return 0;
    }
    let mut parent: Vec<usize> = (0..node_count).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let union = |a: usize, b: usize, parent: &mut Vec<usize>| {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    };
    for (i, b) in bands.iter().enumerate() {
        for (lr, lower_region) in b.lower.iter().enumerate() {
            for (ur, upper_region) in b.upper.iter().enumerate() {
                if regions_overlap(lower_region, upper_region) {
                    union(lower_start[i] + lr, upper_start[i] + ur, &mut parent);
                }
            }
        }
    }
    for i in 0..bands.len().saturating_sub(1) {
        if (bands[i].high - bands[i + 1].low).abs() > Z_EPS {
            continue;
        }
        for (ur, upper_region) in bands[i].upper.iter().enumerate() {
            for (lr, lower_region) in bands[i + 1].lower.iter().enumerate() {
                if regions_overlap(upper_region, lower_region) {
                    union(upper_start[i] + ur, lower_start[i + 1] + lr, &mut parent);
                }
            }
        }
    }
    let mut roots = std::collections::HashSet::new();
    for i in 0..node_count {
        roots.insert(find(&mut parent, i));
    }
    roots.len()
}

/// Sweeps 2.5D ops plus `PerimeterChamfer`/`SubtractSlopedPocket` into a closed `TriMesh`.
pub(crate) fn sweep(
    ops: &[&BodyOp],
    opts: &PreviewOptions,
    allow_multi_shell: bool,
) -> Result<TriMesh, String> {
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
                "PerimeterChamfer '{}' size {} invalid",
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
        *heights
            .iter()
            .min_by(|a, b| (*a - z).abs().total_cmp(&(*b - z).abs()))
            .unwrap_or(&z)
    };
    features.iter_mut().for_each(|f| f.span = f.span.map(snap));
    pockets
        .iter_mut()
        .for_each(|p| p.floor_top = snap(p.floor_top));
    pinned.iter_mut().for_each(|z| *z = snap(*z));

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
                "SubtractSlopedPocket '{}' collides with shell",
                p.id
            ));
        }
    }
    // Exact CAD rejects multiple disconnected shells when `allow_multi_shell`
    // is false; the preview must agree instead of meshing floating islands
    // (e.g., screw bosses severed by a USB corridor) as one silent mesh.
    // Post-ops (clip/bore/chamfer) preserve the band shell count.
    let shells = count_band_shells(&bands);
    if shells > 1 && !allow_multi_shell {
        return Err(format!(
            "preview has {shells} disconnected shells while allow_multi_shell is false"
        ));
    }
    emit(&bands, &pockets, opts)
}

type Lowered = (Vec<Feature>, Vec<Chamfer>, Vec<Pocket>);

fn lower(ops: &[&BodyOp], opts: &PreviewOptions) -> Result<Lowered, String> {
    use BodyOp::*;
    let seg = opts.cylinder_segments;
    let (mut features, mut chamfers, mut pockets) =
        (Vec::with_capacity(ops.len()), Vec::new(), Vec::new());
    for &op in ops {
        let id = op.id();
        let add = matches!(
            op,
            Extrude { .. } | UnionPrism { .. } | UnionCylinder { .. }
        );
        if add && (!chamfers.is_empty() || !pockets.is_empty()) {
            return Err(format!(
                "additive op {id} follows a PerimeterChamfer/SubtractSlopedPocket"
            ));
        }
        let (span, shapes, cone) = match op {
            Extrude {
                outer,
                holes,
                z_min: z0,
                z_max: z1,
                ..
            } => {
                let hs: Vec<_> = holes
                    .iter()
                    .map(|h| ring_ccw(h, opts))
                    .collect::<Result<_, _>>()?;
                (
                    [*z0, *z1],
                    rings::boolean(&[vec![ring_ccw(outer, opts)?]], &[&[hs]], false),
                    None,
                )
            }
            UnionPrism {
                ring: r,
                z_min: z0,
                z_max: z1,
                ..
            } => ([*z0, *z1], vec![vec![ring_ccw(r, opts)?]], None),
            SubtractPrism {
                ring: r,
                z_min: z0,
                z_max: z1,
                ..
            } => ([*z0, *z1], vec![vec![ring_ccw(r, opts)?]], None),
            UnionCylinder {
                at: a,
                radius: r,
                z_min: z0,
                z_max: z1,
                ..
            }
            | SubtractCylinder {
                at: a,
                radius: r,
                z_min: z0,
                z_max: z1,
                ..
            } => ([*z0, *z1], vec![vec![rings::circle(*a, *r, seg)?]], None),
            SubtractCone {
                at: a,
                r_bottom: r0,
                r_top: r1,
                z_min: z0,
                z_max: z1,
                ..
            } => ([*z0, *z1], Vec::new(), Some((*a, [*r0, *r1]))),
            StepRabbet {
                ring: r,
                z_min: z0,
                z_max: z1,
                inset,
                ..
            } => {
                let outer = vec![vec![ring_ccw(r, opts)?]];
                let inner = rings::inset(&outer[0][0], inset.abs(), opts)?;
                if inner.is_empty() {
                    return Err(format!(
                        "StepRabbet '{id}' inset {inset} collapses the ring"
                    ));
                }
                let s = if *inset > 0.0 {
                    rings::boolean(&outer, &[&inner], false)
                } else {
                    inner
                };
                ([*z0, *z1], s, None)
            }
            PerimeterChamfer {
                size,
                top,
                target_normal,
                ..
            } => {
                if target_normal.is_some() {
                    return Err(format!(
                        "PerimeterChamfer '{id}' target_normal requires exact CAD"
                    ));
                }
                chamfers.push(Chamfer {
                    id: id.into(),
                    size: *size,
                    top: *top,
                });
                continue;
            }
            SubtractSlopedPocket {
                ring: rg,
                z_max: z1,
                floor_origin: fo,
                floor_normal: fnm,
                ..
            } => {
                let err = |w: &str| format!("SubtractSlopedPocket '{id}': {w}");
                let n = normalize(v3(*fnm))
                    .filter(|n| n[2] < -1e-9)
                    .ok_or_else(|| err("invalid downward floor normal"))?;
                let o = v3(*fo);
                if !o.into_iter().chain([*z1]).all(f64::is_finite) {
                    return Err(err("floor origin and z_max must be finite"));
                }
                let r = ring_ccw(rg, opts).map_err(|e| err(&e))?;
                let (fmin, ftop) = r
                    .iter()
                    .map(|&p| floor_z(o, n, rings::mm(p)))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), z| {
                        (a.min(z), b.max(z))
                    });
                if ftop >= *z1 {
                    return Err(err("floor reaches or exceeds the pocket top"));
                }
                let sh = vec![vec![r.clone()]];
                pockets.push(Pocket {
                    id: id.into(),
                    ring: r,
                    origin: o,
                    normal: n,
                    floor_min: fmin,
                    floor_top: ftop,
                });
                ([ftop, *z1], sh, None)
            }
            ClipPlane { .. } | CrossBore { .. } => return Err(format!("op {id} is not a band op")),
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
                Some((at, radii)) => {
                    cones.push(vec![rings::circle(at, cone_r(f.span, radii, z), seg)?])
                }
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
            .unwrap_or((0, Vec::new()));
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
                let mut r = rings::circle(at, cone_r(f.span, radii, z), seg)?;
                r.reverse();
                Ok(r)
            };
            let (bot, top) = (r_at(low)?, r_at(high)?);
            if !take_ring(&mut low_r, &bot) || !take_ring(&mut high_r, &top) {
                return Err(format!(
                    "SubtractCone '{}' intersects other features at z {low}..{high}",
                    f.id
                ));
            }
            let feat = [
                (low - f.span[0]).abs() <= Z_EPS,
                (high - f.span[1]).abs() <= Z_EPS,
            ];
            walls.push((bot, Some(top), feat));
        }
        if low_r.len() != high_r.len() || !low_r.iter().all(|r| take_ring(&mut high_r, r)) {
            return Err(format!(
                "SubtractCone z {low}..{high} overlaps changing profile"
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
    let pts: Vec<[f64; 2]> = ring.iter().map(|&p| rings::mm(p)).collect();
    let inset = crate::inset::inset_ccw_polygon(&pts, d)?;
    if inset.points.len() != ring.len() {
        return Err(format!(
            "chamfer size {d} mm exceeds a corner radius or edge"
        ));
    }
    let out: Ring = inset
        .points
        .iter()
        .map(|&[x, y]| rings::grid_pt(x, y))
        .collect::<Result<_, _>>()?;
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let dx = i64::from(ring[j].x - ring[i].x) * i64::from(out[j].x - out[i].x);
        let dy = i64::from(ring[j].y - ring[i].y) * i64::from(out[j].y - out[i].y);
        if dx + dy <= 0 {
            return Err(format!(
                "chamfer size {d} mm exceeds a corner radius or edge"
            ));
        }
    }
    Ok(out)
}

fn apply_chamfer(bands: &mut [Band], ch: &Chamfer, z_bot: f64, z_top: f64) -> Result<(), String> {
    let err = |w: &str| format!("PerimeterChamfer '{}': {w}", ch.id);
    let (zlo, zhi) = if ch.top {
        (z_top - ch.size, z_top)
    } else {
        (z_bot, z_bot + ch.size)
    };
    let mut non_empty = bands
        .iter()
        .filter(|b| !b.lower.is_empty() || !b.upper.is_empty());
    let ext = (if ch.top {
        non_empty.next_back()
    } else {
        non_empty.next()
    })
    .ok_or_else(|| err("body is empty"))?;
    let (cap_z, cap, z_ext) = if ch.top {
        (ext.high, &ext.upper, zhi)
    } else {
        (ext.low, &ext.lower, zlo)
    };
    if (cap_z - z_ext).abs() > Z_EPS {
        return Err(err("no exterior cap at the body's extreme height"));
    }
    let targets: Vec<_> = cap
        .iter()
        .filter_map(|r| r.first())
        .map(|o| {
            Ok((
                rings::ring_key(o),
                o.clone(),
                miter_inset(o, ch.size).map_err(|e| err(&e))?,
            ))
        })
        .collect::<Result<_, String>>()?;
    let depth = |z: f64| (if ch.top { z - zlo } else { zhi - z }).clamp(0.0, ch.size);
    let vert = || err("walls under the outline are not vertical through the chamfer");
    for band in bands
        .iter_mut()
        .filter(|b| b.low >= zlo - Z_EPS && b.high <= zhi + Z_EPS)
    {
        for (key, outer, full) in &targets {
            let lo_r = miter_inset(outer, depth(band.low)).map_err(|e| err(&e))?;
            let hi_r = miter_inset(outer, depth(band.high)).map_err(|e| err(&e))?;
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
            let feat = [
                (band.low - zlo).abs() <= Z_EPS,
                (band.high - zhi).abs() <= Z_EPS,
            ];
            *w = (lo_r, Some(hi_r), feat);
        }
    }
    Ok(())
}

fn emit(bands: &[Band], pockets: &[Pocket], options: &PreviewOptions) -> Result<TriMesh, String> {
    if bands.is_empty() {
        return Ok(TriMesh::default());
    }
    let (mut mesh, empty): (TriMesh, Profile) = (TriMesh::default(), Vec::new());
    for i in 0..=bands.len() {
        let below = if i > 0 { &bands[i - 1].upper } else { &empty };
        let above = if i < bands.len() {
            &bands[i].lower
        } else {
            &empty
        };
        let z = if i < bands.len() {
            bands[i].low
        } else {
            bands[i - 1].high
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
            let (bot, top) = (
                lift(low_r, b.low),
                lift(up_r.as_ref().unwrap_or(low_r), b.high),
            );
            wall_strip(&bot, &top, crease, *feat, &mut mesh);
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
        let loops = [floor.iter().map(|&pt| project_2d(pt, o, u, v)).collect()];
        triangulate::emit_planar_loops(&loops, o, u, v, fnm, &mut mesh)?;
        mesh.push_loop_edges(&floor, fnm);
        floor.reverse();
        let cap_z = |z: f64| {
            if p.floor_top - z <= 1e-9 {
                z
            } else {
                p.floor_top
            }
        };
        let top: Vec<V3> = floor.iter().map(|&[x, y, z]| [x, y, cap_z(z)]).collect();
        wall_strip(&floor, &top, crease, [true, false], &mut mesh);
    }
    Ok(mesh)
}

fn wall_strip(
    bottom: &[V3],
    top: &[V3],
    crease: f64,
    [feat_low, feat_high]: [bool; 2],
    out: &mut TriMesh,
) {
    let n = bottom.len();
    let smooth: Vec<bool> = (0..n)
        .map(|i| {
            let (p, c, q) = (bottom[(i + n - 1) % n], bottom[i], bottom[(i + 1) % n]);
            let (ax, ay, bx, by) = (c[0] - p[0], c[1] - p[1], q[0] - c[0], q[1] - c[1]);
            (ax * by - ay * bx).atan2(ax * bx + ay * by).abs() <= crease
        })
        .collect();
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
                out.edges.push(Edge { a, b, face_n });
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
                target_normal: None,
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
                    target_normal: None,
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
                            target_normal: None,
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

    #[test]
    fn disconnected_extrusions_reject_when_disallowed() {
        let ops = vec![
            extrude(rect(0.0, 0.0, 8.0, 8.0), vec![], 0.0, 4.0),
            extrude(rect(12.0, 0.0, 20.0, 8.0), vec![], 0.0, 4.0),
        ];
        let err = mesh_body(
            &body(ops.clone(), Pose3::IDENTITY),
            &PreviewOptions::default(),
        )
        .err()
        .expect("two disjoint slabs must fail when allow_multi_shell is false");
        assert!(
            err.contains("disconnected shells") && err.contains("allow_multi_shell"),
            "{err}"
        );
        let mut allowed = body(ops, Pose3::IDENTITY);
        allowed.allow_multi_shell = true;
        let m =
            mesh_body(&allowed, &PreviewOptions::default()).expect("allowed multi-shell previews");
        assert_solid(&m, 512.0, 1e-5);
    }

    #[test]
    fn usb_corridor_severing_plate_with_screw_bosses_rejects_when_disallowed() {
        // Base plate 20x10x4 with two screw bosses (r2, bores r0.5) at X=5,15,
        // severed by a full-height USB corridor slot (X 9..11) into left/right
        // islands. Bosses sit 2 mm clear of the slot so caps stay strictly
        // interior (no shared-edge degeneracy); the disconnect is purely the
        // corridor splitting the plate.
        let ops = vec![
            extrude(rect(0.0, 0.0, 20.0, 10.0), vec![], 0.0, 4.0),
            UnionCylinder {
                id: "boss-left".into(),
                at: v2(5.0, 5.0),
                radius: 2.0,
                z_min: 4.0,
                z_max: 6.0,
                semantic: None,
            },
            UnionCylinder {
                id: "boss-right".into(),
                at: v2(15.0, 5.0),
                radius: 2.0,
                z_min: 4.0,
                z_max: 6.0,
                semantic: None,
            },
            SubtractCylinder {
                id: "bore-left".into(),
                at: v2(5.0, 5.0),
                radius: 0.5,
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            SubtractCylinder {
                id: "bore-right".into(),
                at: v2(15.0, 5.0),
                radius: 0.5,
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
            SubtractPrism {
                id: "usb".into(),
                ring: rect(9.0, 0.0, 11.0, 10.0),
                z_min: 0.0,
                z_max: 6.0,
                semantic: None,
            },
        ];
        let err = mesh_body(
            &body(ops.clone(), Pose3::IDENTITY),
            &PreviewOptions::default(),
        )
        .err()
        .expect("severed bosses must fail when allow_multi_shell is false");
        assert!(
            err.contains("disconnected shells") && err.contains("allow_multi_shell"),
            "{err}"
        );
        let mut allowed = body(ops, Pose3::IDENTITY);
        allowed.allow_multi_shell = true;
        let m =
            mesh_body(&allowed, &PreviewOptions::default()).expect("allowed multi-shell previews");
        // Plate band [0,4]: 200 - 20 (slot) - 2*bore05; boss band [4,6]:
        // 2*(boss2 - bore05). Bores lie outside the slot, bosses clear of it.
        let (a2, a05) = (ngon_area(2.0), ngon_area(0.5));
        assert_solid(&m, 4.0 * (180.0 - 2.0 * a05) + 2.0 * 2.0 * (a2 - a05), 1e-3);
    }
}
