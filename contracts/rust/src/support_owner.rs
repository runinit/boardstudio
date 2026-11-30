use num_rational::BigRational;
use num_traits::{One, Zero};
use std::cell::OnceCell;
use std::cmp::Ordering;

type Rat = BigRational;

struct Pt {
    input_xy: Option<[f64; 2]>,
    exact: OnceCell<(Rat, Rat)>,
}

impl Pt {
    fn from_finite(input_xy: [f64; 2]) -> Self {
        Self {
            input_xy: Some(input_xy),
            exact: OnceCell::new(),
        }
    }

    fn from_exact(x: Rat, y: Rat) -> Self {
        Self {
            input_xy: None,
            exact: OnceCell::from((x, y)),
        }
    }

    fn rat(&self) -> &(Rat, Rat) {
        self.exact.get_or_init(|| {
            // Input points are validated before construction; constructed points
            // already carry their exact coordinates.
            let Some([x, y]) = self.input_xy else {
                unreachable!("constructed points have exact coordinates")
            };
            match (Rat::from_float(x), Rat::from_float(y)) {
                (Some(x), Some(y)) => (x, y),
                _ => unreachable!("validated input coordinates are finite"),
            }
        })
    }

    fn sub(&self, b: &Pt) -> Pt {
        let (x, y) = self.rat();
        let (bx, by) = b.rat();
        Pt::from_exact(x - bx, y - by)
    }

    fn add_scaled(&self, v: &Pt, t: &Rat) -> Pt {
        let (x, y) = self.rat();
        let (vx, vy) = v.rat();
        Pt::from_exact(x + vx * t, y + vy * t)
    }
}

fn cross(a: &Pt, b: &Pt) -> Rat {
    let (ax, ay) = a.rat();
    let (bx, by) = b.rat();
    ax * by - ay * bx
}

fn orient(a: &Pt, b: &Pt, c: &Pt) -> Rat {
    cross(&b.sub(a), &c.sub(a))
}

fn dot(a: &Pt, b: &Pt) -> Rat {
    let (ax, ay) = a.rat();
    let (bx, by) = b.rat();
    ax * bx + ay * by
}

// Original f64 coordinates are exact dyadic values. Use the computed sign
// only when the determinant exceeds both its roundoff bound and underflow.
fn orient_sign_fast(a: &Pt, b: &Pt, c: &Pt) -> Option<Ordering> {
    let [ax, ay] = a.input_xy?;
    let [bx, by] = b.input_xy?;
    let [cx, cy] = c.input_xy?;
    // Exact axis-aligned fast check: orthogonal vertices never allocate BigRational.
    if (ax == bx && bx == cx) || (ay == by && by == cy) {
        return Some(Ordering::Equal);
    }
    let left = (bx - ax) * (cy - ay);
    let right = (by - ay) * (cx - ax);
    let det = left - right;
    let err = 4.0 * f64::EPSILON * (left.abs() + right.abs());
    (det.is_finite() && err.is_finite() && det.abs() > err && det.abs() > f64::MIN_POSITIVE * 16.0)
        .then(|| det.total_cmp(&0.0))
}

// Error-bounded f64 dot-product sign filter for adjacent collinear checks.
// Returns None when rounding or underflow could flip the sign.
fn dot_sign_fast(prev: [f64; 2], here: [f64; 2], next: [f64; 2]) -> Option<Ordering> {
    let dx1 = prev[0] - here[0];
    let dy1 = prev[1] - here[1];
    let dx2 = next[0] - here[0];
    let dy2 = next[1] - here[1];
    let p1 = dx1 * dx2;
    let p2 = dy1 * dy2;
    let dot = p1 + p2;
    let err = 4.0 * f64::EPSILON * (p1.abs() + p2.abs());
    (dot.is_finite() && err.is_finite() && dot.abs() > err && dot.abs() > f64::MIN_POSITIVE * 16.0)
        .then(|| dot.total_cmp(&0.0))
}

fn orient_sign(a: &Pt, b: &Pt, c: &Pt) -> Ordering {
    orient_sign_fast(a, b, c).unwrap_or_else(|| orient(a, b, c).cmp(&Rat::zero()))
}

fn half() -> Rat {
    Rat::new(1.into(), 2.into())
}
// Exact rational twice-area: orientation must be decided without rounding.
fn area2(p: &[Pt]) -> Rat {
    let mut s = Rat::zero();
    for i in 0..p.len() {
        s += cross(&p[i], &p[(i + 1) % p.len()]);
    }
    s
}
// Winding only needs the sign. Retain exact area for the area-producing paths.
fn area2_sign(points: &[Pt]) -> Ordering {
    fn fast(points: &[Pt]) -> Option<Ordering> {
        let mut sum = 0.0;
        let mut magnitude = 0.0;
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            let [ax, ay] = a.input_xy?;
            let [bx, by] = b.input_xy?;
            let left = ax * by;
            let right = ay * bx;
            sum += left - right;
            magnitude += left.abs() + right.abs();
        }
        let n = points.len() as f64;
        let error = (2.0 * n * f64::EPSILON) * magnitude;
        // The absolute floor also covers accumulated underflow across the ring.
        (sum.is_finite()
            && error.is_finite()
            && sum.abs() > error
            && sum.abs() > n * (16.0 * f64::MIN_POSITIVE))
            .then(|| sum.total_cmp(&0.0))
    }
    fast(points).unwrap_or_else(|| area2(points).cmp(&Rat::zero()))
}

fn between(a: &Rat, b: &Rat, x: &Rat) -> bool {
    a.min(b) <= x && x <= a.max(b)
}

fn on_segment(a: &Pt, b: &Pt, p: &Pt) -> bool {
    let within_bounds = if let (Some([ax, ay]), Some([bx, by]), Some([px, py])) =
        (a.input_xy, b.input_xy, p.input_xy)
    {
        ax.min(bx) <= px && px <= ax.max(bx) && ay.min(by) <= py && py <= ay.max(by)
    } else {
        let (ax, ay) = a.rat();
        let (bx, by) = b.rat();
        let (px, py) = p.rat();
        between(ax, bx, px) && between(ay, by, py)
    };
    within_bounds && orient_sign(a, b, p) == Ordering::Equal
}

#[derive(Clone, Copy)]
struct EdgeBox {
    idx: usize,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl EdgeBox {
    fn new(idx: usize, [ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> Self {
        Self {
            idx,
            min_x: ax.min(bx),
            min_y: ay.min(by),
            max_x: ax.max(bx),
            max_y: ay.max(by),
        }
    }

    fn overlaps_y(self, other: Self) -> bool {
        self.min_y <= other.max_y && other.min_y <= self.max_y
    }
}

struct Ring {
    points: Vec<Pt>,
    edges: Vec<EdgeBox>,
    bounds: EdgeBox,
}

impl Ring {
    fn edge(&self, i: usize) -> (&Pt, &Pt) {
        (&self.points[i], &self.points[(i + 1) % self.points.len()])
    }
}

// Each direction visits pairs whose later start falls within the earlier X interval.
// Assign equal starts to the first direction only. Box ordering and inclusive
// overlap are exact for finite f64s, including signed zeros and touching edges.
fn cross_ring_candidates<'a>(
    a: &'a [EdgeBox],
    b: &'a [EdgeBox],
) -> impl Iterator<Item = (usize, usize)> + 'a {
    fn from_earlier<'a>(
        earlier: &'a [EdgeBox],
        later: &'a [EdgeBox],
        skip_equal: bool,
    ) -> impl Iterator<Item = (usize, usize)> + 'a {
        earlier.iter().flat_map(move |a| {
            let start =
                later.partition_point(|b| b.min_x < a.min_x || (skip_equal && b.min_x == a.min_x));
            later[start..]
                .iter()
                .take_while(move |b| b.min_x <= a.max_x)
                .filter(move |b| a.overlaps_y(**b))
                .map(move |b| (a.idx, b.idx))
        })
    }
    from_earlier(a, b, false).chain(from_earlier(b, a, true).map(|(j, i)| (i, j)))
}

// The caller already established inclusive overlap on both axes. Within these
// boxes, collinear segments touch and the straddling test includes endpoint hits.
fn segments_touch((a, b): (&Pt, &Pt), (c, d): (&Pt, &Pt)) -> bool {
    let straddles = |a, b, c, d| {
        let first = orient_sign(a, b, c);
        let second = orient_sign(a, b, d);
        first != second || first == Ordering::Equal
    };
    straddles(a, b, c, d) && straddles(c, d, a, b)
}

fn segment_hits(a: &Pt, b: &Pt, c: &Pt, d: &Pt) -> Vec<(Rat, Rat)> {
    let r = b.sub(a);
    let s = d.sub(c);
    let denom = cross(&r, &s);
    let q = c.sub(a);
    if denom.is_zero() {
        if !cross(&q, &r).is_zero() {
            return Vec::new();
        }
        // Collinear contact is valid input. Split both segments at the exact
        // endpoints of their overlap; integration handles coincident spans.
        let (ax, ay) = a.rat();
        let (bx, by) = b.rat();
        let (cx, cy) = c.rat();
        let (dx, dy) = d.rat();
        let (rx, ry) = r.rat();
        let (sx, sy) = s.rat();
        let (a0, a1, c0, c1, ad, cd) = if !rx.is_zero() {
            (ax, bx, cx, dx, rx, sx)
        } else {
            (ay, by, cy, dy, ry, sy)
        };
        let lo = a0.min(a1).max(c0.min(c1)).clone();
        let hi = a0.max(a1).min(c0.max(c1)).clone();
        if lo > hi {
            return Vec::new();
        }
        let coordinates = if lo == hi { vec![lo] } else { vec![lo, hi] };
        let mut out = Vec::with_capacity(coordinates.len());
        for coordinate in coordinates {
            let t = (&coordinate - a0) / ad;
            let u = (&coordinate - c0) / cd;
            out.push((t, u));
        }
        return out;
    }
    let t = &cross(&q, &s) / &denom;
    let u = &cross(&q, &r) / &denom;
    if t >= Rat::zero() && t <= Rat::one() && u >= Rat::zero() && u <= Rat::one() {
        vec![(t, u)]
    } else {
        Vec::new()
    }
}
fn validate_poly(p: &[[f64; 2]]) -> Result<Ring, String> {
    if let Some(point) = p.iter().find(|point| point.iter().any(|x| !x.is_finite())) {
        return Err(format!("nonfinite coordinate at {point:?}"));
    }
    // Preserve the original caller slice for diagnostics; normalize only this
    // local measurement copy. Core's retained CAD baseline accepts exact
    // adjacent and one closing duplicate for the measured fixtures.
    let mut normalized: Vec<[f64; 2]> = Vec::with_capacity(p.len());
    for point in p.iter().copied() {
        if normalized.last().is_none_or(|last| *last != point) {
            normalized.push(point);
        }
    }
    if normalized.len() > 1 && normalized.first() == normalized.last() {
        normalized.pop();
    }
    if normalized.len() < 3 {
        return Err(
            "ring has fewer than three vertices after exact duplicate normalization".into(),
        );
    }
    let mut points: Vec<_> = normalized.iter().copied().map(Pt::from_finite).collect();
    match area2_sign(&points) {
        Ordering::Equal => return Err("zero-area ring".into()),
        Ordering::Less => {
            normalized.reverse();
            points.reverse();
        }
        Ordering::Greater => {}
    }

    // Adjacent edges may be collinear when they continue straight through a
    // vertex. Reject only a reversal, where the adjacent segments overlap.
    let n = points.len();
    for i in 0..n {
        let prev = &points[(i + n - 1) % n];
        let here = &points[i];
        let next = &points[(i + 1) % n];
        if orient_sign(prev, here, next) == Ordering::Equal {
            let fast = match (prev.input_xy, here.input_xy, next.input_xy) {
                (Some(p), Some(h), Some(q)) => dot_sign_fast(p, h, q),
                _ => None,
            };
            let is_backtrack = match fast {
                Some(ordering) => ordering == Ordering::Greater,
                None => dot(&prev.sub(here), &next.sub(here)) > Rat::zero(),
            };
            if is_backtrack {
                return Err(format!(
                    "adjacent collinear backtracking unsupported at {:?}",
                    here.input_xy
                ));
            }
        }
    }
    let mut bounds = EdgeBox::new(0, normalized[0], normalized[0]);
    let mut edges: Vec<_> = normalized
        .iter()
        .zip(normalized.iter().cycle().skip(1))
        .enumerate()
        .map(|(i, (&a, &b))| {
            let edge = EdgeBox::new(i, a, b);
            bounds.min_x = bounds.min_x.min(edge.min_x);
            bounds.min_y = bounds.min_y.min(edge.min_y);
            bounds.max_x = bounds.max_x.max(edge.max_x);
            bounds.max_y = bounds.max_y.max(edge.max_y);
            edge
        })
        .collect();
    edges.sort_unstable_by(|a, b| a.min_x.total_cmp(&b.min_x));
    let ring = Ring {
        points,
        edges,
        bounds,
    };

    // Preserve the original edge-order diagnostic if more than one pair intersects.
    let mut first_contact = None;
    for (pos, a) in ring.edges.iter().enumerate() {
        for b in ring.edges[pos + 1..]
            .iter()
            .take_while(|b| b.min_x <= a.max_x)
        {
            let (i, j) = (a.idx.min(b.idx), a.idx.max(b.idx));
            if j == i + 1 || (i == 0 && j == n - 1) || !a.overlaps_y(*b) {
                continue;
            }
            if first_contact.is_none_or(|first| (i, j) < first)
                && segments_touch(ring.edge(i), ring.edge(j))
            {
                first_contact = Some((i, j));
            }
        }
    }
    if let Some((i, j)) = first_contact {
        let (a, b) = ring.edge(i);
        let (c, d) = ring.edge(j);
        return Err(format!(
            "self-intersecting/touching ring unsupported on edges {:?} to {:?} and {:?} to {:?}",
            a.input_xy, b.input_xy, c.input_xy, d.input_xy
        ));
    }
    Ok(ring)
}
/// X-sweep self-intersection predicate reusing `validate_poly`'s exact
/// machinery (`OnceCell<Rat>` + `orient_sign_fast` + `dot_sign_fast`).
///
/// Normalization and collinear-touching semantics match
/// `support_polygon_has_self_intersection`: exact consecutive duplicates and
/// one closing duplicate are ignored, non-finite points fail closed as
/// `true`, fewer than three distinct vertices return `false`, and any
/// adjacent reversal or non-adjacent touch/crossing returns `true`.
/// Zero-area alone never decides: a simple ring always has nonzero area,
/// so every degenerate case is caught by the reversal/sweep checks below.
pub(crate) fn ring_has_self_intersection(ring: &[[f64; 2]]) -> bool {
    for point in ring.iter() {
        if point.iter().any(|x| !x.is_finite()) {
            return true;
        }
    }
    let mut normalized: Vec<[f64; 2]> = Vec::with_capacity(ring.len());
    for point in ring.iter().copied() {
        if normalized.last().is_none_or(|last| *last != point) {
            normalized.push(point);
        }
    }
    if normalized.len() > 1 && normalized.first() == normalized.last() {
        normalized.pop();
    }
    let n = normalized.len();
    if n < 3 {
        return false;
    }
    let points: Vec<_> = normalized.iter().copied().map(Pt::from_finite).collect();
    for i in 0..n {
        let prev = &points[(i + n - 1) % n];
        let here = &points[i];
        let next = &points[(i + 1) % n];
        if orient_sign(prev, here, next) == Ordering::Equal {
            let fast = match (prev.input_xy, here.input_xy, next.input_xy) {
                (Some(p), Some(h), Some(q)) => dot_sign_fast(p, h, q),
                _ => None,
            };
            let is_backtrack = match fast {
                Some(ordering) => ordering == Ordering::Greater,
                None => dot(&prev.sub(here), &next.sub(here)) > Rat::zero(),
            };
            if is_backtrack {
                return true;
            }
        }
    }
    let mut edges: Vec<_> = normalized
        .iter()
        .zip(normalized.iter().cycle().skip(1))
        .enumerate()
        .map(|(i, (&a, &b))| EdgeBox::new(i, a, b))
        .collect();
    edges.sort_unstable_by(|a, b| a.min_x.total_cmp(&b.min_x));
    let ring_ref = Ring {
        points,
        edges,
        bounds: EdgeBox::new(0, normalized[0], normalized[0]),
    };
    for (pos, a) in ring_ref.edges.iter().enumerate() {
        for b in ring_ref.edges[pos + 1..]
            .iter()
            .take_while(|b| b.min_x <= a.max_x)
        {
            let (i, j) = (a.idx.min(b.idx), a.idx.max(b.idx));
            if j == i + 1 || (i == 0 && j == n - 1) || !a.overlaps_y(*b) {
                continue;
            }
            if segments_touch(ring_ref.edge(i), ring_ref.edge(j)) {
                return true;
            }
        }
    }
    false
}
/// Validate one operand in unit tests without measuring area.
#[cfg(test)]
fn validate_simple_ring(vertices: &[[f64; 2]]) -> Result<(), String> {
    validate_poly(vertices).map(|_| ())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Location {
    Inside,
    Outside,
    Boundary { same_direction: bool },
}
fn locate(p: &Pt, ring: &Ring, reference_edge: Option<(&Pt, &Pt)>) -> Location {
    let EdgeBox {
        min_x,
        min_y,
        max_x,
        max_y,
        ..
    } = ring.bounds;
    if let Some([px, py]) = p.input_xy
        && (px < min_x || px > max_x || py < min_y || py > max_y)
    {
        return Location::Outside;
    }
    let mut result = false;
    for i in 0..ring.points.len() {
        let (a, b) = ring.edge(i);
        if on_segment(a, b, p) {
            let same_direction =
                reference_edge.is_some_and(|(c, d)| dot(&b.sub(a), &d.sub(c)) > Rat::zero());
            return Location::Boundary { same_direction };
        }
        let (up, down) = if let (Some([_, ay]), Some([_, by]), Some([_, py])) =
            (a.input_xy, b.input_xy, p.input_xy)
        {
            (ay <= py && py < by, by <= py && py < ay)
        } else {
            let (_, ay) = a.rat();
            let (_, by) = b.rat();
            let (_, py) = p.rat();
            (ay <= py && py < by, by <= py && py < ay)
        };
        if (up || down)
            && orient_sign(a, b, p)
                == if up {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
        {
            result = !result;
        }
    }
    if result {
        Location::Inside
    } else {
        Location::Outside
    }
}
fn add_breaks(a: &Ring, b: &Ring, ba: &mut [Vec<Rat>], bb: &mut [Vec<Rat>]) -> bool {
    let mut any_hit = false;
    for (i, j) in cross_ring_candidates(&a.edges, &b.edges) {
        let (p, q) = a.edge(i);
        let (r, s) = b.edge(j);
        if segments_touch((p, q), (r, s)) {
            for (t, u) in segment_hits(p, q, r, s) {
                any_hit = true;
                ba[i].push(t);
                bb[j].push(u);
            }
        }
    }
    any_hit
}
fn integrate(
    poly: &Ring,
    other: &Ring,
    breaks: &mut [Vec<Rat>],
    keep_outside: bool,
    subject_boundary: bool,
) -> Rat {
    let mut sum = Rat::zero();
    for (i, ts) in breaks.iter_mut().enumerate() {
        let (a, b) = poly.edge(i);
        let v = b.sub(a);
        ts.sort();
        ts.dedup();
        for w in ts.windows(2) {
            if w[0] == w[1] {
                continue;
            }
            let p = a.add_scaled(&v, &w[0]);
            let q = a.add_scaled(&v, &w[1]);
            let (px, py) = p.rat();
            let (qx, qy) = q.rat();
            let mid = Pt::from_exact((px + qx) * half(), (py + qy) * half());
            let location = locate(&mid, other, Some((&p, &q)));
            let include = match location {
                Location::Outside => keep_outside,
                Location::Inside => !keep_outside,
                Location::Boundary { same_direction } if subject_boundary => !same_direction,
                // Coincident clip boundary is not subtracted: either it is
                // the shared edge of two interiors (cancelled) or clip lies
                // outside subject (no clip contribution to the difference).
                Location::Boundary { .. } => false,
            };
            if include {
                sum += cross(&p, &q);
            }
        }
    }
    sum
}
/// Exact area of `subject \ clip` for two simple, finite rings.
/// Fails closed for self intersections/touches and adjacent backtracking. Valid
/// cross-ring tangencies and coincident collinear boundary spans are supported.
fn difference_area(subject: &[[f64; 2]], clip: &[[f64; 2]]) -> Result<Rat, String> {
    let a = validate_poly(subject).map_err(|e| format!("support ring: {e}"))?;
    let b = validate_poly(clip).map_err(|e| format!("exterior ring: {e}"))?;
    difference_area_validated(&a, &b)
}

fn difference_area_validated(a: &Ring, b: &Ring) -> Result<Rat, String> {
    if a.bounds.max_x < b.bounds.min_x
        || b.bounds.max_x < a.bounds.min_x
        || !a.bounds.overlaps_y(b.bounds)
    {
        return Ok(area2(&a.points) * half());
    }
    let mut ba = vec![vec![Rat::zero(), Rat::one()]; a.points.len()];
    let mut bb = vec![vec![Rat::zero(), Rat::one()]; b.points.len()];
    if !add_breaks(a, b, &mut ba, &mut bb) {
        // Simple rings whose boundaries never touch or cross are either nested or disjoint.
        if locate(&a.points[0], b, None) == Location::Inside {
            return Ok(Rat::zero());
        }
        if locate(&b.points[0], a, None) == Location::Inside {
            return Ok((area2(&a.points) - area2(&b.points)) * half());
        }
        return Ok(area2(&a.points) * half());
    }
    let a_sum = integrate(a, b, &mut ba, true, true);
    let b_sum = integrate(b, a, &mut bb, false, false);
    let result = (a_sum.clone() - b_sum.clone()) * half();
    if result < Rat::zero() {
        return Err(format!(
            "negative difference area: support boundary sum={a_sum}, exterior boundary sum={b_sum}"
        ));
    }
    Ok(result)
}

pub(super) fn outside_area_below_owner_cutoff(
    support: &[[f64; 2]],
    exterior: &[[f64; 2]],
) -> Result<bool, String> {
    let area = difference_area(support, exterior)?;
    let cutoff = Rat::from_float(1e-8).ok_or("owner area cutoff is not finite")?;
    Ok(area < cutoff)
}

fn rings_intersect(a: &Ring, b: &Ring) -> bool {
    cross_ring_candidates(&a.edges, &b.edges).any(|(i, j)| segments_touch(a.edge(i), b.edge(j)))
}

fn input_vertices(ring: &[Pt]) -> Result<Vec<[f64; 2]>, String> {
    ring.iter()
        .map(|point| {
            point
                .input_xy
                .ok_or_else(|| "normalized case profile ring lost an input vertex".into())
        })
        .collect()
}

/// Prepared-case profile validation and winding normalization. Ring predicates
/// and containment use the exact represented-f64 arithmetic above.
pub(super) fn normalize_case_profile_region(
    exterior: &[[f64; 2]],
    holes: &[Vec<[f64; 2]>],
) -> Result<super::NormalizedProfileRegion, String> {
    let exterior = validate_poly(exterior).map_err(|error| format!("exterior: {error}"))?;
    let mut validated_holes = Vec::with_capacity(holes.len());
    let hole_validation = holes.iter().enumerate().try_for_each(|(index, source)| {
        let mut hole = validate_poly(source).map_err(|error| format!("hole {index}: {error}"))?;
        if rings_intersect(&exterior, &hole) {
            return Err(format!("hole {index} intersects or touches the exterior"));
        }
        if locate(&hole.points[0], &exterior, None) != Location::Inside {
            return Err(format!("hole {index} must be strictly inside the exterior"));
        }
        hole.bounds.idx = index;
        validated_holes.push(hole);
        Ok(())
    });

    let mut bounds: Vec<_> = validated_holes.iter().map(|hole| hole.bounds).collect();
    bounds.sort_unstable_by(|a, b| a.min_x.total_cmp(&b.min_x));
    // The sweep uses spatial order. Report the first failing pair in input order,
    // before any later hole that failed its individual validation.
    let mut first_error = None;
    for (pos, a) in bounds.iter().enumerate() {
        for b in bounds[pos + 1..].iter().take_while(|b| b.min_x <= a.max_x) {
            let order = (a.idx.max(b.idx), a.idx.min(b.idx));
            if !a.overlaps_y(*b) || first_error.is_some_and(|(first, _)| order >= first) {
                continue;
            }
            let (a, b) = (&validated_holes[a.idx], &validated_holes[b.idx]);
            if rings_intersect(a, b) {
                first_error = Some((order, "case profile holes intersect or touch"));
            } else if locate(&a.points[0], b, None) == Location::Inside
                || locate(&b.points[0], a, None) == Location::Inside
            {
                first_error = Some((order, "case profile holes must not be nested"));
            }
        }
    }
    if let Some((_, error)) = first_error {
        return Err(error.into());
    }
    hole_validation?;

    let exterior = input_vertices(&exterior.points)?;
    let holes = validated_holes
        .into_iter()
        .map(|mut hole| {
            hole.points.reverse();
            input_vertices(&hole.points)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((exterior, holes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brute_force_region(
        exterior: &[[f64; 2]],
        holes: &[Vec<[f64; 2]>],
    ) -> Option<super::super::NormalizedProfileRegion> {
        fn edges(points: &[Pt]) -> impl Iterator<Item = (&Pt, &Pt)> {
            points.iter().zip(points.iter().cycle().skip(1))
        }

        fn hit((a, b): (&Pt, &Pt), (c, d): (&Pt, &Pt)) -> bool {
            let (ax, ay) = a.rat();
            let (bx, by) = b.rat();
            let (cx, cy) = c.rat();
            let (dx, dy) = d.rat();
            if ax.max(bx) < cx.min(dx)
                || cx.max(dx) < ax.min(bx)
                || ay.max(by) < cy.min(dy)
                || cy.max(dy) < ay.min(by)
            {
                return false;
            }
            !segment_hits(a, b, c, d).is_empty()
        }

        fn ring(source: &[[f64; 2]]) -> Option<Vec<Pt>> {
            if source.iter().flatten().any(|v| !v.is_finite()) {
                return None;
            }
            let mut vertices = source.to_vec();
            vertices.dedup();
            if vertices.first() == vertices.last() {
                vertices.pop();
            }
            if vertices.len() < 3 {
                return None;
            }
            let mut points: Vec<_> = vertices.into_iter().map(Pt::from_finite).collect();
            match area2(&points).cmp(&Rat::zero()) {
                Ordering::Equal => return None,
                Ordering::Less => points.reverse(),
                Ordering::Greater => {}
            }
            let n = points.len();
            for (i, (a, b)) in edges(&points).enumerate() {
                let prev = &points[(i + n - 1) % n];
                if orient(prev, a, b).is_zero() && dot(&prev.sub(a), &b.sub(a)) > Rat::zero() {
                    return None;
                }
                for (j, other) in edges(&points).enumerate().skip(i + 2) {
                    if (i != 0 || j != n - 1) && hit((a, b), other) {
                        return None;
                    }
                }
            }
            Some(points)
        }

        fn strictly_inside(p: &Pt, points: &[Pt]) -> bool {
            let (_, py) = p.rat();
            edges(points).fold(false, |inside, (a, b)| {
                let (_, ay) = a.rat();
                let (_, by) = b.rat();
                inside
                    ^ ((ay <= py && py < by && orient(a, b, p) > Rat::zero())
                        || (by <= py && py < ay && orient(a, b, p) < Rat::zero()))
            })
        }

        fn intersects(a: &[Pt], b: &[Pt]) -> bool {
            edges(a).any(|edge| edges(b).any(|other| hit(edge, other)))
        }

        let exterior = ring(exterior)?;
        let mut accepted: Vec<Vec<Pt>> = Vec::new();
        for source in holes {
            let hole = ring(source)?;
            if intersects(&exterior, &hole) || !strictly_inside(&hole[0], &exterior) {
                return None;
            }
            for other in &accepted {
                if intersects(other, &hole)
                    || strictly_inside(&hole[0], other)
                    || strictly_inside(&other[0], &hole)
                {
                    return None;
                }
            }
            accepted.push(hole);
        }
        Some((
            input_vertices(&exterior).unwrap(),
            accepted
                .into_iter()
                .map(|mut hole| {
                    hole.reverse();
                    input_vertices(&hole).unwrap()
                })
                .collect(),
        ))
    }

    #[test]
    fn swept_profile_normalization_matches_brute_force_rational_oracle() {
        let rect = |x, y, w, h| vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let plate = rect(0., 0., 41., 33.);
        let grid = (0..8)
            .flat_map(|row| {
                (0..10).map(move |col| rect(1. + 4. * col as f64, 1. + 4. * row as f64, 2., 2.))
            })
            .collect();
        let cases = [
            ("80-hole plate", plate.clone(), grid, true),
            (
                "touching AABBs, separated triangles",
                plate.clone(),
                vec![
                    vec![[2., 2.], [4., 2.], [2., 4.]],
                    vec![[4., 4.], [6., 4.], [4., 6.]],
                ],
                true,
            ),
            (
                "single-vertex hole contact",
                plate.clone(),
                vec![rect(2., 2., 2., 2.), rect(4., 4., 2., 2.)],
                false,
            ),
            (
                "hole vertex touches exterior",
                plate.clone(),
                vec![vec![[0., 0.], [3., 1.], [1., 3.]]],
                false,
            ),
            (
                "nested holes",
                plate.clone(),
                vec![rect(2., 2., 6., 6.), rect(4., 4., 1., 1.)],
                false,
            ),
            (
                "collinear backtracking",
                vec![[0., 0.], [4., 0.], [2., 0.], [4., 4.], [0., 4.]],
                vec![],
                false,
            ),
            (
                "self-crossing with nonzero area",
                vec![[0., 0.], [4., 4.], [0., 3.], [3., 0.]],
                vec![],
                false,
            ),
            (
                "overflow-sized area",
                rect(-1e200, -1e200, 2e200, 2e200),
                vec![rect(-1., -1., 2., 2.)],
                true,
            ),
            (
                "underflow-sized area",
                rect(0., 0., 1e-200, 1e-200),
                vec![rect(1e-201, 1e-201, 2e-201, 2e-201)],
                true,
            ),
            (
                "translated 1e-8 sliver",
                rect(1e6, 1e6, 1e-8, 1.).into_iter().rev().collect(),
                vec![],
                true,
            ),
            (
                "1025 vertices",
                regular_test_ring(1025),
                vec![rect(-0.1, -0.1, 0.2, 0.2)],
                true,
            ),
        ];
        for (label, exterior, holes, valid) in cases {
            let expected = brute_force_region(&exterior, &holes);
            assert_eq!(expected.is_some(), valid, "{label}");
            let actual = normalize_case_profile_region(&exterior, &holes);
            assert_eq!(actual.ok(), expected, "{label}");
        }
    }

    #[test]
    fn orientation_filter_matches_exact_sign_near_cancellation_and_at_extreme_scales() {
        let mut state = 42_u64;
        let mut sample = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 11) as f64) * 2f64.powi(-53) - 0.5
        };
        for scale in [1e-300, 1e-150, 1e-8, 1.0, 1e150, 1e200] {
            for _ in 0..48 {
                let [ax, ay, bx, by, t, offset] = std::array::from_fn(|_| sample());
                let a = Pt::from_finite([scale * ax, scale * ay]);
                let b = Pt::from_finite([scale * bx, scale * by]);
                let c = Pt::from_finite([
                    scale * (ax + t * (bx - ax)),
                    scale * (ay + t * (by - ay) + offset * f64::EPSILON),
                ]);
                assert_eq!(
                    orient_sign(&a, &b, &c),
                    orient(&a, &b, &c).cmp(&Rat::zero())
                );
            }
        }
    }

    #[test]
    fn area2_sign_matches_exact_area2_across_normal_collinear_large_offset_and_zero_rings() {
        let ccw = [[0., 0.], [3., 0.], [0., 2.]];
        let [a, b, c] = ccw;
        let offset = 1e8;
        let near = offset + 1e-7;
        let cases: &[&[[f64; 2]]] = &[
            &ccw,
            &[a, c, b],
            &[[0., 0.], [1., 1.], [2., 2.]],
            &[[0., 0.]; 3],
            &[[0., 0.], [1., 0.], [1., 1e-12]],
            &[[offset, offset], [near, offset], [offset, near]],
        ];
        for ring in cases {
            let points: Vec<_> = ring.iter().copied().map(Pt::from_finite).collect();
            assert_eq!(
                area2_sign(&points),
                area2(&points).cmp(&Rat::zero()),
                "{ring:?}"
            );
        }
    }

    #[test]
    fn subnormal_orientation_and_area_fall_back_to_exact_rational() {
        let half_min = f64::MIN_POSITIVE / 2.;
        let smallest = f64::from_bits(1);
        for (x, y) in [(half_min, half_min), (smallest, smallest), (smallest, 1.)] {
            let points = [[0., 0.], [x, 0.], [0., y]].map(Pt::from_finite);
            let [a, b, c] = &points;
            assert_eq!(orient_sign_fast(a, b, c), None);
            let exact_orientation = orient(a, b, c).cmp(&Rat::zero());
            let exact_area = area2(&points).cmp(&Rat::zero());
            assert_eq!(exact_orientation, Ordering::Greater);
            assert_eq!(orient_sign(a, b, c), exact_orientation);
            assert_eq!(area2_sign(&points), exact_area);
        }
    }

    #[test]
    fn collinear_overlap_chain_and_point_contact_report_expected_splits() {
        let a = Pt::from_finite([0.0, 3.0]);
        let b = Pt::from_finite([10.0, 3.0]);
        for (label, c_x, d_x, expected) in [
            ("partial overlap", 0.0, 5.0, vec![0.0, 5.0]),
            ("chain first", 0.0, 2.0, vec![0.0, 2.0]),
            ("chain second", 2.0, 5.0, vec![2.0, 5.0]),
            ("single point contact", 10.0, 15.0, vec![10.0]),
        ] {
            let c = Pt::from_finite([c_x, 3.0]);
            let d = Pt::from_finite([d_x, 3.0]);
            let hits = segment_hits(&a, &b, &c, &d);
            let direction = b.sub(&a);
            let actual: Vec<_> = hits
                .into_iter()
                .map(|(t, _)| a.add_scaled(&direction, &t).rat().clone())
                .collect();
            let want: Vec<_> = expected
                .into_iter()
                .map(|x| Pt::from_finite([x, 3.0]).rat().clone())
                .collect();
            assert_eq!(actual, want, "{label}");
        }
    }

    #[test]
    fn direct_ring_validation_rejects_unsafe_boundary_inputs() {
        assert!(validate_simple_ring(&[[0.0, 0.0], [1.0, 0.0]]).is_err());
        assert!(validate_simple_ring(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0]]).is_ok());
        assert!(validate_simple_ring(&[[0.0, 0.0], [f64::INFINITY, 0.0], [0.0, 1.0]]).is_err());
        assert!(validate_simple_ring(&[[0.0, 0.0], [1_000_001.0, 0.0], [0.0, 1.0]]).is_ok());
        assert!(
            validate_simple_ring(&[[0.0, 0.0], [1.0e200, 0.0], [1.0e200, 1.0], [0.0, 1.0]]).is_ok()
        );
        let more_than_v4_limit = regular_test_ring(1025);
        let validated = validate_poly(&more_than_v4_limit).unwrap();
        assert!(
            validated
                .points
                .iter()
                .all(|point| point.exact.get().is_none())
        );
        let distant = [[3.0, 3.0], [4.0, 3.0], [4.0, 4.0], [3.0, 4.0]];
        assert!(difference_area(&more_than_v4_limit, &distant).unwrap() > Rat::zero());
    }

    #[test]
    fn exact_adjacent_and_closing_duplicates_preserve_area_and_threshold() {
        let clip = [[3.0, 3.0], [4.0, 3.0], [4.0, 4.0], [3.0, 4.0]];
        let plain = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let duplicated = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0],
            [0.0, 0.0],
            [0.0, 0.0],
        ];
        assert_eq!(
            difference_area(&plain, &clip).unwrap(),
            difference_area(&duplicated, &clip).unwrap()
        );
        assert_eq!(
            difference_area(&plain, &clip).unwrap(),
            Rat::from_integer(4.into())
        );

        let sliver = [[0.0, 0.0], [1e-8, 0.0], [1e-8, 1.0], [0.0, 1.0]];
        let duplicate_sliver = [
            [0.0, 0.0],
            [1e-8, 0.0],
            [1e-8, 0.0],
            [1e-8, 1.0],
            [0.0, 1.0],
            [0.0, 0.0],
        ];
        let base_area = difference_area(&sliver, &clip).unwrap();
        let duplicate_area = difference_area(&duplicate_sliver, &clip).unwrap();
        assert_eq!(base_area, duplicate_area);
        let threshold = Rat::from_float(1e-8).unwrap();
        assert_eq!(base_area < threshold, duplicate_area < threshold);
    }

    fn regular_test_ring(count: usize) -> Vec<[f64; 2]> {
        (0..count)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / count as f64;
                [angle.cos(), angle.sin()]
            })
            .collect()
    }

    #[test]
    fn nested_rings_without_contact_take_the_no_breaks_path_both_directions() {
        let big = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let small = [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]];
        // Clip strictly inside subject: subject minus clip.
        assert_eq!(
            difference_area(&big, &small).unwrap(),
            Rat::from_integer(15.into())
        );
        // Subject strictly inside clip: empty difference.
        assert_eq!(difference_area(&small, &big).unwrap(), Rat::zero());
        // No segment contact, so the no-breaks shortcut applies in both directions.
        for (subject, clip) in [(&big, &small), (&small, &big)] {
            let a = validate_poly(subject).unwrap();
            let b = validate_poly(clip).unwrap();
            let mut ba = vec![vec![Rat::zero(), Rat::one()]; a.points.len()];
            let mut bb = vec![vec![Rat::zero(), Rat::one()]; b.points.len()];
            assert!(!add_breaks(&a, &b, &mut ba, &mut bb));
        }
    }

    #[test]
    fn dot_filter_matches_exact_dot_near_cancellation_and_at_extreme_scales() {
        let mut state = 42_u64;
        let mut sample = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 11) as f64) * 2f64.powi(-53) - 0.5
        };
        for scale in [1e-300, 1e-150, 1e-8, 1.0, 1e150, 1e200] {
            for _ in 0..48 {
                let [px, py, hx, hy, nx, ny] = std::array::from_fn(|_| scale * sample());
                let prev = Pt::from_finite([px, py]);
                let here = Pt::from_finite([hx, hy]);
                let next = Pt::from_finite([nx, ny]);
                let exact = dot(&prev.sub(&here), &next.sub(&here)).cmp(&Rat::zero());
                if let Some(fast) =
                    dot_sign_fast([px, py], [hx, hy], [nx, ny])
                {
                    assert_eq!(fast, exact, "{px} {py} {hx} {hy} {nx} {ny}");
                }
            }
        }
        // Axis-aligned reversals are exactly collinear; continuations are exact too.
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [1.0, 0.0], [0.0, 0.0]),
            Some(Ordering::Greater)
        );
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [1.0, 0.0], [2.0, 0.0]),
            Some(Ordering::Less)
        );
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [0.0, 1.0], [0.0, 2.0]),
            Some(Ordering::Less)
        );
    }

    #[test]
    fn axis_aligned_orient_fast_path_reports_collinear_without_rational() {
        let a = Pt::from_finite([0.0, 1.0]);
        let b = Pt::from_finite([2.0, 1.0]);
        let c = Pt::from_finite([5.0, 1.0]);
        assert_eq!(orient_sign_fast(&a, &b, &c), Some(Ordering::Equal));
        let d = Pt::from_finite([1.0, 0.0]);
        let e = Pt::from_finite([1.0, 2.0]);
        let f = Pt::from_finite([1.0, 5.0]);
        assert_eq!(orient_sign_fast(&d, &e, &f), Some(Ordering::Equal));
        assert!(a.exact.get().is_none());
        assert!(b.exact.get().is_none());
    }

    #[test]
    fn ring_predicate_matches_validate_poly_on_adversarial_rings() {
        let cases: &[&[[f64; 2]]] = &[
            &[[0., 0.], [4., 0.], [4., 4.], [2., 0.], [0., 4.]],
            &[[0., 0.], [4., 0.], [4., 4.], [2., 0.], [1., 0.], [0., 4.]],
            &[[0., 0.], [4., 0.], [2., 0.], [2., 4.]],
            &[[0., 0.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]],
            &[[0., 0.], [2., 0.], [2., 2.], [0., 2.]],
            &[[0., 0.], [0., 0.], [2., 0.], [2., 2.], [0., 2.], [0., 0.]],
            &[[0., 0.], [4., 0.], [4., 1.], [2., 1.], [2., 0.], [0., 1.]],
            &[[0., 0.], [4., 0.], [4., 4.], [2., 1e-12], [0., 4.]],
            &[[0., 0.], [1e-200, 0.], [0., 1e-200]],
            &[[0., 0.], [1e200, 0.], [0., 1e200]],
        ];
        for ring in cases {
            let mut normalized: Vec<[f64; 2]> = Vec::with_capacity(ring.len());
            for point in ring.iter().copied() {
                if normalized.last().is_none_or(|last| *last != point) {
                    normalized.push(point);
                }
            }
            if normalized.len() > 1 && normalized.first() == normalized.last() {
                normalized.pop();
            }
            let expected = if normalized.len() < 3 {
                false
            } else {
                validate_poly(&normalized).is_err()
            };
            assert_eq!(ring_has_self_intersection(ring), expected, "{ring:?}");
        }
        assert!(ring_has_self_intersection(&[
            [0., 0.],
            [2., 0.],
            [0., f64::NAN]
        ]));
        assert!(!ring_has_self_intersection(&[[0., 0.], [1., 0.]]));
    }

    #[test]
    fn single_vertex_touch_does_not_take_the_no_breaks_shortcut() {
        let a = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let b = [[2.0, 2.0], [4.0, 2.0], [4.0, 4.0], [2.0, 4.0]];
        let pa = validate_poly(&a).unwrap();
        let pb = validate_poly(&b).unwrap();
        let mut ba = vec![vec![Rat::zero(), Rat::one()]; pa.points.len()];
        let mut bb = vec![vec![Rat::zero(), Rat::one()]; pb.points.len()];
        assert!(add_breaks(&pa, &pb, &mut ba, &mut bb));
        // A point touch removes no area.
        assert_eq!(
            difference_area(&a, &b).unwrap(),
            Rat::from_integer(4.into())
        );
    }
}
