//! Composable enclosure architecture IR, part descriptors, and PCB mount requirements.
//!
//! Introduced under ADR-0042 (formatVersion 9) to replace flat interacting booleans,
//! string-keyed body-ID branching, and JSON-roundtrip pair overlays.
use super::components::is_false;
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

/// What the gasket suspends: the switch plate (Blossom-style) or the PCB
/// itself via `Edge.Cuts` gasket tabs (Cherish-75-style). Orthogonal to
/// [`GasketStyle`], [`PlateMode`], and [`CaseClosureSpec`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GasketCarrier {
    /// Switch plate carries integral perimeter tabs; PCB hangs from switches.
    #[default]
    Plate,
    /// PCB carries `BoardStudio:GasketTab` ears; the switch plate (if present)
    /// floats freely on switches with zero case contact.
    Pcb,
}

/// Whether a switch plate is present. Orthogonal to carrier and closure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlateMode {
    #[default]
    Plated,
    /// Omits the switch plate; validates 5-pin PCB-mount switches and
    /// PCB-mount stabilizers.
    Plateless,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MagneticRailEndCap {
    #[default]
    Auto,
    Rounded,
    Square,
}

impl MagneticRailEndCap {
    fn is_default(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

fn default_rail_disc_spacing_mm() -> f64 {
    6.0
}

fn is_default_rail_disc_spacing(value: &f64) -> bool {
    (*value - default_rail_disc_spacing_mm()).abs() <= 1e-9
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum MagneticRailProfile {
    Bar {
        #[serde(default, skip_serializing_if = "MagneticRailEndCap::is_default")]
        end_cap: MagneticRailEndCap,
    },
    DiscArray {
        #[serde(
            default = "default_rail_disc_spacing_mm",
            skip_serializing_if = "is_default_rail_disc_spacing"
        )]
        spacing_mm: f64,
    },
}

impl MagneticRailProfile {
    fn is_default(&self) -> bool {
        matches!(
            self,
            Self::Bar {
                end_cap: MagneticRailEndCap::Auto
            }
        )
    }
}

impl Default for MagneticRailProfile {
    fn default() -> Self {
        Self::Bar {
            end_cap: MagneticRailEndCap::Auto,
        }
    }
}

fn default_rail_min_wall_mm() -> f64 {
    1.0
}

fn is_default_rail_min_wall(value: &f64) -> bool {
    (*value - default_rail_min_wall_mm()).abs() <= 1e-9
}

fn default_rail_min_length_mm() -> f64 {
    15.0
}

fn is_default_rail_min_length(value: &f64) -> bool {
    (*value - default_rail_min_length_mm()).abs() <= 1e-9
}

/// How the two case halves close. Orthogonal to carrier and plate mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum CaseClosureSpec {
    /// Outboard bottom-entry screws into blind upper receivers outside the
    /// floating envelope.
    Screws {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hardware_id: Option<String>,
    },
    /// Cherish-75-style magnetic closure pockets + interlocking step lip.
    Magnets {
        diameter_mm: f64,
        depth_mm: f64,
        step_height_mm: f64,
        radial_clearance_mm: f64,
        min_per_half: u32,
    },
    /// Continuous straight-run magnetic closure rails + interlocking step lip.
    MagneticRails {
        strip_width_mm: f64,
        strip_depth_mm: f64,
        recess_clearance_mm: f64,
        #[serde(
            default = "default_rail_min_wall_mm",
            skip_serializing_if = "is_default_rail_min_wall"
        )]
        min_wall_mm: f64,
        #[serde(
            default = "default_rail_min_length_mm",
            skip_serializing_if = "is_default_rail_min_length"
        )]
        min_segment_length_mm: f64,
        step_height_mm: f64,
        radial_clearance_mm: f64,
        #[serde(default, skip_serializing_if = "MagneticRailProfile::is_default")]
        profile: MagneticRailProfile,
    },
    /// Integrated snap-fit clips along the perimeter seam.
    Snap {
        clip_width_mm: f64,
        undercut_mm: f64,
    },
}

impl CaseClosureSpec {
    /// Default continuous magnetic rail closure (3.0 × 2.1 mm bar strip, 3.0 mm step lip).
    pub fn default_magnetic_rails() -> Self {
        Self::MagneticRails {
            strip_width_mm: 3.0,
            strip_depth_mm: 2.1,
            recess_clearance_mm: 0.10,
            min_wall_mm: default_rail_min_wall_mm(),
            min_segment_length_mm: default_rail_min_length_mm(),
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::default(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Screws { .. } => Ok(()),
            Self::Magnets {
                diameter_mm,
                depth_mm,
                step_height_mm,
                radial_clearance_mm,
                min_per_half,
            } => {
                require_finite_positive(*diameter_mm, "Gasket magnetic closure diameter_mm")?;
                require_finite_positive(*depth_mm, "Gasket magnetic closure depth_mm")?;
                require_closure_step_height(*step_height_mm, "Gasket magnetic closure")?;
                require_finite_nonnegative(
                    *radial_clearance_mm,
                    "Gasket magnetic closure radial_clearance_mm",
                )?;
                if *min_per_half < 1 {
                    return Err(format!(
                        "Gasket magnetic closure min_per_half must be at least 1 (got {min_per_half})."
                    ));
                }
                Ok(())
            }
            Self::MagneticRails {
                strip_width_mm,
                strip_depth_mm,
                recess_clearance_mm,
                min_wall_mm,
                min_segment_length_mm,
                step_height_mm,
                radial_clearance_mm,
                profile,
            } => {
                require_finite_positive(*strip_width_mm, "Gasket magnetic rail strip_width_mm")?;
                require_finite_positive(*strip_depth_mm, "Gasket magnetic rail strip_depth_mm")?;
                require_finite_nonnegative(
                    *recess_clearance_mm,
                    "Gasket magnetic rail recess_clearance_mm",
                )?;
                require_finite_positive(*min_wall_mm, "Gasket magnetic rail min_wall_mm")?;
                require_finite_positive(
                    *min_segment_length_mm,
                    "Gasket magnetic rail min_segment_length_mm",
                )?;
                require_closure_step_height(*step_height_mm, "Gasket magnetic rail")?;
                require_finite_nonnegative(
                    *radial_clearance_mm,
                    "Gasket magnetic rail radial_clearance_mm",
                )?;
                let channel_width = *strip_width_mm + 2.0 * *recess_clearance_mm;
                if *min_segment_length_mm + 1e-9 < channel_width {
                    return Err(format!(
                        "Gasket magnetic rail min_segment_length_mm ({min_segment_length_mm:.2} mm) must be at least the channel width ({channel_width:.2} mm)."
                    ));
                }
                if let MagneticRailProfile::DiscArray { spacing_mm } = profile {
                    let min_pitch = min_magnetic_rail_disc_pitch_mm(
                        *strip_width_mm,
                        *recess_clearance_mm,
                        *min_wall_mm,
                    );
                    if !spacing_mm.is_finite() || *spacing_mm + 1e-9 < min_pitch {
                        return Err(format!(
                            "Gasket magnetic rail disc spacing_mm ({spacing_mm:.2} mm) must be at least {min_pitch:.2} mm (channel width + minimum wall)."
                        ));
                    }
                }
                Ok(())
            }
            Self::Snap {
                clip_width_mm,
                undercut_mm,
            } => {
                require_finite_positive(*clip_width_mm, "Gasket snap closure clip_width_mm")?;
                require_finite_positive(*undercut_mm, "Gasket snap closure undercut_mm")?;
                Ok(())
            }
        }
    }
}

/// Minimum center-to-center pitch between disc magnets in a disc-array rail (`channel_width + min_wall`).
pub fn min_magnetic_rail_disc_pitch_mm(
    strip_width_mm: f64,
    recess_clearance_mm: f64,
    min_wall_mm: f64,
) -> f64 {
    strip_width_mm + 2.0 * recess_clearance_mm + min_wall_mm
}

/// Whether a saved `closure_mounts` entry belongs to the active closure kind.
pub fn closure_mount_matches_architecture(
    architecture: Option<&EnclosureArchitecture>,
    mount_id: &str,
) -> bool {
    let is_magnet_id = mount_id.starts_with("magnet:") || mount_id.starts_with("magnet-");
    match architecture {
        Some(EnclosureArchitecture::Gasket {
            closure: Some(CaseClosureSpec::MagneticRails { .. }),
            ..
        }) => false,
        Some(EnclosureArchitecture::Gasket {
            closure: Some(CaseClosureSpec::Magnets { .. }),
            ..
        }) => is_magnet_id,
        _ => !is_magnet_id,
    }
}

/// Assembled gasket pad stack: free thickness, preload, travel, and clearances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GasketCompressionSpec {
    pub free_thickness_mm: f64,
    pub preload_ratio: f64,
    pub downward_travel_mm: f64,
    pub upward_travel_mm: f64,
    pub tolerance_mm: f64,
    pub max_compression_ratio: f64,
    pub lateral_clearance_mm: f64,
    pub hard_stop_clearance_mm: f64,
}

/// Internal PCB flex slot routed inside the board outline (Cherish-75: 0.762 mm
/// wide with semicircular ends), subtracted from the accepted PCB contour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlexSlotSpec {
    pub id: String,
    pub start: Vec2,
    pub end: Vec2,
    pub width_mm: f64,
    pub end_radius_mm: f64,
}

/// A placed PCB gasket tab in board coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedMountingTab {
    pub part_id: String,
    pub tab_id: String,
    /// Index among the non-hole contours of the base and fabricated board.
    pub region_id: usize,
    pub outward_normal: Vec2,
    pub contact_pads: Vec<GasketContactZone>,
    pub tab_outline: Vec<Vec2>,
    pub keepout_policy: TabKeepoutPolicy,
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
    #[serde(default)]
    pub bezel_overhang: f64,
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
        #[serde(default)]
        carrier: GasketCarrier,
        #[serde(default)]
        plate_mode: PlateMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compression: Option<GasketCompressionSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        closure: Option<CaseClosureSpec>,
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
    #[serde(default, skip_serializing_if = "crate::model::components::is_zero_f64")]
    pub tenting_angle_deg: f64,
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
            && self.tenting_angle_deg == 0.0
            && self.front_chin_height_mm.is_none()
            && self.top_chamfer_mm == 0.0
            && self.bottom_chamfer_mm == 0.0
            && self.cherry_lip.is_none()
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.typing_angle_deg.is_finite()
            || self.typing_angle_deg < 0.0
            || self.typing_angle_deg > 15.0
        {
            return Err("Typing angle must be between 0 and 15 degrees.".into());
        }
        if !self.tenting_angle_deg.is_finite()
            || self.tenting_angle_deg < -20.0
            || self.tenting_angle_deg > 20.0
        {
            return Err("Tenting angle must be between -20 and 20 degrees.".into());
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

/// Smallest downward gasket travel that still yields a measurable compression
/// window; below it the pads are effectively rigid mounts.
pub const MIN_GASKET_DOWNWARD_TRAVEL_MM: f64 = 0.05;
/// Smallest interlocking step-lip height a magnetic closure can register on.
pub const MIN_CLOSURE_STEP_HEIGHT_MM: f64 = 0.1;

fn require_closure_step_height(step_height_mm: f64, closure: &str) -> Result<(), String> {
    if !step_height_mm.is_finite() || step_height_mm < MIN_CLOSURE_STEP_HEIGHT_MM {
        return Err(format!(
            "{closure} step_height_mm ({step_height_mm}) must be finite and at least {MIN_CLOSURE_STEP_HEIGHT_MM:.1} mm."
        ));
    }
    Ok(())
}

pub fn require_finite_nonnegative(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{label} must be finite and nonnegative."));
    }
    Ok(())
}

pub fn require_finite_positive(value: f64, label: &str) -> Result<(), String> {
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
        require_finite_nonnegative(self.bezel_overhang, "Bezel overhang")?;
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

impl GasketCompressionSpec {
    /// Curated Poron default: 2.0 mm free at 15% preload (1.70 mm assembled)
    /// with +0.20/-0.25 mm vertical travel.
    pub fn poron_default() -> Self {
        Self {
            free_thickness_mm: 2.0,
            preload_ratio: 0.15,
            downward_travel_mm: 0.25,
            upward_travel_mm: 0.2,
            tolerance_mm: 0.05,
            max_compression_ratio: 0.5,
            lateral_clearance_mm: 0.5,
            hard_stop_clearance_mm: 0.4,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        require_finite_positive(
            self.free_thickness_mm,
            "Gasket compression free_thickness_mm",
        )?;
        if !self.preload_ratio.is_finite() || !(0.0..0.5).contains(&self.preload_ratio) {
            return Err(format!(
                "Gasket compression preload_ratio ({}) must be within [0, 0.5).",
                self.preload_ratio
            ));
        }
        if !self.max_compression_ratio.is_finite()
            || self.max_compression_ratio <= 0.0
            || self.max_compression_ratio >= 1.0
        {
            return Err(format!(
                "Gasket compression max_compression_ratio ({}) must be within (0, 1).",
                self.max_compression_ratio
            ));
        }
        if self.max_compression_ratio <= self.preload_ratio {
            return Err(format!(
                "Gasket compression max_compression_ratio ({}) must exceed preload_ratio ({}) or the pads bottom out before reaching travel.",
                self.max_compression_ratio, self.preload_ratio
            ));
        }
        if !self.downward_travel_mm.is_finite()
            || self.downward_travel_mm < MIN_GASKET_DOWNWARD_TRAVEL_MM
        {
            return Err(format!(
                "Gasket compression downward_travel_mm ({}) must be finite and at least {MIN_GASKET_DOWNWARD_TRAVEL_MM:.2} mm.",
                self.downward_travel_mm
            ));
        }
        require_finite_nonnegative(self.upward_travel_mm, "Gasket compression upward_travel_mm")?;
        require_finite_nonnegative(self.tolerance_mm, "Gasket compression tolerance_mm")?;
        require_finite_nonnegative(
            self.lateral_clearance_mm,
            "Gasket compression lateral_clearance_mm",
        )?;
        require_finite_nonnegative(
            self.hard_stop_clearance_mm,
            "Gasket compression hard_stop_clearance_mm",
        )?;
        Ok(())
    }
}

impl EnclosureArchitecture {
    /// Curated Floating-PCB Tab Gasket default (Cherish-style): PCB carrier,
    /// Poron strip, plated, outboard screws, 2.0 mm @ 15% preload.
    pub fn floating_pcb_gasket_default() -> Self {
        Self::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: Some(GasketCompressionSpec::poron_default()),
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        }
    }

    /// Curated Plate-Tab Gasket default (Blossom-style): Plate carrier,
    /// Poron strip, plated, outboard screws, 2.0 mm @ 15% preload.
    pub fn plate_tab_gasket_default() -> Self {
        Self::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: Some(GasketCompressionSpec::poron_default()),
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        }
    }

    /// Whether the PCB footprint owns the gasket contact geometry.
    pub fn uses_pcb_gasket_tabs(&self) -> bool {
        matches!(
            self,
            Self::Gasket {
                carrier: GasketCarrier::Pcb,
                ..
            } | Self::Gasket {
                style: GasketStyle::ORing,
                plate_mode: PlateMode::Plateless,
                ..
            }
        )
    }

    /// Whether `style` is supported by the gasket compiler for `carrier`.
    pub fn gasket_style_supported_for_carrier(style: GasketStyle, carrier: GasketCarrier) -> bool {
        match carrier {
            GasketCarrier::Plate => true,
            GasketCarrier::Pcb => !matches!(style, GasketStyle::Tadpole | GasketStyle::LeafSpring),
        }
    }

    /// Whether `plate_mode` is supported by the gasket compiler for `(carrier, style)`.
    pub fn gasket_plate_mode_supported(
        plate_mode: PlateMode,
        carrier: GasketCarrier,
        style: GasketStyle,
    ) -> bool {
        match plate_mode {
            PlateMode::Plated => true,
            PlateMode::Plateless => carrier == GasketCarrier::Pcb || style == GasketStyle::ORing,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Tray | Self::Rigid { .. } => Ok(()),
            Self::TopMount { two_piece }
            | Self::BottomMount { two_piece }
            | Self::IntegratedPlate { two_piece }
            | Self::TwoPiece { spec: two_piece } => two_piece.validate(),
            Self::Gasket {
                style,
                carrier,
                plate_mode,
                compression,
                closure,
                two_piece,
            } => {
                if !Self::gasket_style_supported_for_carrier(*style, *carrier) {
                    return Err(format!(
                        "Gasket style {style:?} is not supported for carrier {carrier:?}; PCB-carried gaskets use PoronStrip, GasketSock, or ORing."
                    ));
                }
                if !Self::gasket_plate_mode_supported(*plate_mode, *carrier, *style) {
                    return Err(format!(
                        "Plate mode {plate_mode:?} is not supported for carrier {carrier:?} with gasket style {style:?}; plateless builds suspend the PCB itself or use the O-ring style."
                    ));
                }
                if let Some(closure) = closure {
                    closure.validate()?;
                }
                if let Some(compression) = compression {
                    compression.validate()?;
                }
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

fn validate_unique_ids<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    label: &str,
) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        if id.trim().is_empty() || !seen.insert(id) {
            return Err(format!("{label} ids must be non-empty and unique."));
        }
    }
    Ok(())
}

impl ModularAttachments {
    pub fn validate(&self) -> Result<(), String> {
        validate_unique_ids(self.weights.iter().map(|w| w.id.as_str()), "Weight bay")?;
        for weight in &self.weights {
            require_finite_positive(weight.width, "Weight width")?;
            require_finite_positive(weight.depth, "Weight depth")?;
            require_finite_positive(weight.thickness, "Weight thickness")?;
            require_finite_vec2(weight.offset, "Weight offset")?;
        }
        validate_unique_ids(self.badges.iter().map(|b| b.id.as_str()), "Badge")?;
        for badge in &self.badges {
            require_finite_positive(badge.width, "Badge width")?;
            require_finite_positive(badge.height, "Badge height")?;
            require_finite_positive(badge.thickness, "Badge thickness")?;
            require_finite_vec2(badge.offset, "Badge offset")?;
        }
        validate_unique_ids(
            self.daughterboard.iter().map(|db| db.id.as_str()),
            "Daughterboard",
        )?;
        if let Some(db) = &self.daughterboard {
            require_finite_positive(db.width, "Daughterboard width")?;
            require_finite_positive(db.depth, "Daughterboard depth")?;
            require_finite_positive(db.thickness, "Daughterboard thickness")?;
            require_finite_vec2(db.offset, "Daughterboard offset")?;
        }
        validate_unique_ids(
            self.port_inserts.iter().map(|i| i.id.as_str()),
            "Port insert",
        )?;
        for insert in &self.port_inserts {
            if insert.port_id.trim().is_empty() {
                return Err("Port insert port_id must not be empty.".into());
            }
            require_finite_positive(insert.width, "Port insert width")?;
            require_finite_positive(insert.height, "Port insert height")?;
            require_finite_positive(insert.depth, "Port insert depth")?;
        }
        validate_unique_ids(self.side_panels.iter().map(|p| p.id.as_str()), "Side panel")?;
        for panel in &self.side_panels {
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_profile: Option<TrayProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_rim_height: Option<f64>,
    /// Whether `tray_profile`/`tray_rim_height` above are authoritative for
    /// the pair. Tray values have no default worth distinguishing from a
    /// user clearing them back to auto (`None`), so unlike the other
    /// optional overlays they cannot use absence as "leave the member's
    /// stored value". Specs built by [`Self::from_configuration`] set this,
    /// making cleared tray values propagate to both halves. It is absent
    /// (`false`) only on pairs saved before tray construction was shared,
    /// where each member's stored tray values still win until the first
    /// shared-construction edit rebuilds the spec and migrates the pair.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tray_shared: bool,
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
            tray_profile: config.tray_profile,
            tray_rim_height: config.tray_rim_height,
            tray_shared: true,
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
        // Tray values copy unconditionally once shared (see `tray_shared`):
        // a cleared profile/rim on one half must clear the other half too.
        if self.tray_shared {
            target.tray_profile = self.tray_profile;
            target.tray_rim_height = self.tray_rim_height;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_gasket_json_without_orthogonal_axes_still_deserializes() {
        let legacy = json!({
            "kind": "gasket",
            "style": "poron-strip",
            "twoPiece": {
                "bezelTopHeight": 8.0,
                "bezelMargin": 2.0,
            },
        });
        let parsed: EnclosureArchitecture = serde_json::from_value(legacy).unwrap();
        let EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece,
        } = &parsed
        else {
            panic!("legacy gasket keeps its kind");
        };
        assert_eq!(*style, GasketStyle::PoronStrip);
        assert_eq!(*carrier, GasketCarrier::Plate);
        assert_eq!(*plate_mode, PlateMode::Plated);
        assert_eq!(*compression, None);
        assert_eq!(*closure, None);
        assert_eq!(two_piece.as_ref().unwrap().bezel_top_height, 8.0);
        parsed.validate().unwrap();

        let minimal: EnclosureArchitecture = serde_json::from_value(json!({
            "kind": "gasket",
            "style": "tadpole",
        }))
        .unwrap();
        assert!(matches!(
            minimal,
            EnclosureArchitecture::Gasket {
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: None,
                closure: None,
                two_piece: None,
                ..
            }
        ));
        minimal.validate().unwrap();
    }

    #[test]
    fn floating_pcb_gasket_with_magnetic_closure_round_trips() {
        let architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plateless,
            compression: Some(GasketCompressionSpec {
                free_thickness_mm: 2.0,
                preload_ratio: 0.15,
                downward_travel_mm: 0.25,
                upward_travel_mm: 0.2,
                tolerance_mm: 0.05,
                max_compression_ratio: 0.5,
                lateral_clearance_mm: 0.5,
                hard_stop_clearance_mm: 0.4,
            }),
            closure: Some(CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            }),
            two_piece: None,
        };
        let encoded = serde_json::to_value(&architecture).unwrap();
        assert_eq!(encoded["carrier"], "pcb");
        assert_eq!(encoded["plateMode"], "plateless");
        assert_eq!(encoded["closure"]["kind"], "magnets");
        assert_eq!(
            serde_json::from_value::<EnclosureArchitecture>(encoded).unwrap(),
            architecture
        );
        architecture.validate().unwrap();
    }

    #[test]
    fn flex_slots_round_trip() {
        let slot = FlexSlotSpec {
            id: "flex-0".into(),
            start: Vec2 { x: 0.0, y: 0.0 },
            end: Vec2 { x: 10.0, y: 0.0 },
            width_mm: 0.762,
            end_radius_mm: 0.381,
        };
        let encoded = serde_json::to_value(&slot).unwrap();
        assert_eq!(
            serde_json::from_value::<FlexSlotSpec>(encoded).unwrap(),
            slot
        );
    }

    fn split_pair_configuration(board_id: &str) -> MechanicalConfiguration {
        serde_json::from_value(json!({
            "boardId": board_id,
            "method": "printed",
            "mount": "tray",
            "plateThickness": 1.5,
            "plateFoamThickness": 0.5,
            "pcbThickness": 1.6,
            "bottomFoamThickness": 0.5,
            "batteryHeight": 0.0,
            "bottomThickness": 2.0,
            "plateToPcb": 3.5,
            "wallThickness": 2.0,
            "clearance": 0.3,
            "profiles": [],
        }))
        .unwrap()
    }

    #[test]
    fn shared_enclosure_spec_keeps_split_pair_tray_parity() {
        let mut left = split_pair_configuration("left");
        left.tray_profile = Some(TrayProfile::LowProfile);
        left.tray_rim_height = Some(2.5);
        let shared = SharedEnclosureSpec::from_configuration(&left);
        assert_eq!(shared.tray_profile, Some(TrayProfile::LowProfile));
        assert_eq!(shared.tray_rim_height, Some(2.5));
        // Split-pair parity: the shared overlay carries both halves' tray rim
        // onto a half that never set them, while keeping that half's local fields.
        let mut right = split_pair_configuration("right");
        assert_eq!(right.tray_profile, None);
        shared.apply_to(&mut right);
        assert_eq!(right.board_id, "right");
        assert_eq!(right.tray_profile, Some(TrayProfile::LowProfile));
        assert_eq!(right.tray_rim_height, Some(2.5));
        // Pairs saved before tray construction was shared (`tray_shared`
        // absent) keep each member's stored tray values.
        let mut legacy = split_pair_configuration("legacy");
        legacy.tray_profile = Some(TrayProfile::Recessed);
        legacy.tray_rim_height = Some(6.0);
        let mut bare = SharedEnclosureSpec::from_configuration(&split_pair_configuration("bare"));
        bare.tray_profile = None;
        bare.tray_rim_height = None;
        bare.tray_shared = false;
        bare.apply_to(&mut legacy);
        assert_eq!(legacy.tray_profile, Some(TrayProfile::Recessed));
        assert_eq!(legacy.tray_rim_height, Some(6.0));
        // Once shared, clearing the tray values on one half clears the other.
        bare.tray_shared = true;
        bare.apply_to(&mut legacy);
        assert_eq!(legacy.tray_profile, None);
        assert_eq!(legacy.tray_rim_height, None);
        // JSON round-trip preserves the split-pair fields.
        let encoded = serde_json::to_value(&shared).unwrap();
        assert_eq!(encoded["trayProfile"], "low-profile");
        assert_eq!(encoded["trayRimHeight"], 2.5);
        assert_eq!(
            serde_json::from_value::<SharedEnclosureSpec>(encoded).unwrap(),
            shared
        );
    }

    #[test]
    fn magnetic_rails_closure_round_trips_and_defaults_format9_fields() {
        let minimal = json!({
            "kind": "magnetic-rails",
            "stripWidthMm": 3.0,
            "stripDepthMm": 2.1,
            "recessClearanceMm": 0.1,
            "stepHeightMm": 3.0,
            "radialClearanceMm": 0.2,
        });
        let parsed: CaseClosureSpec = serde_json::from_value(minimal).unwrap();
        assert_eq!(parsed, CaseClosureSpec::default_magnetic_rails());
        let encoded_default = serde_json::to_value(&parsed).unwrap();
        let default_obj = encoded_default.as_object().unwrap();
        assert!(!default_obj.contains_key("minWallMm"));
        assert!(!default_obj.contains_key("minSegmentLengthMm"));
        assert!(!default_obj.contains_key("profile"));

        let rounded_bar = CaseClosureSpec::MagneticRails {
            strip_width_mm: 3.0,
            strip_depth_mm: 2.1,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::Bar {
                end_cap: MagneticRailEndCap::Auto,
            },
        };
        let encoded_bar = serde_json::to_value(&rounded_bar).unwrap();
        assert!(!encoded_bar.as_object().unwrap().contains_key("profile"));

        let disc_array = CaseClosureSpec::MagneticRails {
            strip_width_mm: 3.0,
            strip_depth_mm: 2.1,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::DiscArray { spacing_mm: 6.0 },
        };
        let encoded = serde_json::to_value(&disc_array).unwrap();
        assert_eq!(encoded["kind"], "magnetic-rails");
        assert_eq!(encoded["profile"]["kind"], "disc-array");
        assert!(
            !encoded["profile"]
                .as_object()
                .unwrap()
                .contains_key("spacingMm")
        );
        assert_eq!(
            serde_json::from_value::<CaseClosureSpec>(encoded).unwrap(),
            disc_array
        );

        let custom_disc_array = CaseClosureSpec::MagneticRails {
            strip_width_mm: 3.0,
            strip_depth_mm: 2.1,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::DiscArray { spacing_mm: 7.5 },
        };
        let encoded_custom = serde_json::to_value(&custom_disc_array).unwrap();
        assert_eq!(encoded_custom["profile"]["spacingMm"], 7.5);
        assert_eq!(
            serde_json::from_value::<CaseClosureSpec>(encoded_custom).unwrap(),
            custom_disc_array
        );
    }

    #[test]
    fn closure_mount_architecture_partition_and_effective_mounts() {
        let magnets = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            }),
            two_piece: None,
        };
        let screws = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        };
        let rails = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::default_magnetic_rails()),
            two_piece: None,
        };

        for id in [
            "auto-closure/left-front",
            "mount-proposal-0",
            "case-mechanical-mount-1",
            "closure:outline-0:0",
        ] {
            assert!(!closure_mount_matches_architecture(Some(&magnets), id));
            assert!(closure_mount_matches_architecture(Some(&screws), id));
            assert!(closure_mount_matches_architecture(None, id));
            assert!(!closure_mount_matches_architecture(Some(&rails), id));
        }
        for id in ["magnet:outline-0:0", "magnet-0"] {
            assert!(closure_mount_matches_architecture(Some(&magnets), id));
            assert!(!closure_mount_matches_architecture(Some(&screws), id));
            assert!(!closure_mount_matches_architecture(None, id));
            assert!(!closure_mount_matches_architecture(Some(&rails), id));
        }

        let make_mount = |id: &str| Mount {
            id: id.into(),
            at: Vec2 { x: 1.0, y: 2.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        };
        let mut cfg = split_pair_configuration("board");
        cfg.architecture = Some(screws.clone());
        cfg.closure_mounts = None;
        assert_eq!(cfg.effective_closure_mounts(), None);

        cfg.closure_mounts = Some(Vec::new());
        assert_eq!(cfg.effective_closure_mounts(), Some(Vec::new()));

        cfg.closure_mounts = Some(vec![make_mount("magnet:outline-0:0")]);
        assert_eq!(cfg.effective_closure_mounts(), None);

        cfg.architecture = Some(magnets);
        cfg.closure_mounts = Some(vec![
            make_mount("auto-closure/left-front"),
            make_mount("magnet:outline-0:0"),
        ]);
        assert_eq!(
            cfg.effective_closure_mounts(),
            Some(vec![make_mount("magnet:outline-0:0")])
        );
    }

    fn gasket_case(
        style: GasketStyle,
        carrier: GasketCarrier,
        plate_mode: PlateMode,
        closure: Option<CaseClosureSpec>,
        compression: Option<GasketCompressionSpec>,
    ) -> EnclosureArchitecture {
        EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece: None,
        }
    }

    fn magnets_case(
        diameter_mm: f64,
        depth_mm: f64,
        step_height_mm: f64,
        radial_clearance_mm: f64,
        min_per_half: u32,
    ) -> CaseClosureSpec {
        CaseClosureSpec::Magnets {
            diameter_mm,
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            min_per_half,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rails_case(
        strip_width_mm: f64,
        strip_depth_mm: f64,
        recess_clearance_mm: f64,
        min_wall_mm: f64,
        min_segment_length_mm: f64,
        step_height_mm: f64,
        radial_clearance_mm: f64,
        profile: MagneticRailProfile,
    ) -> CaseClosureSpec {
        CaseClosureSpec::MagneticRails {
            strip_width_mm,
            strip_depth_mm,
            recess_clearance_mm,
            min_wall_mm,
            min_segment_length_mm,
            step_height_mm,
            radial_clearance_mm,
            profile,
        }
    }

    fn compression_case(
        free_thickness_mm: f64,
        preload_ratio: f64,
        max_compression_ratio: f64,
        travel: f64,
    ) -> GasketCompressionSpec {
        GasketCompressionSpec {
            free_thickness_mm,
            preload_ratio,
            downward_travel_mm: travel,
            upward_travel_mm: travel,
            tolerance_mm: 0.05,
            max_compression_ratio,
            lateral_clearance_mm: 0.5,
            hard_stop_clearance_mm: 0.4,
        }
    }

    #[test]
    fn gasket_validate_checks_axes_closure_and_compression_with_field_errors() {
        use GasketCarrier::{Pcb, Plate};
        use GasketStyle::{LeafSpring, ORing, PoronStrip, Tadpole};
        use PlateMode::{Plated, Plateless};
        let bar = MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Auto,
        };
        let valid_magnets = magnets_case(3.0, 2.1, 3.0, 0.15, 4);
        let valid_rails = rails_case(3.0, 2.1, 0.10, 1.0, 15.0, 3.0, 0.20, bar);
        let valid_snap = CaseClosureSpec::Snap {
            clip_width_mm: 6.0,
            undercut_mm: 0.6,
        };
        let valid_compression = compression_case(2.0, 0.15, 0.5, 0.25);
        let cases: Vec<(&str, EnclosureArchitecture, Option<&str>)> = vec![
            (
                "plate tadpole",
                gasket_case(Tadpole, Plate, Plated, None, None),
                None,
            ),
            (
                "pcb tadpole rejected",
                gasket_case(Tadpole, Pcb, Plated, None, None),
                Some("Tadpole"),
            ),
            (
                "pcb leaf-spring rejected",
                gasket_case(LeafSpring, Pcb, Plated, None, None),
                Some("LeafSpring"),
            ),
            (
                "plateless plate poron rejected",
                gasket_case(PoronStrip, Plate, Plateless, None, None),
                Some("Plateless"),
            ),
            (
                "plateless plate o-ring",
                gasket_case(ORing, Plate, Plateless, None, None),
                None,
            ),
            (
                "plateless pcb poron",
                gasket_case(PoronStrip, Pcb, Plateless, None, None),
                None,
            ),
            (
                "magnets",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(valid_magnets.clone()),
                    Some(valid_compression.clone()),
                ),
                None,
            ),
            (
                "magnet diameter",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(magnets_case(0.0, 2.1, 3.0, 0.15, 4)),
                    None,
                ),
                Some("diameter_mm"),
            ),
            (
                "magnet depth",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(magnets_case(3.0, f64::NAN, 3.0, 0.15, 4)),
                    None,
                ),
                Some("depth_mm"),
            ),
            (
                "magnet step",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(magnets_case(3.0, 2.1, -1.0, 0.15, 4)),
                    None,
                ),
                Some("step_height_mm"),
            ),
            (
                "magnet clearance",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(magnets_case(3.0, 2.1, 3.0, -0.1, 4)),
                    None,
                ),
                Some("radial_clearance_mm"),
            ),
            (
                "magnet count",
                gasket_case(
                    PoronStrip,
                    Pcb,
                    Plated,
                    Some(magnets_case(3.0, 2.1, 3.0, 0.15, 0)),
                    None,
                ),
                Some("min_per_half"),
            ),
            (
                "rails",
                gasket_case(PoronStrip, Plate, Plated, Some(valid_rails.clone()), None),
                None,
            ),
            (
                "rail strip width",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(0.0, 2.1, 0.10, 1.0, 15.0, 3.0, 0.20, bar)),
                    None,
                ),
                Some("strip_width_mm"),
            ),
            (
                "rail strip depth",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(
                        3.0,
                        f64::INFINITY,
                        0.10,
                        1.0,
                        15.0,
                        3.0,
                        0.20,
                        bar,
                    )),
                    None,
                ),
                Some("strip_depth_mm"),
            ),
            (
                "rail wall",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(3.0, 2.1, 0.10, 0.0, 15.0, 3.0, 0.20, bar)),
                    None,
                ),
                Some("min_wall_mm"),
            ),
            (
                "rail segment below channel",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(3.0, 2.1, 0.10, 1.0, 3.0, 3.0, 0.20, bar)),
                    None,
                ),
                Some("min_segment_length_mm"),
            ),
            (
                "rail step",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(3.0, 2.1, 0.10, 1.0, 15.0, 0.0, 0.20, bar)),
                    None,
                ),
                Some("step_height_mm"),
            ),
            (
                "rail recess",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(3.0, 2.1, -0.1, 1.0, 15.0, 3.0, 0.20, bar)),
                    None,
                ),
                Some("recess_clearance_mm"),
            ),
            (
                "rail radial",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(3.0, 2.1, 0.10, 1.0, 15.0, 3.0, f64::NAN, bar)),
                    None,
                ),
                Some("radial_clearance_mm"),
            ),
            (
                "rail disc pitch",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(
                        3.0,
                        2.1,
                        0.10,
                        1.0,
                        15.0,
                        3.0,
                        0.20,
                        MagneticRailProfile::DiscArray { spacing_mm: 3.0 },
                    )),
                    None,
                ),
                Some("spacing_mm"),
            ),
            (
                "rail disc pitch valid",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(rails_case(
                        3.0,
                        2.1,
                        0.10,
                        1.0,
                        15.0,
                        3.0,
                        0.20,
                        MagneticRailProfile::DiscArray { spacing_mm: 6.0 },
                    )),
                    None,
                ),
                None,
            ),
            (
                "snap",
                gasket_case(PoronStrip, Plate, Plated, Some(valid_snap.clone()), None),
                None,
            ),
            (
                "snap clip",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(CaseClosureSpec::Snap {
                        clip_width_mm: 0.0,
                        undercut_mm: 0.6,
                    }),
                    None,
                ),
                Some("clip_width_mm"),
            ),
            (
                "snap undercut",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    Some(CaseClosureSpec::Snap {
                        clip_width_mm: 6.0,
                        undercut_mm: f64::NAN,
                    }),
                    None,
                ),
                Some("undercut_mm"),
            ),
            (
                "compression",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(valid_compression.clone()),
                ),
                None,
            ),
            (
                "free thickness",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(0.0, 0.15, 0.5, 0.25)),
                ),
                Some("free_thickness_mm"),
            ),
            (
                "preload range",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(2.0, 0.5, 0.6, 0.25)),
                ),
                Some("preload_ratio"),
            ),
            (
                "preload negative",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(2.0, -0.1, 0.5, 0.25)),
                ),
                Some("preload_ratio"),
            ),
            (
                "max compression range",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(2.0, 0.15, 1.0, 0.25)),
                ),
                Some("max_compression_ratio"),
            ),
            (
                "max below preload",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(2.0, 0.3, 0.3, 0.25)),
                ),
                Some("max_compression_ratio"),
            ),
            (
                "travel",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(compression_case(2.0, 0.15, 0.5, -0.1)),
                ),
                Some("downward_travel_mm"),
            ),
            (
                "tolerance",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(GasketCompressionSpec {
                        tolerance_mm: f64::NAN,
                        ..valid_compression.clone()
                    }),
                ),
                Some("tolerance_mm"),
            ),
            (
                "lateral clearance",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(GasketCompressionSpec {
                        lateral_clearance_mm: -0.5,
                        ..valid_compression.clone()
                    }),
                ),
                Some("lateral_clearance_mm"),
            ),
            (
                "hard-stop clearance",
                gasket_case(
                    PoronStrip,
                    Plate,
                    Plated,
                    None,
                    Some(GasketCompressionSpec {
                        hard_stop_clearance_mm: -1.0,
                        ..valid_compression
                    }),
                ),
                Some("hard_stop_clearance_mm"),
            ),
        ];
        for (name, architecture, expected) in cases {
            match (architecture.validate(), expected) {
                (Ok(()), None) => {}
                (Err(message), Some(field)) => assert!(
                    message.contains(field),
                    "{name}: error {message:?} names {field}"
                ),
                (Ok(()), Some(field)) => panic!("{name}: expected {field} error, got Ok"),
                (Err(message), None) => panic!("{name}: expected Ok, got {message:?}"),
            }
        }
        CaseClosureSpec::default_magnetic_rails()
            .validate()
            .unwrap();
        GasketCompressionSpec::poron_default().validate().unwrap();
    }

    #[test]
    fn gasket_travel_step_height_and_compression_ratio_boundaries() {
        let travel = |downward_travel_mm| GasketCompressionSpec {
            downward_travel_mm,
            ..GasketCompressionSpec::poron_default()
        };
        for bad in [0.0, 0.04, f64::NAN] {
            let message = travel(bad).validate().unwrap_err();
            assert!(message.contains("downward_travel_mm"), "{bad}: {message}");
            assert!(message.contains("0.05"), "{bad}: {message}");
        }
        travel(MIN_GASKET_DOWNWARD_TRAVEL_MM).validate().unwrap();

        for closure in [
            |step| magnets_case(3.0, 2.1, step, 0.15, 4),
            |step| {
                rails_case(
                    3.0,
                    2.1,
                    0.10,
                    1.0,
                    15.0,
                    step,
                    0.20,
                    MagneticRailProfile::default(),
                )
            },
        ] {
            let message = closure(0.09).validate().unwrap_err();
            assert!(message.contains("step_height_mm"), "{message}");
            assert!(message.contains("0.1 mm"), "{message}");
            closure(MIN_CLOSURE_STEP_HEIGHT_MM).validate().unwrap();
        }

        let zero_ratio = GasketCompressionSpec {
            preload_ratio: 0.0,
            max_compression_ratio: 0.0,
            ..GasketCompressionSpec::poron_default()
        };
        let message = zero_ratio.validate().unwrap_err();
        assert!(
            message.contains("max_compression_ratio") && message.contains("(0, 1)"),
            "{message}"
        );
    }
}
