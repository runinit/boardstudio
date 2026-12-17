//! Canonical serde wire DTOs for vendor STEP imports and generated-body analysis.
//!
//! Shared by `cad/wasm` (provider serialization) and
//! `web/crates/worker-host` (worker/main-thread protocol). Field names, types,
//! and serde attributes are the exact wire contract: `camelCase` renaming,
//! explicit `null` for unset optionals (no `skip_serializing_if` beyond the
//! pre-existing `color` omission), and full-fidelity JSON for the typed-array
//! buffers when serialized through serde. The provider's zero-JSON
//! typed-array transfer paths build JS objects without serializing those
//! buffers (see `cad/wasm` vendor/generated emission); this module only owns
//! the field definitions both sides agree on.

use crate::qualification::{AnalysisMesh, AnalysisRef, CadStepImportOptions, SourceQualification};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadVendorStep {
    pub analysis_ref: Option<AnalysisRef>,
    pub analysis_mesh: Option<AnalysisMesh>,
    pub source_qualification: Option<SourceQualification>,
    pub source_sha256: String,
    #[serde(default)]
    pub import_options: CadStepImportOptions,
    pub surface_positions_mm_f64: Vec<f64>,
    pub source_faces: Vec<CadStepSourceFace>,
    pub face_occurrences: Vec<CadStepFaceOccurrence>,
    pub triangle_face_occurrence_indices: Vec<u32>,
    pub line_segments_mm_f64: Vec<f64>,
    pub line_render_positions: Vec<f32>,
    pub line_occurrences: Vec<CadStepLineOccurrence>,
    pub segment_line_occurrence_indices: Vec<u32>,
    pub precision: Vec<CadStepPrecision>,
    pub accuracy: CadStepAccuracy,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepSourceFace {
    pub solid_id: String,
    pub shell_index: u32,
    pub face_id: String,
    pub support_id: String,
    pub support_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 4]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepFaceOccurrence {
    pub source_face_index: u32,
    pub solid_occurrence_index: u32,
    pub representation_id: String,
    pub source_uncertainty_mm: Option<f64>,
    pub repair_displacement_mm: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepLineOccurrence {
    pub line_occurrence_index: u32,
    pub trimmed_curve_id: String,
    pub source_line_id: String,
    pub curve_set_id: String,
    pub representation_id: String,
    pub source_unit_to_mm: f64,
    pub placement_f64: [f64; 16],
    pub declared_uncertainty_mm: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepPrecision {
    pub representation_id: String,
    pub context_id: String,
    pub geometric_dimension: Option<u32>,
    pub declarations: Vec<CadStepUncertainty>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepUncertainty {
    pub entity_id: String,
    pub length_unit_id: String,
    pub millimetres: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CadStepAccuracy {
    pub preview_deflection_mm: f64,
    pub preview_angular_rad: f64,
    pub analysis_error_bound_mm: Option<f64>,
    pub selected_repair_budget_mm: Option<f64>,
    pub max_repair_displacement_mm: Option<f64>,
    pub bounds_from_source_geometry: bool,
    pub mesh_closed_oriented: bool,
    pub preview_floor_mm: f64,
    pub preview_declared_multiplier: f64,
    pub relaxed_beyond_declared_precision: bool,
    pub sampled_support_checks: u32,
    pub max_sampled_support_residual_mm: Option<f64>,
    pub fallback_meshed_faces: u32,
    pub discarded_display_triangles: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedAnalysis {
    #[serde(default)]
    pub analysis_ref: Option<AnalysisRef>,
    #[serde(default)]
    pub analysis_mesh: Option<AnalysisMesh>,
    #[serde(default)]
    pub source_qualification: Option<SourceQualification>,
    pub body_id: String,
    pub revision: u64,
    pub geometry_identity: String,
    pub surface_positions_mm_f64: Vec<f64>,
    pub triangle_face_occurrence_indices: Vec<u32>,
    pub source_faces: Vec<CadGeneratedSourceFace>,
    pub face_occurrences: Vec<CadGeneratedFaceOccurrence>,
    pub analysis_error_bound_mm: Option<f64>,
    pub mesh_closed_oriented: bool,
    pub deflection_mm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedSourceFace {
    pub solid_index: u32,
    pub shell_index: u32,
    pub face_index: u32,
    pub support_kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadGeneratedFaceOccurrence {
    pub source_face_index: u32,
    pub solid_occurrence_index: u32,
}
