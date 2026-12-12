use super::{
    Pt, Rat, area2_sign, dot_at, dot_sign_fast, normalized_points, on_segment, orient_sign,
    segments_touch,
};
use num_traits::Zero;
use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) struct EdgeBox {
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

pub(super) struct Ring {
    pub(super) points: Vec<Pt>,
    edges: Vec<EdgeBox>,
    bounds: EdgeBox,
}

/// Why a normalized ring is not simple.
pub(super) enum Defect {
    /// Adjacent collinear reversal at this vertex index.
    Backtrack(usize),
    /// First non-adjacent touching/crossing edge pair in edge-index order.
    Touch(usize, usize),
}

impl Ring {
    /// `points` are in ring order; edges are X-sorted.
    pub(super) fn new(points: Vec<Pt>) -> Self {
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

    pub(super) fn first_defect(&self) -> Option<Defect> {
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
pub(super) fn cross_ring_candidates<'a>(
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
pub(super) fn validate_poly(p: &[[f64; 2]]) -> Result<Ring, String> {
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
pub(super) fn strictly_inside(p: &Pt, ring: &Ring) -> bool {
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

pub(super) fn rings_intersect(a: &Ring, b: &Ring) -> bool {
    cross_ring_candidates(&a.edges, &b.edges).any(|(i, j)| segments_touch(a.edge(i), b.edge(j)))
}

pub(super) fn input_vertices(ring: &[Pt]) -> Vec<[f64; 2]> {
    ring.iter().map(|point| point.input_xy).collect()
}

/// Prepared-case profile validation and winding normalization. Ring predicates
/// and containment use the exact represented-f64 arithmetic above.
pub(crate) fn normalize_case_profile_region(
    exterior: &[[f64; 2]],
    holes: &[Vec<[f64; 2]>],
) -> Result<crate::NormalizedProfileRegion, String> {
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
