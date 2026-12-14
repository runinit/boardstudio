//! Typed mechanical change vocabulary and the edit that carries it.
//!
//! The payload names the specific user change; defaults, effective settings,
//! feature ownership and generated clearance parts stay behind the mechanical
//! module's seam. UI field IDs, labels and drafts live in the Case adapter.
use crate::model::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MountCollection {
    Suspension,
    Closure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MechanicalDimension {
    PlateThickness,
    PlateFoamThickness,
    PcbThickness,
    BottomFoamThickness,
    BottomThickness,
    WallThickness,
    Clearance,
    OpeningAllowance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MechanicalCriticalFitTextField {
    Label,
    Tolerance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MechanicalHardwareTextField {
    Designation,
    Thread,
    Tolerance,
    Notes,
}

/// One reviewed match between the two members of a mechanical mirror pair.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalFeatureCorrespondence {
    pub kind: MechanicalFeatureKind,
    pub first_feature_id: String,
    pub second_feature_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_instance_id: Option<String>,
}

// --- Domain sub-enums ---

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum BatteryChange {
    /// Select a mounting constraint without discarding the authored pose.
    SetPlacementMode(BatteryPlacement),
    SetEnabled(bool),
    SetPreset(Option<String>),
    AutoPlace,
    SetRecessInWedge(bool),
    SetFollowUnderside(bool),
    SetRecessInFloor(bool),
    SetSize(Vec3),
    SetCableWidth(f64),
    SetPosition(Vec2),
    SetCableExit(Vec2),
    SetAngle(f64),
    SetPlacement {
        at: Vec2,
        cable_exit: Vec2,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle_deg: Option<f64>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MountChange {
    Add {
        collection: MountCollection,
    },
    Remove {
        collection: MountCollection,
        mount_id: String,
    },
    SetPosition {
        collection: MountCollection,
        mount_id: String,
        at: Vec2,
    },
    SetKind {
        collection: MountCollection,
        mount_id: String,
        kind: MountKind,
    },
    SetHoleDiameter {
        collection: MountCollection,
        mount_id: String,
        value: f64,
    },
    SetBossDiameter {
        collection: MountCollection,
        mount_id: String,
        value: f64,
    },
    SetBossHeight {
        collection: MountCollection,
        mount_id: String,
        value: f64,
    },
    SetSuspensionMounts(Vec<Mount>),
    SetClosureMounts(Vec<ClosureMount>),
    AddSuggestedClosures(Vec<ClosureMount>),
    AdoptClosurePositions(Vec<ClosureMount>),
    SetClosurePins(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum OpeningChange {
    Add,
    Remove {
        opening_id: String,
    },
    AddVertex {
        opening_id: String,
    },
    RemoveVertex {
        opening_id: String,
        vertex_id: String,
    },
    SetBottomZ {
        opening_id: String,
        z: f64,
    },
    SetHeight {
        opening_id: String,
        height: f64,
    },
    SetVertexPosition {
        opening_id: String,
        vertex_id: String,
        at: Vec2,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum GasketSupportChange {
    SetLength {
        support_id: String,
        anchors: Vec<MechanicalGasketAnchor>,
        value: f64,
    },
    SetWidth {
        support_id: String,
        anchors: Vec<MechanicalGasketAnchor>,
        value: f64,
    },
    SetPlacement {
        support_id: String,
        anchors: Vec<MechanicalGasketAnchor>,
    },
    Unlink {
        support_id: String,
        pair_id: Option<String>,
        anchors: Vec<MechanicalGasketAnchor>,
    },
    Reset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MagneticRailChange {
    SetPlacement { rails: Vec<MagneticRailAnchor> },
    Remove { rail_id: String },
    Reset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum CriticalFitChange {
    Add { part_id: String },
    Remove { fit_id: String },
    SetPart { fit_id: String, part_id: String },
    SetLabel { fit_id: String, value: String },
    SetTolerance { fit_id: String, value: String },
    SetFrom { fit_id: String, at: Vec2 },
    SetTo { fit_id: String, at: Vec2 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum HardwareChange {
    Add {
        part_id: String,
        feature_id: String,
    },
    Remove {
        hardware_id: String,
    },
    SetMount {
        hardware_id: String,
        part_id: String,
        feature_id: String,
    },
    SetText {
        hardware_id: String,
        field: MechanicalHardwareTextField,
        value: String,
    },
    SetLength {
        hardware_id: String,
        value: f64,
    },
    SetQuantity {
        hardware_id: String,
        value: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum ProcessChange {
    AddOverride {
        part_id: String,
    },
    RemoveOverride {
        part_id: String,
    },
    SetMethod {
        part_id: String,
        method: PlateMethod,
    },
    SetMaterial {
        part_id: String,
        material: String,
    },
    SetPreset {
        part_id: String,
        profile: ManufacturingProcessProfile,
    },
    SetThickness {
        part_id: String,
        thickness: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum ProfileChange {
    AssignSwitch {
        definition_id: String,
        family: MechanicalSwitchFamily,
    },
    AssignStabilizer {
        definition_id: String,
        source: MechanicalBuiltinProfile,
    },
    AssignImportedGeometry {
        definition_id: String,
    },
    Update(MechanicalPartProfile),
    Remove {
        definition_id: String,
    },
    SetSwitchFamily {
        definition_id: String,
        family: MechanicalSwitchFamily,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum PartMountingChange {
    SetAutoPortEnabled {
        part_id: String,
        enabled: bool,
    },
    SetSocket {
        part_id: String,
        socket: Option<SocketKind>,
    },
    SetStackedOn {
        part_id: String,
        stacked_on: Option<PartStackSpec>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum PairChange {
    Link {
        pair_id: String,
        members: [String; 2],
        mapping: Pose2,
        construction_source: String,
        correspondences: Vec<MechanicalFeatureCorrespondence>,
    },
    Unlink {
        instance_id: String,
    },
    RemovePhysicalInstance,
    MakeFeatureLocal {
        feature_id: String,
        instance_id: String,
    },
    OmitFeatureMember {
        feature_id: String,
        instance_id: String,
    },
    RejoinFeatureMember {
        feature_id: String,
        instance_id: String,
        source_instance_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MechanicalChange {
    // --- Lifecycle (4) ---
    Enable,
    Disable,
    ResetToDefaults,
    InitializeClosures,

    // --- Top-level construction & dimensions (6) ---
    SetMethod(PlateMethod),
    SetArchitecture(EnclosureArchitecture),
    SetAttachments(ModularAttachments),
    SetExteriorProfile(ExteriorProfileSpec),
    SetDimension {
        field: MechanicalDimension,
        value: f64,
    },
    SetStabilizerKind(MechanicalStabilizerOverride),

    // --- Domain-scoped sub-commands (11) ---
    Battery(BatteryChange),
    Mount(MountChange),
    Opening(OpeningChange),
    GasketSupport(GasketSupportChange),
    MagneticRail(MagneticRailChange),
    CriticalFit(CriticalFitChange),
    Hardware(HardwareChange),
    Process(ProcessChange),
    Profile(ProfileChange),
    PartMounting(PartMountingChange),
    Pair(PairChange),
}

/// The board or physical half a mechanical edit targets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MechanicalTarget {
    Board {
        #[serde(rename = "boardId")]
        board_id: String,
    },
    Instance {
        #[serde(rename = "instanceId")]
        instance_id: String,
    },
}

/// One typed mechanical edit: a typed target, a typed change and the optional
/// normalized mounting-hole catalogue definition projection needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalEdit {
    pub target: MechanicalTarget,
    pub change: MechanicalChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mounting_hole: Option<Box<PartDefinition>>,
}
