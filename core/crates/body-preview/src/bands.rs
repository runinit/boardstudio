//! Z-band sweep of the 2.5D `BodyOp`s into a planar [`FaceMesh`].
//!
//! Sorted Z breakpoints split the body into bands; each band's 2D profile is
//! its active ops applied in order (consecutive same-polarity ops batched into
//! one `i_overlay` call, prefixes cached across bands with the same active-op
//! mask). Walls follow each band's rings (vertical, or frustum where a
//! `SubtractCone` or `PerimeterChamfer` varies the ring with Z); caps fill the
//! profile changes between adjacent bands.
//!
//! Face conventions emitted here (see [`crate::face`]):
//! - Caps are horizontal and carry `feature = true` on every segment (every
//!   cap outline is a crease against a wall).
//! - Vertical / frustum walls carry `feature` only on vertical seams at sharp
//!   corners (turn > [`rings::crease_turn`]) and on frustum ends that are true
//!   B-rep edges; a wall's horizontal ends against caps stay unflagged because
//!   the cap carries the crease. Smooth vertices get per-point shading
//!   `normals`.
//! - Frustum walls are emitted as triangle pairs (exactly planar on the
//!   snapped grid); vertical walls are quads. Bands only split walls where the
//!   profile changes, so loops meet up to T-junctions.

use std::collections::HashMap;
use std::rc::Rc;

use boardstudio_contracts::{BodyOp, Vec2, Vec3};

use crate::PreviewOptions;
use crate::chamfer;
use crate::face::{Face, FaceLoop, FaceMesh};
use crate::rings::{self, Profile, Pt, Region, Ring};
use crate::sloped_pocket::Pocket;

/// Breakpoints closer than this (mm) are one height.
const Z_EPS: f64 = 1e-7;

/// One band ring and how it moves with Z (`upper: None` = vertical wall).
/// Rings wind with the material on their left (outer CCW, holes CW).
#[derive(Clone, Debug)]
pub(crate) struct WallRing {
    pub(crate) lower: Ring,
    pub(crate) upper: Option<Ring>,
    pub(crate) feat_low: bool,
    pub(crate) feat_high: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Band {
    pub(crate) low: f64,
    pub(crate) high: f64,
    pub(crate) lower: Rc<Profile>,
    pub(crate) upper: Rc<Profile>,
    pub(crate) walls: Vec<WallRing>,
}

impl Band {
    fn plain(low: f64, high: f64, profile: Rc<Profile>) -> Self {
        let walls = vertical_walls(&profile);
        Self {
            low,
            high,
            lower: Rc::clone(&profile),
            upper: profile,
            walls,
        }
    }

    fn is_plain(&self) -> bool {
        self.walls.iter().all(|w| w.upper.is_none())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lower.is_empty() && self.upper.is_empty()
    }
}

fn vertical_walls(profile: &[Region]) -> Vec<WallRing> {
    profile
        .iter()
        .flatten()
        .map(|ring| WallRing {
            lower: ring.clone(),
            upper: None,
            feat_low: false,
            feat_high: false,
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
struct Cone {
    at: Vec2,
    radii: [f64; 2],
}

/// One profile operation over a Z span.
struct Feature {
    id: String,
    span: [f64; 2],
    add: bool,
    shapes: Profile,
    cone: Option<Cone>,
}

impl Feature {
    fn cone_radius(&self, cone: Cone, z: f64) -> f64 {
        let [z0, z1] = self.span;
        let [r0, r1] = cone.radii;
        if z <= z0 {
            r0
        } else if z >= z1 {
            r1
        } else {
            r0 + (r1 - r0) * (z - z0) / (z1 - z0)
        }
    }
}

/// Sweeps the 2.5D ops (`Extrude`, `UnionPrism`, `SubtractPrism`,
/// `UnionCylinder`, `SubtractCylinder`, `SubtractCone`, `StepRabbet`) plus the
/// profile-level sculpting ops (`PerimeterChamfer`, `SubtractSlopedPocket`)
/// in order into a closed [`FaceMesh`].
pub(crate) fn sweep(ops: &[&BodyOp], options: &PreviewOptions) -> Result<FaceMesh, String> {
    if !(options.chord_tolerance_mm.is_finite() && options.chord_tolerance_mm > 0.0)
        || options.cylinder_segments < 3
    {
        return Err("preview options need a positive chord tolerance and >= 3 segments".into());
    }
    for op in ops {
        op.validate()?;
    }
    if let [
        BodyOp::Extrude {
            outer,
            holes,
            z_min,
            z_max,
            ..
        },
    ] = ops
    {
        return flat_sheet(outer, holes, *z_min, *z_max, options);
    }
    let lowered = lower(ops, options)?;
    let Lowered {
        mut features,
        chamfers,
        mut pockets,
    } = lowered;

    // Material extent and the chamfer zone boundaries (pinned breakpoints).
    let (mut z_bot, mut z_top) = (f64::INFINITY, f64::NEG_INFINITY);
    for f in features.iter().filter(|f| f.add) {
        z_bot = z_bot.min(f.span[0]);
        z_top = z_top.max(f.span[1]);
    }
    if !z_bot.is_finite() || !z_top.is_finite() {
        return Err("no additive op (Extrude/UnionPrism/UnionCylinder) to sweep".into());
    }
    let mut pinned = Vec::new();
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

    let mut raw: Vec<f64> = features.iter().flat_map(|f| f.span).collect();
    raw.extend(&pinned);
    let heights = snap_heights(raw);
    let snap = |z: f64| {
        heights
            .iter()
            .copied()
            .min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()))
            .unwrap_or(z)
    };
    for f in &mut features {
        f.span = f.span.map(snap);
    }
    for p in &mut pockets {
        p.floor_top = snap(p.floor_top);
    }
    let pinned: Vec<f64> = pinned.into_iter().map(snap).collect();
    let (z_bot, z_top) = (snap(z_bot), snap(z_top));

    let mut bands = evaluate(&heights, &features, &pinned, options)?;
    for c in &chamfers {
        chamfer::apply(&mut bands, c, z_bot, z_top, Z_EPS)?;
    }
    for p in &pockets {
        p.validate(&bands)?;
    }
    let mut mesh = FaceMesh::default();
    emit(&bands, &pockets, options, &mut mesh)?;
    for p in &pockets {
        p.faces(rings::crease_turn(options), &mut mesh.faces);
    }
    Ok(mesh)
}

/// Single `Extrude`: no booleans, caps and walls straight from the rings.
/// Like the exact flat-sheet path, holes are taken as authored (inside the
/// outline and pairwise disjoint, as `BodyOp` validation guarantees upstream).
fn flat_sheet(
    outer: &boardstudio_contracts::ExactRing,
    holes: &[boardstudio_contracts::ExactRing],
    z_min: f64,
    z_max: f64,
    options: &PreviewOptions,
) -> Result<FaceMesh, String> {
    let outer = rings::tessellate(outer, options)?;
    let holes = holes
        .iter()
        .map(|h| rings::tessellate(h, options))
        .collect::<Result<Vec<_>, _>>()?;
    let band = Band::plain(z_min, z_max, Rc::new(vec![rings::region(outer, holes)]));
    let mut mesh = FaceMesh::default();
    emit(&[band], &[], options, &mut mesh)?;
    Ok(mesh)
}

struct Lowered {
    features: Vec<Feature>,
    chamfers: Vec<chamfer::Chamfer>,
    pockets: Vec<Pocket>,
}

fn lower(ops: &[&BodyOp], options: &PreviewOptions) -> Result<Lowered, String> {
    let seg = options.cylinder_segments;
    let mut features = Vec::with_capacity(ops.len());
    let mut chamfers = Vec::new();
    let mut pockets: Vec<Pocket> = Vec::new();
    for op in ops {
        let id = op.id().to_string();
        let additive = matches!(
            op,
            BodyOp::Extrude { .. } | BodyOp::UnionPrism { .. } | BodyOp::UnionCylinder { .. }
        );
        if additive && (!chamfers.is_empty() || !pockets.is_empty()) {
            return Err(format!(
                "additive op {id} follows a PerimeterChamfer/SubtractSlopedPocket"
            ));
        }
        let ring_region = |ring| -> Result<Profile, String> {
            Ok(vec![rings::region(
                rings::tessellate(ring, options)?,
                vec![],
            )])
        };
        let (span, add, shapes, cone) = match op {
            BodyOp::Extrude {
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                let outer = ring_region(outer)?;
                let holes = holes
                    .iter()
                    .map(|h| ring_region(h).map(|mut r| r.remove(0)))
                    .collect::<Result<Vec<_>, _>>()?;
                // Resolve overlapping holes up front so NonZero batching stays exact.
                let shapes = rings::boolean(&outer, &[&holes], false);
                ([*z_min, *z_max], true, shapes, None)
            }
            BodyOp::UnionPrism {
                ring, z_min, z_max, ..
            } => ([*z_min, *z_max], true, ring_region(ring)?, None),
            BodyOp::SubtractPrism {
                ring, z_min, z_max, ..
            } => ([*z_min, *z_max], false, ring_region(ring)?, None),
            BodyOp::UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => (
                [*z_min, *z_max],
                matches!(op, BodyOp::UnionCylinder { .. }),
                vec![vec![rings::circle(*at, *radius, seg)?]],
                None,
            ),
            BodyOp::SubtractCone {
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
                Some(Cone {
                    at: *at,
                    radii: [*r_bottom, *r_top],
                }),
            ),
            BodyOp::StepRabbet {
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                let outer = ring_region(ring)?;
                let inner = rings::inset(&outer[0][0], inset.abs(), options)?;
                if inner.is_empty() {
                    return Err(format!(
                        "StepRabbet '{id}' inset {inset} collapses the ring"
                    ));
                }
                let cutter = if *inset > 0.0 {
                    rings::boolean(&outer, &[&inner], false)
                } else {
                    inner
                };
                ([*z_min, *z_max], false, cutter, None)
            }
            BodyOp::PerimeterChamfer { size, top, .. } => {
                chamfers.push(chamfer::Chamfer {
                    id,
                    size: *size,
                    top: *top,
                });
                continue;
            }
            BodyOp::SubtractSlopedPocket {
                ring,
                z_max,
                floor_origin,
                floor_normal,
                ..
            } => {
                let pocket = Pocket::new(&id, ring, *z_max, *floor_origin, *floor_normal, options)?;
                let shapes = vec![vec![pocket.ring.clone()]];
                let span = [pocket.floor_top, *z_max];
                pockets.push(pocket);
                (span, false, shapes, None)
            }
            BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. } => {
                return Err(format!("op {id} is a mesh-level cut, not a band op"));
            }
        };
        features.push(Feature {
            id,
            span,
            add,
            shapes,
            cone,
        });
    }
    if features.len() > usize::from(u16::MAX) {
        return Err("too many BodyOps for one body".into());
    }
    Ok(Lowered {
        features,
        chamfers,
        pockets,
    })
}

fn snap_heights(mut raw: Vec<f64>) -> Vec<f64> {
    raw.sort_by(f64::total_cmp);
    let mut heights: Vec<f64> = Vec::with_capacity(raw.len());
    for z in raw {
        if heights.last().is_none_or(|last| z - last > Z_EPS) {
            heights.push(z);
        }
    }
    heights
}

/// End of the same-polarity batch of `idx` starting at `from`.
fn batch_end(features: &[Feature], idx: &[u16], from: usize) -> usize {
    let add = features[usize::from(idx[from])].add;
    idx[from..]
        .iter()
        .position(|&i| features[usize::from(i)].add != add)
        .map_or(idx.len(), |k| from + k)
}

/// Applies one same-polarity batch `idx` (feature indices, op order) to
/// `profile` in a single overlay call; cones are sliced at `z`.
fn apply_batch(
    profile: &[Region],
    features: &[Feature],
    idx: &[u16],
    z: f64,
    options: &PreviewOptions,
) -> Result<Profile, String> {
    let Some(&first) = idx.first() else {
        return Ok(profile.to_vec());
    };
    let add = features[usize::from(first)].add;
    let mut cones: Vec<Region> = Vec::new();
    let mut batch: Vec<&[Region]> = Vec::with_capacity(idx.len() + 1);
    for &i in idx {
        let f = &features[usize::from(i)];
        match f.cone {
            Some(cone) => cones.push(vec![rings::circle(
                cone.at,
                f.cone_radius(cone, z),
                options.cylinder_segments,
            )?]),
            None => batch.push(&f.shapes),
        }
    }
    batch.push(&cones);
    Ok(rings::boolean(profile, &batch, add))
}

/// Applies `idx` in op order, one overlay per same-polarity batch.
fn apply(
    profile: &[Region],
    features: &[Feature],
    idx: &[u16],
    z: f64,
    options: &PreviewOptions,
) -> Result<Profile, String> {
    let mut out = profile.to_vec();
    let mut pos = 0;
    while pos < idx.len() {
        let end = batch_end(features, idx, pos);
        out = apply_batch(&out, features, &idx[pos..end], z, options)?;
        pos = end;
    }
    Ok(out)
}

/// Profiles keyed by active-feature prefix (stored at every batch boundary),
/// reused across bands.
#[derive(Default)]
struct PrefixCache {
    map: HashMap<Vec<u16>, Rc<Profile>>,
}

impl PrefixCache {
    fn get(
        &mut self,
        key: &[u16],
        features: &[Feature],
        options: &PreviewOptions,
    ) -> Result<Rc<Profile>, String> {
        let (mut pos, mut profile) = (0..=key.len())
            .rev()
            .find_map(|k| self.map.get(&key[..k]).map(|p| (k, Rc::clone(p))))
            .unwrap_or_else(|| (0, Rc::new(Vec::new())));
        while pos < key.len() {
            let end = batch_end(features, key, pos);
            profile = Rc::new(apply_batch(
                &profile,
                features,
                &key[pos..end],
                0.0,
                options,
            )?);
            pos = end;
            self.map.insert(key[..pos].to_vec(), Rc::clone(&profile));
        }
        Ok(profile)
    }
}

fn evaluate(
    heights: &[f64],
    features: &[Feature],
    pinned: &[f64],
    options: &PreviewOptions,
) -> Result<Vec<Band>, String> {
    let mut cache = PrefixCache::default();
    let mut bands: Vec<Band> = Vec::with_capacity(heights.len());
    for w in heights.windows(2) {
        let [low, high] = [w[0], w[1]];
        let active: Vec<u16> = (0..features.len())
            .filter(|&i| {
                let [s0, s1] = features[i].span;
                s0 <= low + Z_EPS && high <= s1 + Z_EPS
            })
            .filter_map(|i| u16::try_from(i).ok())
            .collect();
        let first_cone = active
            .iter()
            .position(|&i| features[usize::from(i)].cone.is_some());
        let prefix = cache.get(
            &active[..first_cone.unwrap_or(active.len())],
            features,
            options,
        )?;
        let Some(first) = first_cone else {
            if let Some(last) = bands.last_mut()
                && last.is_plain()
                && !pinned.iter().any(|z| (z - low).abs() <= Z_EPS)
                && (Rc::ptr_eq(&last.lower, &prefix)
                    || rings::profile_key(&last.lower) == rings::profile_key(&prefix))
            {
                last.high = high;
                continue;
            }
            bands.push(Band::plain(low, high, prefix));
            continue;
        };
        let rest = &active[first..];
        let lower = apply(&prefix, features, rest, low, options)?;
        let upper = apply(&prefix, features, rest, high, options)?;
        let walls = cone_walls(&lower, &upper, features, rest, [low, high], options)?;
        bands.push(Band {
            low,
            high,
            lower: Rc::new(lower),
            upper: Rc::new(upper),
            walls,
        });
    }
    Ok(bands)
}

/// Walls of a band with active cones: each cone hole must survive intact at
/// both band ends (an isolated countersink / tapered bore) so its frustum
/// pairs vertices; every other ring must match between the ends.
fn cone_walls(
    lower: &[Region],
    upper: &[Region],
    features: &[Feature],
    active: &[u16],
    [low, high]: [f64; 2],
    options: &PreviewOptions,
) -> Result<Vec<WallRing>, String> {
    let mut low_rings: Vec<&Ring> = lower.iter().flatten().collect();
    let mut high_rings: Vec<&Ring> = upper.iter().flatten().collect();
    let mut walls = Vec::new();
    if low_rings.is_empty() && high_rings.is_empty() {
        return Ok(walls);
    }
    for &i in active {
        let f = &features[usize::from(i)];
        let Some(cone) = f.cone else { continue };
        let ring_at = |z| -> Result<Ring, String> {
            let mut ring =
                rings::circle(cone.at, f.cone_radius(cone, z), options.cylinder_segments)?;
            ring.reverse();
            Ok(ring)
        };
        let (bottom, top) = (ring_at(low)?, ring_at(high)?);
        for (pool, ring) in [(&mut low_rings, &bottom), (&mut high_rings, &top)] {
            let key = rings::ring_key(ring);
            let at = pool
                .iter()
                .position(|r| r.len() == ring.len() && rings::ring_key(r) == key)
                .ok_or_else(|| {
                    format!(
                        "SubtractCone '{}' intersects other features between z {low} and {high}",
                        f.id
                    )
                })?;
            pool.swap_remove(at);
        }
        walls.push(WallRing {
            lower: bottom,
            upper: Some(top),
            feat_low: (low - f.span[0]).abs() <= Z_EPS,
            feat_high: (high - f.span[1]).abs() <= Z_EPS,
        });
    }
    let mut lk: Vec<_> = low_rings.iter().map(|r| rings::ring_key(r)).collect();
    let mut hk: Vec<_> = high_rings.iter().map(|r| rings::ring_key(r)).collect();
    lk.sort_unstable();
    hk.sort_unstable();
    if lk != hk {
        return Err(format!(
            "SubtractCone between z {low} and {high} overlaps a changing profile"
        ));
    }
    walls.extend(low_rings.into_iter().map(|ring| WallRing {
        lower: ring.clone(),
        upper: None,
        feat_low: false,
        feat_high: false,
    }));
    Ok(walls)
}

fn emit(
    bands: &[Band],
    pockets: &[Pocket],
    options: &PreviewOptions,
    mesh: &mut FaceMesh,
) -> Result<(), String> {
    let crease = rings::crease_turn(options);
    let empty: Profile = Vec::new();
    for i in 0..=bands.len() {
        let below = if i > 0 { &*bands[i - 1].upper } else { &empty };
        let above = if i < bands.len() {
            &*bands[i].lower
        } else {
            &empty
        };
        let z = match (bands.get(i), i.checked_sub(1).and_then(|j| bands.get(j))) {
            (Some(b), _) => b.low,
            (None, Some(b)) => b.high,
            (None, None) => break,
        };
        // A sloped pocket's floor replaces the cap where its prism starts.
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
        let up = rings::boolean(below, &[above, &floors], false);
        let down = rings::boolean(above, &[below], false);
        cap_faces(&up, z, true, &mut mesh.faces);
        cap_faces(&down, z, false, &mut mesh.faces);
    }
    for band in bands {
        for wall in &band.walls {
            let smooth = smooth_flags(&wall.lower, crease);
            let at = |ring: &Ring, z: f64| -> Vec<Vec3> {
                ring.iter()
                    .map(|&p| {
                        let [x, y] = rings::mm(p);
                        Vec3 { x, y, z }
                    })
                    .collect()
            };
            let bottom = at(&wall.lower, band.low);
            let top = at(wall.upper.as_ref().unwrap_or(&wall.lower), band.high);
            wall_strip(
                &bottom,
                &top,
                &smooth,
                [wall.feat_low, wall.feat_high],
                wall.upper.is_some(),
                &mut mesh.faces,
            );
        }
    }
    Ok(())
}

/// Horizontal cap faces of `profile` at `z`, facing up or down.
pub(crate) fn cap_faces(profile: &[Region], z: f64, up: bool, out: &mut Vec<Face>) {
    let to_loop = |ring: &Ring| {
        let mut points: Vec<Vec3> = ring
            .iter()
            .map(|&p| {
                let [x, y] = rings::mm(p);
                Vec3 { x, y, z }
            })
            .collect();
        if !up {
            points.reverse();
        }
        FaceLoop {
            feature: vec![true; points.len()],
            points,
            normals: Vec::new(),
        }
    };
    for region in profile {
        let Some((outer, holes)) = region.split_first() else {
            continue;
        };
        out.push(Face {
            normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: if up { 1.0 } else { -1.0 },
            },
            outer: to_loop(outer),
            holes: holes.iter().map(to_loop).collect(),
        });
    }
}

/// `true` where the ring turns by at most `crease` radians (a facet joint of
/// one curved surface rather than a real corner).
pub(crate) fn smooth_flags(ring: &[Pt], crease: f64) -> Vec<bool> {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let [px, py] = rings::mm(ring[(i + n - 1) % n]);
            let [cx, cy] = rings::mm(ring[i]);
            let [nx, ny] = rings::mm(ring[(i + 1) % n]);
            let (ax, ay, bx, by) = (cx - px, cy - py, nx - cx, ny - cy);
            let turn = (ax * by - ay * bx).atan2(ax * bx + ay * by);
            turn.abs() <= crease
        })
        .collect()
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

pub(crate) fn normalize(v: Vec3) -> Option<Vec3> {
    let len = dot(v, v).sqrt();
    (len.is_finite() && len > 1e-15).then(|| Vec3 {
        x: v.x / len,
        y: v.y / len,
        z: v.z / len,
    })
}

/// Newell normal of a planar polygon (unit, `None` if degenerate).
pub(crate) fn polygon_normal(points: &[Vec3]) -> Option<Vec3> {
    let n = points.len();
    let mut acc = Vec3::default();
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        acc.x += (a.y - b.y) * (a.z + b.z);
        acc.y += (a.z - b.z) * (a.x + b.x);
        acc.z += (a.x - b.x) * (a.y + b.y);
    }
    normalize(acc)
}

/// Wall faces between `bottom[i]` and `top[i]` along a ring wound with the
/// material on its left. `frustum` walls split into planar triangle pairs;
/// vertical walls stay quads (triangles where an end collapses).
pub(crate) fn wall_strip(
    bottom: &[Vec3],
    top: &[Vec3],
    smooth: &[bool],
    [feat_low, feat_high]: [bool; 2],
    frustum: bool,
    out: &mut Vec<Face>,
) {
    let n = bottom.len();
    let quad = |i: usize| {
        let j = (i + 1) % n;
        [bottom[i], bottom[j], top[j], top[i]]
    };
    let seg_normals: Vec<Option<Vec3>> = (0..n).map(|i| polygon_normal(&quad(i))).collect();
    let vertex_normal = |i: usize| -> Option<Vec3> {
        if !smooth[i] {
            return None;
        }
        let prev = seg_normals[(i + n - 1) % n]?;
        let next = seg_normals[i]?;
        normalize(Vec3 {
            x: prev.x + next.x,
            y: prev.y + next.y,
            z: prev.z + next.z,
        })
    };
    let vn: Vec<Option<Vec3>> = (0..n).map(vertex_normal).collect();
    let mut push = |corners: &[(Vec3, usize)], feature: &[bool]| {
        let mut points: Vec<Vec3> = Vec::with_capacity(4);
        let mut idx = Vec::with_capacity(4);
        let mut feats = Vec::with_capacity(4);
        for (k, &(p, i)) in corners.iter().enumerate() {
            if points.last() == Some(&p) {
                // Collapsed segment: keep the incoming flag on the merged one.
                if let Some(f) = feats.last_mut() {
                    *f = feature[k];
                }
                continue;
            }
            points.push(p);
            idx.push(i);
            feats.push(feature[k]);
        }
        if points.len() > 2 && points.first() == points.last() {
            points.pop();
            idx.pop();
            feats.pop();
        }
        if points.len() < 3 {
            return;
        }
        let Some(normal) = polygon_normal(&points) else {
            return;
        };
        let normals = if idx.iter().any(|&i| vn[i].is_some()) {
            idx.iter().map(|&i| vn[i].unwrap_or(normal)).collect()
        } else {
            Vec::new()
        };
        out.push(Face {
            normal,
            outer: FaceLoop {
                points,
                normals,
                feature: feats,
            },
            holes: Vec::new(),
        });
    };
    for i in 0..n {
        let j = (i + 1) % n;
        let (ci, cj) = (!smooth[i], !smooth[j]);
        if frustum {
            push(
                &[(bottom[i], i), (bottom[j], j), (top[j], j)],
                &[feat_low, cj, false],
            );
            push(
                &[(bottom[i], i), (top[j], j), (top[i], i)],
                &[false, feat_high, ci],
            );
        } else {
            push(
                &[(bottom[i], i), (bottom[j], j), (top[j], j), (top[i], i)],
                &[feat_low, cj, feat_high, ci],
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::f64::consts::TAU;

    use boardstudio_contracts::{BodyOp, CaseBody, ExactRing, Pose3, RingSegment, Vec2, Vec3};

    use crate::face::FaceMesh;
    use crate::{PreviewMesh, PreviewOptions, mesh_body};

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
            id: "body".into(),
            name: "body".into(),
            board_id: "board".into(),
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
        ExactRing {
            start: v2(x0 + r, y0),
            segments: vec![
                RingSegment::Line {
                    end: v2(x1 - r, y0),
                },
                arc(v2(x1, y0 + r), v2(x1 - r, y0 + r)),
                RingSegment::Line {
                    end: v2(x1, y1 - r),
                },
                arc(v2(x1 - r, y1), v2(x1 - r, y1 - r)),
                RingSegment::Line {
                    end: v2(x0 + r, y1),
                },
                arc(v2(x0, y1 - r), v2(x0 + r, y1 - r)),
                RingSegment::Line {
                    end: v2(x0, y0 + r),
                },
                arc(v2(x0 + r, y0), v2(x0 + r, y0 + r)),
            ],
        }
    }

    pub(crate) fn circle_ring(x: f64, y: f64, r: f64) -> ExactRing {
        ExactRing {
            start: v2(x + r, y),
            segments: vec![RingSegment::Arc {
                end: v2(x + r, y),
                center: v2(x, y),
                ccw: true,
            }],
        }
    }

    /// Area of the inscribed `n`-gon the mesher uses for cylinders.
    pub(crate) fn ngon_area(r: f64) -> f64 {
        let n = f64::from(PreviewOptions::default().cylinder_segments);
        n / 2.0 * r * r * (TAU / n).sin()
    }

    pub(crate) fn extrude(outer: ExactRing, holes: Vec<ExactRing>, z0: f64, z1: f64) -> BodyOp {
        BodyOp::Extrude {
            id: "base".into(),
            outer,
            holes,
            z_min: z0,
            z_max: z1,
            semantic: None,
        }
    }

    pub(crate) fn mesh(ops: Vec<BodyOp>) -> PreviewMesh {
        mesh_body(&body(ops, Pose3::IDENTITY), &PreviewOptions::default()).unwrap()
    }

    pub(crate) fn sweep_faces(ops: &[BodyOp]) -> FaceMesh {
        let refs: Vec<&BodyOp> = ops.iter().collect();
        super::sweep(&refs, &PreviewOptions::default()).unwrap()
    }

    fn tri(m: &PreviewMesh, t: usize) -> [Vec3; 3] {
        let p = |k: usize| Vec3 {
            x: f64::from(m.positions[t * 9 + k * 3]),
            y: f64::from(m.positions[t * 9 + k * 3 + 1]),
            z: f64::from(m.positions[t * 9 + k * 3 + 2]),
        };
        [p(0), p(1), p(2)]
    }

    /// Divergence-theorem volume about `origin`.
    pub(crate) fn volume_about(m: &PreviewMesh, origin: Vec3) -> f64 {
        (0..m.positions.len() / 9)
            .map(|t| {
                let [a, b, c] = tri(m, t).map(|p| super::sub(p, origin));
                super::dot(a, super::cross(b, c)) / 6.0
            })
            .sum()
    }

    /// Asserts a closed, outward surface of `expected` volume (relative
    /// `tol`): origin-independent volume and a vanishing area-vector sum hold
    /// for closed surfaces even across T-junctions.
    pub(crate) fn assert_solid(m: &PreviewMesh, expected: f64, tol: f64) {
        assert_eq!(m.positions.len() % 9, 0);
        assert_eq!(m.positions.len(), m.normals.len());
        let vol = volume_about(m, Vec3::default());
        let shifted = volume_about(
            m,
            Vec3 {
                x: 137.0,
                y: -71.0,
                z: 43.0,
            },
        );
        assert!(vol > 0.0, "outward normals give positive volume, got {vol}");
        assert!(
            (vol - shifted).abs() <= 1e-5 * vol.abs().max(1.0) * 10.0,
            "surface not closed: {vol} vs {shifted}"
        );
        let mut area = Vec3::default();
        let mut total = 0.0;
        for t in 0..m.positions.len() / 9 {
            let [a, b, c] = tri(m, t);
            let n = super::cross(super::sub(b, a), super::sub(c, a));
            area.x += n.x;
            area.y += n.y;
            area.z += n.z;
            total += super::dot(n, n).sqrt();
        }
        assert!(
            super::dot(area, area).sqrt() <= 1e-5 * total,
            "open surface: area vector {area:?}"
        );
        assert!(
            (vol - expected).abs() <= tol * expected,
            "volume {vol} vs expected {expected}"
        );
        // Shading normals are unit length and never point inward.
        for (t, n) in m.normals.chunks(9).enumerate() {
            let [a, b, c] = tri(m, t);
            let face = super::cross(super::sub(b, a), super::sub(c, a));
            for k in 0..3 {
                let s = Vec3 {
                    x: f64::from(n[k * 3]),
                    y: f64::from(n[k * 3 + 1]),
                    z: f64::from(n[k * 3 + 2]),
                };
                assert!((super::dot(s, s).sqrt() - 1.0).abs() < 1e-4);
                assert!(super::dot(s, face) > 0.0, "shading normal flips");
            }
        }
    }

    pub(crate) fn bbox(m: &PreviewMesh) -> [[f64; 3]; 2] {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in m.positions.chunks(3) {
            for k in 0..3 {
                lo[k] = lo[k].min(f64::from(p[k]));
                hi[k] = hi[k].max(f64::from(p[k]));
            }
        }
        [lo, hi]
    }

    pub(crate) fn assert_bbox(m: &PreviewMesh, lo: [f64; 3], hi: [f64; 3]) {
        let [l, h] = bbox(m);
        for k in 0..3 {
            assert!((l[k] - lo[k]).abs() < 1e-4, "bbox min {l:?} vs {lo:?}");
            assert!((h[k] - hi[k]).abs() < 1e-4, "bbox max {h:?} vs {hi:?}");
        }
    }

    pub(crate) fn edge_count(m: &PreviewMesh) -> usize {
        assert_eq!(m.edge_starts.len(), m.edge_ends.len());
        m.edge_starts.len() / 3
    }

    /// The `face.rs` conventions 3C-2 relies on.
    pub(crate) fn assert_face_conventions(mesh: &FaceMesh) {
        for face in &mesh.faces {
            let n = face.normal;
            assert!((super::dot(n, n).sqrt() - 1.0).abs() < 1e-9);
            let origin = face.outer.points[0];
            for (k, ring) in std::iter::once(&face.outer).chain(&face.holes).enumerate() {
                assert_eq!(ring.feature.len(), ring.points.len());
                assert!(ring.normals.is_empty() || ring.normals.len() == ring.points.len());
                for &p in &ring.points {
                    let off = super::dot(super::sub(p, origin), n);
                    assert!(off.abs() <= 1e-6, "non-planar face point ({off})");
                }
                let newell = super::polygon_normal(&ring.points).unwrap();
                let along = super::dot(newell, n);
                if k == 0 {
                    assert!(along > 0.999, "outer loop not CCW from outside");
                } else {
                    assert!(along < -0.999, "hole loop not CW from outside");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use boardstudio_contracts::{BodyOp, Pose3, Vec3};

    use super::test_support::*;
    use crate::{PreviewOptions, mesh_body};

    fn plate_ops() -> Vec<BodyOp> {
        let mut holes = vec![rect(20.0, 20.0, 34.0, 34.0)];
        for (x, y) in [(5.0, 5.0), (95.0, 5.0), (5.0, 55.0), (95.0, 55.0)] {
            holes.push(circle_ring(x, y, 1.5));
        }
        vec![extrude(
            rounded_rect(0.0, 0.0, 100.0, 60.0, 4.0),
            holes,
            0.0,
            1.5,
        )]
    }

    #[test]
    fn flat_plate_with_arc_corners_and_holes() {
        let m = mesh(plate_ops());
        let outer = 100.0 * 60.0 - (4.0 - std::f64::consts::PI) * 16.0;
        let area = outer - 14.0 * 14.0 - 4.0 * std::f64::consts::PI * 2.25;
        assert_solid(&m, area * 1.5, 5e-3);
        assert_bbox(&m, [0.0, 0.0, 0.0], [100.0, 60.0, 1.5]);
        // Top + bottom outlines of every ring, plus the square hole's four
        // vertical corners; arc corners and round holes add no seams.
        let faces = sweep_faces(&plate_ops());
        assert_face_conventions(&faces);
        let caps: usize = faces
            .faces
            .iter()
            .filter(|f| f.normal.z.abs() > 0.5)
            .map(|f| f.outer.points.len() + f.holes.iter().map(|h| h.points.len()).sum::<usize>())
            .sum();
        assert_eq!(edge_count(&m), caps + 4);
        assert!(faces.faces.iter().any(|f| !f.outer.normals.is_empty()));
    }

    #[test]
    fn flat_path_is_fast() {
        let body = body(plate_ops(), Pose3::IDENTITY);
        let options = PreviewOptions::default();
        for _ in 0..20 {
            mesh_body(&body, &options).unwrap();
        }
        let runs = 200;
        let start = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(mesh_body(&body, &options).unwrap());
        }
        let per = start.elapsed().as_secs_f64() * 1e3 / f64::from(runs);
        eprintln!("flat plate mesh_body: {per:.4} ms");
        if !cfg!(debug_assertions) {
            assert!(per < 0.5, "flat path took {per} ms");
        }
    }

    #[test]
    fn pose_is_applied_once() {
        let ops = plate_ops();
        let base = mesh(ops.clone());
        let pose = Pose3 {
            origin: Vec3 {
                x: 10.0,
                y: -5.0,
                z: 3.0,
            },
            x_axis: Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            y_axis: Vec3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
            z_axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
        };
        let posed = mesh_body(&body(ops, pose), &PreviewOptions::default()).unwrap();
        assert_eq!(base.positions.len(), posed.positions.len());
        for (p, q) in base.positions.chunks(3).zip(posed.positions.chunks(3)) {
            let w = pose.transform_point(Vec3 {
                x: f64::from(p[0]),
                y: f64::from(p[1]),
                z: f64::from(p[2]),
            });
            assert!((w.x - f64::from(q[0])).abs() < 1e-4);
            assert!((w.y - f64::from(q[1])).abs() < 1e-4);
            assert!((w.z - f64::from(q[2])).abs() < 1e-4);
        }
        for (n, m) in base.normals.chunks(3).zip(posed.normals.chunks(3)) {
            assert!((f64::from(m[0]) + f64::from(n[1])).abs() < 1e-5);
            assert!((f64::from(m[1]) - f64::from(n[0])).abs() < 1e-5);
        }
        assert_bbox(&posed, [-50.0, -5.0, 3.0], [10.0, 95.0, 4.5]);
        assert_eq!(edge_count(&base), edge_count(&posed));
    }

    fn shell_ops() -> Vec<BodyOp> {
        vec![
            extrude(rounded_rect(0.0, 0.0, 120.0, 80.0, 6.0), vec![], 0.0, 12.0),
            BodyOp::SubtractPrism {
                id: "cavity".into(),
                ring: rounded_rect(3.0, 3.0, 117.0, 77.0, 3.0),
                z_min: 2.5,
                z_max: 12.0,
                semantic: None,
            },
        ]
    }

    #[test]
    fn shell_with_cavity() {
        let m = mesh(shell_ops());
        let pi = std::f64::consts::PI;
        let outer = 120.0 * 80.0 - (4.0 - pi) * 36.0;
        let inner = 114.0 * 74.0 - (4.0 - pi) * 9.0;
        assert_solid(&m, outer * 12.0 - inner * 9.5, 5e-3);
        assert_bbox(&m, [0.0, 0.0, 0.0], [120.0, 80.0, 12.0]);
        let faces = sweep_faces(&shell_ops());
        assert_face_conventions(&faces);
        // Bottom, rim and cavity floor caps.
        assert_eq!(
            faces
                .faces
                .iter()
                .filter(|f| f.normal.z.abs() > 0.5)
                .count(),
            3
        );
        assert!(edge_count(&m) > 0);
    }

    fn boss_ops() -> Vec<BodyOp> {
        vec![
            extrude(rect(0.0, 0.0, 50.0, 50.0), vec![], 0.0, 2.0),
            BodyOp::UnionCylinder {
                id: "boss".into(),
                at: v2(25.0, 25.0),
                radius: 3.0,
                z_min: 2.0,
                z_max: 8.0,
                semantic: None,
            },
            BodyOp::SubtractCylinder {
                id: "bore".into(),
                at: v2(25.0, 25.0),
                radius: 1.2,
                z_min: 0.0,
                z_max: 8.0,
                semantic: None,
            },
        ]
    }

    #[test]
    fn bosses_union_and_bore() {
        let m = mesh(boss_ops());
        let expected = 2500.0 * 2.0 + ngon_area(3.0) * 6.0 - ngon_area(1.2) * 8.0;
        assert_solid(&m, expected, 1e-4);
        assert_bbox(&m, [0.0, 0.0, 0.0], [50.0, 50.0, 8.0]);
        assert_face_conventions(&sweep_faces(&boss_ops()));
    }

    fn countersink_ops(r_cyl: f64) -> Vec<BodyOp> {
        vec![
            extrude(rect(0.0, 0.0, 40.0, 40.0), vec![], 0.0, 3.0),
            BodyOp::SubtractCylinder {
                id: "hole".into(),
                at: v2(20.0, 20.0),
                radius: r_cyl,
                z_min: 0.0,
                z_max: 3.0,
                semantic: None,
            },
            BodyOp::SubtractCone {
                id: "sink".into(),
                at: v2(20.0, 20.0),
                r_bottom: 1.5,
                r_top: 3.0,
                z_min: 2.0,
                z_max: 3.0,
                semantic: None,
            },
        ]
    }

    #[test]
    fn countersink_cone_frustum() {
        let m = mesh(countersink_ops(1.5));
        let (a1, a2) = (ngon_area(1.5), ngon_area(3.0));
        let frustum = (a1 + a2 + (a1 * a2).sqrt()) / 3.0;
        assert_solid(&m, 1600.0 * 3.0 - a1 * 2.0 - frustum, 1e-4);
        assert_bbox(&m, [0.0, 0.0, 0.0], [40.0, 40.0, 3.0]);
        let faces = sweep_faces(&countersink_ops(1.5));
        assert_face_conventions(&faces);
        // The cone/cylinder seam at z = 2 is a feature edge.
        let seam = m
            .edge_starts
            .chunks(3)
            .zip(m.edge_ends.chunks(3))
            .filter(|(a, b)| (a[2] - 2.0).abs() < 1e-5 && (b[2] - 2.0).abs() < 1e-5)
            .count();
        assert_eq!(seam, PreviewOptions::default().cylinder_segments as usize);
        // A cone the bore pierces cannot pair its frustum: fall back.
        assert!(
            mesh_body(
                &body(countersink_ops(2.0), Pose3::IDENTITY),
                &PreviewOptions::default()
            )
            .is_err()
        );
    }

    fn rabbet_ops(inset: f64) -> Vec<BodyOp> {
        vec![
            extrude(rect(0.0, 0.0, 60.0, 40.0), vec![], 0.0, 5.0),
            BodyOp::StepRabbet {
                id: "lip".into(),
                ring: rect(0.0, 0.0, 60.0, 40.0),
                z_min: 4.0,
                z_max: 5.0,
                inset,
                semantic: None,
            },
        ]
    }

    #[test]
    fn step_rabbet_both_signs() {
        let lip = mesh(rabbet_ops(1.0));
        assert_solid(&lip, 2400.0 * 4.0 + 58.0 * 38.0, 1e-5);
        assert_bbox(&lip, [0.0, 0.0, 0.0], [60.0, 40.0, 5.0]);
        let rim = mesh(rabbet_ops(-1.0));
        assert_solid(&rim, 2400.0 * 5.0 - 58.0 * 38.0, 1e-5);
        assert_bbox(&rim, [0.0, 0.0, 0.0], [60.0, 40.0, 5.0]);
        assert_face_conventions(&sweep_faces(&rabbet_ops(1.0)));
        assert_face_conventions(&sweep_faces(&rabbet_ops(-1.0)));
        // Rounded outline: the round-joined inset keeps arcs.
        let rounded = vec![
            extrude(rounded_rect(0.0, 0.0, 60.0, 40.0, 5.0), vec![], 0.0, 5.0),
            BodyOp::StepRabbet {
                id: "lip".into(),
                ring: rounded_rect(0.0, 0.0, 60.0, 40.0, 5.0),
                z_min: 4.0,
                z_max: 5.0,
                inset: 1.0,
                semantic: None,
            },
        ];
        let pi = std::f64::consts::PI;
        let full = 2400.0 - (4.0 - pi) * 25.0;
        let inner = 58.0 * 38.0 - (4.0 - pi) * 16.0;
        assert_solid(&mesh(rounded), full * 4.0 + inner, 5e-3);
    }

    /// A representative case shell: cavity, bosses with bores, countersinks
    /// in the floor, a rabbet lip and a top chamfer.
    fn representative_shell() -> Vec<BodyOp> {
        let mut ops = shell_ops();
        for (k, (x, y)) in [
            (15.0, 15.0),
            (105.0, 15.0),
            (15.0, 65.0),
            (105.0, 65.0),
            (60.0, 40.0),
        ]
        .into_iter()
        .enumerate()
        {
            ops.push(BodyOp::UnionCylinder {
                id: format!("boss{k}"),
                at: v2(x, y),
                radius: 2.5,
                z_min: 2.5,
                z_max: 7.0,
                semantic: None,
            });
            ops.push(BodyOp::SubtractCylinder {
                id: format!("bore{k}"),
                at: v2(x, y),
                radius: 1.0,
                z_min: 0.0,
                z_max: 7.0,
                semantic: None,
            });
            ops.push(BodyOp::SubtractCone {
                id: format!("sink{k}"),
                at: v2(x, y),
                r_bottom: 2.0,
                r_top: 1.0,
                z_min: 0.0,
                z_max: 1.0,
                semantic: None,
            });
        }
        ops.push(BodyOp::SubtractPrism {
            id: "port".into(),
            ring: rect(50.0, -1.0, 70.0, 3.5),
            z_min: 5.0,
            z_max: 9.0,
            semantic: None,
        });
        ops.push(BodyOp::StepRabbet {
            id: "lip".into(),
            ring: rounded_rect(0.0, 0.0, 120.0, 80.0, 6.0),
            z_min: 11.0,
            z_max: 12.0,
            inset: 1.0,
            semantic: None,
        });
        ops.push(BodyOp::PerimeterChamfer {
            id: "edge".into(),
            size: 0.5,
            top: true,
            semantic: None,
        });
        ops
    }

    #[test]
    fn representative_shell_is_closed_and_fast() {
        let ops = representative_shell();
        let body = body(ops.clone(), Pose3::IDENTITY);
        let options = PreviewOptions::default();
        let m = mesh_body(&body, &options).unwrap();
        assert_bbox(&m, [0.0, 0.0, 0.0], [120.0, 80.0, 12.0]);
        let pi = std::f64::consts::PI;
        let outer = 120.0 * 80.0 - (4.0 - pi) * 36.0;
        let inner = 114.0 * 74.0 - (4.0 - pi) * 9.0;
        let lip_outer = 118.0 * 78.0 - (4.0 - pi) * 25.0;
        let (a1, a2) = (ngon_area(1.0), ngon_area(2.0));
        let sink = (a1 + a2 + (a1 * a2).sqrt()) / 3.0;
        let boss = (ngon_area(2.5) - a1) * 4.5;
        // Port: removes the wall strip y in [0, 3] (inside the outline) for z
        // in [5, 9]; the cavity starts at y = 3, so only the wall goes.
        let port_wall = 20.0 * 3.0 * 4.0;
        let floor = outer * 2.5 - 5.0 * (a1 * 1.5 + sink);
        let walls = (outer - inner) * 9.5 - port_wall - (outer - lip_outer);
        // Top chamfer of the lip outline (rounded 118 x 78, r 5), Simpson-exact.
        let lip = |t: f64| (118.0 - 2.0 * t) * (78.0 - 2.0 * t) - (4.0 - pi) * (5.0 - t).powi(2);
        let chamfer = 0.5 * lip(0.0) - 0.5 / 6.0 * (lip(0.0) + 4.0 * lip(0.25) + lip(0.5));
        let expected = floor + walls + 5.0 * boss - chamfer;
        assert_solid(&m, expected, 5e-3);
        assert_face_conventions(&sweep_faces(&ops));
        for _ in 0..5 {
            mesh_body(&body, &options).unwrap();
        }
        let runs = 20;
        let start = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(mesh_body(&body, &options).unwrap());
        }
        let per = start.elapsed().as_secs_f64() * 1e3 / f64::from(runs);
        eprintln!(
            "representative shell mesh_body: {per:.3} ms, {} triangles, {} edges",
            m.positions.len() / 9,
            edge_count(&m)
        );
    }
}
