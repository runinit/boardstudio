use crate::layered::{
    brep::{Point3, Support},
    tessellation,
};
pub use crate::model::{ExactModel, GeneratedAnalysisMesh, GeneratedSourceFace};
pub(crate) use crate::model::{closed_oriented_shell_triangles, shell_signed_volume};
use crate::{mesh::MeshBuffers, mesh::push_generated_triangle};
use boardstudio_contracts::{ExportMeshOptions, Pose3};

const PROFILE_MESH_TOLERANCE_MM: f64 = 0.1;
pub(crate) const PROFILE_EDGE_ANGULAR_TOLERANCE_RAD: f64 = 0.5;
const PREVIEW_MESH_OPTIONS: ExportMeshOptions = ExportMeshOptions {
    deflection_mm: PROFILE_MESH_TOLERANCE_MM,
    angular_rad: PROFILE_EDGE_ANGULAR_TOLERANCE_RAD,
};

/// Tessellates exact profile solids into complete, oriented triangle buffers.
pub fn mesh_profile(model: &ExactModel) -> Result<MeshBuffers, String> {
    mesh_with_options(model, PREVIEW_MESH_OPTIONS)
}

/// Tessellates exact profile solids and returns the total tessellation retry count across shells.
pub fn mesh_profile_with_retries(model: &ExactModel) -> Result<(MeshBuffers, u32), String> {
    mesh_with_options_and_retries(model, PREVIEW_MESH_OPTIONS)
}

/// Tessellates profile solids at the requested manufacturing tolerances.
pub fn mesh_profile_for_export(
    model: &ExactModel,
    options: ExportMeshOptions,
) -> Result<MeshBuffers, String> {
    tessellation::validate_options(options)?;
    mesh_with_options(model, options)
}

fn mesh_with_options(
    model: &ExactModel,
    options: ExportMeshOptions,
) -> Result<MeshBuffers, String> {
    mesh_with_options_and_retries(model, options).map(|(mesh, _)| mesh)
}

fn mesh_with_options_and_retries(
    model: &ExactModel,
    options: ExportMeshOptions,
) -> Result<(MeshBuffers, u32), String> {
    let pose = model.tessellation_pose()?;
    let mut result = MeshBuffers::default();
    let mut retries: u32 = 0;
    for (shell, (topology, faces)) in model.shells().enumerate() {
        let (meshes, shell_retries) = tessellation::tessellate_with_retries(
            topology,
            faces,
            options.deflection_mm,
            options.angular_rad,
        )
        .map_err(|error| format!("Generated shell {shell}: {error}"))?;
        retries = retries.saturating_add(shell_retries);
        let tri_count: usize = meshes.iter().map(|m| m.triangles.len()).sum();
        result.positions.reserve(tri_count * 9);
        result.normals.reserve(tri_count * 9);
        for points in meshes
            .iter()
            .flat_map(tessellation::FaceMesh::triangle_points)
        {
            push_generated_triangle(&mut result, crate::mesh::place_triangle(points, pose))?;
        }
    }
    if result.positions.is_empty() {
        return Err("Generated case produced an empty mesh".into());
    }
    Ok((result, retries))
}

/// Tessellates exact generated case/PCB solids into f64 analysis buffers with per-face
/// provenance. Requested tolerances do not certify source-to-mesh error.
pub fn mesh_profile_for_analysis(
    model: &ExactModel,
    target_deflection_mm: Option<f64>,
) -> Result<GeneratedAnalysisMesh, String> {
    emit_analysis(model, target_deflection_mm, model.tessellation_pose()?)
}

pub(crate) fn mesh_profile_for_analysis_local(
    model: &ExactModel,
    target_deflection_mm: Option<f64>,
) -> Result<GeneratedAnalysisMesh, String> {
    emit_analysis(model, target_deflection_mm, None)
}

struct EmittedFace<T> {
    support_kind: &'static str,
    triangles: T,
}

fn emit_analysis(
    model: &ExactModel,
    target_deflection_mm: Option<f64>,
    pose: Option<Pose3>,
) -> Result<GeneratedAnalysisMesh, String> {
    let deflection_mm = match target_deflection_mm {
        Some(target) => {
            if !target.is_finite() || target <= 0.0 {
                return Err("targetDeflectionMm must be finite and positive".into());
            }
            target.min(PROFILE_MESH_TOLERANCE_MM)
        }
        None => PROFILE_MESH_TOLERANCE_MM,
    };

    let mut mesh = MeshBuffers::default();
    let mut positions_mm_f64 = Vec::new();
    let mut source_faces = Vec::new();
    let mut triangle_face_occurrence_indices = Vec::new();
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let mut mesh_closed_oriented = true;

    type Triangles = tessellation::FaceMesh;
    let mut emit_shell = |solid_index,
                          shell_index,
                          faces: Vec<EmittedFace<Triangles>>|
     -> Result<(bool, f64), String> {
        let mut shell_triangles = Vec::new();
        for (face_index, face) in faces.into_iter().enumerate() {
            let EmittedFace {
                triangles,
                support_kind,
            } = face;
            let occurrence_index = source_faces.len();
            source_faces.push(GeneratedSourceFace {
                solid_index,
                shell_index,
                face_index,
                support_kind: support_kind.into(),
            });
            let count_before = triangle_face_occurrence_indices.len();
            let mut emit_triangle = |points: [Point3; 3]| -> Result<(), String> {
                let points = crate::mesh::place_triangle(points, pose);
                push_generated_triangle(&mut mesh, points)?;
                shell_triangles.push(points);
                for point in points {
                    for (axis, coord) in [point.x, point.y, point.z].into_iter().enumerate() {
                        if !coord.is_finite() {
                            return Err(
                                "Generated case produced a non-finite analysis coordinate".into()
                            );
                        }
                        bounds[0][axis] = bounds[0][axis].min(coord);
                        bounds[1][axis] = bounds[1][axis].max(coord);
                        positions_mm_f64.push(coord);
                    }
                }
                triangle_face_occurrence_indices.push(occurrence_index);
                Ok(())
            };
            for points in triangles.triangle_points() {
                emit_triangle(points)?;
            }
            if triangle_face_occurrence_indices.len() == count_before {
                return Err(format!(
                    "Generated case face {face_index} produced no triangles"
                ));
            }
        }
        let closed = closed_oriented_shell_triangles(&shell_triangles);
        Ok((closed, shell_signed_volume(shell_triangles.into_iter())))
    };

    for (solid_index, (topology, shell)) in model.shells().enumerate() {
        let generated = tessellation::tessellate(
            topology,
            shell,
            deflection_mm,
            PROFILE_EDGE_ANGULAR_TOLERANCE_RAD,
        )?;
        let faces = shell
            .iter()
            .zip(generated)
            .map(|(face, mesh)| EmittedFace {
                support_kind: match face.support {
                    Support::Plane { .. } => "PLANE",
                    Support::Round { .. } => "REVOLUTION_SURFACE",
                },
                triangles: mesh,
            })
            .collect();
        let (closed, volume) = emit_shell(solid_index, 0, faces)?;
        mesh_closed_oriented &= closed;
        // Native shells already have exact oriented incidence; still check
        // positive volume on the emitted triangles.
        if !volume.is_finite() || volume <= 0. {
            return Err("Generated case has nonpositive mesh volume".into());
        }
    }
    if positions_mm_f64.is_empty()
        || bounds.iter().flatten().any(|v| !v.is_finite())
        || (0..3).any(|axis| bounds[0][axis] > bounds[1][axis])
    {
        return Err("Generated case produced an empty or invalid analysis mesh".into());
    }
    Ok(GeneratedAnalysisMesh {
        mesh,
        positions_mm_f64,
        source_faces,
        triangle_face_occurrence_indices,
        bounds,
        analysis_error_bound_mm: None,
        mesh_closed_oriented,
        deflection_mm,
        angular_rad: PROFILE_EDGE_ANGULAR_TOLERANCE_RAD,
    })
}

#[cfg(test)]
mod analysis_tests {
    use super::*;

    #[test]
    fn generated_topology_does_not_weld_an_open_submicron_gap() {
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(1.0, 0.0, 0.0);
        let c = Point3::new(0.0, 1.0, 0.0);
        let d = Point3::new(0.0, 0.0, 1.0);
        let mut triangles = [[a, c, b], [a, b, d], [a, d, c], [b, c, d]];
        assert!(closed_oriented_shell_triangles(&triangles));
        triangles[0][0].x = 1e-9;
        assert!(
            !closed_oriented_shell_triangles(&triangles),
            "topology metadata must not silently weld a gap"
        );
    }
}
