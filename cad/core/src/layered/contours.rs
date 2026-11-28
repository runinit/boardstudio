use super::{Feature, Vec2, circle};
use cavalier_contours::{core::math::Vector2, polyline::*};
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CircleSource {
    pub(super) id: String,
    pub(super) center: [f64; 2],
    pub(super) radius: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Line([f64; 2], [f64; 2]),
    Circle(CircleSource),
}
// Native Cavalier geometry plus segment lineage; no second curve representation.
#[derive(Clone)]
pub(super) struct Ring {
    pub(super) pline: Polyline<f64>,
    pub(super) sources: Vec<Option<Source>>,
}
impl std::ops::Deref for Ring {
    type Target = Polyline<f64>;
    fn deref(&self) -> &Self::Target {
        &self.pline
    }
}
impl Ring {
    pub(super) fn new_closed() -> Self {
        Self {
            pline: Polyline::new_closed(),
            sources: vec![],
        }
    }
    pub(super) fn add(&mut self, x: f64, y: f64, bulge: f64) {
        self.pline.add(x, y, bulge);
        self.sources.push(None);
    }
    pub(super) fn invert_direction_mut(&mut self) {
        self.pline.invert_direction_mut();
        self.sources.reverse();
        if !self.sources.is_empty() {
            self.sources.rotate_left(1);
        }
    }
}
const POSITION_EPS: f64 = 1e-10;
/// AABB separation that proves Cavalier disjointness despite `f64` rounding and the
/// `POSITION_EPS` vertex budget. Pairs closer than this fall through to exact checks.
pub(super) const AABB_DISJOINT_EPS: f64 = POSITION_EPS * 100.0;
fn ring_bounds(r: &Ring) -> Option<[f64; 4]> {
    let b = r.extents()?;
    Some([b.min_x, b.min_y, b.max_x, b.max_y])
}
fn aabb_disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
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
fn canonical_line_junctions(ring: &mut Ring) -> Result<(), String> {
    for i in 0..ring.vertex_count() {
        let previous = (i + ring.vertex_count() - 1) % ring.vertex_count();
        if let (Some(Source::Line(a, b)), Some(Source::Line(c, d))) =
            (&ring.sources[previous], &ring.sources[i])
        {
            // Canonical endpoint/source order makes the same two authored lines evaluate identically.
            let order = |a: [f64; 2], b: [f64; 2]| {
                if a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).is_lt() {
                    (a, b)
                } else {
                    (b, a)
                }
            };
            let (a, b) = order(*a, *b);
            let (c, d) = order(*c, *d);
            let (a, b, c, d) = if a[0]
                .total_cmp(&c[0])
                .then(a[1].total_cmp(&c[1]))
                .then(b[0].total_cmp(&d[0]))
                .then(b[1].total_cmp(&d[1]))
                .is_lt()
            {
                (a, b, c, d)
            } else {
                (c, d, a, b)
            };
            let u = [b[0] - a[0], b[1] - a[1]];
            let v = [d[0] - c[0], d[1] - c[1]];
            let determinant = u[0] * v[1] - u[1] * v[0];
            // Collinear segments may share an endpoint away from the Boolean junction.
            if determinant == 0. {
                continue;
            }
            // A shared authored corner is already the exact intersection; preserve its bits.
            let shared = match (a == c || a == d, b == c || b == d) {
                (true, false) => Some(a),
                (false, true) => Some(b),
                _ => None,
            };
            let point = if let Some(shared) = shared {
                shared
            } else {
                let t = ((c[0] - a[0]) * v[1] - (c[1] - a[1]) * v[0]) / determinant;
                let mut point = [a[0] + t * u[0], a[1] + t * u[1]];
                for coordinate in 0..2 {
                    if u[coordinate] == 0. {
                        point[coordinate] = a[coordinate];
                    } else if v[coordinate] == 0. {
                        point[coordinate] = c[coordinate];
                    }
                }
                point
            };
            let old = ring.at(i);
            if !point.iter().all(|value| value.is_finite())
                || (point[0] - old.x).abs() > POSITION_EPS
                || (point[1] - old.y).abs() > POSITION_EPS
            {
                return Err(
                    "authored line intersection exceeds the 2D source residual budget".into(),
                );
            }
            ring.pline
                .set_vertex(i, PlineVertex::new(point[0], point[1], old.bulge));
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
            if same_vertices(&output.pline, &input.pline) {
                return Ok(input.clone());
            }
        }
        return Err("2D Boolean result has no provable unchanged input lineage".into());
    }
    let mut rebuilt = Polyline::new();
    let mut sources = vec![];
    for slice in output.subslices {
        let input = if slice.source_is_pline1 { a } else { b };
        let view = slice.view(&input.pline);
        for (i, vertex) in view.iter_vertexes().enumerate() {
            let source = if i + 1 == view.vertex_count() {
                None
            } else {
                let offset = if slice.view_data.inverted_direction {
                    slice.view_data.end_index_offset - i
                } else {
                    i
                };
                input.sources[(slice.view_data.start_index + offset) % input.vertex_count()].clone()
            };
            let count = rebuilt.vertex_count();
            rebuilt.add_or_replace_vertex(vertex, POSITION_EPS);
            if rebuilt.vertex_count() == count {
                if sources.last().is_some_and(Option::is_some) {
                    return Err("2D Boolean collapsed a sourced segment during stitching".into());
                }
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
    let mut ring = Ring {
        pline: output.pline,
        sources,
    };
    canonical_line_junctions(&mut ring)?;
    Ok(ring)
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
    if r.sources.len() != r.vertex_count() {
        return Err("contour is missing structural segment sources".into());
    }
    for (vertex, source) in r.iter_vertexes().zip(&r.sources) {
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
        || r.scan_for_self_intersect()
    {
        return Err("invalid or self-touching line/arc contour".into());
    }
    Ok(())
}
fn line_ring(points: impl IntoIterator<Item = [f64; 2]>) -> Result<Ring, String> {
    let mut r = Ring::new_closed();
    let mut count = 0;
    for [x, y] in points {
        r.add(x, y, 0.);
        count += 1;
    }
    if count < 3 {
        return Err("invalid or self-touching line/arc contour".into());
    }
    r.sources = r
        .iter_segments()
        .map(|(a, b)| Some(Source::Line([a.x, a.y], [b.x, b.y])))
        .collect();
    validate(&r)?;
    Ok(ccw(r))
}

pub(super) fn polygon(points: &[Vec2]) -> Result<Ring, String> {
    line_ring(points.iter().map(|p| [p.x, p.y]))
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
    let outer_box = ring_bounds(&outer_ring).ok_or("normalized case outer has no bounds")?;
    let hole_boxes: Vec<[f64; 4]> = hole_rings
        .iter()
        .map(ring_bounds)
        .collect::<Option<_>>()
        .ok_or("normalized case hole has no bounds")?;
    for (hole, hole_box) in hole_rings.iter().zip(&hole_boxes) {
        if aabb_disjoint(outer_box, *hole_box) {
            return Err("normalized case hole is not strictly inside its outer".into());
        }
        let (_, _, info) = pair(&outer_ring, hole, BooleanOp::And)?;
        if !matches!(info, BooleanResultInfo::Pline2InsidePline1) {
            return Err("normalized case hole is not strictly inside its outer".into());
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
        let Some(Some(Source::Circle(first))) = ring.sources.first() else {
            return None;
        };
        ring.sources.iter().all(|source| matches!(source,Some(Source::Circle(next)) if first.center==next.center && first.radius==next.radius)).then_some((first.center,first.radius))
    };
    if let (Some(a), Some(b)) = (circle(a), circle(b)) {
        return a == b;
    }
    a.vertex_count() == b.vertex_count()
        && (0..a.vertex_count()).any(|offset| {
            (0..a.vertex_count()).all(|i| {
                let p = a.at(i);
                let q = b.at((i + offset) % b.vertex_count());
                p.x == q.x && p.y == q.y && p.bulge == q.bulge
            })
        })
}
fn pair(
    a: &Ring,
    b: &Ring,
    op: BooleanOp,
) -> Result<(Vec<Ring>, Vec<Ring>, BooleanResultInfo), String> {
    if let (Some(ea), Some(eb)) = (ring_bounds(a), ring_bounds(b))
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
    let r: BooleanResult<Polyline<f64>> = a.pline.boolean_opt(
        &b.pline,
        op,
        &PlineBooleanOptions {
            pos_equal_eps: POSITION_EPS,
            collapsed_area_eps: None,
            ..Default::default()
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
pub(super) fn frame<'a>(rings: impl Iterator<Item = &'a Ring>) -> Result<Ring, String> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for r in rings {
        let b = r.extents().ok_or("empty bounds")?;
        lo[0] = lo[0].min(b.min_x);
        lo[1] = lo[1].min(b.min_y);
        hi[0] = hi[0].max(b.max_x);
        hi[1] = hi[1].max(b.max_y);
    }
    let m = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.);
    polygon(&[
        Vec2 {
            x: lo[0] - m,
            y: lo[1] - m,
        },
        Vec2 {
            x: hi[0] + m,
            y: lo[1] - m,
        },
        Vec2 {
            x: hi[0] + m,
            y: hi[1] + m,
        },
        Vec2 {
            x: lo[0] - m,
            y: hi[1] + m,
        },
    ])
}
fn complement(p: &Profile, frame: &Ring) -> Result<Profile, String> {
    if p.is_empty() {
        return Ok(vec![Region {
            outer: frame.clone(),
            holes: vec![],
        }]);
    }
    let mut rings = Vec::with_capacity(p.len() + 1);
    let mut has_frame = false;
    for r in p {
        // `proven_coincident` rejects vertex-count mismatches in O(1), so no AABB
        // pre-filter is needed before this exact frame-identity check.
        if proven_coincident(frame, &r.outer) {
            has_frame = true;
        } else {
            rings.push((r.outer.clone(), false));
        }
        for h in &r.holes {
            rings.push((h.clone(), true));
        }
    }
    if !has_frame {
        rings.push((frame.clone(), true));
    }
    from_rings(rings)
}
pub(super) fn difference(p: &Profile, cutter: &Ring) -> Result<Profile, String> {
    let cutter_extents = ring_bounds(cutter);
    let mut result = Vec::with_capacity(p.len());
    'regions: for r in p {
        if let (Some(outer_ext), Some(cut_ext)) = (ring_bounds(&r.outer), cutter_extents)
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
            .map(|h| (h.clone(), ring_bounds(h)))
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
                    let remaining = subtract_profile(&vec![r.clone()], &void, &r.outer)?;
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
                pending_extents = ring_bounds(&pending);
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
pub(super) fn union(p: &Profile, add: &Ring, frame: &Ring) -> Result<Profile, String> {
    if p.is_empty() {
        return Ok(vec![Region {
            outer: ccw(add.clone()),
            holes: vec![],
        }]);
    }
    complement(&difference(&complement(p, frame)?, add)?, frame)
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
pub(super) fn subtract_profile(a: &Profile, b: &Profile, _frame: &Ring) -> Result<Profile, String> {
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
pub(super) fn check_contained_cone(
    p: &Profile,
    f: &Feature,
    low: f64,
    high: f64,
) -> Result<(), String> {
    let (center, r0, r1) = f.cone.unwrap();
    // Only this authored band intersects the current material profile.
    let radius = |z| r0 + (r1 - r0) * (z - f.low) / (f.high - f.low);
    let (r0, r1) = (radius(low), radius(high));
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
            let coaxial_bore = h.sources.iter().all(|source| source.as_ref().is_some_and(|source| matches!(source,Source::Circle(source) if source.center == center && source.radius <= r0.min(r1))));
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
    fn difference_union_complement_agree_on_nested_and_disjoint() {
        let outer = rect(0., 0., 10., 10.);
        let far = rect(20., 20., 22., 22.);
        let frame_ring = frame([&outer, &far].into_iter()).unwrap();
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

        // Union onto empty and disjoint union add regions.
        let single = union(&vec![], &outer, &frame_ring).unwrap();
        assert_eq!(single.len(), 1);
        let two = union(&base, &far, &frame_ring).unwrap();
        assert_eq!(two.len(), 2);
        let area: f64 = two.iter().map(|r| r.outer().area()).sum();
        assert!((area - 104.).abs() < 1e-9);

        // Double complement restores the profile; complement of the frame is empty.
        let inverted = complement(&base, &frame_ring).unwrap();
        let restored = complement(&inverted, &frame_ring).unwrap();
        assert_eq!(restored.len(), 1);
        assert!((restored[0].outer().area() - 100.).abs() < 1e-6);
        let framed = from_rings(vec![(frame_ring.clone(), true)]).unwrap();
        assert!(complement(&framed, &frame_ring).unwrap().is_empty());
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
