use crate::model::{MirroredException, MirroredItemKind};
use boardstudio_contracts::{Side, Vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    #[serde(rename = "partId")]
    pub part_id: String,
    #[serde(rename = "padId")]
    pub pad_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub id: String,
    pub name: String,
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub id: String,
    pub name: String,
    #[serde(rename = "outlineIds")]
    pub outline_ids: Vec<String>,
    #[serde(rename = "partIds")]
    pub part_ids: Vec<String>,
    #[serde(rename = "netIds")]
    pub net_ids: Vec<String>,
    pub thickness: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<CopperTrace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vias: Vec<CopperVia>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CopperTrace {
    pub id: String,
    pub start: Vec2,
    pub end: Vec2,
    pub width: f64,
    pub layer: Side,
    #[serde(rename = "netId", skip_serializing_if = "Option::is_none")]
    pub net_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CopperVia {
    pub id: String,
    pub at: Vec2,
    pub size: f64,
    pub drill: f64,
    #[serde(rename = "netId", skip_serializing_if = "Option::is_none")]
    pub net_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: String,
    pub name: String,
    #[serde(rename = "mediaType")]
    pub media_type: String,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub source: String,
    pub enabled: bool,
}

/// A named key layout and its independent, board-owned components.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub id: String,
    pub name: String,
    pub board_id: String,
    pub matrix_ids: Vec<String>,
    pub part_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_link: Option<LayoutMirrorLink>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutMirrorLink {
    pub source_id: String,
    pub axis_x: f64,
    /// Stored Split gap: the key-edge to key-edge distance between the halves,
    /// measured at the half-origin column. Absent on documents saved before the
    /// half-frame contract; those keep board-coordinate placement until their
    /// first committed geometry edit adopts the half frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_gap: Option<f64>,
    /// Current spacing: the evaluated key-edge distance, always
    /// `max(split_gap, minimum)` once a committed edit has run the adaptive
    /// pass. Absent until the first committed edit after the half frame is
    /// adopted; while absent, evaluation follows `split_gap` exactly so saved
    /// boards open with byte-identical geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub correspondences: Vec<LayoutLinkPair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<MirroredException>,
}

/// One same-board layout mirror pair: the mirror of one source item.
/// Each side is unique per kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutLinkPair {
    pub kind: MirroredItemKind,
    pub source_id: String,
    pub mirror_id: String,
}

impl LayoutMirrorLink {
    pub fn partner_matrix(&self, id: &str) -> Option<&str> {
        self.correspondences.iter().find_map(|record| {
            if record.kind != MirroredItemKind::Matrix {
                return None;
            }
            if record.source_id == id {
                Some(record.mirror_id.as_str())
            } else if record.mirror_id == id {
                Some(record.source_id.as_str())
            } else {
                None
            }
        })
    }
}
