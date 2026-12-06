//! Clearance of vertically swept moving bodies against finalized case material.
use super::super::shared::*;
use super::constants::*;
use crate::case::readers::BodyDetails;
pub use crate::geometry::BooleanOverlayRule::{self, Difference, Intersect, Union};
use crate::geometry2d::{
    FloatPath, aabbs_overlap, contour_bounds, convex_hull, iter_bounds, points_bounds,
    polygon_path, regular_polygon,
};
use crate::mechanical::foam::subtract_foam_exclusions;
use crate::mechanical::profiles::transform_part_points;
use crate::mechanical::types::expanded_outline;
use crate::model::*;
use boardstudio_contracts::Vec3;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

const Z_EPSILON: f64 = 1e-8;
/// Chord error budget for arc tessellation on both the moving and case
/// sides; `Travel::body` pads by twice this so inscribed arc polygons on
/// either side can never make clearance checks optimistic.
const ARC_CHORD_ERROR: f64 = 0.02;

#[derive(Clone, Copy)]
pub struct ZRange {
    pub low: f64,
    pub high: f64,
}

impl ZRange {
    pub fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    fn overlap(self, other: Self) -> Self {
        Self::new(self.low.max(other.low), self.high.min(other.high))
    }

    fn has_depth(self) -> bool {
        self.high - self.low > Z_EPSILON
    }
}

struct MovingBody {
    id: String,
    footprint: Vec<FloatPath>,
    bounds: Option<(Vec2, Vec2)>,
    nominal: ZRange,
    swept: ZRange,
    keycap: bool,
    /// The footprint was built from a Hausdorff-coarsened profile (a
    /// conservative outward enclosure). Hits against it must be re-verified
    /// against `exact_source` before reporting a collision.
    coarsened: bool,
    /// Original profile for exact re-verification; kept only when `coarsened`.
    exact_source: Option<Vec<FloatPath>>,
}

fn profile_bounds(profile: &[FloatPath]) -> Option<(Vec2, Vec2)> {
    let mut points = profile
        .iter()
        .flatten()
        .map(|&[x, y]| Vec2 { x, y })
        .peekable();
    points.peek()?;
    Some(iter_bounds(points))
}

fn offset_convex_rectangle(ring: &FloatPath, tolerance: f64) -> Option<FloatPath> {
    // Shared kernel expansion (identical arithmetic); only the 4-vertex
    // `FloatPath` <-> `Vec2` conversion stays local.
    if ring.len() != 4 {
        return None;
    }
    let points: Vec<Vec2> = ring.iter().map(|&[x, y]| Vec2 { x, y }).collect();
    crate::geometry2d::offset_convex_rectangle(&points, tolerance).map(|expanded| {
        expanded
            .into_iter()
            .map(|point| [point.x, point.y])
            .collect()
    })
}

/// Thread-local cache for swept moving-body footprints: identical profiles
/// recur across bodies (`plate`, `plate-foam`, `pcb-reference`) and across
/// Case-only re-resolves, so repeated miter offsets become `0 ms` hits.
/// Follows the `EXPANDED_OUTLINE_CACHE` pattern: FNV-1a over the inputs for a
/// one-`u64` reject, then full `(profile, pad)` equality before accepting.
type TravelBodyCacheEntry = (u64, Vec<FloatPath>, u64, Vec<FloatPath>, bool);

thread_local! {
    static TRAVEL_BODY_CACHE: RefCell<VecDeque<TravelBodyCacheEntry>> =
        const { RefCell::new(VecDeque::new()) };
}

/// FNV-1a hash over a body profile plus the float bits of the pad, so cache
/// lookups reject mismatches on one `u64` compare before paying for slice
/// equality.
fn travel_body_cache_hash(profile: &[FloatPath], pad_bits: u64) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |bits: u64| {
        hash ^= bits;
        hash = hash.wrapping_mul(0x100000001b3);
    };
    mix(pad_bits);
    for ring in profile {
        mix(ring.len() as u64);
        for &[x, y] in ring {
            mix(x.to_bits());
            mix(y.to_bits());
        }
    }
    hash
}

struct Travel {
    down: f64,
    up: f64,
    tolerance: f64,
}

/// A profile is already a clean overlay operand when it holds a lone ring
/// (nothing to union) or when every ring's AABB is strictly disjoint from
/// every other ring's: neither overlap nor boundary touch is possible, so no
/// nesting or holes can hide in it and union-with-empty is the identity.
/// Every clean ring is therefore a solid, so orienting it CCW preserves the
/// even-odd fill exactly. Touching or nested rings return `false` and keep
/// the existing overlay cleaning path, which also groups holes with outers.
fn profile_is_clean(profile: &[FloatPath]) -> bool {
    if profile.len() <= 1 {
        return true;
    }
    for (index, ring) in profile.iter().enumerate() {
        let Some((lo, hi)) = profile_bounds(std::slice::from_ref(ring)) else {
            continue;
        };
        for other in &profile[index + 1..] {
            let Some((olo, ohi)) = profile_bounds(std::slice::from_ref(other)) else {
                continue;
            };
            if aabbs_overlap(lo, hi, olo, ohi, 0.0) {
                return false;
            }
        }
    }
    true
}

/// Ramer-Douglas-Peucker simplification of one open polyline: only vertices
/// within `eps` of a kept chord are dropped, so the Hausdorff distance
/// between input and output never exceeds `eps`.
fn rdp_simplify_open(points: &[[f64; 2]], eps: f64) -> Vec<[f64; 2]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    let eps2 = eps * eps;
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let (ax, ay) = (points[start][0], points[start][1]);
        let (dx, dy) = (points[end][0] - ax, points[end][1] - ay);
        let len2 = dx * dx + dy * dy;
        let mut furthest = start;
        let mut furthest_d2 = 0.0;
        for (relative, point) in points[start + 1..end].iter().enumerate() {
            let index = start + 1 + relative;
            let d2 = if len2 > 0.0 {
                let t = (((point[0] - ax) * dx + (point[1] - ay) * dy) / len2).clamp(0.0, 1.0);
                let (px, py) = (ax + t * dx - point[0], ay + t * dy - point[1]);
                px * px + py * py
            } else {
                let (px, py) = (ax - point[0], ay - point[1]);
                px * px + py * py
            };
            if d2 > furthest_d2 {
                furthest_d2 = d2;
                furthest = index;
            }
        }
        if furthest_d2 > eps2 {
            keep[furthest] = true;
            stack.push((start, furthest));
            stack.push((furthest, end));
        }
    }
    points
        .iter()
        .enumerate()
        .filter(|(index, _)| keep[*index])
        .map(|(_, point)| *point)
        .collect()
}

/// Simplify one closed ring with Hausdorff bound `eps`, splitting the loop at
/// the vertex furthest from the start so both halves simplify as open
/// chains. Returns `None` when simplification gains nothing (tiny rings) or
/// would degenerate below a triangle, letting the caller keep the exact ring.
fn simplify_closed_ring(ring: &[[f64; 2]], eps: f64) -> Option<Vec<[f64; 2]>> {
    if ring.len() <= 4 {
        return None;
    }
    let mut split = 1;
    let mut split_d2 = 0.0;
    for (index, point) in ring.iter().enumerate().skip(1) {
        let d2 = (point[0] - ring[0][0]).powi(2) + (point[1] - ring[0][1]).powi(2);
        if d2 > split_d2 {
            split_d2 = d2;
            split = index;
        }
    }
    if split_d2 <= 0.0 {
        return None;
    }
    let mut chain = Vec::with_capacity(ring.len() + 1);
    for offset in 0..=ring.len() {
        chain.push(ring[(split + offset) % ring.len()]);
    }
    let simplified = rdp_simplify_open(&chain, eps);
    if simplified.len() < 3 || simplified.len() >= ring.len() {
        return None;
    }
    Some(simplified)
}

impl Travel {
    fn sweep(&self, z: ZRange) -> ZRange {
        ZRange::new(
            z.low - self.down - self.tolerance,
            z.high + self.up + self.tolerance,
        )
    }

    /// Offset one profile outward by `pad`, skipping the union-with-empty
    /// cleaning overlay when the rings are already disjoint solids
    /// (`profile_is_clean`). Clean rings offset as lone CCW shapes exactly as
    /// the overlay output would (disjoint solids union to themselves); nested
    /// or touching rings keep the overlay path so holes stay grouped.
    fn offset_profile(&self, profile: &[FloatPath], pad: f64) -> Vec<FloatPath> {
        if profile.len() == 1
            && let Some(expanded) = offset_convex_rectangle(&profile[0], pad)
        {
            return vec![expanded];
        }
        // Arc tessellation inscribes polygons inside true curves on both
        // sides (moving outlines here, case `ring_path` outlines there),
        // each short by up to `ARC_CHORD_ERROR`. Pad by tolerance plus both
        // shortfalls so the effective clearance reserve never drops below
        // `self.tolerance` and checks can never turn optimistic.
        let shapes: Vec<Vec<FloatPath>> = if profile_is_clean(profile) {
            profile
                .iter()
                .map(|ring| vec![crate::geometry::ensure_ccw(ring)])
                .collect()
        } else {
            crate::geometry::overlay(&profile, &Vec::<FloatPath>::new(), Union)
        };
        let offset = if pad > 0.0 {
            crate::geometry::miter_offset_shapes(&shapes, pad).unwrap_or(shapes)
        } else {
            shapes
        };
        offset.into_iter().flatten().collect()
    }

    /// Build a swept footprint for `profile`, coarsening dense profiles when
    /// asked. Coarsening simplifies tessellated chains with Hausdorff error at
    /// most `0.01 mm`, then pads by `pad + 0.01`: the extra `eps` provably
    /// encloses the exact offset body, so tests against the coarsened body
    /// can only false-positive (re-verified by the caller), never miss.
    fn build_footprint(
        &self,
        profile: &[FloatPath],
        pad: f64,
        coarsen: bool,
    ) -> (Vec<FloatPath>, bool) {
        let total: usize = profile.iter().map(Vec::len).sum();
        if coarsen && total > 256 {
            let eps = 0.01;
            let mut simplified = Vec::with_capacity(profile.len());
            let mut reduced = false;
            for ring in profile {
                match simplify_closed_ring(ring, eps) {
                    Some(coarse) => {
                        simplified.push(coarse);
                        reduced = true;
                    }
                    None => simplified.push(ring.clone()),
                }
            }
            if reduced {
                return (self.offset_profile(&simplified, pad + eps), true);
            }
        }
        (self.offset_profile(profile, pad), false)
    }

    fn body(
        &self,
        id: String,
        profile: Vec<FloatPath>,
        nominal: ZRange,
        keycap: bool,
    ) -> MovingBody {
        // Arc tessellation inscribes polygons inside true curves on both
        // sides (moving outlines here, case `ring_path` outlines there),
        // each short by up to `ARC_CHORD_ERROR`. Pad by tolerance plus both
        // shortfalls so the effective clearance reserve never drops below
        // `self.tolerance` and checks can never turn optimistic.
        let pad = self.tolerance + 2.0 * ARC_CHORD_ERROR;
        // Lone rectangles (keycaps, component volumes) expand analytically,
        // exactly as `build_footprint` would. Keep them out of the cache so
        // dozens of cheap keycaps per validation cannot evict the dense
        // plate/foam/PCB footprints that the cache exists for.
        if let [ring] = profile.as_slice()
            && let Some(expanded) = offset_convex_rectangle(ring, pad)
        {
            let footprint = vec![expanded];
            return MovingBody {
                id,
                bounds: profile_bounds(&footprint),
                footprint,
                nominal,
                swept: self.sweep(nominal),
                keycap,
                coarsened: false,
                exact_source: None,
            };
        }
        let pad_bits = pad.to_bits();
        let hash = travel_body_cache_hash(&profile, pad_bits);
        if let Some((footprint, coarsened)) = TRAVEL_BODY_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let position =
                cache
                    .iter()
                    .position(|(cached_hash, cached_profile, cached_pad, _, _)| {
                        *cached_hash == hash
                            && *cached_pad == pad_bits
                            && *cached_profile == profile
                    })?;
            let entry = cache.remove(position)?;
            let result = (entry.3.clone(), entry.4);
            cache.push_back(entry);
            Some(result)
        }) {
            let bounds = profile_bounds(&footprint);
            return MovingBody {
                id,
                footprint,
                bounds,
                nominal,
                swept: self.sweep(nominal),
                keycap,
                coarsened,
                exact_source: coarsened.then(|| profile.clone()),
            };
        }
        let (footprint, coarsened) = self.build_footprint(&profile, pad, true);
        let bounds = profile_bounds(&footprint);
        TRAVEL_BODY_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= 16 {
                cache.pop_front();
            }
            cache.push_back((
                hash,
                profile.clone(),
                pad_bits,
                footprint.clone(),
                coarsened,
            ));
        });
        MovingBody {
            id,
            footprint,
            bounds,
            nominal,
            swept: self.sweep(nominal),
            keycap,
            coarsened,
            exact_source: coarsened.then_some(profile),
        }
    }
}

pub fn combine(a: &[FloatPath], b: &[FloatPath], rule: BooleanOverlayRule) -> Vec<FloatPath> {
    crate::geometry::overlay(&a, &b, rule)
        .into_iter()
        .flatten()
        .collect()
}

pub struct Section {
    pub z: ZRange,
    profile: Vec<FloatPath>,
    rule: BooleanOverlayRule,
    hard_stop: bool,
}

impl Section {
    fn new(low: f64, high: f64, profile: Vec<FloatPath>, rule: BooleanOverlayRule) -> Self {
        Self {
            z: ZRange::new(low, high),
            profile,
            rule,
            hard_stop: false,
        }
    }

    fn support(mut self, id: &str) -> Self {
        self.hard_stop = id.starts_with("hard-stop:") || id.starts_with("boss:hard-stop:");
        self
    }
}

/// Legacy stock sections for the flat PCB reference slab, rebuilt from the
/// grouped outer and hole contours without a full `case::prepare`. Validated
/// PCB contours group every hole strictly inside exactly one outer ring, so
/// the sections match preparation exactly. Returns `None` for degenerate
/// inputs, letting the caller fall back to preparation and its diagnostics.
fn pcb_stock_sections(pcb: &CaseIR) -> Option<Vec<Section>> {
    if pcb
        .contours
        .iter()
        .any(|contour| !crate::geometry2d::is_finite_polygon(&contour.points))
    {
        return None;
    }
    let (slab_bottom, slab_top) = crate::mechanical::datums::plate_stock_range(&pcb.body);
    if !slab_bottom.is_finite() || !slab_top.is_finite() || slab_top < slab_bottom {
        return None;
    }
    let mut outers: Vec<&Contour> = Vec::new();
    let mut holes: Vec<&Contour> = Vec::new();
    for contour in &pcb.contours {
        if contour.hole {
            holes.push(contour);
        } else {
            outers.push(contour);
        }
    }
    if outers.is_empty() {
        return None;
    }
    // `prepare` rejects overlapping rings; under even-odd fill an overlap
    // would silently turn material back on, so fall back to preparation
    // (and its diagnostics) whenever outers or holes touch each other.
    let rings_overlap =
        |a: &Contour, b: &Contour| crate::geometry2d::overlaps(&a.points, &b.points);
    if outers
        .iter()
        .enumerate()
        .any(|(i, a)| outers[i + 1..].iter().any(|b| rings_overlap(a, b)))
        || holes
            .iter()
            .enumerate()
            .any(|(i, a)| holes[i + 1..].iter().any(|b| rings_overlap(a, b)))
    {
        return None;
    }
    // Resolve each hole's sole owning outer once; anything else (orphan,
    // shared, or crossing a boundary) falls back to preparation.
    let mut owners: Vec<usize> = Vec::with_capacity(holes.len());
    for hole in &holes {
        let mut owner: Option<usize> = None;
        for (index, outer) in outers.iter().enumerate() {
            if crate::geometry2d::polygon_within_contours(
                &hole.points,
                std::slice::from_ref(*outer),
            ) {
                if owner.is_some() {
                    return None;
                }
                owner = Some(index);
            }
        }
        owners.push(owner?);
    }
    let mut sections = Vec::with_capacity(outers.len());
    for (index, outer) in outers.iter().enumerate() {
        let stock = std::iter::once(*outer)
            .chain(
                holes
                    .iter()
                    .zip(&owners)
                    .filter(|(_, owner)| **owner == index)
                    .map(|(hole, _)| *hole),
            )
            .map(|contour| polygon_path(&contour.points))
            .collect::<Vec<_>>();
        sections.push(Section::new(slab_bottom, slab_top, stock, Union));
    }
    Some(sections)
}

fn circle(at: Vec2, radius: f64, material: bool) -> FloatPath {
    // 32-segment discs: material discs are circumscribed (radius scaled by
    // 1/cos(pi/32) so polygon edges touch the true circle and material is
    // never underestimated, independent of radius), while cut-out discs
    // stay inscribed (hole underestimated = material overestimated). Both
    // directions keep clearance checks conservative at any radius.
    let radius = if material {
        radius / (std::f64::consts::PI / 32.0).cos()
    } else {
        radius
    };
    polygon_path(&regular_polygon(at, radius, radius, 32, true))
}

fn legacy_sections(prepared: &PreparedCaseIR) -> Vec<Section> {
    let body = &prepared.body;
    let details = BodyDetails::new(prepared);
    let base = body.z.unwrap_or(0.0);
    let (slab_bottom, slab_top) = crate::mechanical::datums::plate_stock_range(body);
    let wall_height = body.wall_height.unwrap_or(0.0);
    let (wall_bottom, wall_top) = match body.kind {
        CaseKind::Lid => (base, slab_bottom),
        _ => (slab_top, slab_top + wall_height),
    };
    let mut sections = Vec::new();
    for region in &prepared.regions {
        let stock = std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|points| polygon_path(points))
            .collect::<Vec<_>>();
        sections.push(Section::new(slab_bottom, slab_top, stock.clone(), Union));
        if body.kind != CaseKind::Plate && wall_top > wall_bottom {
            let cavities = region
                .cavities
                .iter()
                .map(|p| polygon_path(p))
                .collect::<Vec<_>>();
            if region.holes.is_empty() && !cavities.is_empty() {
                // Zero-overlay wall: with no slab holes the stock is a lone
                // outer ring, so the wall is exactly outer-minus-cavities.
                // Emit the CCW outer plus CW cavities directly (0 overlays)
                // instead of spending a Difference on them; even-odd
                // consumers read this identically, and the orientation is
                // already correct for future NonZero batching.
                let mut wall = Vec::with_capacity(1 + cavities.len());
                wall.push(crate::geometry::ensure_ccw(&stock[0]));
                wall.extend(
                    cavities
                        .iter()
                        .map(|cavity| crate::geometry::ensure_cw(cavity)),
                );
                sections.push(Section::new(wall_bottom, wall_top, wall, Union));
            } else {
                sections.push(Section::new(
                    wall_bottom,
                    wall_top,
                    combine(&stock, &cavities, Difference),
                    Union,
                ));
            }
        }
        if let Some(gasket) = &body.gasket {
            let (low, high) = if body.kind == CaseKind::Lid {
                (wall_bottom, wall_bottom + gasket.depth)
            } else {
                (wall_top - gasket.depth, wall_top)
            };
            sections.extend(region.gaskets.iter().map(|groove| {
                let profile = std::iter::once(&groove.outer)
                    .chain(&groove.holes)
                    .map(|points| polygon_path(points))
                    .collect();
                Section::new(low, high, profile, Difference)
            }));
        }
    }
    let mut mount_cuts = Vec::new();
    for mount in prepared.regions.iter().flat_map(|region| &region.mounts) {
        let mut low = base;
        let mut high = slab_top.max(wall_top);
        if let (MountKind::Boss, Some(diameter), Some(height)) =
            (&mount.kind, mount.boss_diameter, mount.height)
        {
            let z = if body.kind == CaseKind::Lid {
                wall_top - height
            } else {
                slab_top
            };
            sections.push(
                Section::new(
                    z,
                    z + height,
                    vec![circle(mount.at, diameter / 2.0, true)],
                    Union,
                )
                .support(&mount.id),
            );
            low = low.min(z);
            high = high.max(z + height);
        }
        mount_cuts.push(Section::new(
            low,
            high,
            vec![circle(mount.at, mount.hole_diameter / 2.0, false)],
            Difference,
        ));
    }
    for detail in &details.features {
        if let CaseFeature::SupportPrism {
            id,
            points,
            z,
            height,
        } = detail.feature.as_ref()
        {
            sections
                .push(Section::new(*z, z + height, vec![polygon_path(points)], Union).support(id));
        }
    }
    sections.extend(mount_cuts);
    for detail in &details.features {
        let (at, z, height, radius) = match detail.feature.as_ref() {
            CaseFeature::RoundSeat {
                at,
                z,
                height,
                diameter,
                ..
            } => (*at, *z, *height, diameter / 2.0),
            CaseFeature::ConicalSeat {
                at,
                z,
                height,
                diameter,
                end_diameter,
                ..
            } => (*at, *z, *height, diameter.min(*end_diameter) / 2.0),
            CaseFeature::SupportPrism { .. } => continue,
        };
        sections.push(Section::new(
            z,
            z + height,
            vec![circle(at, radius, false)],
            Difference,
        ));
    }
    sections.extend(details.openings.iter().map(|detail| {
        let opening = &detail.opening;
        Section::new(
            opening.z,
            opening.z + opening.height,
            vec![polygon_path(&opening.points)],
            Difference,
        )
    }));
    sections
}

fn ring_path(ring: &ExactRing) -> FloatPath {
    // Coarse arcs: `Travel::body` pads every swept footprint by
    // tolerance + 2 * ARC_CHORD_ERROR, covering this shortfall.
    polygon_path(&crate::geometry::tessellate_exact_ring(
        ring,
        ARC_CHORD_ERROR,
    ))
}

fn exact_section(op: &BodyOp) -> Option<Section> {
    let (low, high, profile, rule) = match op {
        BodyOp::Extrude {
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => (
            z_min,
            z_max,
            std::iter::once(ring_path(outer))
                .chain(holes.iter().map(ring_path))
                .collect(),
            Union,
        ),
        BodyOp::UnionPrism {
            ring, z_min, z_max, ..
        } => (z_min, z_max, vec![ring_path(ring)], Union),
        BodyOp::SubtractPrism {
            ring, z_min, z_max, ..
        } => (z_min, z_max, vec![ring_path(ring)], Difference),
        BodyOp::UnionCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        } => (z_min, z_max, vec![circle(*at, *radius, true)], Union),
        BodyOp::SubtractCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        } => (z_min, z_max, vec![circle(*at, *radius, false)], Difference),
        BodyOp::SubtractCone {
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => (
            z_min,
            z_max,
            vec![circle(*at, r_bottom.min(*r_top), false)],
            Difference,
        ),
        BodyOp::StepRabbet {
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            let outer = ring_path(ring);
            let inner = crate::geometry::miter_offset_path(&outer, -inset.abs())
                .into_iter()
                .flatten()
                .flatten()
                .collect::<Vec<_>>();
            let profile = if *inset > 0.0 {
                combine(&[outer], &inner, Difference)
            } else {
                inner
            };
            (z_min, z_max, profile, Difference)
        }
        BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. } => return None,
    };
    let section = Section::new(*low, *high, profile, rule);
    Some(match op {
        BodyOp::UnionPrism { id, .. } | BodyOp::UnionCylinder { id, .. } => section.support(id),
        _ => section,
    })
}

pub fn sections(body: &PreparedCaseIR) -> Vec<Section> {
    if body.body.ops.is_empty() {
        legacy_sections(body)
    } else {
        body.body.ops.iter().filter_map(exact_section).collect()
    }
}

fn bands(
    sections: &[Section],
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<(ZRange, Vec<FloatPath>)> {
    let mut levels = sections
        .iter()
        .flat_map(|s| [s.z.low, s.z.high])
        .collect::<Vec<_>>();
    levels.sort_unstable_by(f64::total_cmp);
    levels.dedup();
    let bands: Vec<ZRange> = levels
        .windows(2)
        .map(|window| ZRange::new(window[0], window[1]))
        .collect();
    let mut folder = BandFolder::new(sections, &bands);
    bands
        .iter()
        .filter_map(|&band| {
            let material = folder.next_material(clipper, |_, _| true)?;
            (!material.is_empty()).then_some((band, material))
        })
        .collect()
}

/// Merge one consecutive run of single-ring `Union` sections (each oriented
/// CCW, so every ring contributes non-negative winding) with a single
/// `FillRule::NonZero` union, then fold the merged run into the accumulated
/// profile with the existing even-odd path. Pure-CCW NonZero union is exactly
/// the geometric union (covered regions wind >= 1, never 0), while the
/// even-odd fold keeps hole semantics for profiles whose ring roles (outer vs
/// hole) are not tracked here. NEVER batch overlapping or arbitrarily
/// oriented polygons here expecting even-odd semantics.
fn flush_union_batch(
    clipper: &mut crate::geometry::OutlineClipper,
    profile: &mut Vec<FloatPath>,
    batch: &mut Vec<FloatPath>,
) {
    if batch.is_empty() {
        return;
    }
    let merged: Vec<FloatPath> = clipper
        .overlay_non_zero(&*batch, &Vec::<FloatPath>::new(), Union)
        .into_iter()
        .flatten()
        .collect();
    batch.clear();
    let next: Vec<FloatPath> = clipper
        .union(&*profile, &merged)
        .into_iter()
        .flatten()
        .collect();
    *profile = next;
}

/// Running state of the ordered section fold behind [`section_material`].
/// It is a pure function of the ordered sections pushed so far, so a clone
/// taken after a prefix resumes any other band sharing that prefix with a
/// bit-identical result (every overlay recomputes its adapter from exactly
/// its own inputs; see `OutlineClipper::overlay`).
#[derive(Clone, Default)]
struct Fold {
    profile: Vec<FloatPath>,
    union_batch: Vec<FloatPath>,
    /// The broad phase for consecutive single-ring cuts uses the material's
    /// bounds at the start of the run. Shrinking them after a cut could skip
    /// an overlay that previously rounded the already-cut profile.
    uncut_bounds: Option<(Vec2, Vec2)>,
}

impl Fold {
    fn push(&mut self, section: &Section, clipper: &mut crate::geometry::OutlineClipper) {
        let Self {
            profile,
            union_batch,
            uncut_bounds,
        } = self;
        if section.rule == BooleanOverlayRule::Union && section.profile.len() == 1 {
            *uncut_bounds = None;
            union_batch.push(crate::geometry::ensure_ccw(&section.profile[0]));
            return;
        }
        flush_union_batch(clipper, profile, union_batch);
        if section.rule == BooleanOverlayRule::Difference
            && let [ring] = section.profile.as_slice()
        {
            if profile.is_empty() {
                return;
            }
            if uncut_bounds.is_none() {
                *uncut_bounds = profile_bounds(profile);
            }
            if let (Some((lo, hi)), Some((slo, shi))) =
                (*uncut_bounds, profile_bounds(&section.profile))
                && (shi.x <= lo.x || slo.x >= hi.x || shi.y <= lo.y || slo.y >= hi.y)
            {
                return;
            }
            // Complete each cut before checkpointing the shared band prefix.
            // A pre-union pass would re-quantize cutter vertices and can turn
            // grazing foam-to-wall contact into a reported collision.
            let cutter = crate::geometry::ensure_ccw(ring);
            *profile = clipper
                .difference(&*profile, std::slice::from_ref(&cutter))
                .into_iter()
                .flatten()
                .collect();
            return;
        }
        *uncut_bounds = None;
        if profile.is_empty() && section.rule == BooleanOverlayRule::Difference {
            return;
        }
        *profile = if section.rule == BooleanOverlayRule::Difference {
            clipper.difference(&*profile, &section.profile)
        } else {
            clipper.union(&*profile, &section.profile)
        }
        .into_iter()
        .flatten()
        .collect();
    }

    fn finish(mut self, clipper: &mut crate::geometry::OutlineClipper) -> Vec<FloatPath> {
        flush_union_batch(clipper, &mut self.profile, &mut self.union_batch);
        self.profile
    }
}

/// A band covered by one single-ring union is that ring as authored.
fn lone_union(overlapping: &[&Section]) -> Option<Vec<FloatPath>> {
    match overlapping {
        [section] if section.rule == BooleanOverlayRule::Union && section.profile.len() == 1 => {
            Some(section.profile.clone())
        }
        _ => None,
    }
}

pub fn section_material<'a>(
    sections: impl Iterator<Item = &'a Section>,
    band: ZRange,
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<FloatPath> {
    let overlapping: Vec<&Section> = sections
        .filter(|section| section.z.overlap(band).has_depth())
        .collect();
    if let Some(lone) = lone_union(&overlapping) {
        return lone;
    }
    let mut fold = Fold::default();
    for section in overlapping {
        fold.push(section, clipper);
    }
    fold.finish(clipper)
}

/// Folds [`section_material`] for a known, ordered list of Z-bands of one
/// body, resuming each band from a [`Fold`] checkpoint at its longest common
/// ordered-section prefix with the previous band. Adjacent bands mostly share
/// the slab, wall, boss and mount-cut prefix and differ only in trailing
/// feature/opening cuts, so this skips the repeated overlays without changing
/// a single output vertex.
pub struct BandFolder<'a> {
    sections: &'a [Section],
    /// Overlapping section indices of each band, in section order.
    sequences: Vec<Vec<usize>>,
    next: usize,
    /// `(prefix length, state)` checkpoints along the previously folded
    /// band's sequence, ascending by length.
    checkpoints: Vec<(usize, Fold)>,
}

fn common_prefix(a: &[usize], b: &[usize]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl<'a> BandFolder<'a> {
    pub fn new(sections: &'a [Section], bands: &[ZRange]) -> Self {
        let sequences = bands
            .iter()
            .map(|&band| {
                (0..sections.len())
                    .filter(|&index| sections[index].z.overlap(band).has_depth())
                    .collect()
            })
            .collect();
        Self {
            sections,
            sequences,
            next: 0,
            checkpoints: Vec::new(),
        }
    }

    /// Material of the next band, identical to `section_material` for it.
    ///
    /// When the band ends in a run of `Difference` sections, the fold state
    /// just before that run is a geometric superset of the final material.
    /// `may_hit` sees that superset first; returning `false` (nothing can
    /// touch even the uncut material) abandons the band's remaining cuts and
    /// yields `None`. The superset is the very state the fold would reach
    /// anyway (the union batch flushes at the first cut either way), so a
    /// completed band is unchanged.
    pub fn has_checkpoints(&self) -> bool {
        !self.checkpoints.is_empty()
    }

    pub fn next_material(
        &mut self,
        clipper: &mut crate::geometry::OutlineClipper,
        mut may_hit: impl FnMut(&[FloatPath], &mut crate::geometry::OutlineClipper) -> bool,
    ) -> Option<Vec<FloatPath>> {
        let index = self.next;
        self.next += 1;
        let sequence = self.sequences.get(index)?;
        // Checkpoints lie on the previous band's sequence; keep the ones that
        // are also a prefix of this band's.
        let shared = index.checked_sub(1).map_or(0, |previous| {
            common_prefix(&self.sequences[previous], sequence)
        });
        self.checkpoints.retain(|(length, _)| *length <= shared);
        let overlapping: Vec<&Section> = sequence
            .iter()
            .map(|&index| &self.sections[index])
            .collect();
        if let Some(lone) = lone_union(&overlapping) {
            return Some(lone);
        }
        let trailing_cuts = overlapping
            .iter()
            .rposition(|section| section.rule != BooleanOverlayRule::Difference)
            .map_or(0, |last_union| last_union + 1);
        let resume_at = self
            .sequences
            .get(index + 1)
            .map(|next| common_prefix(sequence, next));
        let (start, mut fold) = self
            .checkpoints
            .last()
            .map_or((0, Fold::default()), |(length, fold)| {
                (*length, fold.clone())
            });
        for (step, section) in overlapping.iter().enumerate().skip(start) {
            if resume_at == Some(step) && step > start {
                self.checkpoints.push((step, fold.clone()));
            }
            if step == trailing_cuts {
                // Flushing here is the same step that Fold::push performs
                // before the first cut. Screen the resulting stock first.
                flush_union_batch(clipper, &mut fold.profile, &mut fold.union_batch);
                if !may_hit(&fold.profile, clipper) {
                    return None;
                }
            }
            fold.push(section, clipper);
        }
        if resume_at == Some(overlapping.len()) && overlapping.len() > start {
            self.checkpoints.push((overlapping.len(), fold.clone()));
        }
        Some(fold.finish(clipper))
    }
}

fn keep_half_plane(
    profile: Vec<FloatPath>,
    z: ZRange,
    origin: Vec3,
    normal: Vec3,
) -> Vec<FloatPath> {
    // At the Z endpoint nearest the retained half-space, its XY section
    // encloses every retained slice throughout the band.
    let near_z = if normal.z >= 0.0 { z.low } else { z.high };
    let signed = |[x, y]: [f64; 2]| {
        (x - origin.x) * normal.x + (y - origin.y) * normal.y + (near_z - origin.z) * normal.z
    };
    if profile.iter().flatten().all(|&p| signed(p) <= 0.0) {
        return profile;
    }
    let (lo, hi) =
        crate::geometry2d::iter_bounds(profile.iter().flatten().map(|&[x, y]| Vec2 { x, y }));
    let rectangle = [[lo.x, lo.y], [hi.x, lo.y], [hi.x, hi.y], [lo.x, hi.y]];
    let mut keep = Vec::new();
    for (a, b) in rectangle
        .into_iter()
        .zip(rectangle.into_iter().cycle().skip(1))
    {
        let (da, db) = (signed(a), signed(b));
        if da <= 0.0 {
            keep.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            let t = da / (da - db);
            keep.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
        }
    }
    combine(&profile, &[keep], Intersect)
}

fn sculpted_profile(body: &CaseBody, z: ZRange, mut profile: Vec<FloatPath>) -> Vec<FloatPath> {
    for op in &body.ops {
        if profile.is_empty() {
            break;
        }
        match *op {
            BodyOp::ClipPlane { origin, normal, .. } => {
                profile = keep_half_plane(profile, z, origin, normal)
            }
            BodyOp::CrossBore {
                origin,
                axis,
                radius,
                depth,
                ..
            } if axis.z.abs() <= Z_EPSILON => {
                // Only remove the chord guaranteed open throughout the entire
                // band. Ports are separately represented by bounded prisms.
                let dz = (z.low - origin.z).abs().max((z.high - origin.z).abs());
                if dz < radius {
                    let w = (radius * radius - dz * dz).sqrt();
                    let bore = [[0.0, -w], [depth, -w], [depth, w], [0.0, w]].map(|[d, w]| {
                        [
                            origin.x + d * axis.x - w * axis.y,
                            origin.y + d * axis.y + w * axis.x,
                        ]
                    });
                    profile = combine(&profile, &[bore.to_vec()], Difference);
                }
            }
            _ => {}
        }
    }
    profile
}

fn world_band<'a>(
    body: &CaseBody,
    z: ZRange,
    profile: Cow<'a, [FloatPath]>,
) -> (ZRange, Cow<'a, [FloatPath]>) {
    let pose = body.pose;
    if pose.is_identity() {
        return (z, profile);
    }
    let transform = |[x, y]: [f64; 2], z| pose.transform_point(Vec3 { x, y, z });
    let (bottom, top) = (
        transform([0.0, 0.0], z.low).z,
        transform([0.0, 0.0], z.high).z,
    );
    if pose.x_axis.z.abs().max(pose.y_axis.z.abs()) <= Z_EPSILON {
        let footprint = profile
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|&p| {
                        let p = transform(p, 0.0);
                        [p.x, p.y]
                    })
                    .collect()
            })
            .collect();
        return (
            ZRange::new(bottom.min(top), bottom.max(top)),
            Cow::Owned(footprint),
        );
    }
    // For a tilted attachment, project every prism corner into the world frame.
    // A convex enclosing footprint and height interval keep the check conservative.
    let mut z_world = ZRange::new(f64::INFINITY, f64::NEG_INFINITY);
    let points = profile
        .iter()
        .flatten()
        .flat_map(|&p| [transform(p, z.low), transform(p, z.high)])
        .map(|p| {
            z_world.low = z_world.low.min(p.z);
            z_world.high = z_world.high.max(p.z);
            Vec2 { x: p.x, y: p.y }
        })
        .collect();
    (
        z_world,
        Cow::Owned(vec![polygon_path(&convex_hull(points))]),
    )
}

#[doc(hidden)]
pub fn validate(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &MechanicalAssembly,
    components: &[(String, CaseOpening)],
) -> Result<(), String> {
    // The legacy compiler passes its staging assembly, which has no PCB.
    if result.pcb_reference.is_none() {
        return Ok(());
    }
    validate_final(
        config,
        settings,
        result,
        components,
        &crate::case::prepare(&result.case)?,
        None,
    )
}

fn validate_final(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &MechanicalAssembly,
    components: &[(String, CaseOpening)],
    prepared: &PreparedCaseAssemblyIR,
    document: Option<&ProjectDoc>,
) -> Result<(), String> {
    let pcb = result
        .pcb_reference
        .as_ref()
        .ok_or("The finalized gasket assembly is missing its PCB reference.")?;
    let default_travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL);
    let mut travel = Travel {
        down: default_travel,
        up: default_travel,
        tolerance: settings.tolerance,
    };
    if let Some(EnclosureArchitecture::Gasket {
        compression: Some(spec),
        ..
    }) = &config.architecture
    {
        travel = Travel {
            down: spec.downward_travel_mm,
            up: spec.upward_travel_mm,
            tolerance: spec.tolerance_mm,
        };
        if ![travel.down, travel.up, travel.tolerance]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0)
            || !spec.free_thickness_mm.is_finite()
            || spec.free_thickness_mm <= 0.0
            || !(0.0..=1.0).contains(&spec.max_compression_ratio)
            || !(0.0..=spec.max_compression_ratio).contains(&spec.preload_ratio)
        {
            return Err("Gasket travel, tolerance and pad compression limits must be finite and within their physical ranges.".into());
        }
        let allowable = (spec.max_compression_ratio - spec.preload_ratio) * spec.free_thickness_mm;
        let required = travel.down.max(travel.up) + travel.tolerance;
        if required > allowable + Z_EPSILON {
            return Err(format!(
                "Gasket pads exceed their {:.1}% compression limit by {:.3} mm at the travel limit. Reduce travel or preload, or increase pad thickness.",
                100.0 * spec.max_compression_ratio,
                required - allowable
            ));
        }
    } else if settings.support_clearance.unwrap_or(config.clearance) <= 0.0 {
        return Err("PCB-to-support clearance permits rigid contact at the tolerance limit. Choose a positive gap.".into());
    }

    let is_moving =
        |body: &CaseBody| matches!(body.id.as_str(), "plate" | "plate-foam" | "bottom-foam");
    let mut moving = Vec::new();
    let mut clipper = crate::geometry::OutlineClipper::default();
    for body in prepared.bodies.iter().filter(|body| is_moving(&body.body)) {
        for (band, profile) in bands(&sections(body), &mut clipper) {
            let (z, profile) = world_band(&body.body, band, Cow::Owned(profile));
            moving.push(travel.body(body.body.id.clone(), profile.into_owned(), z, false));
        }
    }
    // The PCB reference is a flat slab with no wall, mounts, or features, so
    // its legacy stock sections rebuild directly from the grouped outer and
    // hole contours without a second full `case::prepare`.
    let pcb_sections = match pcb_stock_sections(pcb) {
        Some(sections) => sections,
        None => {
            let prepared_pcb = crate::case::prepare(&CaseAssemblyIR {
                revision: result.revision,
                bodies: vec![pcb.clone()],
            })?;
            sections(&prepared_pcb.bodies[0])
        }
    };
    for (band, profile) in bands(&pcb_sections, &mut clipper) {
        let (z, profile) = world_band(&pcb.body, band, Cow::Owned(profile));
        moving.push(travel.body(pcb.body.id.clone(), profile.into_owned(), z, false));
    }
    moving.extend(components.iter().map(|(id, volume)| {
        travel.body(
            id.clone(),
            vec![polygon_path(&volume.points)],
            ZRange::new(volume.z, volume.z + volume.height),
            false,
        )
    }));
    if let Some(document) = document
        && let Some(board) = document
            .boards
            .iter()
            .find(|board| board.id == config.board_id)
    {
        moving.extend(keycaps(document, config, board, &travel));
        for module in &result.modules {
            let Some(instance) = document.modules.iter().find(|instance| {
                instance.id == module.id && instance.attachment == ModuleAttachment::Board
            }) else {
                continue;
            };
            // Placement volumes are already swept. Start from the resolved
            // nominal module geometry so gasket travel is applied just once.
            for volume in &module.volumes {
                let volume = &volume.geometry;
                moving.push(travel.body(
                    module.id.clone(),
                    vec![polygon_path(&volume.points)],
                    ZRange::new(
                        volume.z - instance.service_clearance,
                        volume.z + volume.height + instance.service_clearance,
                    ),
                    false,
                ));
            }
            for volume in &module.board {
                let outer = polygon_path(&volume.points);
                let profile = combine(&[outer], &paths(&module.board_holes), Difference);
                moving.push(travel.body(
                    module.id.clone(),
                    profile,
                    ZRange::new(
                        volume.z - instance.service_clearance,
                        volume.z + volume.height + instance.service_clearance,
                    ),
                    false,
                ));
            }
        }
    }
    check_case(prepared, &moving, &travel)
}

fn keycaps(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    travel: &Travel,
) -> Vec<MovingBody> {
    let board_parts: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    // First definition wins, exactly like the `find` this replaces.
    let mut definitions: HashMap<&str, &PartDefinition> =
        HashMap::with_capacity(document.definitions.len());
    for definition in &document.definitions {
        definitions
            .entry(definition.id.as_str())
            .or_insert(definition);
    }
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()))
        .filter_map(|part| {
            let definition = definitions.get(part.definition_id.as_str()).copied();
            let size = part.keycap.or_else(|| definition.and_then(|d| d.keycap))?;
            let part = poses.evaluated_part(part);
            let outline = transform_part_points(&part, &crate::geometry2d::centered_rect(size));
            // Use the mounting plane as the conservative fully depressed skirt
            // datum when a footprint supplies only the plan-view cap dimensions.
            let skirt = config.plate_to_pcb + config.plate_thickness;
            Some(travel.body(
                format!("keycap {}", part.id),
                vec![polygon_path(&outline)],
                ZRange::new(skirt, f64::INFINITY),
                true,
            ))
        })
        .collect()
}

/// Conservative screen for one band of a finalized body: `false` proves no
/// eligible moving footprint touches `profile` (the same AABB and batched
/// NonZero tests `check_case` applies, run on a superset of the material).
fn may_collide(
    body: &CaseBody,
    role: BodyRole,
    band: ZRange,
    profile: &[FloatPath],
    moving: &[MovingBody],
    clipper: &mut crate::geometry::OutlineClipper,
) -> bool {
    let (world_z, world_profile) = world_band(body, band, Cow::Borrowed(profile));
    let Some((wmin, wmax)) = profile_bounds(&world_profile) else {
        return false;
    };
    let footprints: Vec<FloatPath> = moving
        .iter()
        .filter(|part| {
            world_z.overlap(part.swept).has_depth()
                && !(part.keycap && role != BodyRole::TopCase)
                && part
                    .bounds
                    .is_some_and(|(pmin, pmax)| aabbs_overlap(wmin, wmax, pmin, pmax, 0.0))
        })
        .flat_map(|part| {
            part.footprint
                .iter()
                .map(|ring| crate::geometry::ensure_ccw(ring))
        })
        .collect();
    !footprints.is_empty()
        && !clipper
            .overlay_non_zero(world_profile.as_ref(), &footprints, Intersect)
            .is_empty()
}

fn check_case(
    prepared: &PreparedCaseAssemblyIR,
    moving: &[MovingBody],
    travel: &Travel,
) -> Result<(), String> {
    let permitted_stop = |section: &Section, part: &MovingBody| {
        section.hard_stop && section.z.high <= part.nominal.low - travel.down + Z_EPSILON
    };
    let mut clipper = crate::geometry::OutlineClipper::default();
    for body in &prepared.bodies {
        let role = body.body.effective_role();
        if role.is_soft_element()
            || matches!(
                body.body.id.as_str(),
                "plate" | "plate-foam" | "bottom-foam"
            )
        {
            continue;
        }
        let sections = sections(body);
        let has_sculpting = body.body.pose.is_identity()
            && body.body.ops.iter().any(|op| match *op {
                BodyOp::ClipPlane { .. } => true,
                BodyOp::CrossBore { axis, .. } => axis.z.abs() <= Z_EPSILON,
                _ => false,
            });
        // Lazy Z-bands: compute the sorted Z-breakpoints first and skip
        // `section_material` entirely for bands with zero Z-overlapping moving
        // candidates. Sub-floor bands rarely overlap any swept body, so this
        // eliminates the sub-floor slab material overlays on deep cases.
        let mut levels: Vec<f64> = sections
            .iter()
            .flat_map(|section| [section.z.low, section.z.high])
            .collect();
        levels.sort_unstable_by(f64::total_cmp);
        levels.dedup();
        let pose = body.body.pose;
        let bands: Vec<ZRange> = levels
            .windows(2)
            .map(|window| ZRange::new(window[0], window[1]))
            .filter(|band| {
                if !band.has_depth() {
                    return false;
                }
                // Conservative world-Z interval for the band without material:
                // exact for identity and Z-extruded poses, unknown for tilted
                // attachments (those keep the full material path below).
                let band_world = if pose.is_identity() {
                    Some(*band)
                } else if pose.x_axis.z.abs().max(pose.y_axis.z.abs()) <= Z_EPSILON {
                    let (bottom, top) = (
                        pose.transform_point(Vec3 {
                            x: 0.0,
                            y: 0.0,
                            z: band.low,
                        })
                        .z,
                        pose.transform_point(Vec3 {
                            x: 0.0,
                            y: 0.0,
                            z: band.high,
                        })
                        .z,
                    );
                    Some(ZRange::new(bottom.min(top), bottom.max(top)))
                } else {
                    None
                };
                band_world.is_none_or(|world| {
                    moving.iter().any(|part| {
                        !(part.keycap && role != BodyRole::TopCase)
                            && world.overlap(part.swept).has_depth()
                    })
                })
            })
            .collect();
        let mut folder = BandFolder::new(&sections, &bands);
        for &band in &bands {
            // Nothing that misses the band's uncut material can hit the cut
            // material, its stop-filtered variant or its sculpted variant
            // (all subsets), so such bands skip their trailing cuts.
            let Some(material) = folder.next_material(&mut clipper, |uncut, clipper| {
                may_collide(&body.body, role, band, uncut, moving, clipper)
            }) else {
                continue;
            };
            if material.is_empty() {
                continue;
            }
            let (world_z, world_profile) = world_band(&body.body, band, Cow::Owned(material));
            let Some((wmin, wmax)) = profile_bounds(&world_profile) else {
                continue;
            };
            let candidates: Vec<(usize, ZRange)> = moving
                .iter()
                .enumerate()
                .filter_map(|(idx, part)| {
                    let overlap = world_z.overlap(part.swept);
                    (overlap.has_depth()
                        && !(part.keycap && role != BodyRole::TopCase)
                        && part
                            .bounds
                            .is_some_and(|(pmin, pmax)| aabbs_overlap(wmin, wmax, pmin, pmax, 0.0)))
                    .then_some((idx, overlap))
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            // Single-pass NonZero batch collision test across every candidate
            // footprint: each footprint ring is oriented CCW, so batch-`Intersect`
            // inside means covered-by-at-least-one-footprint, and a batch miss
            // proves every per-part test below would also miss (the sculpted and
            // stop-filtered profiles below are subsets of this base profile, so
            // the batch can only false-positive, never false-negative). On a hit,
            // fall through to the per-part loop so error IDs and Z-deficit
            // reporting stay identical.
            if candidates.len() > 1 {
                let mut batch = Vec::new();
                for &(index, _) in &candidates {
                    batch.extend(
                        moving[index]
                            .footprint
                            .iter()
                            .map(|ring| crate::geometry::ensure_ccw(ring)),
                    );
                }
                if clipper
                    .overlay_non_zero(world_profile.as_ref(), &batch, Intersect)
                    .is_empty()
                {
                    continue;
                }
            }
            for (idx, overlap) in candidates {
                let part = &moving[idx];
                // Borrow the shared world profile instead of cloning it per
                // unbatched body; only the stop-filtered and sculpted
                // variants hold owned copies.
                // A floor stop may contact the PCB at full nominal travel.
                // Everything else still needs the complete tolerance reserve.
                let section_owned: Option<Vec<FloatPath>> = (body.body.pose.is_identity()
                    && part.id == "pcb-reference"
                    && role == BodyRole::BottomCase
                    && sections
                        .iter()
                        .any(|s| permitted_stop(s, part) && s.z.overlap(band).has_depth()))
                .then(|| {
                    section_material(
                        sections.iter().filter(|s| !permitted_stop(s, part)),
                        band,
                        &mut clipper,
                    )
                });
                let base: &[FloatPath] = section_owned.as_deref().unwrap_or(&world_profile);
                let sculpted_owned: Option<Vec<FloatPath>> =
                    has_sculpting.then(|| sculpted_profile(&body.body, overlap, base.to_vec()));
                let profile: &[FloatPath] = sculpted_owned.as_deref().unwrap_or(base);
                if clipper.intersect(profile, &part.footprint).is_empty() {
                    continue;
                }
                // Coarsened bodies enclose the exact swept body; re-verify hits
                // against the exact footprint so conservative coarsening can
                // never raise a false positive.
                if part.coarsened
                    && let Some(source) = &part.exact_source
                    && clipper
                        .intersect(
                            profile,
                            &travel
                                .build_footprint(
                                    source,
                                    travel.tolerance + 2.0 * ARC_CHORD_ERROR,
                                    false,
                                )
                                .0,
                        )
                        .is_empty()
                {
                    continue;
                }
                let (direction, deficit) = if part.nominal.low >= world_z.high {
                    ("downward travel", world_z.high - part.swept.low)
                } else if part.nominal.high <= world_z.low {
                    ("upward travel", part.swept.high - world_z.low)
                } else {
                    ("the swept range", overlap.high - overlap.low)
                };
                return Err(format!(
                    "Moving {} collides with {} during {direction} (Z clearance deficit {deficit:.3} mm). Increase case clearance or reduce travel.",
                    part.id, body.body.id
                ));
            }
        }
    }
    Ok(())
}

impl crate::mechanical::types::MechanicalResolver<'_> {
    pub fn validate_gasket_motion(
        &mut self,
        components: &[(String, CaseOpening)],
        prepared: &PreparedCaseAssemblyIR,
    ) {
        if self.result.generation_blocked
            || !crate::mechanical::types::is_gasket_architecture(self.config)
        {
            return;
        }
        let defaults = crate::mechanical::default_internal_gasket();
        let settings = self.config.internal_gasket.as_ref().unwrap_or(&defaults);
        if let Err(message) = validate_final(
            self.config,
            settings,
            &self.result,
            components,
            prepared,
            Some(self.document),
        ) {
            self.issue("gasket-motion", Severity::Error, &message, vec![]);
        }
    }
}

/// Analytic radial expansion for regular circular hard-stop discs: every
/// vertex sits on one circle (within 1%), so scaling about the centroid by
/// `(r + margin / cos(pi / n)) / r` advances edges by exactly `margin`,
/// matching the kernel miter offset vertex for vertex. Returns `None` for
/// non-circular polygons so callers fall back to `expanded_outline`.
fn circular_disc_expansion(points: &[Vec2], margin: f64) -> Option<Vec<Vec2>> {
    if points.len() < 8 {
        return None;
    }
    let count = points.len() as f64;
    let mut center = Vec2 { x: 0.0, y: 0.0 };
    for point in points {
        center.x += point.x;
        center.y += point.y;
    }
    center.x /= count;
    center.y /= count;
    let mut radius = 0.0;
    for point in points {
        radius += (point.x - center.x).hypot(point.y - center.y);
    }
    radius /= count;
    if !radius.is_finite() || radius <= 1e-9 {
        return None;
    }
    if points.iter().any(|point| {
        ((point.x - center.x).hypot(point.y - center.y) - radius).abs() > 0.01 * radius
    }) {
        return None;
    }
    // Miter-exact: convex vertices of a regular n-gon advance along the
    // bisector by `margin / cos(pi / n)`.
    let scale = (radius + margin / (std::f64::consts::PI / count).cos()) / radius;
    Some(
        points
            .iter()
            .map(|point| Vec2 {
                x: center.x + (point.x - center.x) * scale,
                y: center.y + (point.y - center.y) * scale,
            })
            .collect(),
    )
}

pub fn clear_foam(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    result: &mut MechanicalAssembly,
) -> Result<(), String> {
    let travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL) + settings.tolerance;
    // Reserve fit clearance as well as the lateral tolerance used by validation.
    let margin =
        config.clearance.max(settings.tolerance) + settings.tolerance + OFFSET_GRID_ALLOWANCE;
    let supports: Vec<_> = result
        .case
        .bodies
        .iter()
        .filter(|body| matches!(body.body.id.as_str(), "bottom" | "top-case"))
        .flat_map(|body| BodyDetails::read_features(&body.body))
        .filter_map(|detail| match detail.feature.into_owned() {
            CaseFeature::SupportPrism {
                points, z, height, ..
            } => Some((points, z, z + height)),
            _ => None,
        })
        .collect();
    for foam in result
        .case
        .bodies
        .iter_mut()
        .filter(|body| matches!(body.body.id.as_str(), "plate-foam" | "bottom-foam"))
    {
        let low = foam.body.z.unwrap_or(0.) - travel;
        let high = foam.body.z.unwrap_or(0.) + foam.body.thickness + travel;
        // AABB of the foam body once: supports whose expanded exclusion cannot
        // touch it are skipped without an overlay.
        let foam_bounds = foam
            .contours
            .iter()
            .any(|contour| !contour.points.is_empty())
            .then(|| contour_bounds(&foam.contours));
        let mut exclusions = Vec::new();
        for (points, bottom, top) in &supports {
            if high > *bottom && low < *top {
                // Analytic prism expansion: 4-vertex rectangles expand exactly
                // along edge normals via the shared kernel helper, and regular
                // circular discs expand radially; arbitrary polygons keep the
                // existing `expanded_outline` fallback unchanged.
                let analytic = if points.len() == 4 {
                    super::envelope::expand_rectangle(points, margin)
                } else {
                    circular_disc_expansion(points, margin)
                };
                match analytic {
                    Some(expanded) => {
                        let overlaps = match foam_bounds {
                            Some((flo, fhi)) if !expanded.is_empty() => {
                                let (lo, hi) = points_bounds(&expanded);
                                aabbs_overlap(lo, hi, flo, fhi, 0.0)
                            }
                            _ => true,
                        };
                        if overlaps {
                            exclusions.push(Contour {
                                points: expanded,
                                hole: false,
                            });
                        }
                    }
                    None => {
                        exclusions.extend(expanded_outline(
                            &[Contour {
                                points: points.clone(),
                                hole: false,
                            }],
                            margin,
                            result.revision,
                        )?);
                    }
                }
            }
        }
        if !exclusions.is_empty() {
            foam.contours = subtract_foam_exclusions(&foam.contours, &exclusions)?;
        }
    }
    Ok(())
}
