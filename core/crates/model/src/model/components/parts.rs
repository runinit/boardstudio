use super::matrix::PartAnchor;
use super::outline::PartOutline;
use crate::hardware::HardwareProfile;
use crate::inputs::InputProfile;
use crate::model::MechanicalPartProfile;
pub use boardstudio_contracts::{
    EnvelopeOrigin, EnvelopeSource, MatrixTerminals, Pad, PadShape, PartKind, PartModel,
    SocketConstruction, SocketContactGroup, SocketLayout, SocketRequirement,
};
use boardstudio_contracts::{
    MountingTabInterface, PartStackSpec, PortInterface, Pose2, Side, SocketKind, TopInterface, Vec2,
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

/// Minimum drill diameter (mm) for auto-grouped socket mounting pads.
/// Excludes 0.4 mm jumper vias while keeping 1.0 mm MCU pins.
const AUTO_SOCKET_MIN_DRILL_MM: f64 = 0.8;
/// Minimum pad copper extent (mm) for auto-grouping; 0.8 mm via lands fail.
const AUTO_SOCKET_MIN_PAD_MM: f64 = 1.0;
/// XY clustering tolerance (mm) for auto-grouped rows.
const AUTO_SOCKET_CLUSTER_TOL_MM: f64 = 0.5;

/// Whether a pad is a suitable through-hole socket mounting candidate (Wave 1A
/// A2): plated through-hole with MCU-class drill and copper, finite geometry.
/// NPTH mounting holes (`plated == Some(false)`) and SMD pads (no drill) never
/// qualify, and neither do sub-millimetre via lands.
fn is_auto_socket_pad(pad: &Pad) -> bool {
    pad.drill
        .is_some_and(|drill| drill.is_finite() && drill >= AUTO_SOCKET_MIN_DRILL_MM)
        && pad.plated != Some(false)
        && pad.at.x.is_finite()
        && pad.at.y.is_finite()
        && pad.size.x.is_finite()
        && pad.size.y.is_finite()
        && pad.size.x >= AUTO_SOCKET_MIN_PAD_MM
        && pad.size.y >= AUTO_SOCKET_MIN_PAD_MM
}

fn median_step(mut steps: Vec<f64>, fallback: f64) -> f64 {
    steps.retain(|step| step.is_finite() && *step > 1e-9);
    if steps.is_empty() {
        return fallback;
    }
    steps.sort_by(f64::total_cmp);
    let mid = steps.len() / 2;
    if steps.len() % 2 == 1 {
        steps[mid]
    } else {
        0.5 * (steps[mid - 1] + steps[mid])
    }
}

/// Auto-group suitable through-hole pads into candidate socket contact groups.
///
/// Vertical rows (shared X, pitch along Y) win; singleton columns that share a
/// Y regroup into horizontal extras. All groups are required strips with full
/// population; the Parts editor (Wave 3) toggles requirement, population, and
/// construction. Returns `None` when no suitable pads exist or the derived
/// layout fails validation.
pub fn auto_socket_groups(pads: &[Pad]) -> Option<SocketLayout> {
    let mut candidates: Vec<&Pad> = pads.iter().filter(|pad| is_auto_socket_pad(pad)).collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| {
        a.at.x
            .total_cmp(&b.at.x)
            .then_with(|| a.at.y.total_cmp(&b.at.y))
    });
    // Cluster by X into vertical columns.
    let mut columns: Vec<Vec<&Pad>> = Vec::new();
    for pad in candidates {
        let start_new = columns
            .last()
            .and_then(|column: &Vec<&Pad>| column.last())
            .is_none_or(|prev| (pad.at.x - prev.at.x).abs() > AUTO_SOCKET_CLUSTER_TOL_MM);
        if start_new {
            columns.push(Vec::new());
        }
        let Some(column) = columns.last_mut() else {
            continue;
        };
        column.push(pad);
    }
    // Singleton columns that share a Y form horizontal extras; the rest stay
    // vertical rows. Multi-pad columns sort along Y, extras along X.
    let mut vertical: Vec<Vec<&Pad>> = Vec::new();
    let mut singletons: Vec<&Pad> = Vec::new();
    for mut column in columns {
        if column.len() == 1 {
            singletons.append(&mut column);
        } else {
            column.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
            vertical.push(column);
        }
    }
    singletons.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
    let mut horizontal: Vec<Vec<&Pad>> = Vec::new();
    for pad in singletons {
        let start_new = horizontal
            .last()
            .and_then(|row: &Vec<&Pad>| row.last())
            .is_none_or(|prev| (pad.at.y - prev.at.y).abs() > AUTO_SOCKET_CLUSTER_TOL_MM);
        if start_new {
            horizontal.push(Vec::new());
        }
        if let Some(row) = horizontal.last_mut() {
            row.push(pad);
        }
    }
    for row in &mut horizontal {
        row.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
    }

    let mut groups: Vec<SocketContactGroup> = Vec::new();
    for (index, column) in vertical.iter().enumerate() {
        let steps = column
            .windows(2)
            .map(|pair| (pair[1].at.y - pair[0].at.y).abs())
            .collect();
        #[allow(clippy::cast_possible_truncation)]
        let populated = column.len() as u32;
        groups.push(SocketContactGroup {
            id: format!("row-{}", index + 1),
            pad_ids: column.iter().map(|pad| pad.id.clone()).collect(),
            positions: column.iter().map(|pad| pad.at).collect(),
            pitch_mm: median_step(steps, 2.54),
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: populated,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        });
    }
    for (index, row) in horizontal.iter().enumerate() {
        let steps = row
            .windows(2)
            .map(|pair| (pair[1].at.x - pair[0].at.x).abs())
            .collect();
        #[allow(clippy::cast_possible_truncation)]
        let populated = row.len() as u32;
        groups.push(SocketContactGroup {
            id: format!("extra-{}", index + 1),
            pad_ids: row.iter().map(|pad| pad.id.clone()).collect(),
            positions: row.iter().map(|pad| pad.at).collect(),
            pitch_mm: median_step(steps, 2.54),
            orientation_deg: 0.0,
            spacing_mm: None,
            populated_count: populated,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        });
    }
    if groups.is_empty() {
        return None;
    }
    let layout = SocketLayout { groups };
    layout.validate().ok().map(|()| layout)
}

impl PartDefinition {
    /// Library-level socket standoff carried on `mechanical_profile.socket`.
    pub fn socket_kind(&self) -> Option<SocketKind> {
        self.mechanical_profile
            .as_ref()
            .and_then(|profile| profile.socket)
    }

    /// Candidate socket layout from suitable through-hole pads (Wave 1A A2).
    /// Generator-backed MCU definitions prefer their declared
    /// `socket_layout`; this covers imported/custom footprints.
    pub fn auto_socket_layout(&self) -> Option<SocketLayout> {
        auto_socket_groups(&self.pads)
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartGenerator {
    pub source: String,
    pub version: String,
    pub parameters: BTreeMap<String, serde_json::Value>,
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
