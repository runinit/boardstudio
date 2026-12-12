use num_rational::BigRational;
use num_traits::Zero;
use std::cell::OnceCell;
use std::cmp::Ordering;

type Rat = BigRational;

/// A finite input vertex with its exact rational value computed on demand.
struct Pt {
    input_xy: [f64; 2],
    exact: OnceCell<(Rat, Rat)>,
}

impl Pt {
    fn from_finite(input_xy: [f64; 2]) -> Self {
        Self {
            input_xy,
            exact: OnceCell::new(),
        }
    }

    fn rat(&self) -> &(Rat, Rat) {
        self.exact.get_or_init(|| {
            // Input points are validated before construction.
            let [x, y] = self.input_xy;
            match (Rat::from_float(x), Rat::from_float(y)) {
                (Some(x), Some(y)) => (x, y),
                _ => unreachable!("validated input coordinates are finite"),
            }
        })
    }
}

/// Exact twice-signed area of triangle `a, b, c`.
fn orient(a: &Pt, b: &Pt, c: &Pt) -> Rat {
    let ((ax, ay), (bx, by), (cx, cy)) = (a.rat(), b.rat(), c.rat());
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

/// Exact dot product of `prev - here` and `next - here`.
fn dot_at(prev: &Pt, here: &Pt, next: &Pt) -> Rat {
    let ((px, py), (hx, hy), (nx, ny)) = (prev.rat(), here.rat(), next.rat());
    (px - hx) * (nx - hx) + (py - hy) * (ny - hy)
}

// Original f64 coordinates are exact dyadic values. Use the computed sign
// only when the determinant exceeds both its roundoff bound and underflow.
fn orient_sign_fast(a: &Pt, b: &Pt, c: &Pt) -> Option<Ordering> {
    let ([ax, ay], [bx, by], [cx, cy]) = (a.input_xy, b.input_xy, c.input_xy);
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

// Exact rational twice-area: orientation must be decided without rounding.
fn area2(p: &[Pt]) -> Rat {
    let mut s = Rat::zero();
    for i in 0..p.len() {
        let ((ax, ay), (bx, by)) = (p[i].rat(), p[(i + 1) % p.len()].rat());
        s += ax * by - ay * bx;
    }
    s
}
// Winding only needs the sign; the exact area is the fallback when the
// error-bounded f64 sum cannot decide it.
fn area2_sign(points: &[Pt]) -> Ordering {
    fn fast(points: &[Pt]) -> Option<Ordering> {
        let mut sum = 0.0;
        let mut magnitude = 0.0;
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            let ([ax, ay], [bx, by]) = (a.input_xy, b.input_xy);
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

fn on_segment(a: &Pt, b: &Pt, p: &Pt) -> bool {
    let ([ax, ay], [bx, by], [px, py]) = (a.input_xy, b.input_xy, p.input_xy);
    let within_bounds =
        ax.min(bx) <= px && px <= ax.max(bx) && ay.min(by) <= py && py <= ay.max(by);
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

/// Why a normalized ring is not simple.
enum Defect {
    /// Adjacent collinear reversal at this vertex index.
    Backtrack(usize),
    /// First non-adjacent touching/crossing edge pair in edge-index order.
    Touch(usize, usize),
}

impl Ring {
    /// `points` are in ring order; edges are X-sorted.
    fn new(points: Vec<Pt>) -> Self {
        let first = points[0].input_xy;
        let mut bounds = EdgeBox::new(0, first, first);
        let mut edges: Vec<_> = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .enumerate()
            .map(|(i, (a, b))| {
                let edge = EdgeBox::new(i, a.input_xy, b.input_xy);
                bounds.min_x = bounds.min_x.min(edge.min_x);
                bounds.min_y = bounds.min_y.min(edge.min_y);
                bounds.max_x = bounds.max_x.max(edge.max_x);
                bounds.max_y = bounds.max_y.max(edge.max_y);
                edge
            })
            .collect();
        edges.sort_unstable_by(|a, b| a.min_x.total_cmp(&b.min_x));
        Self {
            points,
            edges,
            bounds,
        }
    }

    fn edge(&self, i: usize) -> (&Pt, &Pt) {
        (&self.points[i], &self.points[(i + 1) % self.points.len()])
    }

    fn first_defect(&self) -> Option<Defect> {
        // Adjacent edges may be collinear when they continue straight through a
        // vertex. Reject only a reversal, where the adjacent segments overlap.
        let points = &self.points;
        let n = points.len();
        for i in 0..n {
            let prev = &points[(i + n - 1) % n];
            let here = &points[i];
            let next = &points[(i + 1) % n];
            if orient_sign(prev, here, next) == Ordering::Equal {
                let is_backtrack = match dot_sign_fast(prev.input_xy, here.input_xy, next.input_xy)
                {
                    Some(ordering) => ordering == Ordering::Greater,
                    None => dot_at(prev, here, next) > Rat::zero(),
                };
                if is_backtrack {
                    return Some(Defect::Backtrack(i));
                }
            }
        }

        // Preserve the original edge-order diagnostic if more than one pair intersects.
        let mut first_contact = None;
        for (pos, a) in self.edges.iter().enumerate() {
            for b in self.edges[pos + 1..]
                .iter()
                .take_while(|b| b.min_x <= a.max_x)
            {
                let (i, j) = (a.idx.min(b.idx), a.idx.max(b.idx));
                if j == i + 1 || (i == 0 && j == n - 1) || !a.overlaps_y(*b) {
                    continue;
                }
                if first_contact.is_none_or(|first| (i, j) < first)
                    && segments_touch(self.edge(i), self.edge(j))
                {
                    first_contact = Some((i, j));
                }
            }
        }
        first_contact.map(|(i, j)| Defect::Touch(i, j))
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

/// Exact consecutive duplicates and one closing duplicate are dropped from a
/// local copy; the caller's slice is preserved for diagnostics. The first
/// non-finite point is returned as the error.
fn normalized_points(p: &[[f64; 2]]) -> Result<Vec<Pt>, [f64; 2]> {
    if let Some(point) = p.iter().find(|point| point.iter().any(|x| !x.is_finite())) {
        return Err(*point);
    }
    let mut normalized: Vec<[f64; 2]> = Vec::with_capacity(p.len());
    for point in p.iter().copied() {
        if normalized.last().is_none_or(|last| *last != point) {
            normalized.push(point);
        }
    }
    if normalized.len() > 1 && normalized.first() == normalized.last() {
        normalized.pop();
    }
    Ok(normalized.into_iter().map(Pt::from_finite).collect())
}

fn validate_poly(p: &[[f64; 2]]) -> Result<Ring, String> {
    // Core's retained CAD baseline accepts exact adjacent and one closing
    // duplicate for the measured fixtures.
    let mut points =
        normalized_points(p).map_err(|point| format!("nonfinite coordinate at {point:?}"))?;
    if points.len() < 3 {
        return Err(
            "ring has fewer than three vertices after exact duplicate normalization".into(),
        );
    }
    match area2_sign(&points) {
        Ordering::Equal => return Err("zero-area ring".into()),
        Ordering::Less => points.reverse(),
        Ordering::Greater => {}
    }
    let ring = Ring::new(points);
    match ring.first_defect() {
        None => Ok(ring),
        Some(Defect::Backtrack(i)) => Err(format!(
            "adjacent collinear backtracking unsupported at {:?}",
            ring.points[i].input_xy
        )),
        Some(Defect::Touch(i, j)) => {
            let (a, b) = ring.edge(i);
            let (c, d) = ring.edge(j);
            Err(format!(
                "self-intersecting/touching ring unsupported on edges {:?} to {:?} and {:?} to {:?}",
                a.input_xy, b.input_xy, c.input_xy, d.input_xy
            ))
        }
    }
}
/// X-sweep self-intersection predicate sharing `validate_poly`'s normalization
/// and defect search (`OnceCell<Rat>` + `orient_sign_fast` + `dot_sign_fast`).
///
/// Normalization and collinear-touching semantics match
/// `support_polygon_has_self_intersection`: exact consecutive duplicates and
/// one closing duplicate are ignored, non-finite points fail closed as
/// `true`, fewer than three distinct vertices return `false`, and any
/// adjacent reversal or non-adjacent touch/crossing returns `true`.
/// Zero-area alone never decides: a simple ring always has nonzero area,
/// so every degenerate case is caught by the reversal/sweep checks below.
pub(crate) fn ring_has_self_intersection(ring: &[[f64; 2]]) -> bool {
    let Ok(points) = normalized_points(ring) else {
        return true;
    };
    points.len() >= 3 && Ring::new(points).first_defect().is_some()
}
/// Even-odd containment; points on the ring's boundary are not inside.
fn strictly_inside(p: &Pt, ring: &Ring) -> bool {
    let EdgeBox {
        min_x,
        min_y,
        max_x,
        max_y,
        ..
    } = ring.bounds;
    let [px, py] = p.input_xy;
    if px < min_x || px > max_x || py < min_y || py > max_y {
        return false;
    }
    let mut result = false;
    for i in 0..ring.points.len() {
        let (a, b) = ring.edge(i);
        if on_segment(a, b, p) {
            return false;
        }
        let ([_, ay], [_, by]) = (a.input_xy, b.input_xy);
        let (up, down) = (ay <= py && py < by, by <= py && py < ay);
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
    result
}

fn rings_intersect(a: &Ring, b: &Ring) -> bool {
    cross_ring_candidates(&a.edges, &b.edges).any(|(i, j)| segments_touch(a.edge(i), b.edge(j)))
}

fn input_vertices(ring: &[Pt]) -> Vec<[f64; 2]> {
    ring.iter().map(|point| point.input_xy).collect()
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
        if !strictly_inside(&hole.points[0], &exterior) {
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
            } else if strictly_inside(&a.points[0], b) || strictly_inside(&b.points[0], a) {
                first_error = Some((order, "case profile holes must not be nested"));
            }
        }
    }
    if let Some((_, error)) = first_error {
        return Err(error.into());
    }
    hole_validation?;

    let exterior = input_vertices(&exterior.points);
    let holes = validated_holes
        .into_iter()
        .map(|mut hole| {
            hole.points.reverse();
            input_vertices(&hole.points)
        })
        .collect();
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
            let straddles = |a, b, c, d| {
                let first = orient(a, b, c).cmp(&Rat::zero());
                first != orient(a, b, d).cmp(&Rat::zero()) || first == Ordering::Equal
            };
            straddles(a, b, c, d) && straddles(c, d, a, b)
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
                if orient(prev, a, b).is_zero() && dot_at(prev, a, b) > Rat::zero() {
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
            input_vertices(&exterior),
            accepted
                .into_iter()
                .map(|mut hole| {
                    hole.reverse();
                    input_vertices(&hole)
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
                "exact adjacent and closing duplicates",
                vec![
                    [0., 0.],
                    [2., 0.],
                    [2., 0.],
                    [2., 2.],
                    [0., 2.],
                    [0., 0.],
                    [0., 0.],
                ],
                vec![vec![[1., 1.], [1., 1.], [1.5, 1.], [1., 1.5], [1., 1.]]],
                true,
            ),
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
    fn direct_ring_validation_rejects_unsafe_boundary_inputs() {
        assert!(validate_poly(&[[0.0, 0.0], [1.0, 0.0]]).is_err());
        assert!(validate_poly(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0]]).is_ok());
        assert!(validate_poly(&[[0.0, 0.0], [f64::INFINITY, 0.0], [0.0, 1.0]]).is_err());
        assert!(validate_poly(&[[0.0, 0.0], [1_000_001.0, 0.0], [0.0, 1.0]]).is_ok());
        assert!(validate_poly(&[[0.0, 0.0], [1.0e200, 0.0], [1.0e200, 1.0], [0.0, 1.0]]).is_ok());
        let more_than_v4_limit = regular_test_ring(1025);
        let validated = validate_poly(&more_than_v4_limit).unwrap();
        assert!(
            validated
                .points
                .iter()
                .all(|point| point.exact.get().is_none())
        );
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
                let exact = dot_at(&prev, &here, &next).cmp(&Rat::zero());
                if let Some(fast) = dot_sign_fast([px, py], [hx, hy], [nx, ny]) {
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
            let expected = normalized_points(ring).is_ok_and(|points| points.len() >= 3)
                && validate_poly(ring).is_err();
            assert_eq!(ring_has_self_intersection(ring), expected, "{ring:?}");
        }
        assert!(ring_has_self_intersection(&[
            [0., 0.],
            [2., 0.],
            [0., f64::NAN]
        ]));
        assert!(!ring_has_self_intersection(&[[0., 0.], [1., 0.]]));
    }
}
