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
            // `normalized_points` rejects non-finite inputs before construction.
            // If an invalid coordinate ever slipped through, fall back to zero
            // rather than panicking; every real input keeps its exact value.
            let [x, y] = self.input_xy;
            match (Rat::from_float(x), Rat::from_float(y)) {
                (Some(x), Some(y)) => (x, y),
                _ => (Rat::zero(), Rat::zero()),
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

pub(crate) fn ring_has_self_intersection(ring: &[[f64; 2]]) -> bool {
    let Ok(points) = normalized_points(ring) else {
        return true;
    };
    points.len() >= 3 && Ring::new(points).first_defect().is_some()
}
mod ring;

use ring::Ring;
pub(crate) use ring::normalize_case_profile_region;

#[cfg(test)]
mod tests;
