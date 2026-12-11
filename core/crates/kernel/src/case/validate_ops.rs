//! Exact-shell [`BodyOp`] validation: poses and body-level op sequence checks.
use super::*;
use boardstudio_contracts::{BodyOp, Pose3};

pub(super) fn validate_pose(pose: &Pose3, id: &str) -> Result<(), String> {
    pose.validate()
        .map_err(|error| format!("Case body '{id}' {error}"))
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
    for op in &body.ops {
        let is_3d = matches!(
            op,
            BodyOp::ClipPlane { .. }
                | BodyOp::CrossBore { .. }
                | BodyOp::PerimeterChamfer { .. }
                | BodyOp::SubtractSlopedPocket { .. }
        );
        let op_id = op.id();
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
        op.validate()
            .map_err(|error| format!("Case body '{body_id}' {error}"))?;
    }
    Ok(())
}
