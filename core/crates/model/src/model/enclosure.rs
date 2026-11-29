//! Composable enclosure architecture IR, part descriptors, and PCB mount requirements.
//!
//! Introduced under ADR-0042 (formatVersion 9) to replace flat interacting booleans,
//! string-keyed body-ID branching, and JSON-roundtrip pair overlays.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GasketStyle {
    #[default]
    PoronStrip,
    GasketSock,
    Tadpole,
    ORing,
    LeafSpring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StackLayerKind {
    ClosedPlate,
    OpenMidFrame,
    SwitchPlate,
    Diffuser,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackLayerSpec {
    pub id: String,
    pub name: String,
    pub kind: StackLayerKind,
    pub thickness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockerSpec {
    pub gap_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_regions: Vec<Vec<Vec2>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentLipSpec {
    pub width: f64,
    pub height: f64,
    pub radial_clearance: f64,
    pub vertical_clearance: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoPieceSpec {
    pub bezel_top_height: f64,
    pub bezel_margin: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parting_seam_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lip: Option<AlignmentLipSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<BlockerSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum EnclosureArchitecture {
    Tray,
    Rigid {
        #[serde(default)]
        integrated_plate_frame: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bottom_style: Option<MechanicalBottomStyle>,
        #[serde(default)]
        middle_frame: bool,
    },
    TopMount {
        two_piece: TwoPieceSpec,
    },
    BottomMount {
        two_piece: TwoPieceSpec,
    },
    IntegratedPlate {
        two_piece: TwoPieceSpec,
    },
    Sandwich {
        layers: Vec<StackLayerSpec>,
    },
    Gasket {
        style: GasketStyle,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        two_piece: Option<TwoPieceSpec>,
    },
    TwoPiece {
        spec: TwoPieceSpec,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttachmentSide {
    Left,
    Right,
    Rear,
    Front,
    Bottom,
    Top,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeightBaySpec {
    pub id: String,
    pub name: String,
    pub exposed: bool,
    pub width: f64,
    pub depth: f64,
    pub thickness: f64,
    pub offset: Vec2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BadgeSpec {
    pub id: String,
    pub name: String,
    pub side: AttachmentSide,
    pub width: f64,
    pub height: f64,
    pub thickness: f64,
    pub offset: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DaughterboardPreset {
    UnifiedC3,
    UnifiedS1,
    UnifiedC5,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaughterboardSpec {
    pub id: String,
    pub preset: DaughterboardPreset,
    pub width: f64,
    pub depth: f64,
    pub thickness: f64,
    pub offset: Vec2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortInsertSpec {
    pub id: String,
    pub port_id: String,
    pub width: f64,
    pub height: f64,
    pub depth: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidePanelSpec {
    pub id: String,
    pub name: String,
    pub side: AttachmentSide,
    pub thickness: f64,
    pub inset: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModularAttachments {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<WeightBaySpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<BadgeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daughterboard: Option<DaughterboardSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_inserts: Vec<PortInsertSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub side_panels: Vec<SidePanelSpec>,
}

impl ModularAttachments {
    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
            && self.badges.is_empty()
            && self.daughterboard.is_none()
            && self.port_inserts.is_empty()
            && self.side_panels.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CherryLipSpec {
    pub height_mm: f64,
    pub depth_mm: f64,
    pub angle_deg: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExteriorProfileSpec {
    #[serde(default)]
    pub typing_angle_deg: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_chin_height_mm: Option<f64>,
    #[serde(default)]
    pub top_chamfer_mm: f64,
    #[serde(default)]
    pub bottom_chamfer_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cherry_lip: Option<CherryLipSpec>,
}

impl ExteriorProfileSpec {
    pub fn is_default(&self) -> bool {
        self.typing_angle_deg == 0.0
            && self.front_chin_height_mm.is_none()
            && self.top_chamfer_mm == 0.0
            && self.bottom_chamfer_mm == 0.0
            && self.cherry_lip.is_none()
    }
}

/// Shared enclosure construction owned once by a mechanical pair (or single board).
/// Replaces both `MechanicalConstruction` and the `SHARED_OVERLAY_FIELDS` JSON overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedEnclosureSpec {
    pub method: PlateMethod,
    pub mount: MechanicalMount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<EnclosureArchitecture>,
    #[serde(default)]
    pub integrated_plate_frame: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_style: Option<MechanicalBottomStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub middle_frame: Option<bool>,
    pub plate_thickness: f64,
    pub plate_foam_thickness: f64,
    pub bottom_foam_thickness: f64,
    pub bottom_thickness: f64,
    pub plate_to_pcb: f64,
    pub wall_thickness: f64,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket: Option<Gasket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket_travel: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_allowance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_processes: Option<Vec<MechanicalPartProcess>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_gasket: Option<InternalGasketConfiguration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket_layout: Option<MechanicalGasketLayout>,
    #[serde(default, skip_serializing_if = "ModularAttachments::is_empty")]
    pub attachments: ModularAttachments,
    #[serde(default, skip_serializing_if = "ExteriorProfileSpec::is_default")]
    pub exterior_profile: ExteriorProfileSpec,
}

impl SharedEnclosureSpec {
    /// Extract the shared construction subset from a `MechanicalConfiguration`.
    ///
    /// Local gasket support anchors belong to each half and are cleared here.
    pub fn from_configuration(config: &MechanicalConfiguration) -> Self {
        let gasket_layout = config.gasket_layout.as_ref().map(|layout| {
            let mut shared = layout.clone();
            shared.supports.clear();
            shared
        });
        Self {
            method: config.method.clone(),
            mount: config.mount.clone(),
            architecture: config.architecture.clone(),
            integrated_plate_frame: config.integrated_plate_frame,
            bottom_style: config.bottom_style.clone(),
            middle_frame: config.middle_frame,
            plate_thickness: config.plate_thickness,
            plate_foam_thickness: config.plate_foam_thickness,
            bottom_foam_thickness: config.bottom_foam_thickness,
            bottom_thickness: config.bottom_thickness,
            plate_to_pcb: config.plate_to_pcb,
            wall_thickness: config.wall_thickness,
            clearance: config.clearance,
            gasket: config.gasket.clone(),
            gasket_travel: config.gasket_travel,
            opening_allowance: config.opening_allowance,
            part_processes: config.part_processes.clone(),
            internal_gasket: config.internal_gasket.clone(),
            gasket_layout,
            attachments: config.attachments.clone(),
            exterior_profile: config.exterior_profile.clone(),
        }
    }

    /// Overlay only the shared construction fields onto `target`, keeping board-local
    /// fields (`board_id`, `pcb_thickness`, `battery`, `mounts`, `closure_mounts`,
    /// `openings`, `disabled_auto_ports`, `stabilizers`, `hardware`, `critical_fits`,
    /// `profiles`, local gasket supports, and identity counters) untouched.
    ///
    /// Absent optional legacy fields leave `target`'s stored values in place,
    /// matching the pair read path.
    pub fn apply_to(&self, target: &mut MechanicalConfiguration) {
        target.method = self.method.clone();
        target.mount = self.mount.clone();
        target.architecture = self.architecture.clone();
        target.integrated_plate_frame = self.integrated_plate_frame;
        target.plate_thickness = self.plate_thickness;
        target.plate_foam_thickness = self.plate_foam_thickness;
        target.bottom_foam_thickness = self.bottom_foam_thickness;
        target.bottom_thickness = self.bottom_thickness;
        target.plate_to_pcb = self.plate_to_pcb;
        target.wall_thickness = self.wall_thickness;
        target.clearance = self.clearance;
        if self.bottom_style.is_some() {
            target.bottom_style = self.bottom_style.clone();
        }
        if self.middle_frame.is_some() {
            target.middle_frame = self.middle_frame;
        }
        if self.gasket.is_some() {
            target.gasket = self.gasket.clone();
        }
        if self.gasket_travel.is_some() {
            target.gasket_travel = self.gasket_travel;
        }
        if self.opening_allowance.is_some() {
            target.opening_allowance = self.opening_allowance;
        }
        if self.part_processes.is_some() {
            target.part_processes = self.part_processes.clone();
        }
        if self.internal_gasket.is_some() {
            target.internal_gasket = self.internal_gasket.clone();
        }
        if let Some(layout) = self.gasket_layout.as_ref() {
            let local_supports = target
                .gasket_layout
                .as_ref()
                .map(|existing| existing.supports.clone())
                .unwrap_or_default();
            let mut merged = layout.clone();
            merged.supports = local_supports;
            target.gasket_layout = Some(merged);
        }
        target.attachments = self.attachments.clone();
        target.exterior_profile = self.exterior_profile.clone();
    }
}

/// Core-emitted metadata for one editable field on a resolved mechanical part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartFieldDescriptor {
    pub field: crate::mechanical::change::MechanicalDimension,
    pub label: String,
    pub value: f64,
    pub min: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub step: f64,
    pub unit: String,
}

/// Core-emitted UI & packaging descriptor for one resolved mechanical part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartDescriptor {
    pub id: String,
    pub label: String,
    pub role: BodyRole,
    pub z_min: f64,
    pub z_max: f64,
    pub thickness: f64,
    #[serde(default, skip_serializing_if = "Pose3::is_identity")]
    pub pose: Pose3,
    pub process_configurable: bool,
    pub preset_configurable: bool,
    pub thickness_configurable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editable_fields: Vec<PartFieldDescriptor>,
}

/// Typed DFM quick-fix action emitted by Core for a specific finding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DfmQuickFix {
    pub finding_id: String,
    pub part_id: String,
    pub field: crate::mechanical::change::MechanicalDimension,
    pub value: f64,
    pub label: String,
}

/// Deterministic PCB NPTH hole requirement derived from enclosure mounts/joints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcbMountRequirement {
    pub id: String,
    pub at: Vec2,
    pub drill_diameter: f64,
    pub keepout_diameter: f64,
}
