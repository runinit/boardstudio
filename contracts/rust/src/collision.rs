//! Leaf types and checks shared by the host and the CAD worker for collision queries.

use crate::qualification::{self, AnalysisMesh, AnalysisRef, Limits};
use serde::{Deserialize, Serialize};

/// Maximum integer representable without loss of precision in JavaScript numbers (`2^53 - 1`).
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Aggregate byte cap across transferred triangle + provenance tag buffers (64 MiB).
pub const MAX_PAIR_BUFFER_BYTES: usize = 64 * 1024 * 1024;

/// Options that choose how a vendor STEP is imported for a collision operand.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CadStepImportOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_repair_budget_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_deflection_mm: Option<f64>,
}

impl CadStepImportOptions {
    pub fn validate(self) -> Result<Self, String> {
        if self
            .target_deflection_mm
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        {
            return Err("STEP targetDeflectionMm must be finite and positive".into());
        }
        if let Some(budget) = self.preview_repair_budget_mm
            && (!budget.is_finite() || budget <= 0.0)
        {
            return Err("STEP previewRepairBudgetMm must be finite and positive".into());
        }
        Ok(self)
    }

    pub fn same_identity(self, other: Self) -> bool {
        if self.target_deflection_mm.map(f64::to_bits)
            != other.target_deflection_mm.map(f64::to_bits)
            || self.validate().is_err()
            || other.validate().is_err()
        {
            return false;
        }
        match (
            self.preview_repair_budget_mm,
            other.preview_repair_budget_mm,
        ) {
            (None, None) => true,
            (Some(a), Some(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }
}

/// True for a lowercase hexadecimal SHA-256 digest.
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AffineTransformError {
    NonFinite,
    NotAffine,
    Singular,
}

impl std::fmt::Display for AffineTransformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NonFinite => "row transform contains non-finite values",
            Self::NotAffine => "row transform is not an affine 4x4 matrix",
            Self::Singular => "row transform has a singular linear part",
        })
    }
}

impl std::error::Error for AffineTransformError {}

/// Checks that a row-major 4x4 placement is finite, affine and invertible.
pub fn validate_affine_row_transform(matrix: &[f64; 16]) -> Result<(), AffineTransformError> {
    if matrix.iter().any(|value| !value.is_finite()) {
        return Err(AffineTransformError::NonFinite);
    }
    if [matrix[3], matrix[7], matrix[11], matrix[15]] != [0.0, 0.0, 0.0, 1.0] {
        return Err(AffineTransformError::NotAffine);
    }
    let det = matrix[0] * (matrix[5] * matrix[10] - matrix[6] * matrix[9])
        - matrix[4] * (matrix[1] * matrix[10] - matrix[2] * matrix[9])
        + matrix[8] * (matrix[1] * matrix[6] - matrix[2] * matrix[5]);
    if !det.is_finite() || det.abs() <= 1e-12 {
        return Err(AffineTransformError::Singular);
    }
    Ok(())
}

/// True when `positions` holds at least one triangle (`positions % 9 == 0`) and `tags` matches triangle count.
pub fn validate_triangle_tag_buffers(positions: usize, tags: usize) -> bool {
    positions != 0 && positions.is_multiple_of(9) && tags == positions / 9
}

pub fn triangle_tag_buffer_bytes(positions: usize, tags: usize) -> Option<usize> {
    positions
        .checked_mul(size_of::<f64>())?
        .checked_add(tags.checked_mul(size_of::<u32>())?)
}

pub fn checked_pair_buffer_bytes(
    left_positions_len: usize,
    left_tags_len: usize,
    right_positions_len: usize,
    right_tags_len: usize,
) -> Result<usize, String> {
    let total = triangle_tag_buffer_bytes(left_positions_len, left_tags_len)
        .and_then(|left| {
            left.checked_add(triangle_tag_buffer_bytes(
                right_positions_len,
                right_tags_len,
            )?)
        })
        .ok_or_else(|| "Collision pair buffer sizes overflow usize".to_string())?;
    if total > MAX_PAIR_BUFFER_BYTES {
        return Err(format!(
            "Collision pair buffers ({total} bytes) exceed the {MAX_PAIR_BUFFER_BYTES} byte limit"
        ));
    }
    Ok(total)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawCollisionOperand {
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_geometry_identity: Option<String>,
    #[serde(default)]
    pub import_options: CadStepImportOptions,
    pub row_transform_f64: [f64; 16],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawCollisionQuery {
    pub left: RawCollisionOperand,
    pub right: RawCollisionOperand,
    pub clearance_threshold_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_accuracy_mm: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualifiedCollisionOperand {
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_geometry_identity: Option<String>,
    #[serde(default)]
    pub import_options: CadStepImportOptions,
    pub row_transform_f64: [f64; 16],
    pub analysis_ref: Option<AnalysisRef>,
    pub analysis_mesh: Option<AnalysisMesh>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualifiedCollisionQuery {
    pub left: QualifiedCollisionOperand,
    pub right: QualifiedCollisionOperand,
    pub clearance_threshold_mm: f64,
    #[serde(deserialize_with = "qualification::nullable")]
    pub requested_accuracy_mm: Option<f64>,
    pub qualification_limits: Limits,
}

impl QualifiedCollisionOperand {
    pub fn to_raw(&self) -> RawCollisionOperand {
        RawCollisionOperand {
            model_id: self.model_id.clone(),
            source_sha256: self.source_sha256.clone(),
            generated_geometry_identity: self.generated_geometry_identity.clone(),
            import_options: self.import_options,
            row_transform_f64: self.row_transform_f64,
        }
    }

    pub fn validate_base(&self, side: &str) -> Result<(), String> {
        validate_operand_fields(
            &self.model_id,
            self.source_sha256.as_deref(),
            self.generated_geometry_identity.as_deref(),
            self.import_options,
            &self.row_transform_f64,
            side,
        )
    }
}

impl RawCollisionOperand {
    pub fn validate(&self, side: &str) -> Result<(), String> {
        validate_operand_fields(
            &self.model_id,
            self.source_sha256.as_deref(),
            self.generated_geometry_identity.as_deref(),
            self.import_options,
            &self.row_transform_f64,
            side,
        )
    }
}

impl QualifiedCollisionQuery {
    pub fn to_raw(&self) -> RawCollisionQuery {
        RawCollisionQuery {
            left: self.left.to_raw(),
            right: self.right.to_raw(),
            clearance_threshold_mm: self.clearance_threshold_mm,
            requested_accuracy_mm: self.requested_accuracy_mm,
        }
    }

    /// Validates shared limits, thresholds, operand identities, import options, and transforms
    /// (without checking qualification `analysis_ref` / `analysis_mesh` bindings).
    pub fn validate_base(&self) -> Result<(), String> {
        self.qualification_limits.validate()?;
        validate_query_thresholds(self.clearance_threshold_mm, self.requested_accuracy_mm)?;
        self.left.validate_base("left")?;
        self.right.validate_base("right")
    }
}

impl RawCollisionQuery {
    pub fn validate(&self) -> Result<(), String> {
        validate_query_thresholds(self.clearance_threshold_mm, self.requested_accuracy_mm)?;
        self.left.validate("left")?;
        self.right.validate("right")
    }
}

fn validate_query_thresholds(
    clearance_threshold_mm: f64,
    requested_accuracy_mm: Option<f64>,
) -> Result<(), String> {
    if !clearance_threshold_mm.is_finite() || clearance_threshold_mm < 0.0 {
        return Err(
            "Invalid collision query: clearanceThresholdMm must be finite and non-negative".into(),
        );
    }
    if let Some(accuracy) = requested_accuracy_mm
        && (!accuracy.is_finite() || accuracy <= 0.0)
    {
        return Err(
            "Invalid collision query: requestedAccuracyMm must be finite and positive".into(),
        );
    }
    Ok(())
}

fn validate_operand_fields(
    model_id: &str,
    source_sha256: Option<&str>,
    generated_geometry_identity: Option<&str>,
    import_options: CadStepImportOptions,
    row_transform_f64: &[f64; 16],
    side: &str,
) -> Result<(), String> {
    if model_id.trim().is_empty() {
        return Err(format!(
            "Invalid collision query: {side}.modelId must not be empty"
        ));
    }
    match (source_sha256, generated_geometry_identity) {
        (Some(sha), None) if is_sha256_hex(sha) => {}
        (None, Some(identity))
            if !identity.trim().is_empty() && import_options == CadStepImportOptions::default() => {
        }
        _ => {
            return Err(format!(
                "Invalid collision query: {side} requires exactly one valid sourceSha256 or generatedGeometryIdentity; generated operands require default STEP importOptions"
            ));
        }
    }
    import_options.validate()?;
    validate_affine_row_transform(row_transform_f64)
        .map_err(|error| format!("Invalid collision query: {side} {error}"))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TriangleProvenance {
    pub triangle_index: u32,
    pub face_occurrence_index: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrianglePairProvenance {
    pub left: TriangleProvenance,
    pub right: TriangleProvenance,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactWitness {
    pub triangles: TrianglePairProvenance,
    pub point1_mm: [f64; 3],
    pub point2_mm: [f64; 3],
    pub normal1: [f64; 3],
    pub normal2: [f64; 3],
    /// Parry's signed distance for this selected triangle-pair contact only.
    /// It is not a global mesh or solid penetration depth.
    pub triangle_pair_contact_dist_mm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ClosestPointsWitness {
    pub triangles: TrianglePairProvenance,
    pub point1_mm: [f64; 3],
    pub point2_mm: [f64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MeshObservation {
    #[serde(rename_all = "camelCase")]
    SurfaceIntersecting {
        intersection_triangles: TrianglePairProvenance,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contact_witness: Option<ContactWitness>,
    },
    #[serde(rename_all = "camelCase")]
    SurfaceSeparated {
        surface_distance_mm: f64,
        closest_points: ClosestPointsWitness,
    },
    #[serde(rename_all = "camelCase")]
    Uncertain {
        reason: String,
        #[serde(default)]
        partial_intersection: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [f64; 16] = [
        1., 0., 0., 0., //
        0., 1., 0., 0., //
        0., 0., 1., 0., //
        0., 0., 0., 1.,
    ];

    #[test]
    fn sha256_accepts_only_64_lowercase_hex_digits() {
        assert!(is_sha256_hex(&"a1".repeat(32)));
        assert!(!is_sha256_hex(&"A1".repeat(32)), "uppercase");
        assert!(!is_sha256_hex(&"a1".repeat(31)), "short");
        assert!(!is_sha256_hex(&format!("{}g", "a".repeat(63))), "non-hex");
    }

    #[test]
    fn affine_transform_accepts_a_rigid_motion_and_names_each_rejection() {
        let mut moved = IDENTITY;
        moved[12] = 5.;
        assert_eq!(validate_affine_row_transform(&moved), Ok(()));

        let mut not_finite = IDENTITY;
        not_finite[12] = f64::NAN;
        assert_eq!(
            validate_affine_row_transform(&not_finite),
            Err(AffineTransformError::NonFinite)
        );

        let mut projective = IDENTITY;
        projective[3] = 0.5;
        assert_eq!(
            validate_affine_row_transform(&projective),
            Err(AffineTransformError::NotAffine)
        );

        let mut flat = IDENTITY;
        flat[10] = 0.;
        assert_eq!(
            validate_affine_row_transform(&flat),
            Err(AffineTransformError::Singular)
        );
    }

    #[test]
    fn affine_transform_errors_display_user_facing_text() {
        assert_eq!(
            AffineTransformError::NonFinite.to_string(),
            "row transform contains non-finite values"
        );
        assert_eq!(
            AffineTransformError::NotAffine.to_string(),
            "row transform is not an affine 4x4 matrix"
        );
        assert_eq!(
            AffineTransformError::Singular.to_string(),
            "row transform has a singular linear part"
        );
    }

    #[test]
    fn step_import_options_reject_non_positive_values_and_compare_by_bits() {
        let valid = CadStepImportOptions {
            preview_repair_budget_mm: Some(0.03),
            target_deflection_mm: Some(0.01),
        };
        assert_eq!(valid.validate(), Ok(valid));
        for bad in [0., -1., f64::NAN, f64::INFINITY] {
            let target = CadStepImportOptions {
                target_deflection_mm: Some(bad),
                ..Default::default()
            };
            let budget = CadStepImportOptions {
                preview_repair_budget_mm: Some(bad),
                ..Default::default()
            };
            assert!(target.validate().is_err(), "target {bad}");
            assert!(budget.validate().is_err(), "budget {bad}");
        }
        assert!(valid.same_identity(valid));
        let finer = CadStepImportOptions {
            target_deflection_mm: Some(0.005),
            ..valid
        };
        assert!(!valid.same_identity(finer));
    }

    #[test]
    fn pair_buffer_budget_checks_overflow_and_limit() {
        let max_f64_elems = MAX_PAIR_BUFFER_BYTES / 8;
        assert!(checked_pair_buffer_bytes(max_f64_elems, 1, 0, 0).is_err());
        assert!(checked_pair_buffer_bytes(usize::MAX, 1, 1, 1).is_err());
        assert_eq!(checked_pair_buffer_bytes(9, 1, 9, 1).unwrap(), 152);
        assert!(validate_triangle_tag_buffers(9, 1));
        assert!(!validate_triangle_tag_buffers(0, 0));
        assert!(!validate_triangle_tag_buffers(8, 1));
    }

    #[test]
    fn qualified_query_to_raw_strips_v2_fields() {
        let sha = "a".repeat(64);
        let operand = QualifiedCollisionOperand {
            model_id: "m1".into(),
            source_sha256: Some(sha.clone()),
            generated_geometry_identity: None,
            import_options: CadStepImportOptions::default(),
            row_transform_f64: IDENTITY,
            analysis_ref: None,
            analysis_mesh: None,
        };
        let query = QualifiedCollisionQuery {
            left: operand.clone(),
            right: operand,
            clearance_threshold_mm: 0.5,
            requested_accuracy_mm: None,
            qualification_limits: Limits::default(),
        };
        query.validate_base().unwrap();
        let raw = query.to_raw();
        raw.validate().unwrap();
        let json = serde_json::to_value(&raw).unwrap();
        assert!(json.get("qualificationLimits").is_none());
        assert!(json["left"].get("analysisRef").is_none());
        assert!(json["right"].get("analysisMesh").is_none());
    }
}
