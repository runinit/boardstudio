//! Authored-contour parsing: `ExactRing` lowering.
//!
//! These constructors run before any Boolean evaluation; the planar predicates
//! in `super` only ever see validated, winding-normalized `Ring`s.
use super::ring::{CircleSource, POSITION_EPS, Ring, Source, validate};
use crate::layered::validation::admissible_coordinate;
use boardstudio_contracts::Vec2;
use boardstudio_contracts::{ExactRing, RingSegment};
use cavalier_contours::polyline::*;

pub(in crate::layered) const EXACT_RING_TOL_MM: f64 = 1e-5;

/// Converts an authored `ExactRing` into an arc-preserving Cavalier `Ring`,
/// validating coordinates, closure, and arc equidistance, and normalizing winding
/// (CCW when `hole == false`, CW when `hole == true`).
pub(in crate::layered) fn exact_ring_to_ring(
    exact: &ExactRing,
    id: &str,
    hole: bool,
) -> Result<Ring, String> {
    if exact.segments.is_empty() {
        return Err(format!("ring '{id}' has no segments"));
    }
    let check_vec2 = |label: &str, p: Vec2| -> Result<[f64; 2], String> {
        if !admissible_coordinate(p.x) || !admissible_coordinate(p.y) {
            return Err(format!(
                "ring '{id}' {label} ({}, {}) is non-finite or out of range",
                p.x, p.y
            ));
        }
        Ok([p.x, p.y])
    };
    let start = check_vec2("start", exact.start)?;
    let mut ring = Ring::new_closed();
    let mut cur = start;
    let last_idx = exact.segments.len() - 1;
    let is_single = exact.segments.len() == 1;

    for (seg_idx, segment) in exact.segments.iter().enumerate() {
        match *segment {
            RingSegment::Line { end } => {
                let end = check_vec2("line endpoint", end)?;
                let actual_end = if seg_idx == last_idx {
                    if (end[0] - start[0]).hypot(end[1] - start[1]) > EXACT_RING_TOL_MM {
                        return Err(format!(
                            "ring '{id}' is not closed within {EXACT_RING_TOL_MM} mm"
                        ));
                    }
                    start
                } else {
                    end
                };
                if (actual_end[0] - cur[0]).hypot(actual_end[1] - cur[1]) <= POSITION_EPS {
                    return Err(format!(
                        "ring '{id}' has a degenerate zero-length line segment"
                    ));
                }
                ring.add_sourced(
                    PlineVertex::new(cur[0], cur[1], 0.),
                    Source::Line(cur, actual_end),
                );
                cur = actual_end;
            }
            RingSegment::Arc { end, center, ccw } => {
                let end = check_vec2("arc endpoint", end)?;
                let center = check_vec2("arc center", center)?;
                let actual_end = if seg_idx == last_idx {
                    if (end[0] - start[0]).hypot(end[1] - start[1]) > EXACT_RING_TOL_MM {
                        return Err(format!(
                            "ring '{id}' is not closed within {EXACT_RING_TOL_MM} mm"
                        ));
                    }
                    start
                } else {
                    end
                };
                let dx0 = cur[0] - center[0];
                let dy0 = cur[1] - center[1];
                let r0 = dx0.hypot(dy0);
                let dx1 = actual_end[0] - center[0];
                let dy1 = actual_end[1] - center[1];
                let r1 = dx1.hypot(dy1);
                if !r0.is_finite()
                    || !r1.is_finite()
                    || r0 <= POSITION_EPS
                    || r1 <= POSITION_EPS
                    || (r0 - r1).abs() > EXACT_RING_TOL_MM
                {
                    return Err(format!(
                        "ring '{id}' arc segment {seg_idx} has invalid or mismatched radii ({r0} vs {r1})"
                    ));
                }
                let chord = (actual_end[0] - cur[0]).hypot(actual_end[1] - cur[1]);
                let source_id = format!("{id}:seg{seg_idx}");
                if is_single && chord <= EXACT_RING_TOL_MM {
                    // Full 360-degree circle: split into two 180-degree semicircles with bulge = ±1.0.
                    let bulge = if ccw { 1.0 } else { -1.0 };
                    let opp = [2.0 * center[0] - cur[0], 2.0 * center[1] - cur[1]];
                    let source = Source::Circle(CircleSource {
                        id: source_id.into(),
                        center,
                        radius: r0,
                    });
                    ring.add_sourced(PlineVertex::new(cur[0], cur[1], bulge), source.clone());
                    ring.add_sourced(PlineVertex::new(opp[0], opp[1], bulge), source);
                    cur = actual_end;
                    continue;
                }
                if chord <= POSITION_EPS {
                    return Err(format!(
                        "ring '{id}' has a degenerate arc segment {seg_idx}"
                    ));
                }
                let theta0 = dy0.atan2(dx0);
                let theta1 = dy1.atan2(dx1);
                let raw_sweep = if ccw {
                    (theta1 - theta0).rem_euclid(std::f64::consts::TAU)
                } else {
                    (theta0 - theta1).rem_euclid(std::f64::consts::TAU)
                };
                let positive_sweep = if raw_sweep == 0.0 {
                    std::f64::consts::TAU
                } else {
                    raw_sweep
                };
                let sweep = if ccw { positive_sweep } else { -positive_sweep };
                let (circle_center, circle_radius) = if (r0 - r1).abs() <= 1e-11 {
                    (center, 0.5 * (r0 + r1))
                } else {
                    let full_bulge = (sweep / 4.0).tan();
                    if !full_bulge.is_finite() || full_bulge == 0.0 {
                        return Err(format!(
                            "ring '{id}' arc segment {seg_idx} has invalid sweep"
                        ));
                    }
                    let (seg_r, seg_c) = seg_arc_radius_and_center(
                        PlineVertex::new(cur[0], cur[1], full_bulge),
                        PlineVertex::new(actual_end[0], actual_end[1], 0.),
                    );
                    if !seg_r.is_finite()
                        || seg_r <= POSITION_EPS
                        || !seg_c.x.is_finite()
                        || !seg_c.y.is_finite()
                        || (seg_c.x - center[0]).hypot(seg_c.y - center[1]) > 1e-3
                    {
                        return Err(format!(
                            "ring '{id}' arc segment {seg_idx} center is ill-conditioned"
                        ));
                    }
                    ([seg_c.x, seg_c.y], seg_r)
                };
                let source = Source::Circle(CircleSource {
                    id: source_id.into(),
                    center: circle_center,
                    radius: circle_radius,
                });
                if sweep.abs() > std::f64::consts::PI + 1e-12 {
                    let half_sweep = sweep / 2.0;
                    let bulge = if (half_sweep.abs() - std::f64::consts::PI).abs() <= 1e-12 {
                        half_sweep.signum()
                    } else {
                        (half_sweep / 4.0).tan()
                    };
                    if bulge == 0.0 || !bulge.is_finite() || bulge.abs() > 1.0 {
                        return Err(format!("ring '{id}' arc segment {seg_idx} bulge invalid"));
                    }
                    let start_angle = (cur[1] - circle_center[1]).atan2(cur[0] - circle_center[0]);
                    let mid_angle = start_angle + half_sweep;
                    let mid = [
                        circle_center[0] + circle_radius * mid_angle.cos(),
                        circle_center[1] + circle_radius * mid_angle.sin(),
                    ];
                    ring.add_sourced(PlineVertex::new(cur[0], cur[1], bulge), source.clone());
                    ring.add_sourced(PlineVertex::new(mid[0], mid[1], bulge), source);
                } else {
                    let bulge = if (sweep.abs() - std::f64::consts::PI).abs() <= 1e-12 {
                        sweep.signum()
                    } else {
                        (sweep / 4.0).tan()
                    };
                    if bulge == 0.0 || !bulge.is_finite() || bulge.abs() > 1.0 {
                        return Err(format!("ring '{id}' arc segment {seg_idx} bulge invalid"));
                    }
                    ring.add_sourced(PlineVertex::new(cur[0], cur[1], bulge), source);
                }
                cur = actual_end;
            }
        }
    }

    validate(&ring).map_err(|e| format!("ring '{id}': {e}"))?;
    if hole {
        if ring.area() > 0. {
            ring.invert_direction_mut();
        }
    } else if ring.area() < 0. {
        ring.invert_direction_mut();
    }
    Ok(ring)
}

#[cfg(test)]
pub(in crate::layered) fn polygon(points: &[Vec2]) -> Result<Ring, String> {
    super::ring::line_ring(points.iter().map(|p| [p.x, p.y]))
}

