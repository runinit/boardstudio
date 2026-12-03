//! Canonical qualificationV2 wire types and pure boundary validators shared
//! across `cad/core`, `cad/wasm`, and `web/crates/worker-host`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Maximum integer representable without loss of precision in JavaScript numbers (`2^53 - 1`).
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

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

/// Deserializes a required field whose value may be `null` (rejected when key is omitted).
pub(crate) fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

/// True when `value` is a canonical base-10 representation of a `u64`.
pub fn is_canonical_u64_decimal(value: &str) -> bool {
    !value.is_empty()
        && (value == "0" || !value.starts_with('0'))
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u64>().is_ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportOptions {
    #[serde(deserialize_with = "nullable")]
    pub preview_repair_budget_mm: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub target_deflection_mm: Option<f64>,
}

impl From<CadStepImportOptions> for ImportOptions {
    fn from(value: CadStepImportOptions) -> Self {
        Self {
            preview_repair_budget_mm: value.preview_repair_budget_mm,
            target_deflection_mm: value.target_deflection_mm,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Source {
    #[serde(rename = "vendor-step", rename_all = "camelCase")]
    VendorStep {
        source_sha256: String,
        import_options: ImportOptions,
    },
    #[serde(rename = "generated-body", rename_all = "camelCase")]
    GeneratedBody {
        body_id: String,
        revision: u64,
        geometry_identity: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisRef {
    pub worker_generation: String,
    pub mesh_identity: String,
    pub source: Source,
    pub derivation_identity: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeshSettings {
    #[serde(deserialize_with = "nullable")]
    pub target_deflection_mm: Option<f64>,
    pub selected_deflection_mm: f64,
    pub angular_rad: f64,
    #[serde(deserialize_with = "nullable")]
    pub preview_repair_budget_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "profile", deny_unknown_fields)]
pub enum SourceLimits {
    #[serde(rename = "planar-final-v2", rename_all = "camelCase")]
    Planar {
        max_source_bytes: u32,
        max_source_records: u32,
        max_decimal_characters: u32,
        minimum_decimal_exponent: i32,
        maximum_decimal_exponent: i32,
        minimum_exponent: i32,
        maximum_exponent: i32,
        max_final_triangles: u32,
        max_direct_bound_mm: f64,
        corner_snap_distance_squared_mm2: f64,
    },
    #[serde(rename = "analytic-generated-v1", rename_all = "camelCase")]
    Generated {
        max_final_triangles: u32,
        minimum_nonzero_magnitude: f64,
        maximum_magnitude: f64,
    },
}

impl SourceLimits {
    pub fn planar() -> Self {
        Self::Planar {
            max_source_bytes: 2 * 1024 * 1024,
            max_source_records: 10_000,
            max_decimal_characters: 80,
            minimum_decimal_exponent: -64,
            maximum_decimal_exponent: 64,
            minimum_exponent: -128,
            maximum_exponent: 128,
            max_final_triangles: 4096,
            max_direct_bound_mm: 1e-8,
            corner_snap_distance_squared_mm2: 1e-16,
        }
    }

    pub fn generated() -> Self {
        Self::Generated {
            max_final_triangles: 10_000,
            minimum_nonzero_magnitude: 1e-100,
            maximum_magnitude: 1e12,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisMesh {
    pub version: String,
    pub mesh_identity: String,
    pub source_proof: String,
    pub settings: MeshSettings,
    pub source_limits: SourceLimits,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
pub enum SourceQualification {
    #[serde(rename = "unknown")]
    Unknown { reasons: Vec<String> },
    #[serde(rename = "bounded", rename_all = "camelCase")]
    Bounded {
        class: String,
        version: u32,
        direct_bound_mm: f64,
        source_precision_mm: f64,
        total_bound_mm: f64,
        mesh_identity: String,
        accounting: String,
    },
}

impl SourceQualification {
    pub fn total_bound_mm(&self) -> Option<f64> {
        match self {
            Self::Bounded { total_bound_mm, .. } => Some(*total_bound_mm),
            Self::Unknown { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    pub token: String,
    pub session_epoch: String,
    pub document_id: String,
    pub board_id: String,
    #[serde(deserialize_with = "nullable")]
    pub instance_id: Option<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualificationContext {
    pub snapshot: Snapshot,
    pub worker_generation: String,
}

impl QualificationContext {
    pub fn validate(&self) -> Result<(), String> {
        let snapshot = &self.snapshot;
        if self.worker_generation.is_empty()
            || snapshot.document_id.is_empty()
            || snapshot.board_id.is_empty()
            || snapshot.instance_id.as_ref().is_some_and(String::is_empty)
            || snapshot.revision > MAX_SAFE_INTEGER
            || !is_canonical_u64_decimal(&snapshot.token)
            || !is_canonical_u64_decimal(&snapshot.session_epoch)
        {
            return Err("invalid qualification context".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub snapshot_revision: u64,
    pub snapshot: Snapshot,
    pub worker_generation: String,
    pub left_model_id: String,
    pub right_model_id: String,
    pub left_mesh_identity: String,
    pub right_mesh_identity: String,
    pub left_analysis: AnalysisRef,
    pub right_analysis: AnalysisRef,
    pub left_mesh: AnalysisMesh,
    pub right_mesh: AnalysisMesh,
    pub left_row_transform_f64: [f64; 16],
    pub right_row_transform_f64: [f64; 16],
    pub clearance_threshold_mm: f64,
    #[serde(deserialize_with = "nullable")]
    pub requested_accuracy_mm: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub max_triangles: u32,
    pub max_node_pairs: u32,
    pub max_exact_pairs: u32,
    pub max_contact_boxes: u32,
    pub minimum_exponent: i32,
    pub maximum_exponent: i32,
    pub requested_numerical_width_mm: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_triangles: 4096,
            max_node_pairs: 100_000,
            max_exact_pairs: 2048,
            max_contact_boxes: 8,
            minimum_exponent: -128,
            maximum_exponent: 128,
            requested_numerical_width_mm: 1e-10,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), String> {
        let supported = Self::default();
        if self.max_triangles == 0
            || self.max_triangles > supported.max_triangles
            || self.max_node_pairs == 0
            || self.max_node_pairs > supported.max_node_pairs
            || self.max_exact_pairs == 0
            || self.max_exact_pairs > supported.max_exact_pairs
            || self.max_contact_boxes == 0
            || self.max_contact_boxes > supported.max_contact_boxes
            || self.minimum_exponent < supported.minimum_exponent
            || self.maximum_exponent > supported.maximum_exponent
            || self.minimum_exponent > self.maximum_exponent
            || !self.requested_numerical_width_mm.is_finite()
            || self.requested_numerical_width_mm <= 0.0
            || self.requested_numerical_width_mm > supported.requested_numerical_width_mm
        {
            return Err("invalid qualification limits or unsupported cap increase".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
pub enum MeshDistance {
    #[serde(rename = "unknown")]
    Unknown { reasons: Vec<String> },
    #[serde(rename = "bounded", rename_all = "camelCase")]
    Bounded {
        lower_mm: f64,
        upper_mm: f64,
        witness_triangles: [u32; 2],
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
pub enum WorldSourceBound {
    #[serde(rename = "unknown")]
    Unknown { reasons: Vec<String> },
    #[serde(rename = "bounded", rename_all = "camelCase")]
    Bounded {
        mesh_identity: String,
        method: String,
        norm_upper: f64,
        direct_bound_mm: f64,
        source_precision_mm: f64,
        transform_rounding_mm: f64,
        total_bound_mm: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContactBoxPair {
    pub left_mm: [[f64; 3]; 2],
    pub right_mm: [[f64; 3]; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
pub enum ContactRegion {
    #[serde(rename = "unknown")]
    Unknown { reasons: Vec<String> },
    #[serde(rename = "boxes", rename_all = "camelCase")]
    Boxes {
        source_inflation_mm: [f64; 2],
        pairs: Vec<ContactBoxPair>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Containment {
    Unknown { reasons: Vec<String> },
    RuledOut { evidence: ContainmentExclusion },
    ContainedLeft { correspondence_version: String },
    ContainedRight { correspondence_version: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContainmentExclusion {
    Slab {
        axis: u32,
        left_upper_mm: f64,
        right_lower_mm: f64,
    },
    Parity {
        correspondence_version: String,
        component_count: [u32; 2],
    },
}

impl Serialize for Containment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        match self {
            Self::Unknown { reasons } => {
                let mut s = serializer.serialize_struct("Containment", 2)?;
                s.serialize_field("state", "unknown")?;
                s.serialize_field("reasons", reasons)?;
                s.end()
            }
            Self::RuledOut {
                evidence:
                    ContainmentExclusion::Slab {
                        axis,
                        left_upper_mm,
                        right_lower_mm,
                    },
            } => {
                let mut s = serializer.serialize_struct("Containment", 5)?;
                s.serialize_field("state", "ruledOut")?;
                s.serialize_field("method", "slab")?;
                s.serialize_field("axis", axis)?;
                s.serialize_field("leftUpperMm", left_upper_mm)?;
                s.serialize_field("rightLowerMm", right_lower_mm)?;
                s.end()
            }
            Self::RuledOut {
                evidence:
                    ContainmentExclusion::Parity {
                        correspondence_version,
                        component_count,
                    },
            } => {
                let mut s = serializer.serialize_struct("Containment", 4)?;
                s.serialize_field("state", "ruledOut")?;
                s.serialize_field("method", "parity")?;
                s.serialize_field("correspondenceVersion", correspondence_version)?;
                s.serialize_field("componentCount", component_count)?;
                s.end()
            }
            Self::ContainedLeft {
                correspondence_version,
            } => {
                let mut s = serializer.serialize_struct("Containment", 2)?;
                s.serialize_field("state", "containedLeft")?;
                s.serialize_field("correspondenceVersion", correspondence_version)?;
                s.end()
            }
            Self::ContainedRight {
                correspondence_version,
            } => {
                let mut s = serializer.serialize_struct("Containment", 2)?;
                s.serialize_field("state", "containedRight")?;
                s.serialize_field("correspondenceVersion", correspondence_version)?;
                s.end()
            }
        }
    }
}

fn present_non_null<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawContainment {
    state: String,
    #[serde(default, deserialize_with = "present_non_null")]
    reasons: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_non_null")]
    method: Option<String>,
    #[serde(default, deserialize_with = "present_non_null")]
    axis: Option<u32>,
    #[serde(default, deserialize_with = "present_non_null")]
    left_upper_mm: Option<f64>,
    #[serde(default, deserialize_with = "present_non_null")]
    right_lower_mm: Option<f64>,
    #[serde(default, deserialize_with = "present_non_null")]
    correspondence_version: Option<String>,
    #[serde(default, deserialize_with = "present_non_null")]
    component_count: Option<[u32; 2]>,
}

impl<'de> Deserialize<'de> for Containment {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let raw = RawContainment::deserialize(deserializer)?;
        match (
            raw.state.as_str(),
            raw.method.as_deref(),
            raw.reasons,
            raw.axis,
            raw.left_upper_mm,
            raw.right_lower_mm,
            raw.correspondence_version,
            raw.component_count,
        ) {
            ("unknown", None, Some(reasons), None, None, None, None, None) => {
                Ok(Containment::Unknown { reasons })
            }
            (
                "ruledOut",
                Some("slab"),
                None,
                Some(axis),
                Some(left_upper_mm),
                Some(right_lower_mm),
                None,
                None,
            ) => Ok(Containment::RuledOut {
                evidence: ContainmentExclusion::Slab {
                    axis,
                    left_upper_mm,
                    right_lower_mm,
                },
            }),
            (
                "ruledOut",
                Some("parity"),
                None,
                None,
                None,
                None,
                Some(correspondence_version),
                Some(component_count),
            ) => Ok(Containment::RuledOut {
                evidence: ContainmentExclusion::Parity {
                    correspondence_version,
                    component_count,
                },
            }),
            ("containedLeft", None, None, None, None, None, Some(correspondence_version), None) => {
                Ok(Containment::ContainedLeft {
                    correspondence_version,
                })
            }
            (
                "containedRight",
                None,
                None,
                None,
                None,
                None,
                Some(correspondence_version),
                None,
            ) => Ok(Containment::ContainedRight {
                correspondence_version,
            }),
            _ => Err(D::Error::custom("invalid containment state or fields")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueryQualification {
    pub version: u32,
    pub algorithm: String,
    pub binding: Binding,
    pub limits: Limits,
    pub mesh_distance: MeshDistance,
    pub source_bounds: [WorldSourceBound; 2],
    pub contact_region: ContactRegion,
    pub containment: Containment,
}

/// Canonical derivation digest shared between worker handle staging and CAD query checks.
pub fn derivation_identity(source: &Source, mesh: &AnalysisMesh) -> String {
    let selected = |value: Option<f64>| value.map(|v| format!("{:016x}", v.to_bits()));
    match source {
        Source::GeneratedBody {
            geometry_identity, ..
        } => format!(
            "{geometry_identity}/deflection={}/analytic-generated-v1",
            selected(mesh.settings.target_deflection_mm).unwrap_or_else(|| "default".into())
        ),
        Source::VendorStep {
            source_sha256,
            import_options,
        } => {
            let mut key = source_sha256.clone();
            if let Some(bits) = selected(import_options.preview_repair_budget_mm) {
                key.push_str(&format!(":repair={bits}"));
            }
            if let Some(bits) = selected(import_options.target_deflection_mm) {
                key.push_str(&format!(":deflection={bits}"));
            }
            format!("vendor-step-analysis-v2/{key}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_u64_decimal_rejects_leading_zeros_and_signs() {
        assert!(is_canonical_u64_decimal("0"));
        assert!(is_canonical_u64_decimal("42"));
        assert!(is_canonical_u64_decimal(&u64::MAX.to_string()));
        assert!(!is_canonical_u64_decimal(""));
        assert!(!is_canonical_u64_decimal("02"));
        assert!(!is_canonical_u64_decimal("+1"));
        assert!(!is_canonical_u64_decimal("18446744073709551616"));
    }

    #[test]
    fn containment_roundtrips_all_variants_and_rejects_extra_or_mismatched_fields() {
        let cases = [
            Containment::Unknown {
                reasons: vec!["no slab".into()],
            },
            Containment::RuledOut {
                evidence: ContainmentExclusion::Slab {
                    axis: 2,
                    left_upper_mm: 1.0,
                    right_lower_mm: 2.0,
                },
            },
            Containment::RuledOut {
                evidence: ContainmentExclusion::Parity {
                    correspondence_version: "v1".into(),
                    component_count: [1, 2],
                },
            },
            Containment::ContainedLeft {
                correspondence_version: "v1".into(),
            },
            Containment::ContainedRight {
                correspondence_version: "v1".into(),
            },
        ];
        for case in cases {
            let json = serde_json::to_value(&case).unwrap();
            let decoded: Containment = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(decoded, case);
            let mut extra = json.clone();
            extra["sourceHull"] = true.into();
            assert!(serde_json::from_value::<Containment>(extra).is_err());
        }
        assert!(
            serde_json::from_str::<Containment>(r#"{"state":"unknown","reasons":["x"],"axis":0}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<Containment>(
                r#"{"state":"ruledOut","method":"slab","axis":1,"leftUpperMm":0.0}"#
            )
            .is_err()
        );
    }

    #[test]
    fn nullable_fields_require_explicit_keys() {
        let valid: ImportOptions =
            serde_json::from_str(r#"{"previewRepairBudgetMm":null,"targetDeflectionMm":0.01}"#)
                .unwrap();
        assert_eq!(valid.preview_repair_budget_mm, None);
        assert_eq!(valid.target_deflection_mm, Some(0.01));
        assert!(
            serde_json::from_str::<ImportOptions>(r#"{"previewRepairBudgetMm":null}"#).is_err()
        );
    }

    #[test]
    fn limits_validate_rejects_zero_and_cap_increases() {
        Limits::default().validate().unwrap();
        assert!(
            Limits {
                max_exact_pairs: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Limits {
                max_exact_pairs: Limits::default().max_exact_pairs + 1,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}
