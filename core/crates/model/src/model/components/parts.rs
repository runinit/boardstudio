use super::matrix::PartAnchor;
use super::outline::PartOutline;
use crate::hardware::HardwareProfile;
use crate::inputs::InputProfile;
use crate::model::MechanicalPartProfile;
use boardstudio_contracts::{
    MountingTabInterface, PartStackSpec, PortInterface, Pose2, Side, SocketKind, TopInterface,
    Vec2, Vec3,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub id: String,
    pub name: String,
    pub thickness: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub id: String,
    pub number: String,
    pub at: Vec2,
    pub size: Vec2,
    pub shape: PadShape,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drill: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(rename = "netId", skip_serializing_if = "Option::is_none")]
    pub net_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadShape {
    Circle,
    Oval,
    Rect,
    Roundrect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartModel {
    #[serde(rename = "assetId")]
    pub asset_id: String,
    pub offset: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KicadSource {
    pub format_version: u8,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartDefinition {
    #[serde(
        rename = "hardwareProfile",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub hardware_profile: Option<HardwareProfile>,
    #[serde(
        rename = "inputProfile",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub input_profile: Option<InputProfile>,
    pub id: String,
    pub name: String,
    pub kind: PartKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keycap: Option<Vec2>,
    #[serde(
        rename = "envelopeSource",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub envelope_source: Option<EnvelopeSource>,
    #[serde(
        rename = "kicadSource",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub kicad_source: Option<KicadSource>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub terminals: BTreeMap<String, Vec<String>>,
    #[serde(
        rename = "matrixTerminals",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub matrix_terminals: Option<MatrixTerminals>,
    #[serde(
        rename = "envelopeNotice",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub envelope_notice: Option<String>,
    pub courtyard: Vec<Vec2>,
    pub pads: Vec<Pad>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<PartModel>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator: Option<PartGenerator>,
    #[serde(
        rename = "mechanicalProfile",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub mechanical_profile: Option<MechanicalPartProfile>,
    #[serde(
        rename = "portInterfaces",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub port_interfaces: Vec<PortInterface>,
    #[serde(
        rename = "mountingTabs",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub mounting_tabs: Vec<MountingTabInterface>,
    #[serde(
        rename = "topInterfaces",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub top_interfaces: Vec<TopInterface>,
}

impl PartDefinition {
    /// Library-level socket standoff carried on `mechanical_profile.socket`.
    pub fn socket_kind(&self) -> Option<SocketKind> {
        self.mechanical_profile
            .as_ref()
            .and_then(|profile| profile.socket)
    }

    /// The effective generator parameter: a part-level override wins, else the
    /// definition's default. Unwraps the `{value: ...}` envelope footprints use.
    /// This is the single shared generator-parameter read; every caller passes
    /// the part's own map (or `None` when no part is in scope).
    pub fn generator_parameter<'a>(
        &'a self,
        part_parameters: Option<&'a BTreeMap<String, serde_json::Value>>,
        name: &str,
    ) -> Option<&'a serde_json::Value> {
        let value = part_parameters
            .and_then(|values| values.get(name))
            .or_else(|| {
                self.generator
                    .as_ref()
                    .and_then(|generator| generator.parameters.get(name))
            })?;
        Some(value.get("value").unwrap_or(value))
    }

    /// Boolean generator parameter with a fallback default.
    pub fn generator_flag(
        &self,
        part_parameters: Option<&BTreeMap<String, serde_json::Value>>,
        name: &str,
        default: bool,
    ) -> bool {
        self.generator_parameter(part_parameters, name)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvelopeSource {
    pub courtyard: Option<EnvelopeOrigin>,
    pub keycap: Option<EnvelopeOrigin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvelopeOrigin {
    Generated,
    Authored,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixTerminals {
    pub row: String,
    pub column: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartGenerator {
    pub source: String,
    pub version: String,
    pub parameters: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keycap: Option<Vec2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<PartOutline>,
    pub id: String,
    #[serde(rename = "definitionId")]
    pub definition_id: String,
    pub reference: String,
    pub pose: Pose2,
    pub side: Side,
    /// Ticket 13: column-vocabulary anchor for an independent part. `None` is
    /// a detached part placed from the half origin; `Some` derives the
    /// evaluated pose from the anchor key, so anchor edits move the part.
    /// Ignored while the part is a matrix member or generated companion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<PartAnchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(
        rename = "generatorParameters",
        skip_serializing_if = "Option::is_none"
    )]
    pub generator_parameters: Option<BTreeMap<String, serde_json::Value>>,
}

impl Part {
    /// Typed socket standoff kind stored under `properties["socket"]`.
    pub fn socket_kind(&self) -> Option<SocketKind> {
        self.properties
            .as_ref()?
            .get("socket")
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    }

    /// Sets or clears the typed socket standoff under `properties["socket"]`.
    pub fn set_socket_kind(&mut self, socket: Option<SocketKind>) {
        match socket {
            Some(kind) => {
                if let Ok(value) = serde_json::to_value(kind) {
                    self.properties
                        .get_or_insert_with(BTreeMap::new)
                        .insert("socket".into(), value);
                }
            }
            None => {
                if let Some(props) = &mut self.properties {
                    props.remove("socket");
                    if props.is_empty() {
                        self.properties = None;
                    }
                }
            }
        }
    }

    /// Typed vertical stacking specification stored under `properties["stackedOn"]`.
    pub fn stacked_on(&self) -> Option<PartStackSpec> {
        self.properties
            .as_ref()?
            .get("stackedOn")
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    }

    /// Sets or clears the typed vertical stacking specification under `properties["stackedOn"]`.
    pub fn set_stacked_on(&mut self, stacked_on: Option<PartStackSpec>) {
        match stacked_on {
            Some(spec) => {
                if let Ok(value) = serde_json::to_value(spec) {
                    self.properties
                        .get_or_insert_with(BTreeMap::new)
                        .insert("stackedOn".into(), value);
                }
            }
            None => {
                if let Some(props) = &mut self.properties {
                    props.remove("stackedOn");
                    if props.is_empty() {
                        self.properties = None;
                    }
                }
            }
        }
    }

    /// Whether this part may seed a generated outline envelope.
    pub fn contributes_to_outline(&self, definition: &PartDefinition) -> bool {
        definition.kind != PartKind::Utility
            && !self
                .outline
                .as_ref()
                .is_some_and(|outline| outline.excluded)
    }

    /// The effective generator parameter for this part: its own override wins,
    /// else the definition's default. See [`PartDefinition::generator_parameter`].
    pub fn generator_parameter<'a>(
        &'a self,
        definition: &'a PartDefinition,
        name: &str,
    ) -> Option<&'a serde_json::Value> {
        definition.generator_parameter(self.generator_parameters.as_ref(), name)
    }

    /// Boolean generator parameter with a fallback default.
    pub fn generator_flag(&self, definition: &PartDefinition, name: &str, default: bool) -> bool {
        definition.generator_flag(self.generator_parameters.as_ref(), name, default)
    }
}
