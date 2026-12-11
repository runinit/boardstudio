//! Direct preview of planar bands and trailing half-space cuts.
mod chamfer;
mod mesh;
mod ops;
mod ring;
mod surface;

use super::{
    build::{case_context, is_pure_flat_sheet, layered_and_3d_ops, preview_flat_sheet_mesh},
    validation::check_coordinates,
};
use crate::mesh::{MeshBuffers, Point3, Vector3, place_triangle, push_generated_triangle};
use boardstudio_contracts::{BodyOp, PreparedCaseIR};
use ops::{preview_ops, preview_regions};
use surface::{ClipError, clip, surface_components};

fn clip_plane_straddles_cone(ops: &[BodyOp], clips: &[BodyOp]) -> bool {
    if clips.is_empty()
        || !ops
            .iter()
            .any(|op| matches!(op, BodyOp::SubtractCone { .. }))
    {
        return false;
    }
    let cones = ops.iter().filter_map(|op| match op {
        BodyOp::SubtractCone {
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => Some(([at.x, at.y], r_bottom.max(*r_top), [*z_min, *z_max])),
        _ => None,
    });
    for clip_op in clips {
        let BodyOp::ClipPlane { origin, normal, .. } = clip_op else {
            continue;
        };
        let length = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
        if !length.is_finite() || length <= 1e-12 {
            return true;
        }
        let n = [normal.x / length, normal.y / length, normal.z / length];
        for ([cx, cy], r_max, [z0, z1]) in cones.clone() {
            // Sample the cone's bounding cylinder; a straddling plane trims it.
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for sx in [-1., 1.] {
                for sy in [-1., 1.] {
                    for &z in &[z0, z1] {
                        let d = (cx + sx * r_max - origin.x) * n[0]
                            + (cy + sy * r_max - origin.y) * n[1]
                            + (z - origin.z) * n[2];
                        min = min.min(d);
                        max = max.max(d);
                    }
                }
            }
            // Match exact clip's `is_cut` tolerance (`B_REP_EPS`):
            // preview must defer exactly the straddles exact cuts.
            if min < -super::brep3d::B_REP_EPS && max > super::brep3d::B_REP_EPS {
                return true;
            }
        }
    }
    false
}

pub fn build(input: &PreparedCaseIR) -> Result<Option<MeshBuffers>, String> {
    case_context(input, || check_coordinates(input))?;
    if input.body.pcb_source.is_some()
        || input.body.ops.iter().any(|op| {
            matches!(
                op,
                BodyOp::CrossBore { .. } | BodyOp::SubtractSlopedPocket { .. }
            )
        })
    {
        return Ok(None);
    }
    if is_pure_flat_sheet(input) {
        return Ok(preview_flat_sheet_mesh(input).ok().flatten());
    }
    let (triangles, clips) = if input.body.ops.is_empty() {
        (preview_regions(input), &[][..])
    } else {
        let Ok((ops, clips)) = layered_and_3d_ops(input) else {
            return Ok(None);
        };
        // The exact B-rep trimmer rejects any ClipPlane that trims a conical
        // surface (brep3d/clip.rs), while the faceted preview would silently
        // succeed. Defer when a trailing plane cuts a cone envelope so preview
        // never disagrees with exact.
        if clip_plane_straddles_cone(ops, clips) {
            return Ok(None);
        }
        (preview_ops(input, ops), clips)
    };
    let Some(mut triangles) = triangles.filter(|triangles| !triangles.is_empty()) else {
        return Ok(None);
    };
    for op in clips {
        match op {
            BodyOp::ClipPlane {
                id, origin, normal, ..
            } => {
                match clip(
                    &mut triangles,
                    Point3::new(origin.x, origin.y, origin.z),
                    Vector3::new(normal.x, normal.y, normal.z),
                ) {
                    Ok(changed) => {
                        if changed && !surface_components(&triangles, !input.body.allow_multi_shell)
                        {
                            return Ok(None);
                        }
                    }
                    Err(ClipError::Ambiguous) => return Ok(None),
                    Err(ClipError::Removed) => {
                        return case_context(input, || {
                            Err(format!("ClipPlane '{id}' removes entire solid"))
                        });
                    }
                }
            }
            BodyOp::PerimeterChamfer { size, top, .. } => {
                if chamfer::chamfer_triangles(&mut triangles, *size, *top).is_none()
                    || !surface_components(&triangles, !input.body.allow_multi_shell)
                {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
    }
    let pose = (!input.body.pose.is_identity()).then_some(input.body.pose);
    let mut mesh = MeshBuffers::default();
    mesh.positions.reserve(triangles.len().saturating_mul(9));
    mesh.normals.reserve(triangles.len().saturating_mul(9));
    for triangle in triangles {
        if push_generated_triangle(&mut mesh, place_triangle(triangle, pose)).is_err() {
            return Ok(None);
        }
    }
    Ok(Some(mesh))
}
