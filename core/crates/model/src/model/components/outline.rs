use super::helpers::is_false;
use crate::model::ResolvedMountingTab;
use boardstudio_contracts::{Contour, Vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PartOutline {
    pub excluded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    #[serde(skip_serializing_if = "is_false")]
    pub allow_body_overhang: bool,
}

pub const DEFAULT_PROGRESSIVE_RADII: [f64; 3] = [6.0, 4.0, 2.0];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CornerStyle {
    #[default]
    Sharp,
    Fillet,
    Progressive,
    Chamfer,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlineSettings {
    pub corners: CornerStyle,
    pub size: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progressive_radii: Option<Vec<f64>>,
    pub bridge_width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<OutlineRepairSettings>,
}

impl Default for OutlineSettings {
    fn default() -> Self {
        Self {
            corners: CornerStyle::Sharp,
            size: 2.0,
            progressive_radii: None,
            bridge_width: 10.0,
            repair: None,
        }
    }
}

impl OutlineSettings {
    /// Editable progressive fillet radii list (defaults to `[6.0, 4.0, 2.0]`).
    pub fn effective_progressive_radii(&self) -> Vec<f64> {
        match &self.progressive_radii {
            Some(radii) if !radii.is_empty() => radii.clone(),
            _ => DEFAULT_PROGRESSIVE_RADII.to_vec(),
        }
    }

    /// Finite positive progressive radii sorted largest-to-smallest with duplicates removed.
    pub fn progressive_tiers_sorted(&self) -> Vec<f64> {
        let mut tiers: Vec<f64> = self
            .effective_progressive_radii()
            .into_iter()
            .filter(|r| r.is_finite() && *r > 0.0)
            .collect();
        tiers.sort_unstable_by(|a, b| b.total_cmp(a));
        tiers.dedup_by(|a, b| (*a - *b).abs() <= 1e-6);
        tiers
    }

    /// Representative corner size in mm for compact readouts.
    pub fn display_corner_size(&self) -> f64 {
        match self.corners {
            CornerStyle::Sharp => 0.0,
            CornerStyle::Progressive => self
                .progressive_tiers_sorted()
                .first()
                .copied()
                .unwrap_or(0.0),
            CornerStyle::Fillet | CornerStyle::Chamfer => self.size,
        }
    }
}

/// How automatic gap cleanup treats shallow steps vs. deeper recesses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutlineCleanupStyle {
    #[default]
    Cohesive,
    Stepped,
}

/// Corner geometry used when automatic gap cleanup fills an inside concavity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutlineGapJoin {
    #[default]
    Round,
    Bevel,
}

/// Generated cleanup is enabled for legacy documents as well as new outlines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlineRepairSettings {
    pub enabled: bool,
    pub style: OutlineCleanupStyle,
    pub gap_join: OutlineGapJoin,
    pub maximum_gap_span: f64,
    pub minimum_connection_width: f64,
    pub edge_clearance: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keep_gaps: Vec<ProtectedOutlineGap>,
}

impl Default for OutlineRepairSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: OutlineCleanupStyle::Cohesive,
            gap_join: OutlineGapJoin::Round,
            maximum_gap_span: 20.0,
            minimum_connection_width: 2.0,
            edge_clearance: 0.0,
            keep_gaps: vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProtectedOutlineGap {
    pub id: String,
    pub points: Vec<OutlineControlPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineControlPoint {
    pub at: Vec2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutlineConnection {
    pub id: String,
    pub width: f64,
    pub points: Vec<OutlineControlPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum OutlineFeature {
    Polygon {
        #[serde(
            default,
            rename = "anchorPartId",
            skip_serializing_if = "Option::is_none"
        )]
        anchor_part_id: Option<String>,
        id: String,
        points: Vec<Vec2>,
        operation: Operation,
    },
    Rect {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<f64>,
        #[serde(
            default,
            rename = "anchorPartId",
            skip_serializing_if = "Option::is_none"
        )]
        anchor_part_id: Option<String>,
        id: String,
        center: Vec2,
        size: Vec2,
        radius: f64,
        operation: Operation,
    },
    PartEnvelope {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        connections: Vec<OutlineConnection>,
        #[serde(default)]
        settings: OutlineSettings,
        id: String,
        #[serde(rename = "partIds")]
        part_ids: Vec<String>,
        margin: f64,
        operation: Operation,
    },
}

impl OutlineFeature {
    pub fn id(&self) -> &str {
        match self {
            Self::Polygon { id, .. } | Self::Rect { id, .. } | Self::PartEnvelope { id, .. } => id,
        }
    }

    pub fn operation(&self) -> Operation {
        match self {
            Self::Polygon { operation, .. }
            | Self::Rect { operation, .. }
            | Self::PartEnvelope { operation, .. } => *operation,
        }
    }
}

/// One geometry owner per physical board. None selects the permanent Generated version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardOutline {
    pub board_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_version_id: Option<String>,
    pub versions: Vec<OutlineVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_last_valid: Option<OutlineSnapshot>,
    /// Version identities this board used and removed, in removal order.
    ///
    /// Core never reissues one, so a pending edit that names a removed version can never
    /// land on the version created after it. Feature, connection and gap identities are
    /// namespaced by their version identity, so reserving that identity reserves the
    /// whole derived namespace. Omitted while empty, which keeps older documents' shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_version_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineProvenance {
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
}

/// Who owns a version's boundary shape.
///
/// [`OutlineOwnership::Fixed`] is GLOSSARY.md's "edited outline": the geometry stays put
/// when components move. [`OutlineOwnership::Linked`] is an "outline refinement" that
/// follows the board's current included components. Absence in a persisted document
/// means fixed, so existing copies never gain a link and their serialized shape is
/// unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutlineOwnership {
    #[default]
    Fixed,
    Linked,
}

impl OutlineOwnership {
    /// Serde helper: fixed ownership is the default and is left out of the document.
    pub fn is_fixed(&self) -> bool {
        matches!(self, Self::Fixed)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutlineVersion {
    pub id: String,
    pub name: String,
    pub source: OutlineProvenance,
    pub geometry: OutlineSnapshot,
    /// Explicit owner of this version's shape; provenance is origin information only.
    #[serde(default, skip_serializing_if = "OutlineOwnership::is_fixed")]
    pub ownership: OutlineOwnership,
}

/// Fixed world geometry, before corner finishing; source IDs are provenance only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineSnapshot {
    pub features: Vec<OutlineFeature>,
    pub settings: OutlineSettings,
    pub expected_regions: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridges: Vec<OutlineBridge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected_gaps: Vec<ProtectedOutlineGap>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineBridge {
    pub id: String,
    pub width: f64,
    pub points: Vec<Vec2>,
    pub part_ids: Vec<String>,
    pub matrix_ids: Vec<String>,
    pub authored: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineGap {
    pub id: String,
    pub feature_id: String,
    pub span: f64,
    pub points: Vec<OutlineControlPoint>,
    pub protected: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardOutlineScene {
    pub board_id: String,
    pub source_contours: Vec<Contour>,
    pub bridges: Vec<OutlineBridge>,
    pub gaps: Vec<OutlineGap>,
    /// In-process Case input from this board's composition. Wire scenes can resolve directly.
    #[serde(skip)]
    pub case_outline: Option<CaseOutlineProjection>,
}

impl PartialEq for BoardOutlineScene {
    fn eq(&self, other: &Self) -> bool {
        // Scene equality follows the public projection, including after a wire round trip.
        self.board_id == other.board_id
            && self.source_contours == other.source_contours
            && self.bridges == other.bridges
            && self.gaps == other.gaps
    }
}

#[derive(Clone, Debug)]
pub enum CaseOutlineProjection {
    /// The fabricated contours already in the scene are also the finished base.
    Unchanged,
    PcbFeatures(std::sync::Arc<CasePcbFeatures>),
    Failed(std::sync::Arc<str>),
}

#[derive(Debug)]
pub struct CasePcbFeatures {
    pub base_contours: Option<Vec<Contour>>,
    pub mounting_tabs: Vec<ResolvedMountingTab>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingMarker {
    pub finding_id: String,
    pub board_id: String,
    pub contours: Vec<Contour>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Add,
    Subtract,
}
