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

/// Construction mode for one socket contact group (Workstream A2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocketConstruction {
    /// Continuous plastic strip spanning the group's positions.
    #[default]
    Strip,
    /// Individual socket receptacles per position.
    Individual,
}

/// Requirement flag for one socket contact group (Workstream A2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocketRequirement {
    /// Mounting contacts required for the part to seat.
    #[default]
    Required,
    /// Extra center/debug/battery pads populated only when opted in.
    Optional,
}

/// One mounting contact group within a [`SocketLayout`] (Workstream A2).
///
/// Groups describe arbitrary pin layouts independently of `SocketKind`:
/// 2x12, 2x14, 2x20, asymmetric 1x10+1x12, plus optional extra pads.
/// Generator-backed MCU definitions declare exact groups so jumper vias and
/// reversible pads stay excluded unless opted in; imported footprints
/// auto-group through-hole pads with manual selection in the Parts editor
/// (Wave 1/3). Wave 0 persists and validates; geometry defers to Wave 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketContactGroup {
    pub id: String,
    /// Mounting pad IDs on the part footprint (for net association).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_ids: Vec<String>,
    /// Footprint-local XY coordinates of the mounting contacts (mm).
    pub positions: Vec<Vec2>,
    /// Center-to-center pitch between adjacent contacts in a row (mm).
    pub pitch_mm: f64,
    /// Row direction in degrees (0 = along +X).
    #[serde(default)]
    pub orientation_deg: f64,
    /// Optional inter-row spacing or split-strip gap hint (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_mm: Option<f64>,
    /// Number of populated positions in footprint order. Zero disables an optional group.
    pub populated_count: u32,
    #[serde(default)]
    pub construction: SocketConstruction,
    #[serde(default)]
    pub requirement: SocketRequirement,
}

impl SocketContactGroup {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("Socket contact group id must not be empty.".into());
        }
        if self.positions.is_empty() {
            return Err(format!(
                "Socket contact group {:?} must list at least one position.",
                self.id
            ));
        }
        for pos in &self.positions {
            if !pos.x.is_finite() || !pos.y.is_finite() {
                return Err(format!(
                    "Socket contact group {:?} positions must be finite.",
                    self.id
                ));
            }
        }
        if !self.pitch_mm.is_finite() || self.pitch_mm <= 0.0 {
            return Err(format!(
                "Socket contact group {:?} pitch must be finite and positive.",
                self.id
            ));
        }
        if !self.orientation_deg.is_finite() {
            return Err(format!(
                "Socket contact group {:?} orientation must be finite.",
                self.id
            ));
        }
        if let Some(spacing) = self.spacing_mm
            && (!spacing.is_finite() || spacing < 0.0)
        {
            return Err(format!(
                "Socket contact group {:?} spacing must be finite and nonnegative.",
                self.id
            ));
        }
        if self.populated_count as usize > self.positions.len()
            || (self.populated_count == 0 && self.requirement == SocketRequirement::Required)
        {
            return Err(format!(
                "Socket contact group {:?} has an invalid population for its positions.",
                self.id
            ));
        }
        if !self.pad_ids.is_empty() && self.pad_ids.len() != self.positions.len() {
            return Err(format!(
                "Socket group {:?} needs one pad ID per position.",
                self.id
            ));
        }
        Ok(())
    }
}

/// Universal mounting contact layout for a part definition (Workstream A2).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketLayout {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SocketContactGroup>,
}

impl SocketLayout {
    pub fn validate(&self) -> Result<(), String> {
        if self.groups.is_empty() {
            return Err("Socket layout must list at least one contact group.".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for group in &self.groups {
            group.validate()?;
            if !seen.insert(group.id.trim()) {
                return Err("Socket layout group ids must be non-empty and unique.".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn group(id: &str, count: u32, requirement: SocketRequirement) -> SocketContactGroup {
        SocketContactGroup {
            id: id.into(),
            pad_ids: (0..count).map(|i| format!("{id}-{i}")).collect(),
            positions: (0..count)
                .map(|i| Vec2 {
                    x: -7.62,
                    y: -12.7 + f64::from(i) * 2.54,
                })
                .collect(),
            pitch_mm: 2.54,
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: count,
            construction: SocketConstruction::Strip,
            requirement,
        }
    }

    #[test]
    fn socket_layout_round_trips_arbitrary_groups() {
        // Wave 0 v10: 2x12 plus optional extras persist and validate.
        let layout = SocketLayout {
            groups: vec![
                group("left", 12, SocketRequirement::Required),
                group("right", 12, SocketRequirement::Required),
                group("extra", 3, SocketRequirement::Optional),
            ],
        };
        layout.validate().unwrap();
        let wire = serde_json::to_value(&layout).unwrap();
        assert_eq!(wire["groups"].as_array().unwrap().len(), 3);
        assert_eq!(
            serde_json::from_value::<SocketLayout>(wire).unwrap(),
            layout
        );
        // Missing construction and requirement keys select a required strip.
        let minimal = json!({
            "groups": [{
                "id": "left",
                "positions": [{"x": 0.0, "y": 0.0}],
                "pitchMm": 2.54,
                "populatedCount": 1,
            }],
        });
        let parsed: SocketLayout = serde_json::from_value(minimal).unwrap();
        assert_eq!(parsed.groups[0].construction, SocketConstruction::Strip);
        assert_eq!(parsed.groups[0].requirement, SocketRequirement::Required);
        parsed.validate().unwrap();
    }

    #[test]
    fn socket_layout_rejects_empty_and_duplicate_groups() {
        assert!(SocketLayout { groups: vec![] }.validate().is_err());
        let layout = SocketLayout {
            groups: vec![
                group("row", 2, SocketRequirement::Required),
                group("row", 2, SocketRequirement::Required),
            ],
        };
        assert!(layout.validate().is_err());
        let mut bad = group("row", 2, SocketRequirement::Required);
        bad.populated_count = 3;
        assert!(bad.validate().is_err());
        bad.populated_count = 0;
        assert!(bad.validate().is_err());
        bad.requirement = SocketRequirement::Optional;
        bad.validate().unwrap();
        bad.pad_ids.pop();
        assert!(bad.validate().is_err());
        let mut bad = group("row", 2, SocketRequirement::Required);
        bad.pitch_mm = 0.0;
        assert!(bad.validate().is_err());
    }
}
