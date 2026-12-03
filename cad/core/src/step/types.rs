use super::records::Matrix4;
use super::units::precision::StepPrecision;
use super::wireframe::{self, StepLinePresentation};
use crate::layered::brep::Point3;
use crate::mesh::MeshBuffers;
use cgmath::InnerSpace;
use step_p21::ast::Exchange;

pub(super) const TOLERANCE_MM: f64 = 0.1;
/// Imported vendor STEP is preview/alignment geometry: deviations up to
/// `max(PREVIEW_DECLARED_MULTIPLIER * declared, PREVIEW_FLOOR_MM)` are accepted and recorded.
pub(super) const PREVIEW_FLOOR_MM: f64 = 0.02;
pub(super) const PREVIEW_DECLARED_MULTIPLIER: f64 = 2.0;

/// Definition geometry is always the immutable original source support.
#[derive(Clone, Debug, PartialEq)]
pub struct StepSourceFace {
    pub solid_id: u64,
    pub shell_index: usize,
    pub face_id: u64,
    pub support_id: u64,
    pub support_kind: String,
    /// RGBA components of the effective face or body color in the source.
    pub color: Option<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepFaceOccurrence {
    pub source_face: usize,
    pub occurrence: usize,
    pub representation_id: u64,
    pub source_uncertainty_mm: Option<f64>,
    pub repair_displacement_mm: f64,
}

/// Options controlling vendor STEP import and optional on-demand mesh refinement.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepImportOptions {
    pub preview_repair_budget_mm: Option<f64>,
    pub target_deflection_mm: Option<f64>,
}

pub(super) fn repair_allowance(
    budget: Option<f64>,
    uncertainty: Option<f64>,
    placement: Matrix4,
) -> f64 {
    let scale = placement
        .x
        .truncate()
        .magnitude()
        .max(placement.y.truncate().magnitude())
        .max(placement.z.truncate().magnitude());
    budget.unwrap_or_else(|| {
        (PREVIEW_DECLARED_MULTIPLIER * uncertainty.unwrap_or(0.0) * scale).max(PREVIEW_FLOOR_MM)
    })
}

/// Requested preview settings are not a certified analysis error bound.
#[derive(Clone, Debug, PartialEq)]
pub struct StepAccuracy {
    pub preview_deflection_mm: f64,
    pub preview_angular_rad: f64,
    pub analysis_error_bound_mm: Option<f64>,
    pub bounds_from_source_geometry: bool,
    pub mesh_closed_oriented: bool,
    /// Preview floor applied to source attachment bounds, in millimetres.
    pub preview_floor_mm: f64,
    /// Factor applied to the declared precision before the floor, so the effective
    /// attachment bound is `max(preview_declared_multiplier * declared, preview_floor_mm)`.
    pub preview_declared_multiplier: f64,
    /// Explicit per-file preview repair budget in millimetres, when supplied.
    pub selected_repair_budget_mm: Option<f64>,
    /// Unknown until the complete geometric repair path measures actual movement.
    pub max_repair_displacement_mm: Option<f64>,
    /// True when a measured attachment discrepancy or sampled support residual exceeded
    /// the declared precision, so a check passed only because of the preview allowance.
    /// Direction and endpoint-trim relaxations are not observable per check and are not
    /// reflected here.
    pub relaxed_beyond_declared_precision: bool,
    /// Boundary curves whose support incidence was accepted by sampling because exact
    /// certification was unsupported or inconclusive (preview geometry, not certified).
    pub sampled_support_checks: usize,
    /// Largest sampled boundary-to-support distance among those curves, in millimetres.
    pub max_sampled_support_residual_mm: Option<f64>,
    /// Faces the ordinary mesher left without triangles that were meshed from their shared
    /// boundary samples instead. Preview geometry within the preview deflection; the
    /// boundary vertices are the shared edge samples.
    pub fallback_meshed_faces: usize,
    /// Fallback triangles kept in the exact f64 analysis geometry whose f32 render projection
    /// collapses or reverses (a face finer than the f32 render grid at its placement). The render
    /// buffer carries the projected points, so these triangles draw as nothing or as a sliver of
    /// at most one render-grid step; the analysis buffers keep the full source coverage.
    pub render_degraded_fallback_triangles: usize,
    /// STEP triangles lost within the f32 coordinate rounding envelope.
    pub discarded_display_triangles: usize,
}

/// Owns immutable source definitions, transforms, bytes and source-tagged preview data.
/// Completeness gates are separate from topology and analysis qualification.
pub struct ImportedStep {
    pub(super) original_bytes: Vec<u8>,
    pub(super) analysis_options: StepImportOptions,
    pub(super) _original_source: Exchange,
    pub(super) solid_count: usize,
    pub(super) occurrences: Vec<(u64, Matrix4, u64)>,
    pub(super) bounds: [[f64; 3]; 2],
    pub(super) mesh: MeshBuffers,
    pub(super) preview_positions_f64: Vec<[f64; 3]>,
    pub(super) source_faces: Vec<StepSourceFace>,
    pub(super) face_occurrences: Vec<StepFaceOccurrence>,
    pub(super) triangle_faces: Vec<usize>,
    pub(super) precision: Vec<StepPrecision>,
    pub(super) accuracy: StepAccuracy,
    pub(super) wireframe: wireframe::Wireframe,
}

impl ImportedStep {
    /// The options this analysis mesh was imported with.
    pub(crate) fn analysis_options(&self) -> StepImportOptions {
        self.analysis_options
    }
    pub fn original_bytes(&self) -> &[u8] {
        &self.original_bytes
    }
    pub fn bounds(&self) -> [[f64; 3]; 2] {
        self.bounds
    }
    pub fn solid_count(&self) -> usize {
        self.solid_count
    }
    pub fn occurrence_count(&self) -> usize {
        self.occurrences.len()
    }
    /// Surface triangles only; non-surface curves require line-capable delivery.
    pub fn mesh(&self) -> &MeshBuffers {
        &self.mesh
    }
    pub fn preview_positions_f64(&self) -> &[[f64; 3]] {
        &self.preview_positions_f64
    }
    pub fn source_faces(&self) -> &[StepSourceFace] {
        &self.source_faces
    }
    pub fn face_occurrences(&self) -> &[StepFaceOccurrence] {
        &self.face_occurrences
    }
    /// One face-occurrence index per triangle; definition geometry stays shared.
    pub fn triangle_faces(&self) -> &[usize] {
        &self.triangle_faces
    }
    pub fn precision(&self) -> &[StepPrecision] {
        &self.precision
    }
    pub fn accuracy(&self) -> &StepAccuracy {
        &self.accuracy
    }

    /// Retained finite source lines, separate from the surface-only preview mesh.
    pub fn line_presentation(&self) -> StepLinePresentation<'_> {
        self.wireframe.presentation()
    }

    /// Post-import invariant suite. Returns Ok(()) if all cheap invariants hold,
    /// or a list of failure reasons. These are deterministic checks that catch
    /// incomplete or corrupt imports without per-route accounting.
    pub fn validate_invariants(&self) -> Result<(), Vec<String>> {
        let mut failures = Vec::new();

        // 1. Mesh is nonempty.
        if self.mesh.positions.is_empty() {
            failures.push("mesh has no positions".to_string());
        }

        // 2. No NaN or Inf vertices.
        for (i, v) in self.mesh.positions.iter().enumerate() {
            if !v.is_finite() {
                if failures.len() >= 10 {
                    failures.push("... (truncated)".to_string());
                    break;
                }
                failures.push(format!("mesh position {i} is not finite: {v}"));
            }
        }

        // 3. Bounds are finite.
        for (axis, range) in self.bounds.iter().enumerate() {
            for (i, v) in range.iter().enumerate() {
                if !v.is_finite() {
                    failures.push(format!("bounds[{axis}][{i}] is not finite: {v}"));
                }
            }
        }

        // 4. Source faces nonempty.
        if self.source_faces.is_empty() {
            failures.push("no source faces retained".to_string());
        }

        // 5. Triangle-face consistency: one face index per triangle.
        let triangle_count = self.mesh.positions.len() / 9;
        if !self.triangle_faces.is_empty() && self.triangle_faces.len() != triangle_count {
            failures.push(format!(
                "triangle_faces count ({}) != triangle count ({})",
                self.triangle_faces.len(),
                triangle_count
            ));
        }

        // 6. Bounds non-degenerate (min < max on at least one axis).
        let mut degenerate = true;
        for axis in 0..3 {
            if self.bounds[1][axis] > self.bounds[0][axis] {
                degenerate = false;
                break;
            }
        }
        if degenerate && !self.mesh.positions.is_empty() {
            failures.push("bounds are degenerate (zero volume)".to_string());
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures)
        }
    }
}

/// A fallback triangle carries source coverage only when its f64 cross product has at least one
/// representably nonzero component. Checking components (rather than the squared magnitude)
/// prevents a representably nonzero cross product of ~1e-200 from being treated as zero.
pub(super) fn fallback_triangle_has_representable_area(points: [Point3; 3]) -> bool {
    let cross = (points[1] - points[0]).cross(points[2] - points[0]);
    cross.x != 0.0 || cross.y != 0.0 || cross.z != 0.0
}

/// Appends the f32 projection of a positive-area fallback triangle whose render orientation does
/// not survive the projection. The normal is the exact f64 normal, so the render buffer remains
/// the f32 image of the analysis geometry. Ordinary faces keep the strict refusal.
pub(super) fn push_render_degraded_triangle(
    buffers: &mut MeshBuffers,
    points: [Point3; 3],
) -> Result<(), String> {
    let normal = (points[1] - points[0]).cross(points[2] - points[0]);
    let length = normal.x.hypot(normal.y).hypot(normal.z);
    if !length.is_finite() || length == 0.0 {
        return Err("fallback triangle lost its f64 area".into());
    }
    let normal = Point3::new(normal.x / length, normal.y / length, normal.z / length);
    if !normal.x.is_finite() || !normal.y.is_finite() || !normal.z.is_finite() {
        return Err("fallback triangle lost its f64 area".into());
    }
    for point in points {
        crate::mesh::append_point(&mut buffers.positions, point)
            .map_err(|_| "fallback triangle is outside the render range".to_string())?;
        crate::mesh::append_point(&mut buffers.normals, normal)
            .map_err(|_| "fallback triangle is outside the render range".to_string())?;
    }
    Ok(())
}

pub(super) fn closed_oriented_mesh(triangles: &[[Point3; 3]]) -> bool {
    // Preserve the imported STEP preview's existing 1e7 rounded coordinate policy.
    let point = |p: Point3| {
        (
            (p.x * 1e7).round() as i64,
            (p.y * 1e7).round() as i64,
            (p.z * 1e7).round() as i64,
        )
    };
    crate::mesh::closed_oriented_edges(triangles, |p| Some(point(p)))
}
