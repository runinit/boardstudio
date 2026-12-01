pub(super) mod parse;
use super::{Feature, circle};
use cavalier_contours::{core::math::Vector2, polyline::*, static_aabb2d_index::StaticAABB2DIndex};
pub(super) use parse::{cavity_polygon, exact_ring_to_ring, polygon};
use std::{cell::OnceCell, rc::Rc};
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CircleSource {
    pub(super) id: Rc<str>,
    pub(super) center: [f64; 2],
    pub(super) radius: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Line([f64; 2], [f64; 2]),
    Circle(CircleSource),
}
// Native Cavalier geometry plus segment lineage; no second curve representation.
//
// The polyline, lineage, cached bounds, and segment index share one `Rc` so
// cloning a `Ring` (profiles clone rings freely) never copies vertices, and
// every mutation goes through `inner_mut`, which drops the derived caches.
#[derive(Clone)]
pub(super) struct Ring {
    inner: Rc<RingInner>,
}
pub(super) struct RingInner {
    pline: Polyline<f64>,
    sources: Vec<Option<Source>>,
    bounds: OnceCell<Option<[f64; 4]>>,
    index: OnceCell<StaticAABB2DIndex<f64>>,
}
/// Manual `Clone`: a clone only ever happens inside `Rc::make_mut` on the
/// mutation path, where derived caches are dropped anyway — never copy a
/// built segment index just to reset it.
impl Clone for RingInner {
    fn clone(&self) -> Self {
        Self {
            pline: self.pline.clone(),
            sources: self.sources.clone(),
            bounds: OnceCell::new(),
            index: OnceCell::new(),
        }
    }
}
impl std::ops::Deref for Ring {
    type Target = Polyline<f64>;
    fn deref(&self) -> &Self::Target {
        &self.inner.pline
    }
}
impl Ring {
    pub(super) fn pline(&self) -> &Polyline<f64> {
        &self.inner.pline
    }
    pub(super) fn sources(&self) -> &[Option<Source>] {
        &self.inner.sources
    }
    fn from_parts(pline: Polyline<f64>, sources: Vec<Option<Source>>) -> Self {
        Self {
            inner: Rc::new(RingInner {
                pline,
                sources,
                bounds: OnceCell::new(),
                index: OnceCell::new(),
            }),
        }
    }
    /// Cached [`Polyline::extents`]: computed once per mutation generation.
    pub(super) fn cached_bounds(&self) -> Option<[f64; 4]> {
        *self.inner.bounds.get_or_init(|| {
            self.inner
                .pline
                .extents()
                .map(|b| [b.min_x, b.min_y, b.max_x, b.max_y])
        })
    }
    /// Cached segment index passed as `pline1_aabb_index` to every Boolean.
    pub(super) fn aabb_index(&self) -> &StaticAABB2DIndex<f64> {
        self.inner
            .index
            .get_or_init(|| self.inner.pline.create_approx_aabb_index())
    }
    /// Structural equality: shared backing or identical vertices and lineage.
    pub(super) fn same_path(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
            || (self.inner.pline.vertex_data == other.inner.pline.vertex_data
                && self.inner.sources == other.inner.sources)
    }
    fn inner_mut(&mut self) -> &mut RingInner {
        // `RingInner: Clone` (including the lazily built segment index), so a
        // shared backing store is cloned here and the derived caches are reset.
        let inner = Rc::make_mut(&mut self.inner);
        inner.bounds = OnceCell::new();
        inner.index = OnceCell::new();
        inner
    }
    fn set_sources(&mut self, sources: Vec<Option<Source>>) {
        self.inner_mut().sources = sources;
    }
    pub(super) fn fill_sources(&mut self, source: Option<Source>) {
        let inner = self.inner_mut();
        let count = inner.pline.vertex_count();
        inner.sources = vec![source; count];
    }
    fn remove_vertex(&mut self, index: usize) {
        let inner = self.inner_mut();
        inner.pline.remove(index);
        inner.sources.remove(index);
    }
    fn set_vertex(&mut self, index: usize, vertex: PlineVertex<f64>) {
        self.inner_mut().pline.set_vertex(index, vertex);
    }
    pub(super) fn new_closed() -> Self {
        Self::from_parts(Polyline::new_closed(), vec![])
    }
    pub(super) fn add(&mut self, x: f64, y: f64, bulge: f64) {
        let inner = self.inner_mut();
        inner.pline.add(x, y, bulge);
        inner.sources.push(None);
    }
    pub(super) fn add_sourced(&mut self, vertex: PlineVertex<f64>, source: Source) {
        let inner = self.inner_mut();
        inner.pline.add_vertex(vertex);
        inner.sources.push(Some(source));
    }

    pub(super) fn invert_direction_mut(&mut self) {
        let inner = self.inner_mut();
        inner.pline.invert_direction_mut();
        inner.sources.reverse();
        if !inner.sources.is_empty() {
            inner.sources.rotate_left(1);
        }
    }
}
pub(super) const POSITION_EPS: f64 = 1e-10;
/// AABB separation that proves Cavalier disjointness despite `f64` rounding and the
/// `POSITION_EPS` vertex budget. Pairs closer than this fall through to exact checks.
pub(super) const AABB_DISJOINT_EPS: f64 = POSITION_EPS * 100.0;
pub(super) fn aabb_disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] + AABB_DISJOINT_EPS < b[0]
        || b[2] + AABB_DISJOINT_EPS < a[0]
        || a[3] + AABB_DISJOINT_EPS < b[1]
        || b[3] + AABB_DISJOINT_EPS < a[1]
}
fn same_vertices(a: &Polyline<f64>, b: &Polyline<f64>) -> bool {
    a.is_closed() == b.is_closed()
        && a.vertex_count() == b.vertex_count()
        && a.iter_vertexes()
            .zip(b.iter_vertexes())
            .all(|(a, b)| a.x == b.x && a.y == b.y && a.bulge == b.bulge)
}
fn compare_xy(a: [f64; 2], b: [f64; 2]) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
}
fn ordered_line(a: [f64; 2], b: [f64; 2]) -> [[f64; 2]; 2] {
    if compare_xy(a, b).is_gt() {
        [b, a]
    } else {
        [a, b]
    }
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn along(a: [f64; 2], u: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + t * u[0], a[1] + t * u[1]]
}
fn closest(old: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let distance = |p| {
        let d = sub(p, old);
        dot(d, d)
    };
    if distance(a) <= distance(b) { a } else { b }
}
fn line_intersection(first: [[f64; 2]; 2], second: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let ([a, b], [c, d]) = if compare_xy(first[0], second[0])
        .then(compare_xy(first[1], second[1]))
        .is_gt()
    {
        (second, first)
    } else {
        (first, second)
    };
    let u = sub(b, a);
    let v = sub(d, c);
    let determinant = cross(u, v);
    // For almost-parallel carriers Cramer's division can magnify cancellation.
    if determinant.abs() <= 8. * f64::EPSILON * u[0].hypot(u[1]) * v[0].hypot(v[1]) {
        return None;
    }
    if let Some(shared) = [a, b].into_iter().find(|p| *p == c || *p == d) {
        return Some(shared);
    }
    let mut point = along(a, u, cross(sub(c, a), v) / determinant);
    for coordinate in 0..2 {
        if u[coordinate] == 0. {
            point[coordinate] = a[coordinate];
        } else if v[coordinate] == 0. {
            point[coordinate] = c[coordinate];
        }
    }
    Some(point)
}
fn line_circle(line: [[f64; 2]; 2], circle: &CircleSource, old: [f64; 2]) -> Option<[f64; 2]> {
    let [a, b] = line;
    let d = sub(b, a);
    let length = d[0].hypot(d[1]);
    if length == 0. {
        return None;
    }
    let u = d.map(|value| value / length);
    let offset = sub(circle.center, a);
    let distance = cross(u, offset).abs();
    let t = dot(offset, u);
    // At tangency, `sqrt((r-d)(r+d))` turns ~1e-15 roundoff into ~1e-7 mm; use the perpendicular foot.
    let point = if (circle.radius - distance).abs() <= POSITION_EPS {
        along(a, u, t)
    } else {
        let half = chord_half_length(circle.radius, distance)?;
        closest(old, along(a, u, t - half), along(a, u, t + half))
    };
    // Preserve an authored corner when the solved root is the endpoint to roundoff.
    let budget = 8.
        * f64::EPSILON
        * length
            .max(circle.radius)
            .max(old[0].abs())
            .max(old[1].abs());
    Some(
        [a, b]
            .into_iter()
            .find(|&end| {
                let radial = sub(end, circle.center);
                let delta = sub(point, end);
                delta[0].hypot(delta[1]) <= budget
                    && (radial[0].hypot(radial[1]) - circle.radius).abs() <= budget
            })
            .unwrap_or(point),
    )
}
fn chord_half_length(radius: f64, distance: f64) -> Option<f64> {
    (distance <= radius + 8. * f64::EPSILON * radius)
        .then(|| ((radius - distance).max(0.) * (radius + distance)).sqrt())
}
fn circle_intersection(a: &CircleSource, b: &CircleSource, old: [f64; 2]) -> Option<[f64; 2]> {
    let (a, b) = if compare_xy(a.center, b.center).is_gt() {
        (b, a)
    } else {
        (a, b)
    };
    let d = sub(b.center, a.center);
    let distance = d[0].hypot(d[1]);
    if distance == 0. {
        return None;
    }
    let u = d.map(|value| value / distance);
    let t = 0.5 * (distance + (a.radius - b.radius) * (a.radius + b.radius) / distance);
    let midpoint = along(a.center, u, t);
    // At circle-circle tangency, avoid sqrt amplification near |t| == a.radius.
    if (a.radius - t.abs()).abs() <= POSITION_EPS {
        return Some(midpoint);
    }
    let half = chord_half_length(a.radius, t.abs())?;
    let normal = [-u[1], u[0]];
    Some(closest(
        old,
        along(midpoint, normal, -half),
        along(midpoint, normal, half),
    ))
}
fn canonical_junctions(ring: &mut Ring) -> Result<(), String> {
    for i in 0..ring.vertex_count() {
        let previous = (i + ring.vertex_count() - 1) % ring.vertex_count();
        let vertex = ring.at(i);
        let old = [vertex.x, vertex.y];
        let point = match (&ring.sources()[previous], &ring.sources()[i]) {
            (Some(Source::Line(a, b)), Some(Source::Line(c, d))) => {
                line_intersection(ordered_line(*a, *b), ordered_line(*c, *d))
            }
            (Some(Source::Line(a, b)), Some(Source::Circle(circle)))
            | (Some(Source::Circle(circle)), Some(Source::Line(a, b))) => {
                line_circle(ordered_line(*a, *b), circle, old)
            }
            (Some(Source::Circle(a)), Some(Source::Circle(b))) => circle_intersection(a, b, old),
            _ => None,
        };
        if let Some(point) = point {
            let on_source = |source: &Option<Source>| match source {
                Some(Source::Circle(c)) => {
                    ((old[0] - c.center[0]).hypot(old[1] - c.center[1]) - c.radius).abs()
                        <= POSITION_EPS
                }
                Some(Source::Line(a, b)) => {
                    let d = sub(*b, *a);
                    let len = d[0].hypot(d[1]);
                    len > 0. && (cross(d, sub(old, *a)) / len).abs() <= POSITION_EPS
                }
                None => false,
            };
            let moved = sub(point, old);
            if (moved[0].abs() > POSITION_EPS || moved[1].abs() > POSITION_EPS)
                && on_source(&ring.sources()[previous])
                && on_source(&ring.sources()[i])
            {
                continue;
            }
            if !point.iter().all(|value| value.is_finite())
                || (point[0] - old[0]).abs() > POSITION_EPS
                || (point[1] - old[1]).abs() > POSITION_EPS
            {
                return Err(format!(
                    "authored junction at {old:?} solved to {point:?}, beyond the 2D source residual budget"
                ));
            }
            ring.set_vertex(i, PlineVertex::new(point[0], point[1], vertex.bulge));
        }
    }
    Ok(())
}
fn retain_lineage(
    output: BooleanResultPline<Polyline<f64>>,
    a: &Ring,
    b: &Ring,
) -> Result<Ring, String> {
    if output.subslices.is_empty() {
        // Non-intersected Boolean results are unchanged whole input polylines.
        for input in [a, b] {
            if same_vertices(&output.pline, input.pline()) {
                return Ok(input.clone());
            }
        }
        return Err("2D Boolean result has no provable unchanged input lineage".into());
    }
    let mut rebuilt = Polyline::new();
    let mut sources = vec![];
    for slice in output.subslices {
        let input = if slice.source_is_pline1 { a } else { b };
        let view = slice.view(input.pline());
        for (i, vertex) in view.iter_vertexes().enumerate() {
            let source = if i + 1 == view.vertex_count() {
                None
            } else {
                let offset = if slice.view_data.inverted_direction {
                    slice.view_data.end_index_offset - i
                } else {
                    i
                };
                input.sources()[(slice.view_data.start_index + offset) % input.vertex_count()]
                    .clone()
            };
            let count = rebuilt.vertex_count();
            rebuilt.add_or_replace_vertex(vertex, POSITION_EPS);
            if rebuilt.vertex_count() == count {
                // Cavalier already collapses this chord within POSITION_EPS.
                // Its outgoing source takes ownership of the retained vertex.
                *sources.last_mut().ok_or("empty lineage stitch")? = source;
            } else {
                sources.push(source);
            }
        }
    }
    rebuilt.remove_last();
    sources.pop();
    rebuilt.set_is_closed(true);
    if !same_vertices(&rebuilt, &output.pline) {
        return Err("2D Boolean slice lineage does not reproduce returned contour".into());
    }
    let mut ring = Ring::from_parts(output.pline, sources);
    canonical_junctions(&mut ring)?;
    collapse_micro_segments(&mut ring);
    Ok(ring)
}
// A trim of at most a semicircle has sagitta at most half its chord.
fn collapse_micro_segments(ring: &mut Ring) {
    while let Some((index, _)) = ring
        .iter_segments()
        .enumerate()
        .find(|(_, (a, b))| (a.x - b.x).hypot(a.y - b.y) <= POSITION_EPS)
    {
        ring.remove_vertex(index);
    }
}
#[derive(Clone)]
pub(super) struct Region {
    outer: Ring,
    holes: Vec<Ring>,
}

impl Region {
    /// Read-only access keeps the strict-containment and pairwise-disjoint hole invariants intact.
    pub(super) fn outer(&self) -> &Ring {
        &self.outer
    }

    pub(super) fn holes(&self) -> &[Ring] {
        &self.holes
    }

    pub(super) fn into_parts(self) -> (Ring, Vec<Ring>) {
        (self.outer, self.holes)
    }
}
pub(super) type Profile = Vec<Region>;
pub(super) fn validate(r: &Ring) -> Result<(), String> {
    if r.sources().len() != r.vertex_count() {
        return Err("contour is missing structural segment sources".into());
    }
    for (vertex, source) in r.iter_vertexes().zip(r.sources()) {
        match (vertex.bulge == 0., source) {
            (true, Some(Source::Line(_, _))) => (),
            (false, Some(Source::Circle(circle)))
                if circle.radius.is_finite()
                    && circle.radius > 0.
                    && circle.center.into_iter().all(f64::is_finite) => {}
            _ => {
                return Err(
                    "contour segment has no matching structural line or circular source".into(),
                );
            }
        }
    }
    if !r.is_closed()
        || r.vertex_count() < 2
        || r.iter_vertexes().any(|p| {
            !p.x.is_finite() || !p.y.is_finite() || !p.bulge.is_finite() || p.bulge.abs() > 1.
        })
        || r.area() == 0.
        || r.scan_for_self_intersect_opt(&PlineSelfIntersectOptions {
            pos_equal_eps: POSITION_EPS,
            ..Default::default()
        })
    {
        return Err(format!(
            "invalid or self-touching line/arc contour at {:?}",
            r.cached_bounds()
        ));
    }
    Ok(())
}
fn line_ring(points: impl IntoIterator<Item = [f64; 2]>) -> Result<Ring, String> {
    let mut r = Ring::new_closed();
    for [x, y] in points {
        r.add(x, y, 0.);
    }
    collapse_micro_segments(&mut r);
    if r.vertex_count() < 3 {
        return Err("invalid or self-touching line/arc contour".into());
    }
    r.set_sources(
        r.iter_segments()
            .map(|(a, b)| Some(Source::Line([a.x, a.y], [b.x, b.y])))
            .collect(),
    );
    validate(&r)?;
    Ok(ccw(r))
}

/// Builds a `Profile` from an outer ring and holes already proven simple,
/// finite, non-overlapping, and strictly contained by `normalize_case_profile_region`.
pub(super) fn from_normalized_region(
    outer: &[[f64; 2]],
    holes: &[Vec<[f64; 2]>],
) -> Result<Profile, String> {
    let outer_ring = line_ring(outer.iter().copied())?;
    let mut hole_rings = Vec::with_capacity(holes.len());
    for hole in holes {
        hole_rings.push(line_ring(hole.iter().copied())?);
    }
    // Exact rational predicates proved strict containment and disjointness, but Cavalier
    // evaluates in `f64` with a `POSITION_EPS` vertex budget. Re-prove every pair whose
    // AABBs are closer than the disjointness epsilon so sub-epsilon near-touching rings
    // fail closed here instead of slipping into topology/CDT.
    let outer_box = outer_ring
        .cached_bounds()
        .ok_or("normalized case outer has no bounds")?;
    let outer_segments: Vec<_> = outer_ring
        .iter_segments()
        .map(|(a, b)| [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)])
        .collect();
    let hole_boxes: Vec<[f64; 4]> = hole_rings
        .iter()
        .map(|ring| ring.cached_bounds())
        .collect::<Option<_>>()
        .ok_or("normalized case hole has no bounds")?;
    for (hole, hole_box) in hole_rings.iter().zip(&hole_boxes) {
        if aabb_disjoint(outer_box, *hole_box) {
            return Err("normalized case hole is not strictly inside its outer".into());
        }
        if outer_segments
            .iter()
            .any(|&segment| !aabb_disjoint(segment, *hole_box))
        {
            let (_, _, info) = pair(&outer_ring, hole, BooleanOp::And)?;
            if !matches!(info, BooleanResultInfo::Pline2InsidePline1) {
                return Err("normalized case hole is not strictly inside its outer".into());
            }
        }
    }
    for (i, a) in hole_rings.iter().enumerate() {
        for (b, b_box) in hole_rings[i + 1..].iter().zip(&hole_boxes[i + 1..]) {
            if !aabb_disjoint(hole_boxes[i], *b_box) {
                let (_, _, info) = pair(a, b, BooleanOp::And)?;
                if !matches!(info, BooleanResultInfo::Disjoint) {
                    return Err("normalized case holes intersect or touch".into());
                }
            }
        }
    }
    Ok(vec![Region {
        outer: outer_ring,
        holes: hole_rings,
    }])
}
fn ccw(mut r: Ring) -> Ring {
    if r.area() < 0. {
        r.invert_direction_mut();
    }
    r
}
fn proven_coincident(a: &Ring, b: &Ring) -> bool {
    let circle = |ring: &Ring| -> Option<([f64; 2], f64)> {
        let Some(Some(Source::Circle(first))) = ring.sources().first() else {
            return None;
        };
        ring.sources().iter().all(|source| matches!(source,Some(Source::Circle(next)) if first.center==next.center && first.radius==next.radius)).then_some((first.center,first.radius))
    };
    if let (Some(a), Some(b)) = (circle(a), circle(b)) {
        return a == b;
    }
    if a.cached_bounds() != b.cached_bounds() {
        return false;
    }
    let corners = |ring: &Ring| {
        (0..ring.vertex_count())
            .filter_map(|i| {
                let previous = ring.at((i + ring.vertex_count() - 1) % ring.vertex_count());
                let p = ring.at(i);
                let next = ring.at((i + 1) % ring.vertex_count());
                let u = sub([p.x, p.y], [previous.x, previous.y]);
                let v = sub([next.x, next.y], [p.x, p.y]);
                let straight = previous.bulge == 0.
                    && p.bulge == 0.
                    && dot(u, v) > 0.
                    && cross(u, v).abs()
                        <= 4. * f64::EPSILON * ((u[0] * v[1]).abs() + (u[1] * v[0]).abs());
                (!straight).then_some(p)
            })
            .collect::<Vec<_>>()
    };
    let a = corners(a);
    let b = corners(b);
    a.len() == b.len()
        && a.first().is_some_and(|first| {
            b.iter().enumerate().any(|(offset, p)| {
                p == first
                    && a.iter()
                        .zip(b.iter().cycle().skip(offset))
                        .all(|(p, q)| p == q)
            })
        })
}

pub(super) fn pair(
    a: &Ring,
    b: &Ring,
    op: BooleanOp,
) -> Result<(Vec<Ring>, Vec<Ring>, BooleanResultInfo), String> {
    if let (Some(ea), Some(eb)) = (a.cached_bounds(), b.cached_bounds())
        && aabb_disjoint(ea, eb)
    {
        return match op {
            BooleanOp::And => Ok((vec![], vec![], BooleanResultInfo::Disjoint)),
            BooleanOp::Not => Ok((vec![ccw(a.clone())], vec![], BooleanResultInfo::Disjoint)),
            BooleanOp::Or | BooleanOp::Xor => Ok((
                vec![ccw(a.clone()), ccw(b.clone())],
                vec![],
                BooleanResultInfo::Disjoint,
            )),
        };
    }
    // No collapsed-area filter; the private XY position equality budget is 1e-10 mm.
    let r: BooleanResult<Polyline<f64>> = a.pline().boolean_opt(
        b.pline(),
        op,
        &PlineBooleanOptions {
            pos_equal_eps: POSITION_EPS,
            collapsed_area_eps: None,
            pline1_aabb_index: Some(a.aabb_index()),
        },
    );
    if matches!(r.result_info, BooleanResultInfo::Overlapping) && !proven_coincident(a, b) {
        return Err("2D Boolean reported unproved coincidence of distinct authored sources".into());
    }
    if matches!(r.result_info, BooleanResultInfo::InvalidInput) {
        return Err("2D Boolean rejected contour input".into());
    }
    let pos: Vec<_> = r
        .pos_plines
        .into_iter()
        .map(|r| retain_lineage(r, a, b).map(ccw))
        .collect::<Result<_, _>>()?;
    let neg: Vec<_> = r
        .neg_plines
        .into_iter()
        .map(|r| retain_lineage(r, a, b).map(ccw))
        .collect::<Result<_, _>>()?;
    for ring in pos.iter().chain(&neg) {
        validate(ring).map_err(|e| format!("{e}: op={op:?} info={:?}", r.result_info))?;
    }
    Ok((pos, neg, r.result_info))
}
fn contained(outer: &Ring, inner: &Ring) -> Result<bool, String> {
    let (_, _, info) = pair(outer, inner, BooleanOp::And)?;
    Ok(matches!(info, BooleanResultInfo::Pline2InsidePline1))
}
pub(super) fn from_rings(rings: Vec<(Ring, bool)>) -> Result<Profile, String> {
    for (ring, _) in &rings {
        validate(ring)?;
    }
    let mut p: Profile = rings
        .iter()
        .filter(|(_, positive)| *positive)
        .map(|(r, _)| Region {
            outer: ccw(r.clone()),
            holes: vec![],
        })
        .collect();
    for (h, positive) in &rings {
        if *positive {
            continue;
        }
        let mut owners = vec![];
        for (i, r) in p.iter().enumerate() {
            if contained(&r.outer, h)? {
                owners.push(i);
            }
        }
        let owner = owners
            .into_iter()
            .min_by(|&a, &b| p[a].outer.area().total_cmp(&p[b].outer.area()))
            .ok_or("2D hole has no fully containing material owner")?;
        for existing in &p[owner].holes {
            // `difference()` requires pairwise-disjoint holes, so touching holes fail
            // closed here rather than slipping a degenerate region into topology/CDT.
            let (_, _, info) = pair(existing, h, BooleanOp::And)?;
            if !matches!(info, BooleanResultInfo::Disjoint) {
                return Err("2D hole interiors overlap or touch".into());
            }
        }
        p[owner].holes.push(ccw(h.clone()));
    }
    for i in 0..p.len() {
        for j in i + 1..p.len() {
            let (overlap, _, info) = pair(&p[i].outer, &p[j].outer, BooleanOp::And)?;
            if overlap.is_empty() {
                continue;
            }
            let (large, small) = match info {
                BooleanResultInfo::Pline2InsidePline1 => (i, j),
                BooleanResultInfo::Pline1InsidePline2 => (j, i),
                _ => return Err("2D material exteriors overlap or touch".into()),
            };
            let mut island = false;
            for h in &p[large].holes {
                if contained(h, &p[small].outer)? {
                    island = true;
                }
            }
            if !island {
                return Err("nested material has no separating owned hole".into());
            }
        }
    }
    Ok(p)
}

/// Direct union of two material regions with hole lineage.
///
/// This replaces the old complement-based `union`: instead of building a
/// synthetic `frame` ring and running every operand through two `from_rings`
/// passes, overlapping exteriors merge pairwise, voids survive only where
/// neither material fills them, and disjoint or island-nested exteriors stay
/// separate regions. `Ok(None)` means the regions stay separate; `Err` fails
/// closed on ambiguous void topology.
fn merge_regions(a: &Region, b: &Region) -> Result<Option<Region>, String> {
    if let (Some(a_box), Some(b_box)) = (a.outer.cached_bounds(), b.outer.cached_bounds())
        && aabb_disjoint(a_box, b_box)
    {
        return Ok(None);
    }
    // A material island fully inside the other side's void is not a merge.
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if contained(hole, &added.outer)? {
                return Ok(None);
            }
        }
    }
    let (pos, neg, info) = pair(&a.outer, &b.outer, BooleanOp::Or)?;
    if matches!(info, BooleanResultInfo::Disjoint) {
        return Ok(None);
    }
    let outer = match info {
        BooleanResultInfo::Pline2InsidePline1 | BooleanResultInfo::Overlapping => a.outer.clone(),
        BooleanResultInfo::Pline1InsidePline2 => b.outer.clone(),
        _ => {
            let [ring] = pos
                .try_into()
                .map_err(|_| "2D union produced no single exterior")?;
            ring
        }
    };
    let mut holes = neg;
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if let (Some(h_box), Some(a_box)) = (hole.cached_bounds(), added.outer.cached_bounds())
                && aabb_disjoint(h_box, a_box)
            {
                holes.push(hole.clone());
                continue;
            }
            let (kept, filled, _) = pair(hole, &added.outer, BooleanOp::Not)?;
            if !filled.is_empty() {
                return Err("unsupported void union in 2D merge".into());
            }
            holes.extend(kept);
        }
    }
    for a_hole in &a.holes {
        for b_hole in &b.holes {
            if let (Some(x), Some(y)) = (a_hole.cached_bounds(), b_hole.cached_bounds())
                && aabb_disjoint(x, y)
            {
                continue;
            }
            let (overlap, _, _) = pair(a_hole, b_hole, BooleanOp::And)?;
            holes.extend(overlap);
        }
    }
    // A clipped void can share edges with the intersection of two voids.
    // Consolidate only when both inputs had holes.
    if !a.holes.is_empty() && !b.holes.is_empty() {
        let mut voids = vec![];
        for hole in holes {
            union_region_into(
                &mut voids,
                Region {
                    outer: hole,
                    holes: vec![],
                },
            )?;
        }
        if voids.iter().any(|region| !region.holes.is_empty()) {
            return Err("unsupported void union in 2D merge".into());
        }
        holes = voids.into_iter().map(|region| region.outer).collect();
    }
    Ok(Some(Region { outer, holes }))
}
/// Folds one region into a disjoint profile, merging every exterior it touches.
/// The grown region restarts the scan because it may now reach an earlier island.
fn union_region_into(out: &mut Profile, mut added: Region) -> Result<(), String> {
    validate(&added.outer).map_err(|error| format!("2D union exterior: {error}"))?;
    let mut i = 0;
    while i < out.len() {
        match merge_regions(&out[i], &added)? {
            Some(merged) => {
                added = merged;
                out.remove(i);
                i = 0;
            }
            None => i += 1,
        }
    }
    out.push(added);
    Ok(())
}
pub(super) fn difference(p: &Profile, cutter: &Ring) -> Result<Profile, String> {
    let cutter_extents = cutter.cached_bounds();
    let mut result = Vec::with_capacity(p.len());
    'regions: for r in p {
        if let (Some(outer_ext), Some(cut_ext)) = (r.outer.cached_bounds(), cutter_extents)
            && aabb_disjoint(outer_ext, cut_ext)
        {
            result.push(r.clone());
            continue;
        }
        // Existing holes in `r` are already pairwise disjoint and strictly inside `r.outer`.
        // Only merge `cutter` against holes whose bounds overlap the growing void.
        let mut remaining_holes: Vec<(Ring, Option<[f64; 4]>)> = r
            .holes
            .iter()
            .map(|h| (h.clone(), h.cached_bounds()))
            .collect();
        let mut pending = ccw(cutter.clone());
        let mut pending_extents = cutter_extents;
        loop {
            let mut grew = false;
            let mut i = 0;
            while i < remaining_holes.len() {
                if let (Some(pe), Some(he)) = (pending_extents, remaining_holes[i].1)
                    && aabb_disjoint(pe, he)
                {
                    i += 1;
                    continue;
                }
                let (pos, neg, info) = pair(&pending, &remaining_holes[i].0, BooleanOp::Or)?;
                if !neg.is_empty() {
                    let void = from_rings(
                        pos.into_iter()
                            .map(|ring| (ring, true))
                            .chain(neg.into_iter().map(|ring| (ring, false)))
                            .collect(),
                    )?;
                    // This union contains only old voids and possibly the cutter.
                    // Keep its inner rings as material, then apply the complete cutter.
                    let remaining = subtract_profile(&vec![r.clone()], &void)?;
                    result.extend(difference(&remaining, cutter)?);
                    continue 'regions;
                }
                if matches!(info, BooleanResultInfo::Disjoint) {
                    i += 1;
                    continue;
                }
                if pos.len() != 1 {
                    return Err("unsupported touching void union".into());
                }
                pending = pos.into_iter().next().ok_or("empty positive void union")?;
                pending_extents = pending.cached_bounds();
                remaining_holes.remove(i);
                grew = true;
                break;
            }
            if !grew {
                break;
            }
        }
        let (pos, neg, info) = pair(&r.outer, &pending, BooleanOp::Not)?;
        match info {
            BooleanResultInfo::Disjoint => {
                result.push(Region {
                    outer: r.outer.clone(),
                    holes: remaining_holes.into_iter().map(|(h, _)| h).collect(),
                });
                continue 'regions;
            }
            BooleanResultInfo::Pline2InsidePline1 if pos.len() == 1 => {
                let mut holes: Vec<Ring> = remaining_holes.into_iter().map(|(h, _)| h).collect();
                holes.extend(neg);
                if let Some(outer) = pos.into_iter().next() {
                    result.push(Region { outer, holes });
                }
                continue 'regions;
            }
            BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping
                if pos.is_empty() =>
            {
                continue 'regions;
            }
            _ => {}
        }
        let mut outers = pos;
        let mut holes = neg;
        for (void, _) in remaining_holes {
            let mut next = vec![];
            for outer in outers {
                let (pos, neg, _) = pair(&outer, &void, BooleanOp::Not)?;
                next.extend(pos);
                holes.extend(neg);
            }
            outers = next;
        }
        result.extend(from_rings(
            outers
                .into_iter()
                .map(|r| (r, true))
                .chain(holes.into_iter().map(|r| (r, false)))
                .collect(),
        )?);
    }
    Ok(result)
}
pub(super) fn union(p: &Profile, add: &Ring) -> Result<Profile, String> {
    let mut out = p.clone();
    union_region_into(
        &mut out,
        Region {
            outer: ccw(add.clone()),
            holes: vec![],
        },
    )?;
    Ok(out)
}
pub(super) fn union_profile(a: &Profile, b: &Profile) -> Result<Profile, String> {
    let mut out = a.clone();
    for region in b {
        union_region_into(&mut out, region.clone())?;
    }
    Ok(out)
}
/// Offsets an arc-preserving `Ring` by a signed distance in millimeters
/// (negative = inward shrink, positive = outward expansion) using Cavalier `parallel_offset_opt`,
/// restoring `Source::Line` / `Source::Circle` lineage on every output segment.
pub(super) fn offset_ring(ring: &Ring, signed_distance: f64, id: &str) -> Result<Profile, String> {
    if !signed_distance.is_finite() {
        return Err(format!("ring '{id}' offset distance must be finite"));
    }
    let input = ccw(ring.clone());
    if signed_distance == 0.0 {
        return from_rings(vec![(input, true)]);
    }
    // For a CCW polyline, Cavalier positive offset moves left (inward),
    // so negate standard signed distance (negative = inward).
    let opts = PlineOffsetOptions {
        handle_self_intersects: false,
        touching_loop_behavior: TouchingLoopBehavior::Separate,
        coincident_segment_behavior: CoincidentSegmentBehavior::Discard,
        ..Default::default()
    };
    let offset_plines = input.pline().parallel_offset_opt(-signed_distance, &opts);
    let mut rings = Vec::with_capacity(offset_plines.len());
    for (loop_idx, pline) in offset_plines.into_iter().enumerate() {
        if pline.vertex_count() < 2 {
            continue;
        }
        let count = pline.vertex_count();
        let mut out = Ring::from_parts(pline, vec![None; count]);
        collapse_micro_segments(&mut out);
        if out.vertex_count() < 2 || out.area().abs() <= 1e-12 {
            continue;
        }
        let mut sources = Vec::with_capacity(out.vertex_count());
        let mut clamped_bulges = Vec::new();
        for (seg_idx, (mut a, b)) in out.iter_segments().enumerate() {
            if a.bulge == 0.0 {
                sources.push(Some(Source::Line([a.x, a.y], [b.x, b.y])));
            } else {
                if a.bulge.abs() > 1.0 + 1e-12 || !a.bulge.is_finite() {
                    return Err(format!(
                        "ring '{id}' offset produced unsupported arc bulge {}",
                        a.bulge
                    ));
                }
                if a.bulge.abs() > 1.0 {
                    a.bulge = a.bulge.signum();
                    clamped_bulges.push((seg_idx, a));
                }
                let (radius, center) = seg_arc_radius_and_center(a, b);
                if !radius.is_finite()
                    || radius <= POSITION_EPS
                    || !center.x.is_finite()
                    || !center.y.is_finite()
                {
                    return Err(format!(
                        "ring '{id}' offset produced degenerate arc at segment {seg_idx}"
                    ));
                }
                sources.push(Some(Source::Circle(CircleSource {
                    id: format!("{id}:offset:{loop_idx}:{seg_idx}").into(),
                    center: [center.x, center.y],
                    radius,
                })));
            }
        }
        for (seg_idx, vertex) in clamped_bulges {
            out.set_vertex(seg_idx, vertex);
        }
        out.set_sources(sources);
        let positive = out.area() > 0.0;
        rings.push((out, positive));
    }
    if rings.is_empty() {
        return Ok(vec![]);
    }
    from_rings(rings)
}
fn intersection(a: &Profile, b: &Profile) -> Result<Profile, String> {
    let mut result = vec![];
    for ar in a {
        for br in b {
            let (pos, neg, _) = pair(&ar.outer, &br.outer, BooleanOp::And)?;
            let mut p = from_rings(
                pos.into_iter()
                    .map(|r| (r, true))
                    .chain(neg.into_iter().map(|r| (r, false)))
                    .collect(),
            )?;
            for h in ar.holes.iter().chain(&br.holes) {
                p = difference(&p, h)?;
            }
            result.extend(p);
        }
    }
    Ok(result)
}
pub(super) fn subtract_profile(a: &Profile, b: &Profile) -> Result<Profile, String> {
    // Single-region cutter fast path: one `Not` difference per material region,
    // with only the region's own holes re-applied. This skips the general
    // hole-island fallback loop below (no O(H^2) hole re-subtraction) while
    // the AABB check inside `difference` still skips disjoint regions.
    if b.len() == 1 && b[0].holes.is_empty() {
        let cutter = &b[0].outer;
        let mut result = Vec::with_capacity(a.len());
        for ar in a {
            if let (Some(outer_ext), Some(cut_ext)) =
                (ar.outer.cached_bounds(), cutter.cached_bounds())
                && aabb_disjoint(outer_ext, cut_ext)
            {
                result.push(ar.clone());
                continue;
            }
            let (pos, neg, _) = pair(&ar.outer, cutter, BooleanOp::Not)?;
            let mut remaining = from_rings(
                pos.into_iter()
                    .map(|r| (r, true))
                    .chain(neg.into_iter().map(|r| (r, false)))
                    .collect(),
            )?;
            for h in &ar.holes {
                remaining = difference(&remaining, h)?;
            }
            result.extend(remaining);
        }
        return Ok(result);
    }
    let mut result = a.clone();
    for r in b {
        let previous = result;
        result = vec![];
        for ar in &previous {
            let (pos, neg, _) = pair(&ar.outer, &r.outer, BooleanOp::Not)?;
            let mut remaining = from_rings(
                pos.into_iter()
                    .map(|r| (r, true))
                    .chain(neg.into_iter().map(|r| (r, false)))
                    .collect(),
            )?;
            for h in &ar.holes {
                remaining = difference(&remaining, h)?;
            }
            result.extend(remaining);
        }
        for h in &r.holes {
            result.extend(intersection(
                &previous,
                &vec![Region {
                    outer: h.clone(),
                    holes: vec![],
                }],
            )?);
        }
    }
    Ok(result)
}
pub(super) fn check_cone_opening(
    cone: &Feature,
    opening: &Feature,
    low: f64,
    high: f64,
) -> Result<(), String> {
    let context = || {
        format!(
            "opening '{}' and conical seat '{}' at z={low}..{high}",
            opening.id, cone.id
        )
    };
    let (center, _, _) = cone.cone.ok_or("missing conical support")?;
    let (r0, r1) = (cone.radius_at(low), cone.radius_at(high));
    let max_circle = circle(center, r0.max(r1), &cone.id);
    let (overlap, _, relation) = pair(&max_circle, &opening.ring, BooleanOp::And)
        .map_err(|error| format!("{}: {error}", context()))?;
    if overlap.is_empty() || matches!(relation, BooleanResultInfo::Pline1InsidePline2) {
        return Ok(());
    }
    // A cutter wholly inside the smallest section is redundant throughout this band.
    if matches!(relation, BooleanResultInfo::Pline2InsidePline1)
        && contained(&circle(center, r0.min(r1), &cone.id), &opening.ring)
            .map_err(|error| format!("{}: {error}", context()))?
    {
        return Ok(());
    }
    Err(format!(
        "opening '{}' clips conical seat '{}' in z={low}..{high}",
        opening.id, cone.id
    ))
}

pub(super) fn check_contained_cone(
    p: &Profile,
    f: &Feature,
    low: f64,
    high: f64,
) -> Result<(), String> {
    let (center, _, _) = f.cone.ok_or("missing conical support")?;
    // Only this authored band intersects the current material profile.
    let (r0, r1) = (f.radius_at(low), f.radius_at(high));
    let max = circle(center, r0.max(r1), &f.id);
    let min = circle(center, r0.min(r1), &f.id);
    let mut overlaps_exterior = false;
    for r in p {
        let (overlap, _, info) = pair(&r.outer, &max, BooleanOp::And)?;
        overlaps_exterior |= !overlap.is_empty();
        if !matches!(info, BooleanResultInfo::Pline2InsidePline1) {
            continue;
        }
        let mut valid = true;
        for h in &r.holes {
            let (overlap, _, _) = pair(h, &max, BooleanOp::And)?;
            if overlap.is_empty() {
                continue;
            }
            // A coaxial authored bore at the cone's minimum radius is contained exactly,
            // including equality; do not infer that equality from a tolerant Boolean result.
            let coaxial_bore = h.sources().iter().all(|source| source.as_ref().is_some_and(|source| matches!(source,Source::Circle(source) if source.center == center && source.radius <= r0.min(r1))));
            if !coaxial_bore {
                let (_, _, contained) = pair(&min, h, BooleanOp::And)?;
                if !matches!(contained, BooleanResultInfo::Pline2InsidePline1) {
                    valid = false;
                }
            }
        }
        if valid && r.outer.winding_number(Vector2::new(center[0], center[1])) != 0 {
            return Ok(());
        }
    }
    if overlaps_exterior {
        Err("cone crosses a vertical wall or has unproved containment".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Vec2;
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
        polygon(&[
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ])
        .unwrap()
    }

    #[test]
    fn contour_validation_resolves_a_gap_between_native_and_default_epsilon() {
        let ring = line_ring([
            [0., 0.],
            [3., 0.],
            [3., 3.],
            [2., 3.],
            [2., 1.],
            [2. - 1e-7, 1.],
            [2. - 1e-7, 3.],
            [0., 3.],
        ])
        .unwrap();
        assert_eq!(ring.vertex_count(), 8);
        assert!((ring.area() - (9. - 2e-7)).abs() < 1e-13);
    }

    #[test]
    fn line_contours_collapse_only_sub_epsilon_segments() {
        let ring = line_ring([[0., 0.], [5e-11, 0.], [2., 0.], [2., 2.], [0., 2.]]).unwrap();
        assert_eq!(ring.vertex_count(), 4);
        assert!((ring.area() - 4.).abs() < POSITION_EPS);
        assert_eq!(ring.sources().len(), ring.vertex_count());
    }

    #[test]
    fn coincident_line_rings_may_partition_an_edge_differently() {
        let original = line_ring([[0., 0.], [4., 2.], [4., 4.], [0., 4.]]).unwrap();
        let split = line_ring([[0., 0.], [1., 0.5], [4., 2.], [4., 4.], [0., 4.]]).unwrap();
        let bent = line_ring([[0., 0.], [1., 0.5 + 1e-12], [4., 2.], [4., 4.], [0., 4.]]).unwrap();
        assert!(proven_coincident(&original, &split));
        assert!(!proven_coincident(&original, &bent));
        let (remaining, holes, _) = pair(&original, &split, BooleanOp::Not).unwrap();
        assert!(remaining.is_empty() && holes.is_empty());
    }

    #[test]
    fn alternate_arc_junction_order_uses_identical_intersection_bits() {
        let first = [0.3, 0.7];
        let second = [4.0, 3.0];
        let circle = |center, id: &str| {
            Source::Circle(CircleSource {
                id: id.into(),
                center,
                radius: 2.,
            })
        };
        let a = circle([0.9, 0.1], "a");
        let b = circle([2.8, 0.7], "b");
        for (left, right, near) in [
            (Source::Line(first, second), a.clone(), [2.088, 1.812]),
            (a, b, [1.32, 2.06]),
        ] {
            let solve = |left: Source, right: Source, near: [f64; 2]| match (left, right) {
                (Source::Line(a, b), Source::Circle(c))
                | (Source::Circle(c), Source::Line(a, b)) => {
                    line_circle(ordered_line(a, b), &c, near).unwrap()
                }
                (Source::Circle(a), Source::Circle(b)) => {
                    circle_intersection(&a, &b, near).unwrap()
                }
                _ => panic!("expected arc intersection"),
            };
            let point = solve(left.clone(), right.clone(), near);
            assert_eq!(
                point.map(f64::to_bits),
                solve(right, left, point.map(f64::next_up)).map(f64::to_bits),
            );
        }
    }

    #[test]
    fn pair_matches_across_disjoint_nested_and_sub_eps_gaps() {
        let a = rect(0., 0., 2., 2.);
        let b = rect(5., 5., 7., 7.);
        // Disjoint far apart: AABB fast path.
        let (pos, neg, info) = pair(&a, &b, BooleanOp::And).unwrap();
        assert!(pos.is_empty() && neg.is_empty());
        assert!(matches!(info, BooleanResultInfo::Disjoint));
        for op in [BooleanOp::Or, BooleanOp::Xor] {
            let (pos, neg, info) = pair(&a, &b, op).unwrap();
            assert_eq!(pos.len(), 2);
            assert!(neg.is_empty());
            assert!(matches!(info, BooleanResultInfo::Disjoint));
        }
        let (pos, neg, info) = pair(&a, &b, BooleanOp::Not).unwrap();
        assert_eq!(pos.len(), 1);
        assert!(neg.is_empty());
        assert!(matches!(info, BooleanResultInfo::Disjoint));
        assert!((pos[0].area() - a.area()).abs() < 1e-12);

        // Nested: full Boolean.
        let outer = rect(0., 0., 10., 10.);
        let inner = rect(2., 2., 4., 4.);
        let (pos, _, info) = pair(&outer, &inner, BooleanOp::And).unwrap();
        assert!(matches!(info, BooleanResultInfo::Pline2InsidePline1));
        assert_eq!(pos.len(), 1);
        assert!((pos[0].area() - 4.).abs() < 1e-9);
        let (pos, neg, info) = pair(&outer, &inner, BooleanOp::Not).unwrap();
        assert!(matches!(info, BooleanResultInfo::Pline2InsidePline1));
        assert_eq!(pos.len(), 1);
        assert_eq!(neg.len(), 1);

        // 1e-9 gap: inside the AABB epsilon, so Cavalier resolves it as disjoint.
        let near = rect(2. + 1e-9, 0., 4., 2.);
        let (pos, neg, info) = pair(&a, &near, BooleanOp::And).unwrap();
        assert!(pos.is_empty() && neg.is_empty());
        assert!(matches!(info, BooleanResultInfo::Disjoint));
    }

    #[test]
    fn direct_union_agrees_with_difference_on_nested_and_disjoint() {
        let outer = rect(0., 0., 10., 10.);
        let far = rect(20., 20., 22., 22.);
        let base = from_rings(vec![(outer.clone(), true)]).unwrap();

        // Disjoint cutter leaves the profile unchanged.
        let kept = difference(&base, &far).unwrap();
        assert_eq!(kept.len(), 1);
        assert!((kept[0].outer().area() - 100.).abs() < 1e-9);
        assert!(kept[0].holes().is_empty());

        // Strictly interior cutter becomes a hole.
        let inner = rect(2., 2., 4., 4.);
        let holed = difference(&base, &inner).unwrap();
        assert_eq!(holed.len(), 1);
        assert_eq!(holed[0].holes().len(), 1);
        assert!((holed[0].outer().area() - 100.).abs() < 1e-9);

        // Direct union onto empty and disjoint union add regions.
        let single = union(&vec![], &outer).unwrap();
        assert_eq!(single.len(), 1);
        let two = union(&base, &far).unwrap();
        assert_eq!(two.len(), 2);
        let area: f64 = two.iter().map(|r| r.outer().area()).sum();
        assert!((area - 104.).abs() < 1e-9);

        // Overlapping union merges exteriors without a frame ring.
        let bridge = rect(8., 4., 22., 21.);
        let merged = union(&two, &bridge).unwrap();
        assert_eq!(merged.len(), 1);
        let area: f64 = merged
            .iter()
            .map(|r| r.outer().area() - r.holes().iter().map(|h| h.area()).sum::<f64>())
            .sum();
        assert!((area - 328.).abs() < 1e-9);

        // Direct union_profile folds whole profiles without a frame ring.
        let halves = union_profile(&single, &two).unwrap();
        assert_eq!(halves.len(), 2);
        let holed = union(&holed, &inner).unwrap();
        assert_eq!(holed.len(), 1);
        assert!(holed[0].holes().is_empty());
        assert!((holed[0].outer().area() - 100.).abs() < 1e-9);
    }

    #[test]
    fn from_rings_rejects_touching_overlapping_and_nested_holes() {
        let outer = rect(0., 0., 20., 20.);
        let h1 = rect(2., 2., 4., 4.);
        // Shared edge with h1.
        let touching = rect(4., 2., 6., 4.);
        assert!(
            from_rings(vec![
                (outer.clone(), true),
                (h1.clone(), false),
                (touching, false),
            ])
            .is_err()
        );
        // Overlapping interiors.
        let overlap = rect(3., 3., 5., 5.);
        assert!(
            from_rings(vec![
                (outer.clone(), true),
                (h1.clone(), false),
                (overlap, false),
            ])
            .is_err()
        );
        // Hole nested inside h1.
        let nested = rect(2.5, 2.5, 3.5, 3.5);
        assert!(
            from_rings(vec![
                (outer.clone(), true),
                (h1.clone(), false),
                (nested, false),
            ])
            .is_err()
        );
        // Disjoint holes are fine.
        let h2 = rect(10., 10., 12., 12.);
        let ok = from_rings(vec![(outer, true), (h1, false), (h2, false)]).unwrap();
        assert_eq!(ok[0].holes().len(), 2);
    }

    #[test]
    fn from_normalized_region_rejects_sub_eps_near_touching() {
        let outer = vec![[0., 0.], [20., 0.], [20., 20.], [0., 20.]];
        let h1 = vec![[2., 2.], [4., 2.], [4., 4.], [2., 4.]];
        // Well-separated control.
        let far = vec![[10., 10.], [12., 10.], [12., 12.], [10., 12.]];
        assert!(from_normalized_region(&outer, &[h1.clone(), far]).is_ok());
        // 1e-9 gap resolves as disjoint (above the 1e-10 vertex budget).
        let near = vec![[4. + 1e-9, 2.], [6., 2.], [6., 4.], [4. + 1e-9, 4.]];
        assert!(from_normalized_region(&outer, &[h1.clone(), near]).is_ok());
        // 5e-11 gap is below the vertex budget: fail closed.
        let grazing = vec![[4. + 5e-11, 2.], [6., 2.], [6., 4.], [4. + 5e-11, 4.]];
        assert!(from_normalized_region(&outer, &[h1.clone(), grazing]).is_err());
        // Shared edge fails closed.
        let touching = vec![[4., 2.], [6., 2.], [6., 4.], [4., 4.]];
        assert!(from_normalized_region(&outer, &[h1.clone(), touching]).is_err());
        // Hole grazing the outer boundary fails closed.
        let edge_graze = vec![[2., 2.], [4., 2.], [4., 20. - 5e-11], [2., 20. - 5e-11]];
        assert!(from_normalized_region(&outer, &[edge_graze]).is_err());
    }
}
