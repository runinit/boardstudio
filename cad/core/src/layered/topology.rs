use super::bands::canonical_f64_bits;
use super::brep::{
    self, Edge, EdgeCurve, EdgeUse, Face, FxHashMap, Point3, Region, Ring as EdgeRing, Strip,
    Support, Topology, Vector3, fx_map_with_capacity,
};
use super::contours::{self, Profile, Ring};
use super::feature::Feature;
use cavalier_contours::polyline::*;
use cgmath::{EuclideanSpace, InnerSpace};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    rc::Rc,
};
type Result<T> = std::result::Result<T, String>;
pub(super) struct Band {
    pub low: f64,
    pub high: f64,
    pub initial: bool,
    pub active: Vec<bool>,
    // Shared across identical consecutive Z-bands so merging bands is O(1) and
    // `partition_points`/`caps` never clone a profile twice for one span.
    pub lower: Rc<Profile>,
    pub upper: Rc<Profile>,
}
/// Folds `band` into `bands`, extending the previous band when the new span
/// evaluates the identical shared profiles under the identical activity mask.
pub(super) fn push_merged_band(bands: &mut Vec<Band>, band: Band) {
    if let Some(last) = bands.last_mut()
        && canonical_f64_bits(last.high) == canonical_f64_bits(band.low)
        && last.initial == band.initial
        && last.active == band.active
        && Rc::ptr_eq(&last.lower, &band.lower)
        && Rc::ptr_eq(&last.upper, &band.upper)
    {
        last.high = band.high;
        return;
    }
    bands.push(band);
}
#[derive(Clone)]
struct Cap {
    z: f64,
    profile: Profile,
    up: bool,
}
struct Patch {
    wire: [EdgeUse; 4],
    support: Support,
    reversed: bool,
    strip: Strip,
}
#[derive(Default)]
struct Cache {
    vertices: FxHashMap<[u64; 3], usize>,
    edges: FxHashMap<EdgeKey, usize>,
    topology: Topology,
}
type EdgeKey = ([u64; 3], [u64; 3], [u64; 4]);
type SurfaceKey = [u64; 6];

fn key(p: Point3) -> [u64; 3] {
    [
        canonical_f64_bits(p.x),
        canonical_f64_bits(p.y),
        canonical_f64_bits(p.z),
    ]
}
impl Cache {
    fn vertex(&mut self, point: Point3) -> usize {
        *self.vertices.entry(key(point)).or_insert_with(|| {
            let index = self.topology.vertices.len();
            self.topology.vertices.push(point);
            index
        })
    }
    fn edge(
        &mut self,
        a: Point3,
        b: Point3,
        bulge: f64,
        source: Option<&contours::Source>,
    ) -> Result<EdgeUse> {
        let forward = key(a) < key(b);
        let (first, last, bulge) = if forward {
            (a, b, bulge)
        } else {
            (b, a, -bulge)
        };
        let circle = match source {
            Some(contours::Source::Circle(circle)) if bulge != 0. => Some(circle),
            Some(contours::Source::Line(_, _)) | None if bulge == 0. => None,
            _ => return Err("edge has no matching structural line or circular source".into()),
        };
        let support = circle.map_or([0; 4], |circle| {
            let [x, y] = circle.center;
            [
                canonical_f64_bits(x),
                canonical_f64_bits(y),
                canonical_f64_bits(circle.radius),
                canonical_f64_bits(bulge.signum()),
            ]
        });
        let k = (key(first), key(last), support);
        if key(first) == key(last) {
            return Err(format!("layered edge has coincident vertices at {first:?}"));
        }
        if let Some(&index) = self.edges.get(&k) {
            return Ok(EdgeUse { index, forward });
        }
        let curve = if let Some(circle) = circle {
            let [x, y] = circle.center;
            // Measure the signed trim on the authored carrier in the shared edge direction.
            let sweep = arc_distance(
                circle.center,
                [first.x, first.y],
                [last.x, last.y],
                bulge.signum(),
            );
            if !(sweep > 0. && sweep <= std::f64::consts::PI + 1e-10) {
                return Err(format!(
                    "circular edge '{}' has invalid signed trim {sweep} from {first:?} to {last:?}",
                    circle.id
                ));
            }
            EdgeCurve::Circle {
                center: Point3::new(x, y, first.z),
                normal: Vector3::unit_z(),
                ref_x: Vector3::unit_x(),
                radius: circle.radius,
                sweep: bulge.signum() * sweep,
            }
        } else {
            EdgeCurve::Line
        };
        let vertices = [self.vertex(first), self.vertex(last)];
        let index = self.topology.edges.len();
        self.topology.edges.push(Edge { vertices, curve });
        self.edges.insert(k, index);
        Ok(EdgeUse { index, forward })
    }
}
fn rings(p: &Profile) -> Vec<Ring> {
    p.iter()
        .flat_map(|r| {
            let mut rings = vec![r.outer().clone()];
            for h in r.holes() {
                let mut h = h.clone();
                h.invert_direction_mut();
                rings.push(h);
            }
            rings
        })
        .collect()
}
#[derive(Clone)]
struct PartitionPoint {
    xy: [f64; 2],
    lines: Vec<([f64; 2], [f64; 2])>,
    circles: Vec<([f64; 2], f64)>,
}
fn ring_points(ring: &Ring, reversed: bool) -> Vec<PartitionPoint> {
    let count = ring.vertex_count();
    let point_at = |index: usize| {
        let vertex = ring.at(index);
        let previous = (index + count - 1) % count;
        // Reversing a hole matches `Ring::invert_direction_mut`, which reverses
        // vertex order and swaps each vertex's outgoing/incoming source order.
        let adjacent = if reversed {
            [previous, index]
        } else {
            [index, previous]
        };
        let lines = adjacent
            .into_iter()
            .filter_map(|i| match &ring.sources()[i] {
                Some(contours::Source::Line(a, b)) => Some((*a, *b)),
                _ => None,
            })
            .collect();
        PartitionPoint {
            xy: [vertex.x, vertex.y],
            lines,
            circles: adjacent
                .into_iter()
                .filter_map(|i| match &ring.sources()[i] {
                    Some(contours::Source::Circle(circle)) => Some((circle.center, circle.radius)),
                    _ => None,
                })
                .collect(),
        }
    };
    if reversed {
        (0..count).rev().map(point_at).collect()
    } else {
        (0..count).map(point_at).collect()
    }
}
struct PartitionIndex {
    points: Vec<PartitionPoint>,
    by_circle: FxHashMap<[u64; 3], Vec<[f64; 2]>>,
}
fn partition_points(caps: &[Cap], bands: &[Band]) -> PartitionIndex {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::PartitionIndex);
    let mut by_z: BTreeMap<u64, Vec<PartitionPoint>> = BTreeMap::new();
    let profiles = caps.iter().map(|cap| (cap.z, &cap.profile)).chain(
        bands
            .iter()
            .flat_map(|band| [(band.low, &*band.lower), (band.high, &*band.upper)]),
    );
    for (z, profile) in profiles {
        // Read holes in place in inverted order so vertex & source visitation
        // matches `Ring::invert_direction_mut` without cloning rings.
        by_z.entry(canonical_f64_bits(z))
            .or_default()
            .extend(profile.iter().flat_map(|region| {
                std::iter::once((region.outer(), false))
                    .chain(region.holes().iter().map(|hole| (hole, true)))
                    .flat_map(|(ring, reversed)| ring_points(ring, reversed))
            }));
    }
    // Deduplicate vertices across z-levels while preserving their combined line/circle sources.
    let mut dedup_map: FxHashMap<[u64; 2], usize> = FxHashMap::default();
    let mut points: Vec<PartitionPoint> = Vec::new();
    let mut by_circle: FxHashMap<[u64; 3], Vec<[f64; 2]>> = FxHashMap::default();
    for p in by_z.into_values().flatten() {
        let xy_key = [canonical_f64_bits(p.xy[0]), canonical_f64_bits(p.xy[1])];
        if let Some(&idx) = dedup_map.get(&xy_key) {
            let existing = &mut points[idx];
            for line in p.lines {
                if !existing.lines.contains(&line) {
                    existing.lines.push(line);
                }
            }
            for circle in p.circles {
                if !existing.circles.contains(&circle) {
                    existing.circles.push(circle);
                    let ckey = [
                        canonical_f64_bits(circle.0[0]),
                        canonical_f64_bits(circle.0[1]),
                        canonical_f64_bits(circle.1),
                    ];
                    by_circle.entry(ckey).or_default().push(p.xy);
                }
            }
        } else {
            let idx = points.len();
            dedup_map.insert(xy_key, idx);
            for &circle in &p.circles {
                let ckey = [
                    canonical_f64_bits(circle.0[0]),
                    canonical_f64_bits(circle.0[1]),
                    canonical_f64_bits(circle.1),
                ];
                by_circle.entry(ckey).or_default().push(p.xy);
            }
            points.push(p);
        }
    }
    points.sort_unstable_by(|a, b| a.xy[0].total_cmp(&b.xy[0]));
    PartitionIndex { points, by_circle }
}
fn arc_distance(center: [f64; 2], from: [f64; 2], to: [f64; 2], sign: f64) -> f64 {
    let [x, y] = [from[0] - center[0], from[1] - center[1]];
    let [u, v] = [to[0] - center[0], to[1] - center[1]];
    (sign * (x * v - y * u))
        .atan2(x * u + y * v)
        .rem_euclid(std::f64::consts::TAU)
}

/// Splits one boundary segment at every partition point, reusing `out` across segments.
/// `out` holds `(t, xy, rank)` sorted by `(t, xy)`; endpoints outrank authored
/// junctions, which outrank geometric matches. Callers only read `t`/`xy`.
fn partitions_into<'s>(
    a: PlineVertex,
    b: PlineVertex,
    source: Option<&contours::Source>,
    index: &PartitionIndex,
    out: &'s mut Vec<(f64, [f64; 2], u8)>,
) -> &'s [(f64, [f64; 2], u8)] {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Partitions);
    out.clear();
    // Endpoints outrank authored junctions, which outrank geometric matches.
    out.extend([(0., [a.x, a.y], 2), (1., [b.x, b.y], 2)]);
    if a.bulge == 0. {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length = dx * dx + dy * dy;
        let cross_tolerance = contours::POSITION_EPS * length.sqrt();
        let pad = contours::AABB_DISJOINT_EPS;
        let min_x = a.x.min(b.x) - pad;
        let max_x = a.x.max(b.x) + pad;
        let min_y = a.y.min(b.y) - pad;
        let max_y = a.y.max(b.y) + pad;
        let start = index.points.partition_point(|p| p.xy[0] < min_x);
        let end = index.points.partition_point(|p| p.xy[0] <= max_x);
        for p in &index.points[start..end] {
            if p.xy[1] < min_y || p.xy[1] > max_y {
                continue;
            }
            let x = p.xy[0] - a.x;
            let y = p.xy[1] - a.y;
            if x.hypot(y) <= contours::POSITION_EPS
                || (p.xy[0] - b.x).hypot(p.xy[1] - b.y) <= contours::POSITION_EPS
            {
                continue;
            }
            let same_source = matches!(source,Some(contours::Source::Line(first,last)) if p.lines.iter().any(|(a,b)| (a==first && b==last)||(b==first && a==last)));
            if same_source || (dx * y - dy * x).abs() <= cross_tolerance {
                let t = (x * dx + y * dy) / length;
                if t > 0. && t < 1. {
                    out.push((t, p.xy, u8::from(same_source)));
                }
            }
        }
    } else if let Some(contours::Source::Circle(circle)) = source {
        let first = [a.x, a.y];
        let last = [b.x, b.y];
        let sign = a.bulge.signum();
        let span = arc_distance(circle.center, first, last, sign);
        let ckey = [
            canonical_f64_bits(circle.center[0]),
            canonical_f64_bits(circle.center[1]),
            canonical_f64_bits(circle.radius),
        ];
        if let Some(candidates) = index.by_circle.get(&ckey) {
            for &xy in candidates {
                if xy == first || xy == last {
                    continue;
                }
                let distance = arc_distance(circle.center, first, xy, sign);
                if distance > 0. && distance < span {
                    out.push((distance / span, xy, 1));
                }
            }
        }
    }
    if out.len() > 2 {
        let compare_xy =
            |a: [f64; 2], b: [f64; 2]| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1]));
        out.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| compare_xy(a.1, b.1)));
        out.dedup_by(|next, kept| {
            if (next.2 == 2 && kept.2 == 2)
                || (next.1[0] - kept.1[0]).hypot(next.1[1] - kept.1[1]) > contours::POSITION_EPS
            {
                return false;
            }
            // Resolve ties by coordinate so wall and cap traversals agree in either direction.
            if next.2 > kept.2 || (next.2 == kept.2 && compare_xy(next.1, kept.1).is_lt()) {
                *kept = *next;
            }
            true
        });
    }
    out
}
fn propagate_cone_partitions(index: &mut PartitionIndex, bands: &[Band], features: &[Feature]) {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::PartitionIndex);
    for (feature_index, feature) in features.iter().enumerate() {
        let Some((center, _, _)) = feature.cone else {
            continue;
        };
        let radii: std::collections::BTreeSet<_> = bands
            .iter()
            .filter(|band| band.active[feature_index])
            .flat_map(|band| [band.low, band.high])
            .map(|z| canonical_f64_bits(feature.radius_at(z)))
            .collect();
        let key = |radius| {
            [
                canonical_f64_bits(center[0]),
                canonical_f64_bits(center[1]),
                radius,
            ]
        };
        let directions: Vec<_> = radii
            .iter()
            .filter_map(|&radius| index.by_circle.get(&key(radius)))
            .flatten()
            .map(|point| {
                let offset = [point[0] - center[0], point[1] - center[1]];
                let length = offset[0].hypot(offset[1]);
                offset.map(|coordinate| coordinate / length)
            })
            .collect();
        for radius in radii {
            let Some(points) = index.by_circle.get_mut(&key(radius)) else {
                continue;
            };
            let radius = f64::from_bits(radius);
            for direction in &directions {
                let point = [
                    center[0] + radius * direction[0],
                    center[1] + radius * direction[1],
                ];
                if !points
                    .iter()
                    .any(|p| (p[0] - point[0]).hypot(p[1] - point[1]) <= contours::POSITION_EPS)
                {
                    points.push(point);
                }
            }
        }
    }
}
fn ring_wire(
    cache: &mut Cache,
    ring: &Ring,
    z: f64,
    points: &PartitionIndex,
    scratch: &mut Vec<(f64, [f64; 2], u8)>,
) -> Result<EdgeRing> {
    let mut edges = vec![];
    for (index, (a, b)) in ring.iter_segments().enumerate() {
        let ts = partitions_into(a, b, ring.sources()[index].as_ref(), points, scratch);
        for pair in ts.windows(2) {
            edges.push(cache.edge(
                Point3::new(pair[0].1[0], pair[0].1[1], z),
                Point3::new(pair[1].1[0], pair[1].1[1], z),
                a.bulge,
                ring.sources()[index].as_ref(),
            )?);
        }
    }
    Ok(edges)
}
/// Whether two ordered-CSG profiles are exactly identical (same regions in
/// order, same rings by `same_path`). Matches identical Extrude/StepRabbet
/// bases across a band interface; `from_rings` is deterministic, so order
/// matters. Fails closed (false) on reordered holes; the caller falls back to
/// the exact boolean.
fn profiles_identical(a: &Profile, b: &Profile) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (ra, rb) in a.iter().zip(b) {
        if !ra.outer().same_path(rb.outer()) {
            return false;
        }
        if ra.holes().len() != rb.holes().len() {
            return false;
        }
        for (ha, hb) in ra.holes().iter().zip(rb.holes()) {
            if !ha.same_path(hb) {
                return false;
            }
        }
    }
    true
}

/// Whether two features add/subtract identical 2D geometry (same polarity,
/// same rings/profiles by `same_path`, neither conical). Spans and ids are
/// ignored: only the 2D shape at the shared interface Z matters.
fn features_identical(a: &Feature, b: &Feature) -> bool {
    if a.add != b.add || a.cone.is_some() || b.cone.is_some() {
        return false;
    }
    match (&a.profile, &b.profile) {
        (Some(pa), Some(pb)) => profiles_identical(pa, pb),
        (None, None) => a.ring.same_path(&b.ring),
        _ => false,
    }
}

/// Whether the active features in `mask` apply all adds before all subs (no
/// interleaving). Ordered unions/differences are monotone, but interleaved
/// adds/subs make subset reasoning order-dependent, so the proof fails closed.
fn adds_before_subs(features: &[Feature], mask: &[bool]) -> bool {
    let mut seen_sub = false;
    for (f, &active) in features.iter().zip(mask) {
        if !active {
            continue;
        }
        if f.add {
            if seen_sub {
                return false;
            }
        } else {
            seen_sub = true;
        }
    }
    true
}

/// Whether every feature in `need` matches a distinct identical feature in
/// `have` (multiset inclusion by `features_identical`). Proves add-subset
/// (minuend adds ⊆ subtrahend adds) and sub-superset (each subtrahend sub has
/// a matching minuend sub).
fn multiset_included(need: &[&Feature], have: &[&Feature]) -> bool {
    if need.len() > have.len() {
        return false;
    }
    let mut used = vec![false; have.len()];
    'outer: for n in need {
        for (i, h) in have.iter().enumerate() {
            if !used[i] && features_identical(n, h) {
                used[i] = true;
                continue 'outer;
            }
        }
        return false;
    }
    true
}

/// Sound feature-level proof that `minuend - subtrahend` is empty at a band
/// interface, without running the 2D boolean.
///
/// `minuend_band`/`subtrahend_band` are the bands that built the profiles
/// (`None` past the stack ends means empty: no initial, no active features).
/// When the minuend side's active adds are a subset of the subtrahend's
/// (identical geometry, adds-before-subs on both sides, no conical features
/// active on either side) and its subs are a superset, ordered-CSG
/// monotonicity guarantees containment: union is commutative (equal multisets
/// give equal bases, subsets give sub-bases) and differences after the base
/// equal base-minus-union (a superset of subs removes more). Identical Extrude
/// swaps (lower-skirt off, same-profile top-bezel on) cancel as equal
/// multisets, so a partial-Z USB notch (an extra sub on the C-shape side)
/// proves the C-shape ⊆ frame without touching Cavalier's shared-notch
/// degeneracy. Anything else fails closed (returns false; the caller runs the
/// exact boolean and fails closed on error). Equal bounds with smaller area do
/// NOT prove containment (see the unequal-notch counterexample below).
fn proves_subset(
    features: &[Feature],
    minuend_band: Option<&Band>,
    subtrahend_band: Option<&Band>,
) -> bool {
    let empty: Vec<bool> = vec![false; features.len()];
    let (mask_m, init_m) = minuend_band.map_or((empty.as_slice(), false), |b| {
        (b.active.as_slice(), b.initial)
    });
    let (mask_s, init_s) = subtrahend_band.map_or((empty.as_slice(), false), |b| {
        (b.active.as_slice(), b.initial)
    });
    // Conical features vary with Z; their rings at the interface need geometric
    // proof, so fail closed whenever any cone is active on either side.
    if features
        .iter()
        .zip(mask_m)
        .any(|(f, &a)| a && f.cone.is_some())
        || features
            .iter()
            .zip(mask_s)
            .any(|(f, &a)| a && f.cone.is_some())
    {
        return false;
    }
    // Identical active sets + identical initial at the same interface Z give
    // identical deterministic builds, hence equal profiles and empty difference.
    if init_m == init_s && mask_m == mask_s {
        return true;
    }
    let minuend_has_base = init_m || features.iter().zip(mask_m).any(|(f, &a)| a && f.add);
    if !minuend_has_base {
        // No base and no adds builds empty by construction, hence empty ⊆ anything.
        return true;
    }
    let subtrahend_has_base = init_s || features.iter().zip(mask_s).any(|(f, &a)| a && f.add);
    if !subtrahend_has_base {
        // Non-empty minuend cannot sit inside an empty subtrahend.
        return false;
    }
    if init_m && !init_s {
        // Minuend's PCB base has no proven cover in the subtrahend's adds.
        return false;
    }
    if !adds_before_subs(features, mask_m) || !adds_before_subs(features, mask_s) {
        return false;
    }
    let adds_m: Vec<&Feature> = features
        .iter()
        .zip(mask_m)
        .filter(|item| *item.1 && item.0.add)
        .map(|(f, _)| f)
        .collect();
    let adds_s: Vec<&Feature> = features
        .iter()
        .zip(mask_s)
        .filter(|item| *item.1 && item.0.add)
        .map(|(f, _)| f)
        .collect();
    let subs_m: Vec<&Feature> = features
        .iter()
        .zip(mask_m)
        .filter(|item| *item.1 && !item.0.add)
        .map(|(f, _)| f)
        .collect();
    let subs_s: Vec<&Feature> = features
        .iter()
        .zip(mask_s)
        .filter(|item| *item.1 && !item.0.add)
        .map(|(f, _)| f)
        .collect();
    // Minuend base ⊆ subtrahend base (adds subset) and minuend subtracts ⊇
    // (each subtrahend sub matched in the minuend) imply minuend ⊆ subtrahend.
    multiset_included(&adds_m, &adds_s) && multiset_included(&subs_s, &subs_m)
}

/// Computes `minuend - subtrahend` for a cap at `z`, proving empty via ordered-
/// CSG features when possible and failing closed otherwise.
///
/// `minuend_band`/`subtrahend_band` built the profiles (`None` past the stack
/// ends). Trivially empty/equal profiles and feature-proven containment return
/// without running Cavalier; anything else runs the exact boolean and
/// propagates its error. There is no bounds/area fallback: equal bounds with
/// smaller-or-equal area do not prove containment.
#[allow(clippy::too_many_arguments)]
fn cap_difference(
    minuend: &Rc<Profile>,
    subtrahend: &Rc<Profile>,
    features: &[Feature],
    minuend_band: Option<&Band>,
    subtrahend_band: Option<&Band>,
    context: &str,
    z: f64,
) -> Result<Profile> {
    if minuend.is_empty() {
        return Ok(Vec::new());
    }
    if subtrahend.is_empty() {
        return Ok((**minuend).clone());
    }
    if Rc::ptr_eq(minuend, subtrahend) {
        return Ok(Vec::new());
    }
    if proves_subset(features, minuend_band, subtrahend_band) {
        return Ok(Vec::new());
    }
    contours::subtract_profile(minuend, subtrahend).map_err(|e| format!("{context} at z={z}: {e}"))
}

fn caps(bands: &[Band], features: &[Feature]) -> Result<Vec<Cap>> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Caps);
    let mut caps = vec![];
    for i in 0..=bands.len() {
        let below = if i == 0 {
            Rc::new(vec![])
        } else {
            bands[i - 1].upper.clone()
        };
        let above = if i == bands.len() {
            Rc::new(vec![])
        } else {
            bands[i].lower.clone()
        };
        let z = if i == bands.len() {
            bands[i - 1].high
        } else {
            bands[i].low
        };
        let previous = if i == 0 { None } else { Some(&bands[i - 1]) };
        let next = if i == bands.len() {
            None
        } else {
            Some(&bands[i])
        };
        let mut grows = false;
        let mut shrinks = false;
        let was = previous.is_some_and(|b| b.initial);
        let now = next.is_some_and(|b| b.initial);
        grows |= !was && now;
        shrinks |= was && !now;
        for (n, f) in features.iter().enumerate() {
            let was = previous.is_some_and(|b| b.active[n]);
            let now = next.is_some_and(|b| b.active[n]);
            if was != now {
                if now == f.add {
                    grows = true;
                } else {
                    shrinks = true;
                }
            }
        }
        // Every ordered union/difference is monotone in its material input.
        if shrinks {
            caps.push(Cap {
                z,
                profile: cap_difference(&below, &above, features, previous, next, "upper cap", z)?,
                up: true,
            });
        }
        if grows {
            caps.push(Cap {
                z,
                profile: cap_difference(&above, &below, features, next, previous, "lower cap", z)?,
                up: false,
            });
        }
    }
    Ok(caps)
}
fn surface_key(
    a: Point3,
    b: Point3,
    c: Point3,
    bulge: f64,
    authored: Option<([f64; 2], f64, f64)>,
    authored_line: Option<([f64; 2], [f64; 2])>,
) -> Result<(SurfaceKey, Support, bool)> {
    if bulge == 0. {
        let (first, last) = authored_line.ok_or("planar wall has no structural authored line")?;
        let mut first = Point3::new(first[0], first[1], 0.);
        let mut last = Point3::new(last[0], last[1], 0.);
        if (last - first).dot(b - a) < 0. {
            std::mem::swap(&mut first, &mut last);
        }
        let direction = last - first;
        if direction.magnitude2() == 0. {
            return Err("planar wall has a zero-length authored source".into());
        }
        let normal = Vector3::new(direction.y, -direction.x, 0.).normalize();
        let d = normal.dot(first.to_vec());
        // Every split patch uses its authored carrier, independent of split-point roundoff.
        let support = Support::Plane {
            origin: first,
            u: direction,
            v: Vector3::unit_z(),
        };
        Ok((
            [
                0,
                canonical_f64_bits(normal.x),
                canonical_f64_bits(normal.y),
                canonical_f64_bits(d),
                0,
                0,
            ],
            support,
            false,
        ))
    } else {
        let positive = bulge > 0.;
        let ([x, y], r, top_radius) =
            authored.ok_or("circular wall has no structural authored source")?;
        // STEP cylinders have an outward natural normal; hole orientation belongs on the face.
        let reversed = top_radius == r && !positive;
        // Keep the generator's radius in local coordinates, before translating its authored axis.
        // Measuring an arbitrary intersection endpoint would round the nominal radius differently.
        let support =
            Support::vertical_round([x, y], [a.z, r], [c.z, top_radius], positive || reversed);
        let slope = (top_radius - r) / (c.z - a.z);
        let intercept = r - slope * a.z;
        Ok((
            [
                1,
                canonical_f64_bits(x),
                canonical_f64_bits(y),
                canonical_f64_bits(intercept),
                canonical_f64_bits(slope),
                positive as u64,
            ],
            support,
            reversed,
        ))
    }
}
struct WallSegment<'a> {
    low_z: f64,
    high_z: f64,
    a: PlineVertex,
    b: PlineVertex,
    c: PlineVertex,
    d: PlineVertex,
    low_source: Option<&'a contours::Source>,
    high_source: Option<&'a contours::Source>,
}

struct WallBuildCtx<'a> {
    points: &'a PartitionIndex,
    cache: &'a mut Cache,
    lower_scratch: &'a mut Vec<(f64, [f64; 2], u8)>,
    upper_scratch: &'a mut Vec<(f64, [f64; 2], u8)>,
    groups: BTreeMap<SurfaceKey, Vec<Patch>>,
}

fn wall_patches(
    bands: &[Band],
    points: &PartitionIndex,
    cache: &mut Cache,
    lower_scratch: &mut Vec<(f64, [f64; 2], u8)>,
    upper_scratch: &mut Vec<(f64, [f64; 2], u8)>,
) -> Result<BTreeMap<SurfaceKey, Vec<Patch>>> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::WallPatches);
    let mut ctx = WallBuildCtx {
        points,
        cache,
        lower_scratch,
        upper_scratch,
        groups: BTreeMap::new(),
    };
    for band in bands {
        ctx.add_band(band)?;
    }
    Ok(ctx.groups)
}

impl WallBuildCtx<'_> {
    fn add_band(&mut self, band: &Band) -> Result<()> {
        let lower = rings(&band.lower);
        // Non-cone bands share one profile `Rc` for both faces; cloning the ring `Vec`
        // only bumps `Rc`s (holes were already inverted once above).
        let upper = if Rc::ptr_eq(&band.lower, &band.upper) {
            lower.clone()
        } else {
            rings(&band.upper)
        };
        if lower.len() != upper.len() {
            return Err(format!(
                "varying profile changes contour ownership in z={}..{}",
                band.low, band.high
            ));
        }
        for (low, high) in lower.iter().zip(&upper) {
            self.add_ring_pair(band.low, band.high, low, high)?;
        }
        Ok(())
    }

    fn add_ring_pair(&mut self, low_z: f64, high_z: f64, low: &Ring, high: &Ring) -> Result<()> {
        if low.vertex_count() != high.vertex_count() {
            return Err(format!(
                "varying profile changes edge count in z={low_z}..{high_z}"
            ));
        }
        // One comparison per ring pair: the whole-ring path cannot change mid-ring.
        let same = low.same_path(high);
        for (index, ((a, b), (c, d))) in low.iter_segments().zip(high.iter_segments()).enumerate() {
            let seg = WallSegment {
                low_z,
                high_z,
                a,
                b,
                c,
                d,
                low_source: low.sources()[index].as_ref(),
                high_source: high.sources()[index].as_ref(),
            };
            self.add_segment(&seg, same)?;
        }
        Ok(())
    }

    fn add_segment(&mut self, seg: &WallSegment<'_>, same_path: bool) -> Result<()> {
        if seg.a.bulge != seg.c.bulge || seg.b.bulge != seg.d.bulge {
            return Err(format!(
                "varying profile changes arc spans in z={}..{}",
                seg.low_z, seg.high_z
            ));
        }
        let lower = partitions_into(
            seg.a,
            seg.b,
            seg.low_source,
            self.points,
            self.lower_scratch,
        );
        // Non-cone bands share identical lower/upper rings: reuse the lower
        // partitions instead of re-walking the same segment index twice.
        let upper = if same_path {
            lower
        } else {
            partitions_into(
                seg.c,
                seg.d,
                seg.high_source,
                self.points,
                self.upper_scratch,
            )
        };
        if lower.len() != upper.len() {
            return Err(format!(
                "wall partitions disagree from ({}, {}, {}) to ({}, {}, {})",
                seg.a.x, seg.a.y, seg.low_z, seg.c.x, seg.c.y, seg.high_z
            ));
        }
        for (low_span, high_span) in lower.windows(2).zip(upper.windows(2)) {
            emit_wall_patch(seg, low_span, high_span, self.cache, &mut self.groups)?;
        }
        Ok(())
    }
}

fn emit_wall_patch(
    seg: &WallSegment<'_>,
    low_span: &[(f64, [f64; 2], u8)],
    high_span: &[(f64, [f64; 2], u8)],
    cache: &mut Cache,
    groups: &mut BTreeMap<SurfaceKey, Vec<Patch>>,
) -> Result<()> {
    // Cap and wall keep the same exact indexed vertex at each elevation.
    let point = |xy: [f64; 2], z| Point3::new(xy[0], xy[1], z);
    let p = point(low_span[0].1, seg.low_z);
    let q = point(low_span[1].1, seg.low_z);
    let r = point(high_span[0].1, seg.high_z);
    let s = point(high_span[1].1, seg.high_z);
    let bulge = seg.a.bulge;
    let lower = cache.edge(p, q, bulge, seg.low_source)?;
    let right = cache.edge(q, s, 0., None)?;
    let upper = cache.edge(r, s, bulge, seg.high_source)?;
    let left = cache.edge(p, r, 0., None)?;
    let wire = [lower, right, upper.inverse(), left.inverse()];
    let authored = wall_authored_sources(seg)?;
    let (key, support, reversed) = surface_key(p, q, r, bulge, authored.circle, authored.line)?;
    groups.entry(key).or_default().push(Patch {
        wire,
        support,
        reversed,
        strip: Strip { lower, upper },
    });
    Ok(())
}

struct WallAuthoredSources {
    circle: Option<([f64; 2], f64, f64)>,
    line: Option<([f64; 2], [f64; 2])>,
}

fn wall_authored_sources(seg: &WallSegment<'_>) -> Result<WallAuthoredSources> {
    if seg.a.bulge == 0. {
        if seg.low_source != seg.high_source {
            return Err("planar wall changed authored source".into());
        }
        let line = match seg.low_source {
            Some(contours::Source::Line(a, b)) => Some((*a, *b)),
            _ => None,
        };
        return Ok(WallAuthoredSources { circle: None, line });
    }
    fn as_circle(source: Option<&contours::Source>) -> Option<&contours::CircleSource> {
        match source {
            Some(contours::Source::Circle(circle)) => Some(circle),
            _ => None,
        }
    }
    let source =
        as_circle(seg.low_source).ok_or("circular wall has no structural authored source")?;
    let top = as_circle(seg.high_source)
        .ok_or("upper circular wall has no structural authored source")?;
    if source.id != top.id || source.center != top.center {
        return Err("circular wall changed authored source".into());
    }
    // Lineage selects the source. Residuals only reject inconsistent output.
    for (first, last, circle) in [(seg.a, seg.b, source), (seg.c, seg.d, top)] {
        let (radius, center) = seg_arc_radius_and_center(first, last);
        if (center.x - circle.center[0]).abs() > 1e-10
            || (center.y - circle.center[1]).abs() > 1e-10
            || (radius - circle.radius).abs() > 1e-10
        {
            return Err(format!(
                "circular wall '{}' exceeds the 2D source residual budget",
                circle.id
            ));
        }
    }
    Ok(WallAuthoredSources {
        circle: Some((source.center, source.radius, top.radius)),
        line: None,
    })
}

fn merge(patches: Vec<Patch>, topology: &Topology) -> Result<Vec<Face>> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Merge);
    // Single-patch fast path: one quad closes on itself, so skip the
    // adjacency map, candidate heap, and boundary re-chaining entirely.
    if let [patch] = patches.as_slice()
        && let Some(face) = try_single_patch_face(patch, topology)
    {
        return Ok(vec![face]);
    }
    // Patches tile a grid, so unique wall edges run ~2x the patch count.
    let mut adjacent: FxHashMap<usize, Vec<usize>> =
        fx_map_with_capacity(patches.len().saturating_mul(2));
    for (index, patch) in patches.iter().enumerate() {
        for edge in patch.wire {
            adjacent.entry(edge.index).or_default().push(index);
        }
    }
    let mut patches: Vec<_> = patches.into_iter().map(Some).collect();
    let mut faces = vec![];
    // Reuse one heap across disconnected components sharing a surface key.
    let mut candidates = BinaryHeap::with_capacity(patches.len().saturating_mul(2));
    for seed_index in (0..patches.len()).rev() {
        let Some(seed) = patches[seed_index].take() else {
            continue;
        };
        let mut component = grow_patch_component(seed, &mut patches, &adjacent, &mut candidates)?;
        let wires = chain_boundary_wires(&mut component.boundary, topology)?;
        faces.push(oriented_face(
            wires,
            component.support,
            component.reversed,
            component.strips,
        ));
    }
    Ok(faces)
}

fn try_single_patch_face(patch: &Patch, topology: &Topology) -> Option<Face> {
    let [e0, e1, e2, e3] = patch.wire;
    let closed = e0.vertices(topology)[1] == e1.vertices(topology)[0]
        && e1.vertices(topology)[1] == e2.vertices(topology)[0]
        && e2.vertices(topology)[1] == e3.vertices(topology)[0]
        && e3.vertices(topology)[1] == e0.vertices(topology)[0];
    if !closed {
        return None;
    }
    Some(oriented_face(
        vec![vec![e0, e1, e2, e3]],
        patch.support,
        patch.reversed,
        vec![patch.strip],
    ))
}

fn oriented_face(
    mut rings: Vec<EdgeRing>,
    support: Support,
    reversed: bool,
    strips: Vec<Strip>,
) -> Face {
    if reversed {
        for ring in &mut rings {
            brep::reverse(ring);
        }
    }
    Face {
        rings,
        support,
        forward: !reversed,
        strips,
    }
}

struct MergedComponent {
    boundary: Vec<Option<EdgeUse>>,
    strips: Vec<Strip>,
    support: Support,
    reversed: bool,
}

fn grow_patch_component(
    seed: Patch,
    patches: &mut [Option<Patch>],
    adjacent: &FxHashMap<usize, Vec<usize>>,
    candidates: &mut BinaryHeap<Reverse<(usize, usize)>>,
) -> Result<MergedComponent> {
    let support = seed.support;
    let reversed = seed.reversed;
    // Tombstones preserve the former insertion order when choosing each wire's seed.
    let mut boundary = seed.wire.map(Some).to_vec();
    let mut boundary_edges: FxHashMap<_, _> = seed
        .wire
        .iter()
        .enumerate()
        .map(|(i, e)| (e.index, i))
        .collect();
    let mut strips = vec![seed.strip];
    // The former scan chose the earliest surviving patch adjacent to the
    // current boundary. Keep that order even when an edge is canceled.
    candidates.clear();
    let enqueue = |edge, candidates: &mut BinaryHeap<_>| {
        candidates.extend(adjacent[&edge].iter().map(|&i| Reverse((i, edge))));
    };
    for edge in seed.wire {
        enqueue(edge.index, candidates);
    }
    while let Some(Reverse((index, edge))) = candidates.pop() {
        if !boundary_edges.contains_key(&edge) {
            continue;
        }
        let Some(patch) = patches[index].take() else {
            continue;
        };
        strips.push(patch.strip);
        for edge in patch.wire {
            if let Some(i) = boundary_edges.remove(&edge.index) {
                let Some(old) = boundary[i].take() else {
                    return Err("wall merge boundary disagrees with its edge set".into());
                };
                if old.forward == edge.forward {
                    return Err("coincident wall patches have inconsistent orientation".into());
                }
            } else {
                boundary_edges.insert(edge.index, boundary.len());
                boundary.push(Some(edge));
                enqueue(edge.index, candidates);
            }
        }
    }
    Ok(MergedComponent {
        boundary,
        strips,
        support,
        reversed,
    })
}

fn chain_boundary_wires(
    boundary: &mut [Option<EdgeUse>],
    topology: &Topology,
) -> Result<Vec<EdgeRing>> {
    let mut outgoing: FxHashMap<usize, Vec<usize>> = fx_map_with_capacity(boundary.len());
    for (i, edge) in boundary.iter().enumerate() {
        if let Some(edge) = edge {
            outgoing
                .entry(edge.vertices(topology)[0])
                .or_default()
                .push(i);
        }
    }
    let mut wires = vec![];
    for i in (0..boundary.len()).rev() {
        let Some(first) = boundary[i].take() else {
            continue;
        };
        let [start, mut end] = first.vertices(topology);
        outgoing.get_mut(&start).and_then(Vec::pop);
        let mut edges = vec![first];
        while end != start {
            let Some(indices) = outgoing.get_mut(&end) else {
                return Err("wall merge leaves an open or branching boundary".into());
            };
            let &[next] = indices.as_slice() else {
                return Err("wall merge leaves an open or branching boundary".into());
            };
            indices.clear();
            let Some(edge) = boundary[next].take() else {
                return Err("wall merge boundary disagrees with its adjacency map".into());
            };
            end = edge.vertices(topology)[1];
            edges.push(edge);
        }
        wires.push(edges);
    }
    Ok(wires)
}
pub(super) fn assemble(bands: &[Band], features: &[Feature]) -> Result<Region> {
    let caps = caps(bands, features)?;
    let mut points = partition_points(&caps, bands);
    propagate_cone_partitions(&mut points, bands, features);
    let mut cache = Cache::default();
    let mut faces = vec![];
    // Reused across every `partitions_into` call so segment splitting allocates once.
    let mut lower_scratch = Vec::new();
    let mut upper_scratch = Vec::new();
    for cap in caps {
        for region in cap.profile {
            let (outer, holes) = region.into_parts();
            let mut wires = vec![ring_wire(
                &mut cache,
                &outer,
                cap.z,
                &points,
                &mut lower_scratch,
            )?];
            for mut hole in holes {
                hole.invert_direction_mut();
                wires.push(ring_wire(
                    &mut cache,
                    &hole,
                    cap.z,
                    &points,
                    &mut lower_scratch,
                )?);
            }
            faces.push(Face {
                rings: wires,
                support: Support::Plane {
                    origin: Point3::new(0., 0., cap.z),
                    u: Vector3::unit_x(),
                    v: Vector3::unit_y(),
                },
                forward: cap.up,
                strips: vec![],
            });
        }
    }
    for patches in wall_patches(
        bands,
        &points,
        &mut cache,
        &mut lower_scratch,
        &mut upper_scratch,
    )?
    .into_values()
    {
        faces.extend(merge(patches, &cache.topology)?);
    }
    Region::new(cache.topology, faces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_contracts::Vec2;

    fn poly(points: &[[f64; 2]]) -> Ring {
        contours::polygon(
            &points
                .iter()
                .map(|&[x, y]| Vec2 { x, y })
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    fn cap_at(z: f64, ring: Ring) -> Cap {
        Cap {
            z,
            profile: contours::from_rings(vec![(ring, true)]).unwrap(),
            up: true,
        }
    }

    #[test]
    fn angled_wall_partitions_accept_a_near_collinear_t_junction_only_within_budget() {
        let junction = [4., 3_f64.next_up()];
        let outside = [4., 3. + 5e-9];
        let points = PartitionIndex {
            points: [junction, outside]
                .into_iter()
                .map(|xy| PartitionPoint {
                    xy,
                    lines: vec![],
                    circles: vec![],
                })
                .collect(),
            by_circle: FxHashMap::default(),
        };
        let mut scratch = Vec::new();
        let splits = partitions_into(
            PlineVertex::new(0., 0., 0.),
            PlineVertex::new(8., 6., 0.),
            None,
            &points,
            &mut scratch,
        );
        assert_eq!(
            splits
                .iter()
                .map(|(_, point, _)| *point)
                .collect::<Vec<_>>(),
            [[0., 0.], junction, [8., 6.]]
        );
    }

    #[test]
    fn long_and_cap_sub_edges_keep_the_same_authored_junction() {
        let line = ([0., 0.], [8., 6.]);
        let source = contours::Source::Line(line.0, line.1);
        let first = [2., 1.5];
        let junction = [4., 3.];
        let last = [6., 4.5];
        let points = PartitionIndex {
            points: [
                (first, vec![line]),
                ([4. - contours::POSITION_EPS / 2., 3.], vec![]),
                (junction, vec![line]),
                (last, vec![line]),
            ]
            .into_iter()
            .map(|(xy, lines)| PartitionPoint {
                xy,
                lines,
                circles: vec![],
            })
            .collect(),
            by_circle: FxHashMap::default(),
        };
        let split = |a: [f64; 2], b: [f64; 2]| {
            let mut scratch = Vec::new();
            partitions_into(
                PlineVertex::new(a[0], a[1], 0.),
                PlineVertex::new(b[0], b[1], 0.),
                Some(&source),
                &points,
                &mut scratch,
            )
            .iter()
            .map(|(_, xy, _)| *xy)
            .collect::<Vec<_>>()
        };
        assert_eq!(split(first, last), [first, junction, last]);
        assert_eq!(split(line.0, line.1)[1..4], [first, junction, last]);
        assert_eq!(split(last, first), [last, junction, first]);
    }

    #[test]
    fn conical_partitions_keep_an_existing_exact_vertex_on_each_radius() {
        let lower = super::super::feature::circle([0., 0.], 4., "cone");
        let upper = super::super::feature::circle([0., 0.], 2., "cone");
        let profile = |ring| contours::from_rings(vec![(ring, true)]).unwrap();
        let band = Band {
            low: 1.,
            high: 2.,
            initial: true,
            active: vec![true],
            lower: Rc::new(profile(lower.clone())),
            upper: Rc::new(profile(upper.clone())),
        };
        let feature = Feature {
            id: "cone".into(),
            ring: lower.clone(),
            low: 1.,
            high: 2.,
            add: false,
            cone: Some(([0., 0.], 4., 2.)),
            profile: None,
        };
        let mut index = partition_points(&[], std::slice::from_ref(&band));
        let existing = [0., 4.];
        index
            .by_circle
            .get_mut(&[0, 0, canonical_f64_bits(4.)])
            .unwrap()
            .push(existing);
        propagate_cone_partitions(&mut index, &[band], &[feature]);
        let mut scratch = Vec::new();
        for (ring, expected) in [(lower, existing), (upper, [0., 2.])] {
            let (a, b) = ring.iter_segments().next().unwrap();
            let partition = partitions_into(a, b, ring.sources()[0].as_ref(), &index, &mut scratch);
            assert_eq!(partition.len(), 3);
            assert_eq!((partition[1].0, partition[1].1), (0.5, expected));
        }
    }

    #[test]
    fn partition_points_merge_shared_xy_across_z_levels() {
        // Square at z=0 and triangle at z=1 share vertex (0,0) with different line sources.
        let square = poly(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.]]);
        let triangle = poly(&[[0., 0.], [6., 0.], [0., 6.]]);
        let index = partition_points(&[cap_at(0., square), cap_at(1., triangle)], &[]);
        // Seven vertices collapse to six; the shared corner keeps every incident source.
        assert_eq!(index.points.len(), 6);
        let shared = index.points.iter().find(|p| p.xy == [0., 0.]).unwrap();
        assert_eq!(shared.lines.len(), 4);
        assert!(shared.circles.is_empty());
    }

    #[test]
    fn partition_points_merge_shared_xy_with_different_circle_sources() {
        // Two circles through (2,0) with different centers and radii.
        let outer = super::super::feature::circle([0., 0.], 2., "outer");
        let inner = super::super::feature::circle([1., 0.], 1., "inner");
        let index = partition_points(&[cap_at(0., outer), cap_at(2., inner)], &[]);
        let shared = index.points.iter().find(|p| p.xy == [2., 0.]).unwrap();
        assert!(shared.lines.is_empty());
        assert!(shared.circles.contains(&([0., 0.], 2.)));
        assert!(shared.circles.contains(&([1., 0.], 1.)));
        for (center, radius) in [([0., 0.], 2.), ([1., 0.], 1.)] {
            let key = [
                canonical_f64_bits(center[0]),
                canonical_f64_bits(center[1]),
                canonical_f64_bits(radius),
            ];
            assert!(
                index
                    .by_circle
                    .get(&key)
                    .is_some_and(|points| points.contains(&[2., 0.])),
                "circle ({center:?}, {radius}) must index the shared vertex"
            );
        }
    }

    #[test]
    fn reversed_hole_ring_points_match_inverted_clone_in_order() {
        let mut pline = Polyline::new_closed();
        pline.add(0., 0., 0.);
        pline.add(4., 0., 0.5);
        pline.add(4., 3., 0.);
        pline.add(0., 3., 0.);
        let sources = vec![
            Some(contours::Source::Line([0., 0.], [4., 0.])),
            Some(contours::Source::Circle(contours::CircleSource {
                id: Rc::from("arc"),
                center: [4., 1.5],
                radius: 1.5,
            })),
            Some(contours::Source::Line([4., 3.], [0., 3.])),
            Some(contours::Source::Line([0., 3.], [0., 0.])),
        ];
        let hole = Ring::from_parts(pline, sources);
        let mut inverted = hole.clone();
        inverted.invert_direction_mut();

        let in_place = ring_points(&hole, true);
        let from_clone = ring_points(&inverted, false);
        assert_eq!(in_place.len(), from_clone.len());
        for (a, b) in in_place.iter().zip(&from_clone) {
            assert_eq!(a.xy, b.xy);
            assert_eq!(a.lines, b.lines);
            assert_eq!(a.circles, b.circles);
        }
    }

    #[test]
    fn equal_bounds_unequal_notches_do_not_prove_containment() {
        // Same outer bounds (0,0..10,10) and same area (92), but notches on
        // opposite sides: C1 lacks the top middle, C2 lacks the bottom middle.
        // The old bounds+area heuristic claimed C1 ⊆ C2 (empty difference);
        // the true difference is the 2x4 bottom notch (non-empty).
        let c1 = poly(&[
            [0., 0.],
            [10., 0.],
            [10., 10.],
            [6., 10.],
            [6., 6.],
            [4., 6.],
            [4., 10.],
            [0., 10.],
        ]);
        let c2 = poly(&[
            [0., 0.],
            [4., 0.],
            [4., 4.],
            [6., 4.],
            [6., 0.],
            [10., 0.],
            [10., 10.],
            [0., 10.],
        ]);
        let p1 = contours::from_rings(vec![(c1, true)]).unwrap();
        let p2 = contours::from_rings(vec![(c2, true)]).unwrap();
        assert_eq!(p1.len(), 1);
        assert_eq!(p2.len(), 1);
        for p in [&p1, &p2] {
            let area: f64 = p
                .iter()
                .map(|r| {
                    r.outer().area().abs() - r.holes().iter().map(|h| h.area().abs()).sum::<f64>()
                })
                .sum();
            assert!((area - 92.0).abs() < 1e-9, "area {area} != 92");
            assert_eq!(
                p[0].outer().cached_bounds(),
                Some([0., 0., 10., 10.]),
                "counterexample needs equal bounds"
            );
        }
        let diff = contours::subtract_profile(&p1, &p2).expect("distinct notches subtract cleanly");
        assert!(
            !diff.is_empty(),
            "equal bounds + equal area must not claim empty"
        );
        let diff_area: f64 = diff
            .iter()
            .map(|r| r.outer().area().abs() - r.holes().iter().map(|h| h.area().abs()).sum::<f64>())
            .sum();
        assert!(
            (diff_area - 8.0).abs() < 1e-9,
            "diff area {diff_area} != 8 (bottom notch)"
        );
    }

    #[test]
    fn feature_subset_proof_accepts_identical_swap_plus_notch_and_rejects_swapped_notches() {
        // Base frame: outer 0,0..10,10 with hole 2,2..8,8 (two identical
        // Extrudes with different ids, as lower-skirt/top-bezel). Notches are
        // 2-wide rects joining the outer to the hole on opposite sides.
        let outer = poly(&[[0., 0.], [10., 0.], [10., 10.], [0., 10.]]);
        let hole = poly(&[[2., 2.], [2., 8.], [8., 8.], [8., 2.]]);
        let frame =
            || contours::from_rings(vec![(outer.clone(), true), (hole.clone(), false)]).unwrap();
        let notch_top = poly(&[[4., 6.], [6., 6.], [6., 10.], [4., 10.]]);
        let notch_bottom = poly(&[[4., 0.], [6., 0.], [6., 4.], [4., 4.]]);
        let feature = |id: &str, ring: Ring, profile: Option<Profile>, add: bool| Feature {
            id: id.into(),
            ring,
            low: 0.,
            high: 1.,
            add,
            cone: None,
            profile,
        };
        let base1 = feature("lower", outer.clone(), Some(frame()), true);
        let base2 = feature("upper", outer.clone(), Some(frame()), true);
        let top = feature("notch-top", notch_top, None, false);
        let bottom = feature("notch-bottom", notch_bottom, None, false);
        let band = |active: Vec<bool>| Band {
            low: 0.,
            high: 1.,
            initial: false,
            active,
            lower: Rc::new(Vec::new()),
            upper: Rc::new(Vec::new()),
        };
        // True subset (Wave 4 C-shape ⊆ frame): minuend swaps in the identical
        // upper base plus the top notch; subtrahend keeps the lower base alone.
        // Features: [base1, base2, top, bottom].
        let features = vec![base1, base2, top, bottom];
        let c_shape = band(vec![false, true, true, false]);
        let full_frame = band(vec![true, false, false, false]);
        assert!(
            proves_subset(&features, Some(&c_shape), Some(&full_frame)),
            "identical Extrude swap + extra notch must prove C-shape ⊆ frame"
        );
        assert!(
            !proves_subset(&features, Some(&full_frame), Some(&c_shape)),
            "frame ⊈ C-shape (missing notch sub)"
        );
        // Counterexample: same base, notches on opposite sides. Neither side's
        // subs cover the other's, so neither direction proves.
        let c_top = band(vec![true, false, true, false]);
        let c_bottom = band(vec![true, false, false, true]);
        assert!(
            !proves_subset(&features, Some(&c_top), Some(&c_bottom)),
            "top-notch C-shape ⊈ bottom-notch C-shape"
        );
        assert!(
            !proves_subset(&features, Some(&c_bottom), Some(&c_top)),
            "bottom-notch C-shape ⊈ top-notch C-shape"
        );
    }
}
