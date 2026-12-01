//! Exact-shell [`BodyOp`] validation: rings, poses, and per-op well-formedness.
use super::*;
use boardstudio_contracts::{BodyOp, ExactRing, MAX_COORDINATE_MM, Pose3, RingSegment};

pub(super) fn validate_pose(pose: &Pose3, id: &str) -> Result<(), String> {
    pose.validate()
        .map_err(|error| format!("Case body '{id}' {error}"))
}

pub(super) fn validate_exact_ring(
    ring: &ExactRing,
    body_id: &str,
    op_id: &str,
) -> Result<(), String> {
    const RING_TOL: f64 = 1e-5;
    const POS_EPS: f64 = 1e-10;
    if ring.segments.is_empty() {
        return Err(format!(
            "Case body '{body_id}' op '{op_id}' ring has no segments"
        ));
    }
    if !valid_point(ring.start) {
        return Err(format!(
            "Case body '{body_id}' op '{op_id}' ring start is invalid"
        ));
    }
    let mut cur = ring.start;
    let last_idx = ring.segments.len() - 1;
    let is_single = ring.segments.len() == 1;
    for (idx, seg) in ring.segments.iter().enumerate() {
        let end = match *seg {
            RingSegment::Line { end } => end,
            RingSegment::Arc { end, center, .. } => {
                if !valid_point(center) {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' arc center is invalid"
                    ));
                }
                end
            }
        };
        if !valid_point(end) {
            return Err(format!(
                "Case body '{body_id}' op '{op_id}' segment endpoint is invalid"
            ));
        }
        let actual_end = if idx == last_idx {
            if (end.x - ring.start.x).hypot(end.y - ring.start.y) > RING_TOL {
                return Err(format!(
                    "Case body '{body_id}' op '{op_id}' ring is not closed"
                ));
            }
            ring.start
        } else {
            end
        };
        match *seg {
            RingSegment::Line { .. } => {
                if (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' has degenerate zero-length line"
                    ));
                }
            }
            RingSegment::Arc { center, .. } => {
                let r0 = (cur.x - center.x).hypot(cur.y - center.y);
                let r1 = (actual_end.x - center.x).hypot(actual_end.y - center.y);
                if !r0.is_finite()
                    || !r1.is_finite()
                    || r0 <= POS_EPS
                    || r1 <= POS_EPS
                    || (r0 - r1).abs() > RING_TOL
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' arc has invalid or mismatched radii"
                    ));
                }
                if !is_single && (actual_end.x - cur.x).hypot(actual_end.y - cur.y) <= POS_EPS {
                    return Err(format!(
                        "Case body '{body_id}' op '{op_id}' has degenerate arc"
                    ));
                }
            }
        }
        cur = actual_end;
    }
    Ok(())
}

pub(super) fn validate_body_ops(body: &CaseBody) -> Result<(), String> {
    if body.ops.is_empty() {
        return Ok(());
    }
    let body_id = &body.id;
    if body.pcb_source.is_some()
        || body.gasket.is_some()
        || body.features.as_ref().is_some_and(|f| !f.is_empty())
        || body.openings.as_ref().is_some_and(|o| !o.is_empty())
        || body.mounts.as_ref().is_some_and(|m| !m.is_empty())
    {
        return Err(format!(
            "Case body '{body_id}' cannot combine BodyOp ops with legacy features, openings, mounts, gasket, or pcb_source"
        ));
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_25d = false;
    let mut seen_3d = false;
    let check_span = |op_id: &str, z_min: f64, z_max: f64| -> Result<(), String> {
        if op_id.is_empty() {
            return Err(format!("Case body '{body_id}' op id must not be empty"));
        }
        if !z_min.is_finite()
            || !z_max.is_finite()
            || z_min.abs() > MAX_COORDINATE_MM
            || z_max.abs() > MAX_COORDINATE_MM
            || z_max <= z_min
        {
            return Err(format!(
                "Case body '{body_id}' op '{op_id}' requires finite z_max > z_min"
            ));
        }
        Ok(())
    };
    for op in &body.ops {
        let is_3d = matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. });
        let op_id = match op {
            BodyOp::Extrude { id, .. }
            | BodyOp::UnionPrism { id, .. }
            | BodyOp::SubtractPrism { id, .. }
            | BodyOp::UnionCylinder { id, .. }
            | BodyOp::SubtractCylinder { id, .. }
            | BodyOp::SubtractCone { id, .. }
            | BodyOp::StepRabbet { id, .. }
            | BodyOp::ClipPlane { id, .. }
            | BodyOp::CrossBore { id, .. } => id.as_str(),
        };
        if is_3d {
            if !seen_25d {
                return Err(format!(
                    "Case body '{body_id}' 3D op '{op_id}' requires at least one preceding 2.5D base op"
                ));
            }
            seen_3d = true;
        } else {
            if seen_3d {
                return Err(format!(
                    "Case body '{body_id}' 2.5D op '{op_id}' cannot appear after a 3D op"
                ));
            }
            seen_25d = true;
        }
        if !op_id.is_empty() && !seen_ids.insert(op_id) {
            return Err(format!(
                "Case body '{body_id}' has duplicate op id '{op_id}'"
            ));
        }
        match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(outer, body_id, id)?;
                for hole in holes {
                    validate_exact_ring(hole, body_id, id)?;
                }
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(ring, body_id, id)?;
            }
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point(*at)
                    || !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cylinder requires valid center and positive radius"
                    ));
                }
            }
            BodyOp::SubtractCone {
                id,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                if !valid_point(*at)
                    || !r_bottom.is_finite()
                    || !r_top.is_finite()
                    || *r_bottom <= 0.0
                    || *r_top <= 0.0
                    || *r_bottom > MAX_COORDINATE_MM
                    || *r_top > MAX_COORDINATE_MM
                    || r_bottom == r_top
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cone requires positive distinct r_bottom and r_top"
                    ));
                }
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                check_span(id, *z_min, *z_max)?;
                validate_exact_ring(ring, body_id, id)?;
                if !inset.is_finite() || *inset == 0.0 || inset.abs() > MAX_COORDINATE_MM {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' rabbet inset must be finite and non-zero"
                    ));
                }
            }
            BodyOp::ClipPlane {
                id, origin, normal, ..
            } => {
                if id.is_empty() {
                    return Err(format!("Case body '{body_id}' op id must not be empty"));
                }
                if ![origin.x, origin.y, origin.z]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' clip plane origin is invalid"
                    ));
                }
                let norm = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if ![normal.x, normal.y, normal.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' clip plane normal must be finite and non-zero"
                    ));
                }
            }
            BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius,
                depth,
                ..
            } => {
                if id.is_empty() {
                    return Err(format!("Case body '{body_id}' op id must not be empty"));
                }
                if ![origin.x, origin.y, origin.z]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_MM)
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore origin is invalid"
                    ));
                }
                let norm = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
                if ![axis.x, axis.y, axis.z].iter().all(|v| v.is_finite())
                    || !norm.is_finite()
                    || norm <= 1e-6
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore axis must be finite and non-zero"
                    ));
                }
                if !radius.is_finite()
                    || *radius <= 0.0
                    || *radius > MAX_COORDINATE_MM
                    || !depth.is_finite()
                    || *depth <= 0.0
                    || *depth > MAX_COORDINATE_MM
                {
                    return Err(format!(
                        "Case body '{body_id}' op '{id}' cross-bore requires positive finite radius and depth"
                    ));
                }
            }
        }
    }
    Ok(())
}
