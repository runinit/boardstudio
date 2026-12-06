use super::{ARC_CHORD_ERROR, ZRange};
use crate::geometry2d::{FloatPath, aabbs_overlap, iter_bounds};
use crate::model::Vec2;
use std::cell::RefCell;
use std::collections::VecDeque;

pub(super) struct MovingBody {
    pub(super) id: String,
    pub(super) footprint: Vec<FloatPath>,
    pub(super) bounds: Option<(Vec2, Vec2)>,
    pub(super) nominal: ZRange,
    pub(super) swept: ZRange,
    pub(super) keycap: bool,
    /// The footprint was built from a Hausdorff-coarsened profile (a
    /// conservative outward enclosure). Hits against it must be re-verified
    /// against `exact_source` before reporting a collision.
    pub(super) coarsened: bool,
    /// Original profile for exact re-verification; kept only when `coarsened`.
    pub(super) exact_source: Option<Vec<FloatPath>>,
}

pub(super) fn profile_bounds(profile: &[FloatPath]) -> Option<(Vec2, Vec2)> {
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

fn cache_lookup(hash: u64, pad_bits: u64, profile: &[FloatPath]) -> Option<(Vec<FloatPath>, bool)> {
    TRAVEL_BODY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let position =
            cache
                .iter()
                .position(|(cached_hash, cached_profile, cached_pad, _, _)| {
                    *cached_hash == hash && *cached_pad == pad_bits && *cached_profile == profile
                })?;
        let entry = cache.remove(position)?;
        let result = (entry.3.clone(), entry.4);
        cache.push_back(entry);
        Some(result)
    })
}

fn cache_insert(
    hash: u64,
    profile: Vec<FloatPath>,
    pad_bits: u64,
    footprint: Vec<FloatPath>,
    coarsened: bool,
) {
    TRAVEL_BODY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 16 {
            cache.pop_front();
        }
        cache.push_back((hash, profile, pad_bits, footprint, coarsened));
    });
}

pub(super) struct Travel {
    pub(super) down: f64,
    pub(super) up: f64,
    pub(super) tolerance: f64,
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
            crate::geometry::overlay(&profile, &Vec::<FloatPath>::new(), super::Union)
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
    pub(super) fn build_footprint(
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

    pub(super) fn body(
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
        if let Some((footprint, coarsened)) = cache_lookup(hash, pad_bits, &profile) {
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
        cache_insert(
            hash,
            profile.clone(),
            pad_bits,
            footprint.clone(),
            coarsened,
        );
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
