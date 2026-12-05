//! Shared leaf part/pad/net wire types for footprint definitions.
//!
//! Canonical home of the leaf types previously duplicated between
//! `boardstudio-footprints` (`footprints/src/types.rs`) and `boardstudio-model`
//! (`core/crates/model`). Both crates re-export these names so existing import
//! paths keep working.
//!
//! Serde formats preserve `boardstudio-model`'s exact wire layout byte for
//! byte: document bytes, fingerprints, and hashes depend on it. In particular
//! [`EnvelopeSource`] keeps the null-preserving layout (missing fields
//! serialize as explicit `null`), and [`PartKind`] / [`EnvelopeOrigin`] keep
//! the union of derives (`Copy`, `Eq`) from both previous homes.
use serde::{Deserialize, Serialize};

use crate::primitives::{Side, Vec2, Vec3};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadShape {
    Circle,
    Oval,
    Rect,
    Roundrect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub id: String,
    pub number: String,
    pub at: Vec2,
    pub size: Vec2,
    pub shape: PadShape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(rename = "netId", default, skip_serializing_if = "Option::is_none")]
    pub net_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartModel {
    #[serde(rename = "assetId")]
    pub asset_id: String,
    pub offset: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartKind {
    Switch,
    Controller,
    Connector,
    Encoder,
    Passive,
    Custom,
    Utility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvelopeOrigin {
    Generated,
    Authored,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvelopeSource {
    pub courtyard: Option<EnvelopeOrigin>,
    pub keycap: Option<EnvelopeOrigin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixTerminals {
    pub row: String,
    pub column: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReservedNet {
    pub name: String,
    pub index: u32,
}
