use super::{
    CadBounds, CadGeneratedAnalysis, CadGeneratedAnalysisRequest, CadJobError, CadMesh,
    CadOperation, CadRequest, CadResult, CadStepImportOptions, CadVendorStep,
    MAX_COLLISION_QUERY_BYTES, invalid_result, is_sha256_hex, triangle_tag_buffer_bytes,
    valid_body_meshes, valid_mesh_parts, valid_step_entity_id, validate_generated_analysis_request,
    validate_triangle_tag_buffers,
};
use crate::cad_qualification::{self, AnalysisMesh, AnalysisRef, Source, SourceQualification};

pub(super) fn validate_result_payload(
    request: &CadRequest,
    result: &CadResult,
) -> Result<(), CadJobError> {
    match request.operation {
        CadOperation::AnalyzeGeneratedBody => {
            let metadata = request
                .generated_analysis_request
                .as_ref()
                .ok_or_else(|| invalid_result("generated analysis omitted request metadata"))?;
            let revision = request.identity.revision;
            validate_generated_analysis_request(request.prepared.as_ref(), revision, metadata)
                .map_err(|reason| invalid_result(&reason))?;
            let analysis = result
                .generated_analysis
                .as_ref()
                .ok_or_else(|| invalid_result("generated analysis omitted payload"))?;
            validate_generated_analysis(metadata, revision, analysis)
                .map_err(|reason| invalid_result(&reason))
        }
        CadOperation::PrintKeycaps => Err(invalid_result(
            "printable keycaps require the keycap request adapter",
        )),
        CadOperation::Preview => validate_preview(request, result),
        CadOperation::Exact => validate_exact(request, result),
        CadOperation::ExportStep if !valid_step_bytes(&result.step) => {
            Err(invalid_result("STEP export omitted valid STEP data"))
        }
        CadOperation::ExportStep => Ok(()),
        CadOperation::ExportStl => validate_stl_export(request, result),
        CadOperation::ReadStep => validate_step_import(request, result),
        CadOperation::CollisionQuery => Err(invalid_result(
            "collision query requires validate_collision_reply",
        )),
    }
}

fn valid_mesh(mesh: &CadMesh) -> bool {
    valid_mesh_parts(&mesh.positions, &mesh.normals, 3)
}

fn valid_bounds(bounds: &CadBounds) -> bool {
    bounds
        .min
        .iter()
        .chain(&bounds.max)
        .all(|value| value.is_finite())
        && (0..3).all(|axis| bounds.min[axis] <= bounds.max[axis])
}

fn valid_step_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ISO-10303-21;") && bytes.len() <= 32 * 1024 * 1024
}

fn validate_preview(request: &CadRequest, result: &CadResult) -> Result<(), CadJobError> {
    let prepared = request
        .prepared
        .as_ref()
        .ok_or_else(|| invalid_result("preview has no prepared bodies"))?;
    let expected_ids = prepared.bodies.iter().map(|body| body.body.id.as_str());
    if !valid_body_meshes(&result.bodies, expected_ids, 3) {
        return Err(invalid_result(
            "preview body meshes are missing, malformed, or out of order",
        ));
    }
    if result
        .preview_body_ids
        .iter()
        .any(|id| !result.bodies.iter().any(|body| &body.id == id))
    {
        return Err(invalid_result("preview metadata names an unknown body"));
    }
    Ok(())
}

fn validate_exact(request: &CadRequest, result: &CadResult) -> Result<(), CadJobError> {
    let invalid_geometry = "exact assembly mesh, bodies, or supplied bounds are invalid";
    if !valid_step_bytes(&result.step) {
        return Err(invalid_result("exact assembly omitted valid STEP data"));
    }
    if !result.mesh.as_ref().is_some_and(valid_mesh)
        || !result.bounds.as_ref().is_none_or(valid_bounds)
    {
        return Err(invalid_result(invalid_geometry));
    }
    if let Some(prepared) = request.prepared.as_ref() {
        let expected_ids = prepared.bodies.iter().map(|body| body.body.id.as_str());
        if !valid_body_meshes(&result.bodies, expected_ids, 3) {
            return Err(invalid_result(
                "exact assembly body meshes are missing, malformed, or out of order",
            ));
        }
    } else if result.bodies.is_empty()
        || result
            .bodies
            .iter()
            .any(|body| body.id.is_empty() || !valid_mesh_parts(&body.positions, &body.normals, 3))
    {
        return Err(invalid_result(invalid_geometry));
    }
    Ok(())
}

fn validate_stl_export(request: &CadRequest, result: &CadResult) -> Result<(), CadJobError> {
    let bytes = result
        .stl
        .as_deref()
        .ok_or_else(|| invalid_result("STL export omitted bytes"))?;
    let report = result
        .stl_report
        .as_ref()
        .ok_or_else(|| invalid_result("STL export omitted its verification report"))?;
    let triangle_count = bytes
        .get(80..84)
        .and_then(|count| count.try_into().ok())
        .map(u32::from_le_bytes);
    if triangle_count != Some(report.triangles)
        || 84 + 50 * u64::from(report.triangles) != bytes.len() as u64
        || report.triangles == 0
        || !report.watertight_f32
        || !report.manifold_f32
        || !positive_finite(report.volume_cm3)
        || report.deflection_mm != request.stl_options.unwrap_or_default().deflection_mm
        || !valid_bounds(&CadBounds {
            min: report.bounds_mm[0],
            max: report.bounds_mm[1],
        })
    {
        return Err(invalid_result(
            "binary STL does not match a valid verification report",
        ));
    }
    Ok(())
}

fn validate_step_import(request: &CadRequest, result: &CadResult) -> Result<(), CadJobError> {
    let expected_sha = request
        .source_sha256
        .as_deref()
        .filter(|sha| is_sha256_hex(sha))
        .ok_or_else(|| invalid_result("STEP import requires a canonical source SHA-256"))?;
    let expected_options = request
        .step_import_options
        .unwrap_or_default()
        .validate()
        .map_err(|reason| invalid_result(&reason))?;
    let (Some(mesh), Some(bounds)) = (
        result.mesh.as_ref().filter(|mesh| valid_mesh(mesh)),
        result.bounds.as_ref().filter(|bounds| valid_bounds(bounds)),
    ) else {
        return Err(invalid_result("STEP import mesh or bounds are invalid"));
    };
    let vendor_step = result
        .vendor_step
        .as_ref()
        .ok_or_else(|| invalid_result("STEP import omitted vendor STEP source metadata"))?;
    validate_vendor_step(expected_sha, expected_options, mesh, bounds, vendor_step)
        .map_err(|reason| invalid_result(&reason))
}

fn validate_surface_qualification(
    reference: &AnalysisRef,
    mesh: &AnalysisMesh,
    source: &SourceQualification,
    error_bound_mm: Option<f64>,
    tags: &[u32],
) -> Result<(), String> {
    cad_qualification::validate_analysis(reference, mesh, source, error_bound_mm)?;
    cad_qualification::validate_source_triangle_cap(mesh, source, tags.len())
}

fn valid_triangle_face_indices(positions: &[f64], tags: &[u32], occurrences: usize) -> bool {
    tags.len() == positions.len() / 9 && tags.iter().all(|&index| (index as usize) < occurrences)
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative_finite(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

pub fn validate_generated_analysis(
    metadata: &CadGeneratedAnalysisRequest,
    revision: u64,
    analysis: &CadGeneratedAnalysis,
) -> Result<(), String> {
    validate_generated_qualification(metadata, revision, analysis)?;
    if analysis.body_id != metadata.body_id
        || analysis.revision != revision
        || analysis.geometry_identity != metadata.geometry_identity
    {
        return Err("generated analysis belongs to another body, geometry or revision".into());
    }
    let selected_deflection_mm = metadata.target_deflection_mm.unwrap_or(0.1).min(0.1);
    if !metadata.target_deflection_mm.is_none_or(positive_finite)
        || !positive_finite(analysis.deflection_mm)
        || analysis.deflection_mm != selected_deflection_mm
        || !analysis
            .analysis_error_bound_mm
            .is_none_or(nonnegative_finite)
    {
        return Err("generated analysis has invalid or insufficient accuracy settings".into());
    }
    let positions = &analysis.surface_positions_mm_f64;
    let tags = &analysis.triangle_face_occurrence_indices;
    if !validate_triangle_tag_buffers(positions.len(), tags.len())
        || triangle_tag_buffer_bytes(positions.len(), tags.len())
            .is_none_or(|bytes| bytes > MAX_COLLISION_QUERY_BYTES)
        || positions.iter().any(|value| !value.is_finite())
        || !valid_triangle_face_indices(positions, tags, analysis.face_occurrences.len())
        || analysis
            .face_occurrences
            .iter()
            .any(|occurrence| occurrence.source_face_index as usize >= analysis.source_faces.len())
        || analysis
            .source_faces
            .iter()
            .any(|face| face.support_kind.trim().is_empty())
    {
        return Err("generated analysis mesh or retained face occurrences are invalid".into());
    }
    Ok(())
}

fn validate_generated_qualification(
    metadata: &CadGeneratedAnalysisRequest,
    revision: u64,
    analysis: &CadGeneratedAnalysis,
) -> Result<(), String> {
    match (
        &analysis.analysis_ref,
        &analysis.analysis_mesh,
        &analysis.source_qualification,
    ) {
        (Some(reference), Some(mesh), Some(source)) => {
            validate_surface_qualification(
                reference,
                mesh,
                source,
                analysis.analysis_error_bound_mm,
                &analysis.triangle_face_occurrence_indices,
            )?;
            if reference.source
                != (Source::GeneratedBody {
                    body_id: analysis.body_id.clone(),
                    revision,
                    geometry_identity: metadata.geometry_identity.clone(),
                })
                || mesh.settings.target_deflection_mm.map(f64::to_bits)
                    != metadata.target_deflection_mm.map(f64::to_bits)
                || mesh.settings.selected_deflection_mm.to_bits()
                    != analysis.deflection_mm.to_bits()
            {
                return Err("generated source descriptor does not match preparation".into());
            }
        }
        (None, None, None) if analysis.analysis_error_bound_mm.is_none() => {}
        _ => return Err("incomplete generated qualification metadata".into()),
    }
    Ok(())
}

pub fn validate_vendor_step(
    expected_sha: &str,
    expected_options: CadStepImportOptions,
    mesh: &CadMesh,
    bounds: &CadBounds,
    vendor_step: &CadVendorStep,
) -> Result<(), String> {
    validate_vendor_qualification(expected_sha, expected_options, vendor_step)?;
    if !is_sha256_hex(expected_sha)
        || !is_sha256_hex(&vendor_step.source_sha256)
        || vendor_step.source_sha256 != expected_sha
    {
        return Err("STEP import returned a mismatched or non-canonical sourceSha256".into());
    }
    let expected_options = expected_options.validate()?;
    vendor_step.import_options.validate()?;
    if !vendor_step.import_options.same_identity(expected_options) {
        return Err("STEP import returned mismatched import options".into());
    }
    validate_vendor_surfaces(mesh, vendor_step)?;
    validate_vendor_lines(vendor_step)?;
    validate_vendor_accuracy(expected_options, vendor_step)?;
    validate_vendor_bounds(bounds, vendor_step)
}

fn validate_vendor_qualification(
    expected_sha: &str,
    expected_options: CadStepImportOptions,
    vendor_step: &CadVendorStep,
) -> Result<(), String> {
    match (
        &vendor_step.analysis_ref,
        &vendor_step.analysis_mesh,
        &vendor_step.source_qualification,
    ) {
        (Some(reference), Some(descriptor), Some(source)) => {
            validate_surface_qualification(
                reference,
                descriptor,
                source,
                vendor_step.accuracy.analysis_error_bound_mm,
                &vendor_step.triangle_face_occurrence_indices,
            )?;
            if let SourceQualification::Bounded {
                source_precision_mm,
                ..
            } = source
            {
                let declared = vendor_step
                    .precision
                    .iter()
                    .flat_map(|precision| &precision.declarations)
                    .map(|declaration| declaration.millimetres)
                    .chain(
                        vendor_step
                            .face_occurrences
                            .iter()
                            .filter_map(|face| face.source_uncertainty_mm),
                    )
                    .fold(0_f64, f64::max);
                if *source_precision_mm < declared {
                    return Err("source qualification omits declared STEP precision".into());
                }
            }
            if reference.source
                != (Source::VendorStep {
                    source_sha256: expected_sha.to_owned(),
                    import_options: expected_options.into(),
                })
                || descriptor.settings.selected_deflection_mm.to_bits()
                    != vendor_step.accuracy.preview_deflection_mm.to_bits()
                || descriptor.settings.angular_rad.to_bits()
                    != vendor_step.accuracy.preview_angular_rad.to_bits()
            {
                return Err("vendor source descriptor does not match authenticated import".into());
            }
        }
        (None, None, None) if vendor_step.accuracy.analysis_error_bound_mm.is_none() => {}
        _ => return Err("incomplete vendor qualification metadata".into()),
    }
    Ok(())
}

fn matches_render_coordinates(source: &[f64], render: &[f32]) -> bool {
    source.len() == render.len()
        && source.iter().all(|value| value.is_finite())
        && source
            .iter()
            .zip(render)
            .all(|(source, render)| (*source as f32) == *render)
}

fn validate_vendor_surfaces(mesh: &CadMesh, vendor_step: &CadVendorStep) -> Result<(), String> {
    if !valid_mesh_parts(&mesh.positions, &mesh.normals, 9)
        || !matches_render_coordinates(&vendor_step.surface_positions_mm_f64, &mesh.positions)
    {
        return Err("STEP import surface buffers are missing or inconsistent".into());
    }
    if vendor_step.source_faces.is_empty()
        || vendor_step.source_faces.iter().any(|face| {
            !valid_step_entity_id(&face.solid_id)
                || !valid_step_entity_id(&face.face_id)
                || !valid_step_entity_id(&face.support_id)
                || face.support_kind.trim().is_empty()
        })
    {
        return Err("STEP import source face provenance is missing or invalid".into());
    }
    if vendor_step.face_occurrences.is_empty()
        || vendor_step.face_occurrences.iter().any(|face| {
            (face.source_face_index as usize) >= vendor_step.source_faces.len()
                || !valid_step_entity_id(&face.representation_id)
                || !face.source_uncertainty_mm.is_none_or(positive_finite)
                || !face.repair_displacement_mm.is_none_or(nonnegative_finite)
        })
    {
        return Err("STEP import face occurrence provenance is missing or invalid".into());
    }
    if !valid_triangle_face_indices(
        &vendor_step.surface_positions_mm_f64,
        &vendor_step.triangle_face_occurrence_indices,
        vendor_step.face_occurrences.len(),
    ) {
        return Err("STEP import triangle face occurrence indices are invalid".into());
    }
    Ok(())
}

fn validate_vendor_lines(vendor_step: &CadVendorStep) -> Result<(), String> {
    let segments = &vendor_step.line_segments_mm_f64;
    let render = &vendor_step.line_render_positions;
    let tags = &vendor_step.segment_line_occurrence_indices;
    let occurrences = &vendor_step.line_occurrences;
    if !segments.len().is_multiple_of(6)
        || tags.len() != segments.len() / 6
        || render.iter().any(|value| !value.is_finite())
        || !matches_render_coordinates(segments, render)
        || occurrences.iter().enumerate().any(|(index, line)| {
            line.line_occurrence_index as usize != index
                || !valid_step_entity_id(&line.trimmed_curve_id)
                || !valid_step_entity_id(&line.source_line_id)
                || !valid_step_entity_id(&line.curve_set_id)
                || !valid_step_entity_id(&line.representation_id)
                || !positive_finite(line.source_unit_to_mm)
                || line.placement_f64.iter().any(|value| !value.is_finite())
                || !line.declared_uncertainty_mm.is_none_or(positive_finite)
        })
        || tags
            .iter()
            .any(|index| (*index as usize) >= occurrences.len())
    {
        return Err("STEP import source line buffers or metadata are invalid".into());
    }
    Ok(())
}

fn validate_vendor_accuracy(
    expected_options: CadStepImportOptions,
    vendor_step: &CadVendorStep,
) -> Result<(), String> {
    if vendor_step.precision.iter().any(|precision| {
        !valid_step_entity_id(&precision.representation_id)
            || !valid_step_entity_id(&precision.context_id)
            || precision.declarations.iter().any(|declaration| {
                !valid_step_entity_id(&declaration.entity_id)
                    || !valid_step_entity_id(&declaration.length_unit_id)
                    || !positive_finite(declaration.millimetres)
            })
    }) {
        return Err("STEP import precision declarations are invalid".into());
    }
    let accuracy = &vendor_step.accuracy;
    if !positive_finite(accuracy.preview_deflection_mm)
        || !positive_finite(accuracy.preview_angular_rad)
        || !accuracy
            .analysis_error_bound_mm
            .is_none_or(nonnegative_finite)
        || !accuracy
            .selected_repair_budget_mm
            .is_none_or(positive_finite)
        || !accuracy
            .max_repair_displacement_mm
            .is_none_or(nonnegative_finite)
        || expected_options
            .target_deflection_mm
            .is_some_and(|target| accuracy.preview_deflection_mm > target)
        || !nonnegative_finite(accuracy.preview_floor_mm)
        || !nonnegative_finite(accuracy.preview_declared_multiplier)
        || !accuracy
            .max_sampled_support_residual_mm
            .is_none_or(nonnegative_finite)
    {
        return Err("STEP import accuracy metadata is invalid".into());
    }
    Ok(())
}

fn validate_vendor_bounds(bounds: &CadBounds, vendor_step: &CadVendorStep) -> Result<(), String> {
    let bounds_tolerance = if vendor_step.accuracy.bounds_from_source_geometry {
        0.03
    } else {
        0.0
    };
    let contains = |positions: &[f64]| {
        positions.len().is_multiple_of(3)
            && positions.as_chunks::<3>().0.iter().all(|point| {
                (0..3).all(|axis| {
                    bounds.min[axis] - bounds_tolerance <= point[axis]
                        && point[axis] <= bounds.max[axis] + bounds_tolerance
                })
            })
    };
    if !contains(&vendor_step.surface_positions_mm_f64)
        || !contains(&vendor_step.line_segments_mm_f64)
    {
        return Err("STEP import bounds omit returned surface or line coordinates".into());
    }
    Ok(())
}
