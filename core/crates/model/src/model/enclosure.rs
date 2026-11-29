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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrayProfile {
    /// High-profile tray: the perimeter rim rises above the switch plate and
    /// frames the switches and keycap skirts.
    #[default]
    Recessed,
    /// Floating-key tray: the rim stays flush with or just below the plate top
    /// while the plate still drops inside the cavity.
    LowProfile,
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

    pub fn validate(&self) -> Result<(), String> {
        if !self.typing_angle_deg.is_finite()
            || self.typing_angle_deg < 0.0
            || self.typing_angle_deg > 25.0
        {
            return Err("Typing angle must be between 0 and 25 degrees.".into());
        }
        if let Some(chin) = self.front_chin_height_mm {
            require_finite_positive(chin, "Front chin height")?;
        }
        require_finite_nonnegative(self.top_chamfer_mm, "Top chamfer")?;
        require_finite_nonnegative(self.bottom_chamfer_mm, "Bottom chamfer")?;
        if let Some(lip) = &self.cherry_lip {
            require_finite_positive(lip.height_mm, "Cherry lip height")?;
            require_finite_positive(lip.depth_mm, "Cherry lip depth")?;
            if !lip.angle_deg.is_finite() || lip.angle_deg <= 0.0 || lip.angle_deg >= 90.0 {
                return Err("Cherry lip angle must be strictly between 0 and 90 degrees.".into());
            }
        }
        Ok(())
    }
}

fn require_finite_nonnegative(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{label} must be finite and nonnegative."));
    }
    Ok(())
}

fn require_finite_positive(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{label} must be finite and positive."));
    }
    Ok(())
}

fn require_finite_vec2(value: Vec2, label: &str) -> Result<(), String> {
    if !value.x.is_finite() || !value.y.is_finite() {
        return Err(format!("{label} coordinates must be finite."));
    }
    Ok(())
}

impl TwoPieceSpec {
    pub fn validate(&self) -> Result<(), String> {
        require_finite_nonnegative(self.bezel_top_height, "Bezel top height")?;
        require_finite_nonnegative(self.bezel_margin, "Bezel margin")?;
        if let Some(z) = self.parting_seam_z
            && !z.is_finite()
        {
            return Err("Parting seam Z must be finite.".into());
        }
        if let Some(lip) = &self.lip {
            require_finite_positive(lip.width, "Alignment lip width")?;
            require_finite_positive(lip.height, "Alignment lip height")?;
            require_finite_nonnegative(lip.radial_clearance, "Alignment lip radial clearance")?;
            require_finite_nonnegative(lip.vertical_clearance, "Alignment lip vertical clearance")?;
        }
        if let Some(blocker) = &self.blocker {
            require_finite_nonnegative(blocker.gap_mm, "Blocker gap")?;
            for region in &blocker.blocked_regions {
                if region.len() < 3 {
                    return Err("Blocker regions must have at least 3 vertices.".into());
                }
                for point in region {
                    require_finite_vec2(*point, "Blocker region")?;
                }
            }
        }
        Ok(())
    }
}

impl EnclosureArchitecture {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Tray | Self::Rigid { .. } => Ok(()),
            Self::TopMount { two_piece }
            | Self::BottomMount { two_piece }
            | Self::IntegratedPlate { two_piece }
            | Self::TwoPiece { spec: two_piece } => two_piece.validate(),
            Self::Gasket { two_piece, .. } => {
                if let Some(spec) = two_piece {
                    spec.validate()?;
                }
                Ok(())
            }
            Self::Sandwich { layers } => {
                if layers.is_empty() {
                    return Err("Sandwich architecture requires at least one stack layer.".into());
                }
                let mut ids = std::collections::BTreeSet::new();
                for layer in layers {
                    if layer.id.trim().is_empty() {
                        return Err("Sandwich stack layer id must not be empty.".into());
                    }
                    if !ids.insert(layer.id.as_str()) {
                        return Err(format!("Duplicate sandwich stack layer id {:?}.", layer.id));
                    }
                    require_finite_positive(layer.thickness, "Sandwich stack layer thickness")?;
                    if let Some(inset) = layer.inset {
                        require_finite_nonnegative(inset, "Sandwich stack layer inset")?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl ModularAttachments {
    pub fn validate(&self) -> Result<(), String> {
        let mut weight_ids = std::collections::BTreeSet::new();
        for weight in &self.weights {
            if weight.id.trim().is_empty() || !weight_ids.insert(weight.id.as_str()) {
                return Err("Weight bay ids must be non-empty and unique.".into());
            }
            require_finite_positive(weight.width, "Weight width")?;
            require_finite_positive(weight.depth, "Weight depth")?;
            require_finite_positive(weight.thickness, "Weight thickness")?;
            require_finite_vec2(weight.offset, "Weight offset")?;
        }
        let mut badge_ids = std::collections::BTreeSet::new();
        for badge in &self.badges {
            if badge.id.trim().is_empty() || !badge_ids.insert(badge.id.as_str()) {
                return Err("Badge ids must be non-empty and unique.".into());
            }
            require_finite_positive(badge.width, "Badge width")?;
            require_finite_positive(badge.height, "Badge height")?;
            require_finite_positive(badge.thickness, "Badge thickness")?;
            require_finite_vec2(badge.offset, "Badge offset")?;
        }
        if let Some(db) = &self.daughterboard {
            if db.id.trim().is_empty() {
                return Err("Daughterboard id must not be empty.".into());
            }
            require_finite_positive(db.width, "Daughterboard width")?;
            require_finite_positive(db.depth, "Daughterboard depth")?;
            require_finite_positive(db.thickness, "Daughterboard thickness")?;
            require_finite_vec2(db.offset, "Daughterboard offset")?;
        }
        let mut insert_ids = std::collections::BTreeSet::new();
        for insert in &self.port_inserts {
            if insert.id.trim().is_empty() || !insert_ids.insert(insert.id.as_str()) {
                return Err("Port insert ids must be non-empty and unique.".into());
            }
            if insert.port_id.trim().is_empty() {
                return Err("Port insert port_id must not be empty.".into());
            }
            require_finite_positive(insert.width, "Port insert width")?;
            require_finite_positive(insert.height, "Port insert height")?;
            require_finite_positive(insert.depth, "Port insert depth")?;
        }
        let mut panel_ids = std::collections::BTreeSet::new();
        for panel in &self.side_panels {
            if panel.id.trim().is_empty() || !panel_ids.insert(panel.id.as_str()) {
                return Err("Side panel ids must be non-empty and unique.".into());
            }
            require_finite_positive(panel.thickness, "Side panel thickness")?;
            require_finite_nonnegative(panel.inset, "Side panel inset")?;
        }
        Ok(())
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
