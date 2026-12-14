#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Tier 1 fast `BodyOp` preview mesher (Track 3, ADR-0044 IR).

mod bands;
mod chamfer;
mod clip;
mod cross_bore;
mod face;
mod inset;
mod rings;
mod triangulate;

use boardstudio_contracts::{BodyOp, CaseBody};

/// Tessellation controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewOptions {
    pub chord_tolerance_mm: f64,
    pub cylinder_segments: u32,
    pub cross_bore_segments: u32,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            chord_tolerance_mm: 0.02,
            cylinder_segments: 32,
            cross_bore_segments: 24,
        }
    }
}

/// One posed body mesh: unindexed triangles and split feature edges (`3 * N` world-space `f32`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewMesh {
    pub id: String,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub edge_starts: Vec<f32>,
    pub edge_ends: Vec<f32>,
}

/// Meshes `body` from its `BodyOp`s; errors name the body and reason so callers fall back.
pub fn mesh_body(body: &CaseBody, options: &PreviewOptions) -> Result<PreviewMesh, String> {
    if body.ops.is_empty() {
        return Err(format!("body {}: no BodyOps to mesh", body.id));
    }
    let (mut band_ops, mut post_ops) = (Vec::with_capacity(body.ops.len()), Vec::new());
    for op in &body.ops {
        match op {
            BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. } => post_ops.push(op),
            BodyOp::PerimeterChamfer { target_normal, .. }
                if target_normal.is_some() || !post_ops.is_empty() =>
            {
                post_ops.push(op);
            }
            BodyOp::Extrude { .. } | BodyOp::UnionPrism { .. } | BodyOp::UnionCylinder { .. }
                if !post_ops.is_empty() =>
            {
                return Err(format!(
                    "body {}: additive op {} follows a ClipPlane/CrossBore/PerimeterChamfer",
                    body.id,
                    op.id()
                ));
            }
            // Post-clip SubtractSlopedPocket commutes into band_ops because it removes an
            // interior void disjoint from the exterior wedge clip (guarded by bands::sweep).
            _ => band_ops.push(op),
        }
    }
    let mut tri_mesh = bands::sweep(&band_ops, options, body.allow_multi_shell)
        .map_err(|e| format!("body {}: {e}", body.id))?;
    for op in post_ops {
        match op {
            BodyOp::ClipPlane { origin, normal, .. } => {
                clip::clip_plane(&mut tri_mesh, face::v3(*origin), face::v3(*normal))
            }
            BodyOp::CrossBore {
                origin,
                axis,
                radius,
                depth,
                ..
            } => cross_bore::cross_bore(
                &mut tri_mesh,
                face::v3(*origin),
                face::v3(*axis),
                *radius,
                *depth,
                options,
            ),
            BodyOp::PerimeterChamfer {
                id,
                size,
                top,
                target_normal,
                ..
            } => chamfer::chamfer_mesh_cap(
                &mut tri_mesh,
                id,
                *size,
                *top,
                target_normal.map(face::v3),
                options,
            ),
            _ => Err("unsupported post op".into()),
        }
        .map_err(|e| format!("body {}: {e}", body.id))?;
    }
    let mut out = PreviewMesh {
        id: body.id.clone(),
        ..PreviewMesh::default()
    };
    triangulate::emit_preview_mesh(&tri_mesh, &body.pose, &mut out);
    Ok(out)
}
