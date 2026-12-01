//! Export geometry, PCB preview, and assembly-model structs shared by export pipelines.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalPurpose {
    ElectricalPcbMountingHole,
    PlateCutout,
    ClearanceEnvelope,
    DrawingGuide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalGeometryKind {
    Line,
    Arc,
    Circle,
    Rectangle,
    Polygon,
    Drill,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPurposeMapping {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MechanicalGeometryKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub purpose: MechanicalPurpose,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPrimitive {
    pub id: String,
    pub source_group_id: String,
    pub kind: MechanicalGeometryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default)]
    pub layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<MechanicalPurpose>,
    pub geometry: MechanicalShape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalGeometry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    pub primitives: Vec<MechanicalPrimitive>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalExtraction {
    pub geometry: MechanicalGeometry,
    pub plate_cutouts: Vec<Vec<Vec2>>,
    pub clearance_envelopes: Vec<Vec<Vec2>>,
    pub pcb_holes: Vec<MechanicalPcbHole>,
    pub source_geometry: MechanicalProfileSource,
}

/// Render-only projection of a KiCad board. All coordinates are millimetres, Y up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcbPreview {
    pub revision: u64,
    pub thickness: f64,
    pub contours: Vec<Contour>,
    pub surfaces: Vec<PcbSurface>,
    pub holes: Vec<Vec<Vec2>>,
    pub models: Vec<PcbModel>,
    pub diagnostics: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcbSurface {
    pub layer: String,
    pub points: Vec<Vec2>,
    pub width: f64,
    pub filled: bool,
    pub text: String,
    pub rotation: f64,
    pub text_size: f64,
}
/// Model transforms retain KiCad's clockwise ZYX convention, not Pose2's convention.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcbModel {
    pub id: String,
    pub reference: String,
    pub path: String,
    pub pose: Pose2,
    pub side: Side,
    pub offset: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardReference {
    pub id: String,
    pub board_id: String,
    pub asset_id: String,
    pub enabled: bool,
    pub pose: Pose2,
    pub elevation: f64,
    pub model_assets: BTreeMap<String, String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyDefinition {
    pub id: String,
    pub name: String,
    pub members: Vec<AssemblyMember>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyMember {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(rename = "modelMode", default, skip_serializing_if = "Option::is_none")]
    pub model_mode: Option<AssemblyModelMode>,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition_id: Option<String>,
    pub pose: Pose2,
    pub side: Side,
    pub models: Vec<PartModel>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseBodyMesh {
    pub id: String,
    pub name: String,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssemblyModelMode {
    Defaults,
    Custom,
}
