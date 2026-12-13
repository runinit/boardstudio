#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Tier 1 fast `BodyOp` preview mesher (Track 3, ADR-0044 IR).
//!
//! Meshes one [`CaseBody`] from its `BodyOp` list into render-only triangles
//! plus analytic feature edges. The output is never STEP/STL export or
//! collision-qualification input (ADR-0014/0015/0016); `cad/core` stays the
//! exact B-rep authority.
//!
//! Pipeline: the 2.5D ops and the profile-level sculpting ops
//! (`PerimeterChamfer`, `SubtractSlopedPocket`) sweep into a planar
//! [`face::FaceMesh`]; `ClipPlane` and `CrossBore` then cut that mesh in op
//! order; finally faces are triangulated and posed once. Every sculpting op is
//! subtractive with a fixed cutter, so applying the mesh-level cuts after the
//! sweep is exact as long as no additive op and no `PerimeterChamfer` (whose
//! cutter derives from the current body) follows a mesh-level cut; [`mesh_body`]
//! rejects both so callers fall back.

mod bands;
mod chamfer;
mod clip;
mod cross_bore;
mod edges;
mod face;
mod rings;
mod sloped_pocket;
mod triangulate;

use boardstudio_contracts::{BodyOp, CaseBody};

/// Tessellation controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewOptions {
    /// Maximum chord deviation for arcs, in millimetres.
    pub chord_tolerance_mm: f64,
    /// Facets per full cylinder or cone.
    pub cylinder_segments: u32,
    /// Facets per full cross bore.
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

/// One posed body mesh: unindexed triangles and split feature edges, all
/// flat `3 * N` world-space `f32` arrays matching the renderer's
/// `SceneMeshEntry` buffers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewMesh {
    pub id: String,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub edge_starts: Vec<f32>,
    pub edge_ends: Vec<f32>,
}

enum MeshCut<'a> {
    Clip(&'a BodyOp),
    Bore(&'a BodyOp),
}

/// Meshes `body` from its `BodyOp`s. Errors name the body and the reason;
/// callers fall back to their previous preview, never to a coarser canonical
/// geometry.
pub fn mesh_body(body: &CaseBody, options: &PreviewOptions) -> Result<PreviewMesh, String> {
    if body.ops.is_empty() {
        return Err(format!("body {}: no BodyOps to mesh", body.id));
    }
    let mut band_ops = Vec::with_capacity(body.ops.len());
    let mut cuts = Vec::new();
    for op in &body.ops {
        match op {
            BodyOp::ClipPlane { .. } => cuts.push(MeshCut::Clip(op)),
            BodyOp::CrossBore { .. } => cuts.push(MeshCut::Bore(op)),
            // The chamfer cutter derives from the body's current extreme cap,
            // so it does not commute with an earlier cut (a typing-wedge clip
            // replaces the bottom it would bevel). Fall back instead of
            // bevelling the uncut stock.
            BodyOp::PerimeterChamfer { .. } if !cuts.is_empty() => {
                return Err(format!(
                    "body {}: PerimeterChamfer {} follows a ClipPlane/CrossBore",
                    body.id,
                    op.id()
                ));
            }
            BodyOp::Extrude { .. } | BodyOp::UnionPrism { .. } | BodyOp::UnionCylinder { .. }
                if !cuts.is_empty() =>
            {
                return Err(format!(
                    "body {}: additive op {} follows a ClipPlane/CrossBore",
                    body.id,
                    op.id()
                ));
            }
            _ => band_ops.push(op),
        }
    }
    let mut faces =
        bands::sweep(&band_ops, options).map_err(|err| format!("body {}: {err}", body.id))?;
    for cut in cuts {
        let result = match cut {
            MeshCut::Clip(BodyOp::ClipPlane { origin, normal, .. }) => {
                clip::clip_plane(&mut faces, *origin, *normal, options)
            }
            MeshCut::Bore(BodyOp::CrossBore {
                origin,
                axis,
                radius,
                depth,
                ..
            }) => cross_bore::cross_bore(&mut faces, *origin, *axis, *radius, *depth, options),
            MeshCut::Clip(op) | MeshCut::Bore(op) => {
                Err(format!("op {} is not a mesh-level cut", op.id()))
            }
        };
        result.map_err(|err| format!("body {}: {err}", body.id))?;
    }
    let mut mesh = PreviewMesh {
        id: body.id.clone(),
        ..PreviewMesh::default()
    };
    triangulate::emit(&faces, &body.pose, &mut mesh)
        .map_err(|err| format!("body {}: {err}", body.id))?;
    edges::emit(&faces, &body.pose, &mut mesh);
    Ok(mesh)
}
