//! Wire types for the values the provider reads and returns.
//!
//! The shared leaf types (`Pad`, `PadShape`, `PartKind`, `EnvelopeOrigin`,
//! `EnvelopeSource`, `MatrixTerminals`, `ReservedNet`, and `PartModel`) are
//! canonical in `boardstudio-contracts` and re-exported here so internal
//! `crate::types::*` and external `boardstudio_footprints::types::*` imports
//! keep working. `GeneratorRef` and `PartRef` stay here as intentional
//! projections: their optional/defaulted fields differ from Core's required
//! document fields.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use boardstudio_contracts::PartModel as ModelBinding;
pub use boardstudio_contracts::{
    EnvelopeOrigin, EnvelopeSource, MatrixTerminals, Pad, PadShape, PartKind, Pose2, ReservedNet,
    Side, Vec2, Vec3,
};

/// The `generator` field of a definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneratorRef {
    pub source: String,
    pub version: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, Value>,
}

/// The fields of a placed part that rendering reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartRef {
    pub id: String,
    pub reference: String,
    pub pose: Pose2,
    pub side: Side,
    #[serde(
        rename = "generatorParameters",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub generator_parameters: Option<BTreeMap<String, Value>>,
}
