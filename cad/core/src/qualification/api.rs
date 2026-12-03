use super::final_trace;
use super::generated_qualification;
use super::types::{
    AnalysisMesh, Emission, Limits, MeshSettings, PreparedAnalysisMesh,
    PreparedGeneratedFaceOccurrence, PreparedVendorView, QueryEvidence, SourceLimits,
    SourceQualification,
};
use crate::{
    model::{ExactModel, GeneratedAnalysisMesh},
    step::ImportedStep,
};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_MESH: AtomicU64 = AtomicU64::new(1);

fn descriptor(settings: MeshSettings, generated: bool) -> Result<AnalysisMesh, String> {
    let token = NEXT_MESH
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |x| x.checked_add(1))
        .map_err(|_| "analysis identity exhausted")?;
    Ok(AnalysisMesh {
        version: "final-f64-v1".into(),
        mesh_identity: format!("final-f64-v1/{token}"),
        source_proof: if generated {
            "analytic-generated-v1"
        } else {
            "planar-final-v2"
        }
        .into(),
        settings,
        source_limits: if generated {
            SourceLimits::generated()
        } else {
            SourceLimits::planar()
        },
    })
}

fn source_report(
    bound: Result<[f64; 3], Vec<String>>,
    descriptor: &AnalysisMesh,
    generated: bool,
) -> SourceQualification {
    match bound {
        Ok([direct, precision, total]) => SourceQualification::Bounded {
            class: if generated {
                "analytic-generated"
            } else {
                "complete-native-line-plane"
            }
            .into(),
            version: if generated { 1 } else { 2 },
            direct_bound_mm: direct,
            source_precision_mm: precision,
            total_bound_mm: total,
            mesh_identity: descriptor.mesh_identity.clone(),
            accounting: "direct-includes-conversion-repair-trims-evaluation".into(),
        },
        Err(reasons) => SourceQualification::Unknown { reasons },
    }
}

/// Direct, source-precision and total mesh-error bounds in mm, or why none is proven.
type LocalMeshBound = Result<[f64; 3], Vec<String>>;

// Owner-side wrapper keeps the native AST and retained trace private.
fn prepare_qualified_emission(
    model: &ExactModel,
    target: Option<f64>,
) -> Result<(GeneratedAnalysisMesh, LocalMeshBound), String> {
    let mesh = crate::profile::mesh_profile_for_analysis(model, target)?;
    let (result, pose_margin_mm) = if model.pose().is_identity() {
        (final_trace::qualified_bound(model, &mesh), 0.0)
    } else {
        let pose = model.pose();
        pose.validate()?;
        let local_mesh = crate::profile::mesh_profile_for_analysis_local(model, target)?;
        let binding_ok = local_mesh.positions_mm_f64.len() == mesh.positions_mm_f64.len()
            && mesh.positions_mm_f64.len() == mesh.mesh.positions.len()
            && mesh
                .positions_mm_f64
                .iter()
                .zip(&mesh.mesh.positions)
                .all(|(&world, &rendered)| {
                    rendered.is_finite() && (world as f32).to_bits() == rendered.to_bits()
                })
            && local_mesh.triangle_face_occurrence_indices == mesh.triangle_face_occurrence_indices
            && local_mesh.source_faces == mesh.source_faces
            && mesh.mesh_closed_oriented;
        if !binding_ok {
            (
                generated_qualification::GeneratedQualification::Unknown {
                    reasons: vec!["posed analysis mesh binding mismatch".into()],
                },
                0.0,
            )
        } else {
            let mut max_vertex_err = 0.0_f64;
            let mut max_local_radius = 0.0_f64;
            let mut finite = true;
            for (local_chunk, world_chunk) in local_mesh
                .positions_mm_f64
                .as_chunks::<3>()
                .0
                .iter()
                .zip(mesh.positions_mm_f64.as_chunks::<3>().0)
            {
                let lp = boardstudio_contracts::Vec3 {
                    x: local_chunk[0],
                    y: local_chunk[1],
                    z: local_chunk[2],
                };
                let radius = (lp.x * lp.x + lp.y * lp.y + lp.z * lp.z).sqrt();
                let mapped = pose.transform_point(lp);
                let err = ((mapped.x - world_chunk[0]).powi(2)
                    + (mapped.y - world_chunk[1]).powi(2)
                    + (mapped.z - world_chunk[2]).powi(2))
                .sqrt();
                if !radius.is_finite() || !err.is_finite() {
                    finite = false;
                    break;
                }
                max_local_radius = max_local_radius.max(radius);
                max_vertex_err = max_vertex_err.max(err);
            }
            // Bound non-isometry from Pose3's 1e-6 orthonormal basis tolerance across local radius.
            let basis_margin = 3e-6 * max_local_radius;
            if finite && basis_margin.is_finite() && max_vertex_err <= 1e-9 {
                (
                    final_trace::qualified_bound(model, &local_mesh),
                    max_vertex_err + basis_margin,
                )
            } else {
                (
                    generated_qualification::GeneratedQualification::Unknown {
                        reasons: vec![
                            "posed analysis vertices diverge from local pose transform".into(),
                        ],
                    },
                    0.0,
                )
            }
        }
    };
    let bound = match result {
        generated_qualification::GeneratedQualification::Bounded {
            direct_bound_mm,
            source_precision_mm,
            total_bound_mm,
            ..
        } => Ok([
            direct_bound_mm + pose_margin_mm,
            source_precision_mm,
            total_bound_mm + pose_margin_mm,
        ]),
        generated_qualification::GeneratedQualification::Unknown { reasons } => Err(reasons),
    };
    Ok((mesh, bound))
}

pub fn prepare_generated_analysis(
    model: &ExactModel,
    target: Option<f64>,
) -> Result<PreparedAnalysisMesh, String> {
    let (mesh, bound) = prepare_qualified_emission(model, target)?;
    let descriptor = descriptor(
        MeshSettings {
            target_deflection_mm: target,
            selected_deflection_mm: mesh.deflection_mm,
            angular_rad: mesh.angular_rad,
            preview_repair_budget_mm: None,
        },
        true,
    )?;
    let source = source_report(bound, &descriptor, true);
    let occurrences = mesh
        .source_faces
        .iter()
        .enumerate()
        .map(|(index, face)| PreparedGeneratedFaceOccurrence {
            source_face_index: index,
            solid_occurrence_index: face.solid_index,
        })
        .collect();
    Ok(PreparedAnalysisMesh::new(
        Emission::Generated { mesh, occurrences },
        descriptor,
        source,
    ))
}

pub fn prepare_vendor_analysis(model: &ImportedStep) -> Result<PreparedAnalysisMesh, String> {
    let options = model.analysis_options();
    let settings = MeshSettings {
        target_deflection_mm: options.target_deflection_mm,
        selected_deflection_mm: model.accuracy().preview_deflection_mm,
        angular_rad: model.accuracy().preview_angular_rad,
        preview_repair_budget_mm: options.preview_repair_budget_mm,
    };
    let descriptor = descriptor(settings, false)?;
    let bound = crate::collision_qualification::asset_bound(model);
    let source = source_report(bound, &descriptor, false);
    let emission = Emission::Vendor {
        positions: model.preview_positions_f64().to_vec(),
        tags: model.triangle_faces().to_vec(),
        faces: model.source_faces().to_vec(),
        occurrences: model.face_occurrences().to_vec(),
    };
    Ok(PreparedAnalysisMesh::new(emission, descriptor, source))
}

/// Restore a default preview emission without granting source accuracy evidence.
pub fn prepare_baked_vendor_preview(
    view: PreparedVendorView<'_>,
    selected_deflection_mm: f64,
    angular_rad: f64,
    reasons: Vec<String>,
) -> Result<PreparedAnalysisMesh, String> {
    let descriptor = descriptor(
        MeshSettings {
            target_deflection_mm: None,
            selected_deflection_mm,
            angular_rad,
            preview_repair_budget_mm: None,
        },
        false,
    )?;
    Ok(PreparedAnalysisMesh::new(
        Emission::Vendor {
            positions: view.positions_mm_f64.to_vec(),
            tags: view.triangle_face_occurrence_indices.to_vec(),
            faces: view.source_faces.to_vec(),
            occurrences: view.face_occurrences.to_vec(),
        },
        descriptor,
        SourceQualification::Unknown { reasons },
    ))
}

pub fn verify_analysis_pair(
    left: &PreparedAnalysisMesh,
    right: &PreparedAnalysisMesh,
    rows: [[f64; 16]; 2],
    limits: Limits,
) -> QueryEvidence {
    crate::collision_qualification::prepared_pair([left, right], rows, limits)
}
