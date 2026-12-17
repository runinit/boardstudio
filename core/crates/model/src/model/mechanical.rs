use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(Default)]
pub enum PlateMethod {
    PcbFr4,
    #[default]
    Printed,
    Cnc,
    CutSheet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnknownObstacleReason {
    MissingGeometry,
    AmbiguousPurpose,
    UnverifiedAccess,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "camelCase")]
pub enum ObstaclePurpose {
    Stackable,
    #[default]
    Protected,
    Unknown(UnknownObstacleReason),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPartProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_geometry: Option<MechanicalProfileSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb_holes: Option<Vec<MechanicalPcbHole>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_volumes: Option<Vec<CaseOpening>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openings: Option<Vec<CaseOpening>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearances: Option<Vec<Vec<Vec2>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_thickness: Option<Vec2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_family: Option<MechanicalSwitchFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<SocketKind>,
    /// Universal mounting contact groups (Workstream A2). `None` preserves
    /// legacy behavior; Wave 1 declares generator groups and auto-groups
    /// imported footprints, with manual selection in the Parts editor (Wave 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket_layout: Option<SocketLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underside_purpose: Option<ObstaclePurpose>,
    pub definition_id: String,
    pub source: String,
    pub cutouts: Vec<Vec<Vec2>>,
    pub plate_to_pcb: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalGasketAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GasketPlacement>,
    pub id: String,
    pub region_id: String,
    pub outline_key: String,
    pub anchor: f64,
    pub unlinked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalGasketSupport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_error: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GasketPlacement>,
    pub id: String,
    pub region_id: String,
    pub outline_key: String,
    pub anchor: f64,
    pub at: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub length: f64,
    pub width: f64,
    pub z: f64,
    pub thickness: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror_axis: Option<f64>,
    pub unlinked: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagneticRailAnchor {
    pub id: String,
    pub region_id: String,
    pub outline_key: String,
    pub anchor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GasketPlacement>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlinked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub suppressed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedMagneticRail {
    pub id: String,
    pub region_id: String,
    pub outline_key: String,
    pub anchor: f64,
    pub at: Vec2,
    pub channel_center: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub length: f64,
    pub channel_width: f64,
    pub pocket_depth: f64,
    pub land_width: f64,
    pub lower_z_band: (f64, f64),
    pub upper_z_band: (f64, f64),
    pub profile: MagneticRailProfile,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disc_centers: Vec<Vec2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GasketPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_axis: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlinked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalGasketTrack {
    pub region_id: String,
    pub start: Vec2,
    pub end: Vec2,
    pub start_anchor: f64,
    pub end_anchor: f64,
}

/// One eligible gasket closure site (screw land or magnet pocket centre) in
/// board XY, published by the gasket compiler from the exact candidate filter
/// it resolves saved closures against. Placement snaps closures onto these.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalClosureSite {
    pub region_id: String,
    pub center: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    /// Band within which the compiler matches a saved closure to this site.
    pub tolerance: ClosureSiteTolerance,
}

/// Saved-closure match band around a closure site, owned by the gasket
/// compiler and shared with live placement. Normal offsets are signed
/// (positive = outboard along the site normal).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosureSiteTolerance {
    pub inboard_mm: f64,
    pub outboard_mm: f64,
    pub along_mm: f64,
}

impl ClosureSiteTolerance {
    /// Screws stay at their authored position: only grid noise is accepted.
    pub const EXACT: Self = Self {
        inboard_mm: 1e-2,
        outboard_mm: 1e-2,
        along_mm: 0.51,
    };

    /// Signed normal and along-track offsets of `at` from a site frame.
    pub fn offsets(center: Vec2, normal: Vec2, tangent: Vec2, at: Vec2) -> (f64, f64) {
        let (dx, dy) = (at.x - center.x, at.y - center.y);
        (
            dx * normal.x + dy * normal.y,
            dx * tangent.x + dy * tangent.y,
        )
    }

    /// Distance outside the band; `0.0` when the offsets match.
    pub fn deficit(&self, normal: f64, along: f64) -> f64 {
        let normal_excess = if normal >= 0.0 {
            normal - self.outboard_mm
        } else {
            -normal - self.inboard_mm
        };
        normal_excess
            .max(0.0)
            .hypot((along.abs() - self.along_mm).max(0.0))
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalConfiguration {
    pub board_id: String,
    // --- Shared enclosure construction (mirrored identically in `SharedEnclosureSpec`) ---
    pub method: PlateMethod,
    /// The single authority for the enclosure construction style (ADR-0043).
    pub architecture: EnclosureArchitecture,
    #[serde(default, skip_serializing_if = "ModularAttachments::is_empty")]
    pub attachments: ModularAttachments,
    #[serde(default, skip_serializing_if = "ExteriorProfileSpec::is_default")]
    pub exterior_profile: ExteriorProfileSpec,
    pub plate_thickness: f64,
    pub plate_foam_thickness: f64,
    pub bottom_foam_thickness: f64,
    pub bottom_thickness: f64,
    pub plate_to_pcb: f64,
    pub wall_thickness: f64,
    pub clearance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_allowance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_processes: Option<Vec<MechanicalPartProcess>>,

    // --- Board-local fields ---
    pub pcb_thickness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<MechanicalBattery>,
    pub mounts: Vec<Mount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_mounts: Option<Vec<ClosureMount>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_closure_mount_ids: Option<Vec<String>>,
    /// Board-local gasket support anchors; shared pad sizing lives in
    /// `EnclosureArchitecture::Gasket::pad`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gasket_supports: Vec<MechanicalGasketAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnetic_rails: Option<Vec<MagneticRailAnchor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openings: Option<Vec<MechanicalOpening>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_auto_ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilizers: Option<Vec<MechanicalStabilizerOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<Vec<MechanicalHardwareSpecification>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical_fits: Option<Vec<MechanicalCriticalFit>>,
    pub profiles: Vec<MechanicalPartProfile>,
    /// Monotonic reservation for authored opening identities.
    ///
    /// Zero means nothing has been reserved yet: the first allocation normalizes to
    /// the highest identity the configuration already carries, so a legacy document
    /// keeps its geometry. Once reserved, an identity is never handed out again, so a
    /// queued intent naming a removed opening can never reach a later addition.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_opening_identity: u64,
    /// Monotonic reservations for identities that have no per-entity counter.
    ///
    /// Zero means nothing has been reserved yet: the first allocation normalizes to the
    /// highest identity the configuration already carries. Once reserved, a removed
    /// identity is never handed out again within the document session. Absence needs no
    /// format migration: it is the same unset state as zero, and a successful Open starts
    /// a new session that seeds these counters from the live identities it receives.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_critical_fit_identity: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_hardware_identity: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_mount_identity: u64,
}

// Field-wise clone identical to the former derive, kept out of line for the
// same reason as ProjectDoc: configurations are cloned in every core crate.
impl Clone for MechanicalConfiguration {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            board_id: self.board_id.clone(),
            method: self.method.clone(),
            architecture: self.architecture.clone(),
            attachments: self.attachments.clone(),
            exterior_profile: self.exterior_profile.clone(),
            plate_thickness: self.plate_thickness,
            plate_foam_thickness: self.plate_foam_thickness,
            bottom_foam_thickness: self.bottom_foam_thickness,
            bottom_thickness: self.bottom_thickness,
            plate_to_pcb: self.plate_to_pcb,
            wall_thickness: self.wall_thickness,
            clearance: self.clearance,
            opening_allowance: self.opening_allowance,
            part_processes: self.part_processes.clone(),
            pcb_thickness: self.pcb_thickness,
            battery: self.battery.clone(),
            mounts: self.mounts.clone(),
            closure_mounts: self.closure_mounts.clone(),
            pinned_closure_mount_ids: self.pinned_closure_mount_ids.clone(),
            gasket_supports: self.gasket_supports.clone(),
            magnetic_rails: self.magnetic_rails.clone(),
            openings: self.openings.clone(),
            disabled_auto_ports: self.disabled_auto_ports.clone(),
            stabilizers: self.stabilizers.clone(),
            hardware: self.hardware.clone(),
            critical_fits: self.critical_fits.clone(),
            profiles: self.profiles.clone(),
            next_opening_identity: self.next_opening_identity,
            next_critical_fit_identity: self.next_critical_fit_identity,
            next_hardware_identity: self.next_hardware_identity,
            next_mount_identity: self.next_mount_identity,
        }
    }
}

impl MechanicalConfiguration {
    /// Derived battery height; there is no separately stored height to drift from
    /// `battery.size.z`.
    pub fn battery_height(&self) -> f64 {
        self.battery.as_ref().map_or(0.0, |battery| battery.size.z)
    }

    /// Saved `closure_mounts` entries of the kind the active architecture consumes.
    pub fn active_closure_mounts(&self) -> impl Iterator<Item = &ClosureMount> {
        self.closure_mounts_for(&self.architecture)
    }

    fn closure_mounts_for(
        &self,
        architecture: &EnclosureArchitecture,
    ) -> impl Iterator<Item = &ClosureMount> {
        let expected = architecture.expected_closure_mount_kind();
        self.closure_mounts
            .iter()
            .flatten()
            .filter(move |entry| expected == Some(entry.kind))
    }

    /// Authored `closure_mounts` filtered for `architecture`.
    /// Returns `None` when unauthored or when all saved entries belong to a different closure kind,
    /// while preserving an explicitly authored empty list (`Some(vec![])`).
    pub fn effective_closure_mounts_for(
        &self,
        architecture: &EnclosureArchitecture,
    ) -> Option<Vec<ClosureMount>> {
        let mounts = self.closure_mounts.as_ref()?;
        let active: Vec<_> = self.closure_mounts_for(architecture).cloned().collect();
        (mounts.is_empty() || !active.is_empty()).then_some(active)
    }

    /// Authored `closure_mounts` filtered for this configuration's active architecture.
    pub fn effective_closure_mounts(&self) -> Option<Vec<ClosureMount>> {
        self.effective_closure_mounts_for(&self.architecture)
    }

    /// Whether `closure_mounts` has been authored for `architecture` (preserving
    /// an explicitly authored empty list `Some(vec![])`), without cloning entries.
    pub fn has_authored_closure_mounts_for(&self, architecture: &EnclosureArchitecture) -> bool {
        self.closure_mounts.as_ref().is_some_and(Vec::is_empty)
            || self.closure_mounts_for(architecture).next().is_some()
    }

    /// Whether `closure_mounts` has been authored for this configuration's active architecture.
    pub fn has_authored_closure_mounts(&self) -> bool {
        self.has_authored_closure_mounts_for(&self.architecture)
    }
}

/// Serde helper: omit an unset identity reservation so existing documents keep their shape.
pub(crate) fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalStackLayer {
    pub id: String,
    pub z: f64,
    pub thickness: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveKeepoutKind {
    SwitchCutout,
    SwitchPin,
    SwitchHousing,
    HotswapSocket,
    Stabilizer,
    Component,
    Module,
    BatteryAndCable,
    PortCorridor,
    CaseOpening,
    KeycapEnvelope,
    Mount,
    GasketSupport,
    MagneticRail,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveKeepout {
    pub owner: String,
    pub kind: LiveKeepoutKind,
    pub purpose: ObstaclePurpose,
    pub points: Vec<Vec2>,
    pub bounds: (Vec2, Vec2),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<(Vec2, f64)>,
    pub z_range: (f64, f64),
    pub courtyard_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlopedPlaneSpec {
    pub origin: Vec3,
    pub normal: Vec3,
    pub floor_offset_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStackDatums {
    pub pcb_bottom: f64,
    pub plate_bottom: f64,
    pub suspension_top: f64,
    pub stack_range: (f64, f64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_z_band: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_driver_radius: Option<f64>,
    pub clearance: f64,
    pub minimum_wall: f64,
    pub settings_tolerance: f64,
    pub travel_down: f64,
    pub travel_up: f64,
    pub travel_tolerance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGasketTower {
    pub inner: f64,
    pub width: f64,
    pub extra_length: f64,
    pub z_band: (f64, f64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGasketContext {
    pub style: GasketStyle,
    pub pad_inner: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_z_band: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tadpole_stem: Option<((f64, f64), ExplosionGroup)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tower: Option<LiveGasketTower>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMagneticShell {
    pub floor: f64,
    pub seam: f64,
    pub roof: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_interior: Vec<Contour>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_cutouts: Vec<Vec<Vec2>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gasket_grooves: Vec<CaseOpening>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnet_pocket_radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_pocket: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_pocket: Option<(f64, f64)>,
    pub lower_bar_rounded: bool,
    pub upper_bar_rounded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveBatteryFitContext {
    /// Wedge gain uses the frame before bezel expansion. Sculpting uses the finished shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_bounds: Option<(Vec2, Vec2)>,
    pub nominal_floor_z: f64,
    pub occupied_floor_z: f64,
    pub min_pocket_floor_mm: f64,
    pub accepted_enclosure_height_mm: f64,
    pub accepted_floor_z: f64,
    pub accepted_bottom_z: f64,
    pub accepted_top_z: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_board_contours: Option<Vec<Contour>>,
    /// Exact PCB and component/module Z bands (excluding the battery) used by Sandwich layer checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occupied_bands: Vec<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePlacementContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_fit: Option<LiveBatteryFitContext>,
    pub effective_board_contours: Vec<Contour>,
    pub outer_shell_contours: Vec<Contour>,
    /// Structural bottom-skeleton perimeter (mounts, lands, battery boundary).
    /// Preserved directly from the compiler's structural outer (never a lossy
    /// inset of the shroud); empty on bare fixtures falls back to `outer`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structural_shell_contours: Vec<Contour>,
    pub keepouts: Vec<LiveKeepout>,
    pub datums: LiveStackDatums,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_spec: Option<CaseClosureSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket: Option<LiveGasketContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnetic_shell: Option<LiveMagneticShell>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_underside_plane: Option<SlopedPlaneSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalAssembly {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enclosure_height_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enclosure_z_span: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finding_markers: Vec<FindingMarker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ResolvedModule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generated_materials: Vec<MechanicalMaterialSpecification>,
    pub gasket_supports: Vec<MechanicalGasketSupport>,
    pub gasket_tracks: Vec<MechanicalGasketTrack>,
    /// Runtime-only eligible gasket closure sites; never persisted in `ProjectDoc`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closure_sites: Vec<MechanicalClosureSite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
    pub generated_hardware: Vec<MechanicalHardwareSpecification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb_reference: Option<CaseIR>,
    /// Suggested closure mounts, typed with their kind and owning gasket region.
    pub suggested_mounts: Vec<ClosureMount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_suspension_mounts: Vec<Mount>,
    pub nominal_plate_contours: Vec<Contour>,
    pub revision: u64,
    pub plate_contours: Vec<Contour>,
    pub case: CaseAssemblyIR,
    pub stack: Vec<MechanicalStackLayer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub part_descriptors: Vec<PartDescriptor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dfm_quick_fixes: Vec<DfmQuickFix>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pcb_mount_requirements: Vec<PcbMountRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<MechanicalBattery>,
    /// Runtime 3D pose of the battery cell when sloped parallel to the case underside;
    /// `None` for flat/horizontal battery placements. Never persisted in `ProjectDoc`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_pose: Option<Pose3>,
    pub diagnostics: Vec<Finding>,
    pub generation_blocked: bool,
    /// Runtime-only live-preview context emitted by the mechanical compiler;
    /// never stored in `ProjectDoc`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_placement: Option<LivePlacementContext>,
}

impl MechanicalAssembly {
    pub const UNSAVED_PCB_HOLES: &str = "mechanical:closures:unsaved-pcb-holes";

    pub fn closure_holes_blocking_fabrication(&self) -> bool {
        self.diagnostics.iter().any(|finding| {
            finding.id == Self::UNSAVED_PCB_HOLES
                || finding
                    .id
                    .strip_prefix(Self::UNSAVED_PCB_HOLES)
                    .is_some_and(|suffix| suffix.starts_with(':'))
        })
    }
}

/// Battery placement mode (Workstream A3/E).
///
/// `Manual` preserves legacy free placement via `MechanicalBattery::at`.
/// `UnderController` tucks the cell into the XY corridor between a socketed
/// MCU's rows, checking underside height and lead clearance without deepening
/// the bottom case for above-PCB conflicts (Wave 2 geometry).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum BatteryPlacement {
    /// Manually placed (or auto-placed) at `MechanicalBattery::at`.
    #[default]
    Manual,
    /// Placed under the named controller part's socket corridor.
    UnderController { part_id: String },
}

impl BatteryPlacement {
    pub fn validate_target(&self, document: &ProjectDoc) -> Result<(), String> {
        self.validate()?;
        if let Self::UnderController { part_id } = self
            && !document.parts.iter().any(|part| part.id == *part_id)
        {
            return Err(format!(
                "Under-controller battery references missing part {part_id:?}."
            ));
        }
        Ok(())
    }

    pub fn is_manual(&self) -> bool {
        matches!(self, Self::Manual)
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Self::UnderController { part_id } = self
            && part_id.trim().is_empty()
        {
            return Err("Under-controller battery placement must name a part id.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalBattery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_width: Option<f64>,
    pub size: Vec3,
    pub at: Vec2,
    pub cable_exit: Vec2,
    /// Yaw of the cell in its own frame, in degrees.
    #[serde(default, skip_serializing_if = "crate::model::components::is_zero_f64")]
    pub angle_deg: f64,
    /// Whether solid wedged cases carve a pocket below the flat floor so the
    /// cell tucks into the typing-angle wedge rather than deepening the whole
    /// case. Defaults to `true` (and is omitted in JSON when `true`).
    #[serde(
        default = "crate::model::components::default_true",
        skip_serializing_if = "crate::model::components::is_true"
    )]
    pub recess_in_wedge: bool,
    /// Whether solid wedged/tented cases tilt the battery pocket floor and cell
    /// parallel to the sloped underside plane instead of cutting a horizontal pocket.
    #[serde(default, skip_serializing_if = "crate::model::components::is_false")]
    pub follow_underside: bool,
    /// Whether solid flat-bottomed cases carve a local interior pocket downward
    /// into spare bottom floor thickness (down to the process's recommended
    /// pocket floor) while keeping the outer bottom flat. Opt-in (`false` by
    /// default and omitted in JSON when `false`).
    #[serde(default, skip_serializing_if = "crate::model::components::is_false")]
    pub recess_in_floor: bool,
    /// The [`BATTERY_PRESETS`](crate::model::BATTERY_PRESETS) id this size came
    /// from; `None` is a custom size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Placement mode (`Manual` by default, omitted in JSON when manual).
    /// Wave 0 persists and validates; corridor fit lands in Wave 2.
    #[serde(default, skip_serializing_if = "BatteryPlacement::is_manual")]
    pub placement: BatteryPlacement,
}

/// Wraps a battery yaw into the canonical `(-180, 180]` degree interval.
///
/// Non-finite inputs are returned unchanged so callers can validate them
/// explicitly instead of receiving a misleading wrapped value.
pub fn normalize_battery_angle_deg(angle_deg: f64) -> f64 {
    if !angle_deg.is_finite() {
        return angle_deg;
    }
    let mut wrapped = ((angle_deg + 180.0).rem_euclid(360.0)) - 180.0;
    // The half-open interval excludes -180, so map it onto the equivalent +180.
    if (wrapped + 180.0).abs() <= 1e-9 {
        wrapped = 180.0;
    }
    // Canonicalize both signed zeros and values inside the tolerance of zero.
    if wrapped.abs() <= 1e-9 {
        return 0.0;
    }
    if (wrapped - 180.0).abs() <= 1e-9 {
        return 180.0;
    }
    wrapped
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalBuiltinProfile {
    MxSwitch,
    ChocV1Switch,
    ChocV2Switch,
    GateronLowProfileSwitch,
    MxStab2u,
    MxStab625u,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalSwitchFamily {
    Mx,
    ChocV1,
    ChocV2,
    GateronLowProfile,
}

impl MechanicalSwitchFamily {
    pub fn builtin_profile(self) -> MechanicalBuiltinProfile {
        match self {
            Self::Mx => MechanicalBuiltinProfile::MxSwitch,
            Self::ChocV1 => MechanicalBuiltinProfile::ChocV1Switch,
            Self::ChocV2 => MechanicalBuiltinProfile::ChocV2Switch,
            Self::GateronLowProfile => MechanicalBuiltinProfile::GateronLowProfileSwitch,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ManufacturingProcessProfile {
    Jlc3dpFdm,
    Jlc3dpSla,
    Jlc3dpMjfSls,
    JlcCncMetal,
    JlcCncPlastic,
    JlcPcbFr4,
}

impl ManufacturingProcessProfile {
    /// Resolves known material names and process names without guessing a profile
    /// for unsupported method/material combinations.
    pub fn from_material(method: &PlateMethod, material: &str) -> Option<Self> {
        let material = material.trim().to_ascii_lowercase();
        match (method, material.as_str()) {
            (PlateMethod::Printed, "fdm" | "pla" | "abs" | "petg" | "asa" | "tpu") => {
                Some(Self::Jlc3dpFdm)
            }
            (PlateMethod::Printed, "sla" | "resin" | "sla resin") => Some(Self::Jlc3dpSla),
            (PlateMethod::Printed, "mjf" | "sls" | "nylon" | "pa12" | "pa11") => {
                Some(Self::Jlc3dpMjfSls)
            }
            (
                PlateMethod::Cnc,
                "aluminium" | "aluminum" | "steel" | "stainless steel" | "brass" | "copper"
                | "titanium",
            ) => Some(Self::JlcCncMetal),
            (
                PlateMethod::Cnc,
                "acrylic" | "pmma" | "abs" | "pom" | "delrin" | "nylon" | "pc" | "peek",
            ) => Some(Self::JlcCncPlastic),
            (PlateMethod::PcbFr4, "fr-4" | "fr4") => Some(Self::JlcPcbFr4),
            _ => None,
        }
    }

    pub const ALL: [Self; 6] = [
        Self::Jlc3dpFdm,
        Self::Jlc3dpSla,
        Self::Jlc3dpMjfSls,
        Self::JlcCncMetal,
        Self::JlcCncPlastic,
        Self::JlcPcbFr4,
    ];

    pub fn material_options(self) -> &'static [&'static str] {
        match self {
            Self::Jlc3dpFdm => &["PLA", "ABS", "PETG", "ASA", "TPU"],
            Self::Jlc3dpSla => &["Resin"],
            Self::Jlc3dpMjfSls => &["PA12", "PA11"],
            Self::JlcCncMetal => &[
                "Aluminium",
                "Steel",
                "Stainless steel",
                "Brass",
                "Copper",
                "Titanium",
            ],
            Self::JlcCncPlastic => &["Acrylic", "ABS", "POM", "Nylon", "PC", "PEEK"],
            Self::JlcPcbFr4 => &["FR-4"],
        }
    }

    pub fn method(self) -> PlateMethod {
        match self {
            Self::Jlc3dpFdm | Self::Jlc3dpSla | Self::Jlc3dpMjfSls => PlateMethod::Printed,
            Self::JlcCncMetal | Self::JlcCncPlastic => PlateMethod::Cnc,
            Self::JlcPcbFr4 => PlateMethod::PcbFr4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPartProcess {
    pub part_id: String,
    pub method: PlateMethod,
    pub material: String,
    /// Explicit override thickness; `None` inherits from the stack scalar or the
    /// resolved envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    pub constraints_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ManufacturingProcessProfile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalStabilizerKind {
    None,
    PcbMount,
    PlateMount,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalStabilizerOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<MechanicalPartProfile>,
    pub part_id: String,
    pub kind: MechanicalStabilizerKind,
    pub units: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
}

/// An authored mechanical opening with stable identity for edit targeting.
///
/// Only `MechanicalConfiguration.openings` uses this identified shape; profile and
/// derived geometry keeps plain [`CaseOpening`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalOpening {
    pub id: String,
    pub vertices: Vec<MechanicalOpeningVertex>,
    pub z: f64,
    pub height: f64,
    /// Monotonic reservation for this opening's authored vertex identities, with the
    /// same zero-means-unset rule as [`MechanicalConfiguration::next_opening_identity`].
    /// The address is the opening id together with the vertex id, so a removed vertex
    /// identity is never reused within its opening.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_vertex_identity: u64,
}

impl MechanicalOpening {
    /// The authored outline in authoring order.
    pub fn points(&self) -> Vec<Vec2> {
        self.vertices.iter().map(|vertex| vertex.point).collect()
    }

    /// The plain derived shape, for the existing cavity and clearance projection.
    pub fn as_case_opening(&self) -> CaseOpening {
        CaseOpening {
            points: self.points(),
            z: self.z,
            height: self.height,
        }
    }
}

impl From<&MechanicalOpening> for CaseOpening {
    fn from(opening: &MechanicalOpening) -> Self {
        opening.as_case_opening()
    }
}

/// One editable vertex of an authored mechanical opening, addressed by ID rather
/// than by its position in the outline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalOpeningVertex {
    pub id: String,
    pub point: Vec2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalProfileSource {
    pub text: String,
    pub sha256: String,
    pub mappings: Vec<MechanicalPurposeMapping>,
    pub source_ids: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalPcbHole {
    pub source_id: String,
    pub at: Vec2,
    pub diameter: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MechanicalBottomStyle {
    #[default]
    Shell,
    Sheet,
}

/// Manufacturing callout metadata; thread geometry is not modeled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalHardwareSpecification {
    pub id: String,
    pub part_id: String,
    pub feature_id: String,
    pub designation: String,
    pub thread: String,
    pub length: f64,
    pub quantity: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<String>,
}

/// A dimension between two document-space XY points, in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalCriticalFit {
    pub id: String,
    pub part_id: String,
    pub label: String,
    pub from: Vec2,
    pub to: Vec2,
    pub tolerance: String,
}

/// Complete custom geometry. Catalog provenance and process approval are separate from geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InternalClosureHardware {
    pub drive: ScrewDrive,
    pub installation: InsertInstallation,
    pub thread_diameter: f64,
    pub pitch: f64,
    pub insert_length: f64,
    pub thread_start: f64,
    pub tip_allowance: f64,
    pub seat_lead_depth: f64,
    pub seat_lead_diameter: f64,
    pub bearing_thickness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_length: Option<f64>,
    pub length_datum: ScrewLengthDatum,
    pub head_profile: ScrewHeadProfile,
    pub id: String,
    pub thread: String,
    pub screw_lengths: Vec<f64>,
    pub head_diameter: f64,
    pub head_height: f64,
    pub hole_diameter: f64,
    pub insert_diameter: f64,
    pub seat_diameter: f64,
    pub seat_depth: f64,
    pub engagement: f64,
    pub bottoming_clearance: f64,
    pub roof: f64,
    pub surround: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosureInsertPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub thread_diameter: f64,
    pub pitch: f64,
    pub insert_length: f64,
    pub insert_diameter: f64,
}

/// Supported heat-set insert presets for screw closures.
pub const CLOSURE_INSERT_PRESETS: [ClosureInsertPreset; 6] = [
    ClosureInsertPreset {
        id: "m2-3",
        label: "M2 × L3 × OD3.2",
        thread_diameter: 2.0,
        pitch: 0.4,
        insert_length: 3.0,
        insert_diameter: 3.2,
    },
    ClosureInsertPreset {
        id: "m2-4",
        label: "M2 × L4 × OD3.2",
        thread_diameter: 2.0,
        pitch: 0.4,
        insert_length: 4.0,
        insert_diameter: 3.2,
    },
    ClosureInsertPreset {
        id: "m2.5-3",
        label: "M2.5 × L3 × OD3.5",
        thread_diameter: 2.5,
        pitch: 0.45,
        insert_length: 3.0,
        insert_diameter: 3.5,
    },
    ClosureInsertPreset {
        id: "m2.5-4",
        label: "M2.5 × L4 × OD3.5",
        thread_diameter: 2.5,
        pitch: 0.45,
        insert_length: 4.0,
        insert_diameter: 3.5,
    },
    ClosureInsertPreset {
        id: "m2.5-5",
        label: "M2.5 × L5 × OD3.5",
        thread_diameter: 2.5,
        pitch: 0.45,
        insert_length: 5.0,
        insert_diameter: 3.5,
    },
    ClosureInsertPreset {
        id: "m3-3",
        label: "M3 × L3 × OD4.2",
        thread_diameter: 3.0,
        pitch: 0.5,
        insert_length: 3.0,
        insert_diameter: 4.2,
    },
];

pub fn closure_insert_preset(id: &str) -> Option<&'static ClosureInsertPreset> {
    CLOSURE_INSERT_PRESETS.iter().find(|preset| preset.id == id)
}

impl InternalClosureHardware {
    /// The curated M2 × L3 heat-set screw closure default.
    pub fn default_m2() -> Self {
        Self {
            id: "custom-m2".into(),
            thread: "M2 × 0.4".into(),
            screw_lengths: vec![8.0, 10.0, 12.0, 14.0, 15.0, 16.0],
            thread_diameter: 2.0,
            pitch: 0.4,
            drive: ScrewDrive::Hex,
            installation: InsertInstallation::HeatSet,
            length_datum: ScrewLengthDatum::UnderHead,
            head_profile: ScrewHeadProfile::Flat,
            fixed_length: None,
            head_diameter: 4.0,
            head_height: 1.0,
            hole_diameter: 2.2,
            insert_diameter: 3.2,
            insert_length: 3.0,
            seat_diameter: 2.8,
            seat_depth: 3.5,
            engagement: 2.5,
            thread_start: 0.2,
            tip_allowance: 0.1,
            bottoming_clearance: 0.5,
            roof: 1.5,
            surround: 1.5,
            seat_lead_depth: 0.25,
            seat_lead_diameter: 3.0,
            bearing_thickness: 1.5,
        }
    }

    /// Resizes the insert, seat, and screw head to the named insert preset,
    /// clamping the thread start and lead-in so the hardware stays valid.
    pub fn with_insert_preset(&self, id: &str) -> Result<Self, String> {
        let preset = closure_insert_preset(id)
            .ok_or_else(|| "The selected insert preset is unavailable.".to_owned())?;
        let mut hardware = self.clone();
        hardware.id = format!("custom-{id}");
        hardware.thread = format!("M{} × {}", preset.thread_diameter, preset.pitch);
        hardware.thread_diameter = preset.thread_diameter;
        hardware.pitch = preset.pitch;
        hardware.insert_length = preset.insert_length;
        hardware.insert_diameter = preset.insert_diameter;
        hardware.seat_diameter = preset.insert_diameter - 0.4;
        hardware.seat_lead_diameter = preset.insert_diameter - 0.2;
        hardware.seat_depth = preset.insert_length + hardware.bottoming_clearance;
        // A shorter insert must not strand the thread start past the insert end
        // or the lead-in at/below the seat floor: clamp both so `engagement > 0`
        // and `seat_lead_depth < seat_depth` remain valid.
        if !hardware.thread_start.is_finite() || hardware.thread_start < 0.0 {
            hardware.thread_start = 0.0;
        }
        let max_thread_start = (preset.insert_length - 0.5).max(0.0);
        hardware.thread_start = hardware.thread_start.min(max_thread_start);
        hardware.engagement =
            (preset.insert_length - 0.5).min(preset.insert_length - hardware.thread_start);
        if !hardware.seat_lead_depth.is_finite() || hardware.seat_lead_depth <= 0.0 {
            hardware.seat_lead_depth = 0.25;
        }
        let max_lead_depth = (hardware.seat_depth - 0.05).max(0.05);
        hardware.seat_lead_depth = hardware.seat_lead_depth.min(max_lead_depth);
        hardware.hole_diameter = preset.thread_diameter + 0.2;
        hardware.head_diameter = preset.thread_diameter * 2.0;
        hardware.head_height = preset.thread_diameter / 2.0;
        Ok(hardware)
    }

    /// Process-independent geometry rules shared by the editor and the compiler.
    pub fn validate(&self) -> Result<(), String> {
        for (value, label) in [
            (self.head_diameter, "Closure hardware head_diameter"),
            (self.head_height, "Closure hardware head_height"),
            (self.hole_diameter, "Closure hardware hole_diameter"),
            (self.insert_diameter, "Closure hardware insert_diameter"),
            (self.seat_diameter, "Closure hardware seat_diameter"),
            (self.seat_depth, "Closure hardware seat_depth"),
            (self.engagement, "Closure hardware engagement"),
            (
                self.bottoming_clearance,
                "Closure hardware bottoming_clearance",
            ),
            (self.roof, "Closure hardware roof"),
            (self.surround, "Closure hardware surround"),
            (self.thread_diameter, "Closure hardware thread_diameter"),
            (self.pitch, "Closure hardware pitch"),
            (self.insert_length, "Closure hardware insert_length"),
            (self.seat_lead_depth, "Closure hardware seat_lead_depth"),
            (
                self.seat_lead_diameter,
                "Closure hardware seat_lead_diameter",
            ),
            (self.bearing_thickness, "Closure hardware bearing_thickness"),
        ] {
            require_finite_positive(value, label)?;
        }
        require_finite_nonnegative(self.thread_start, "Closure hardware thread_start")?;
        require_finite_nonnegative(self.tip_allowance, "Closure hardware tip_allowance")?;
        if self.screw_lengths.is_empty() {
            return Err(
                "Closure hardware screw_lengths must list at least one screw length.".into(),
            );
        }
        if let Some(bad) = self
            .screw_lengths
            .iter()
            .find(|v| !v.is_finite() || **v <= 0.)
        {
            return Err(format!(
                "Closure hardware screw_lengths ({bad}) must be finite and positive."
            ));
        }
        if self.id.is_empty() {
            return Err("Closure hardware id must not be empty.".into());
        }
        if self.thread.trim().is_empty() {
            return Err("Closure hardware thread designation must not be empty.".into());
        }
        if self.hole_diameter <= self.thread_diameter {
            return Err(format!(
                "Closure hole_diameter ({:.2} mm) must exceed thread_diameter ({:.2} mm) so the screw shank clears the lid.",
                self.hole_diameter, self.thread_diameter
            ));
        }
        if self.installation == InsertInstallation::Tapped && self.pitch >= self.thread_diameter {
            return Err(format!(
                "Tapped closure pitch ({:.2} mm) must be smaller than thread_diameter ({:.2} mm).",
                self.pitch, self.thread_diameter
            ));
        }
        if self.thread_start + self.engagement > self.insert_length {
            return Err(format!(
                "Closure thread_start ({:.2} mm) + engagement ({:.2} mm) exceeds insert_length ({:.2} mm).",
                self.thread_start, self.engagement, self.insert_length
            ));
        }
        if self.seat_depth < self.insert_length + self.bottoming_clearance {
            return Err(format!(
                "Closure seat_depth ({:.2} mm) must be at least insert_length ({:.2} mm) + bottoming_clearance ({:.2} mm).",
                self.seat_depth, self.insert_length, self.bottoming_clearance
            ));
        }
        if self.seat_lead_depth >= self.seat_depth {
            return Err(format!(
                "Closure seat_lead_depth ({:.2} mm) must be smaller than seat_depth ({:.2} mm).",
                self.seat_lead_depth, self.seat_depth
            ));
        }
        if self.seat_lead_diameter <= self.seat_diameter {
            return Err(format!(
                "Closure seat_lead_diameter ({:.2} mm) must exceed seat_diameter ({:.2} mm) so the lead-in guides the insert.",
                self.seat_lead_diameter, self.seat_diameter
            ));
        }
        if self.seat_lead_diameter > self.insert_diameter {
            return Err(format!(
                "Closure seat_lead_diameter ({:.2} mm) must not exceed insert_diameter ({:.2} mm).",
                self.seat_lead_diameter, self.insert_diameter
            ));
        }
        if let Some(fixed) = self.fixed_length {
            if !fixed.is_finite() || fixed <= 0. {
                return Err(format!(
                    "Closure fixed_length ({fixed}) must be finite and positive."
                ));
            }
            if !self.screw_lengths.contains(&fixed) {
                return Err(format!(
                    "Closure fixed_length ({fixed:.1} mm) is not in screw_lengths ({:?}); choose a listed length or automatic length.",
                    self.screw_lengths
                ));
            }
        }
        if self.head_diameter <= self.hole_diameter {
            return Err(format!(
                "Closure head_diameter ({:.2} mm) must exceed hole_diameter ({:.2} mm) so the screw head bears on the lid.",
                self.head_diameter, self.hole_diameter
            ));
        }
        if self.seat_diameter >= self.insert_diameter {
            return Err(format!(
                "Closure seat_diameter ({:.2} mm) must be smaller than insert_diameter ({:.2} mm) so the seat grips the insert.",
                self.seat_diameter, self.insert_diameter
            ));
        }
        if self.engagement + self.bottoming_clearance > self.seat_depth {
            return Err(format!(
                "Closure engagement ({:.2} mm) + bottoming_clearance ({:.2} mm) exceeds seat_depth ({:.2} mm).",
                self.engagement, self.bottoming_clearance, self.seat_depth
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScrewLengthDatum {
    UnderHead,
    Overall,
    Unresolved,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScrewHeadProfile {
    Flat,
    Countersunk,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GasketPlacement {
    Generated,
    User,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScrewDrive {
    Hex,
    Torx,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InsertInstallation {
    HeatSet,
    Tapped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GasketFoamPreset {
    A2,
    A3,
    A4,
    B2,
    B3,
    B4,
    E2,
    E3,
    E4,
    F2,
    F3,
    F4,
    F5,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalMaterialSpecification {
    pub adhesive_thickness: f64,
    pub id: String,
    pub feature_id: String,
    pub quantity: u32,
    pub size: Vec3,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<GasketFoamPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycapResolution {
    pub revision: u64,
    pub specs: Vec<KeycapSpec>,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(tag = "kind", rename_all = "kebab-case"))]
pub enum KeycapBoardChange {
    Color {
        value: String,
    },
    LegendColor {
        value: String,
    },
    /// Cap and legend colours together, so a colorway swatch is one atomic undo step.
    #[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
    Colorway {
        color: String,
        legend_color: String,
    },
    Clearance {
        value: f64,
    },
}
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(tag = "kind", rename_all = "kebab-case"))]
pub enum KeycapMatrixChange {
    Profile { value: Option<KeycapProfile> },
    Mount { value: Option<KeycapMount> },
    FirstRow { value: u8 },
    WallThickness { value: f64 },
}
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(tag = "kind", rename_all = "kebab-case"))]
pub enum KeycapKeyChange {
    Profile { value: Option<KeycapProfile> },
    Mount { value: Option<KeycapMount> },
    Legend { value: Option<String> },
    Color { value: Option<String> },
    Row { value: Option<u8> },
    Units { value: Option<Vec2> },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_error_format_with_diagnostics_appends_messages() {
        let mut error = ArtifactError::new(ArtifactErrorCode::Validation, "Primary error.");
        assert_eq!(error.format_with_diagnostics(), "Primary error.");

        error.diagnostics.push(ArtifactDiagnostic {
            kind: ArtifactDiagnosticKind::ParseError,
            message: "First detail.".into(),
            target_id: None,
            source_start: None,
            source_end: None,
        });
        error.diagnostics.push(ArtifactDiagnostic {
            kind: ArtifactDiagnosticKind::ExportUnsupported,
            message: "Second detail.".into(),
            target_id: Some("part-1".into()),
            source_start: None,
            source_end: None,
        });
        assert_eq!(
            error.format_with_diagnostics(),
            "Primary error. First detail. Second detail."
        );
    }

    #[test]
    fn magnetic_rails_configuration_round_trips_and_defaults() {
        let base_json = serde_json::json!({
            "boardId": "board",
            "method": "printed",
            "architecture": { "kind": "tray", "profile": "recessed" },
            "plateThickness": 1.5,
            "plateFoamThickness": 0.0,
            "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0,
            "bottomThickness": 3.0,
            "plateToPcb": 3.5,
            "wallThickness": 2.0,
            "clearance": 0.4,
            "mounts": [],
            "profiles": []
        });
        let mut config: MechanicalConfiguration = serde_json::from_value(base_json).unwrap();
        assert!(config.magnetic_rails.is_none());
        let json = serde_json::to_string(&config).unwrap();
        assert!(!json.contains("magneticRails"));

        let anchor = MagneticRailAnchor {
            id: "rail:top:0".into(),
            region_id: "region:0".into(),
            outline_key: "outer:0".into(),
            anchor: 0.5,
            length: Some(30.0),
            placement: Some(GasketPlacement::User),
            unlinked: true,
            suppressed: false,
        };
        let default_anchor = MagneticRailAnchor {
            id: "rail:bottom:0".into(),
            region_id: "region:0".into(),
            outline_key: "outer:0".into(),
            anchor: 0.2,
            length: None,
            placement: None,
            unlinked: false,
            suppressed: false,
        };
        let default_anchor_json = serde_json::to_string(&default_anchor).unwrap();
        assert!(!default_anchor_json.contains("unlinked"));
        assert!(!default_anchor_json.contains("suppressed"));
        let decoded_default_anchor: MagneticRailAnchor =
            serde_json::from_str(&default_anchor_json).unwrap();
        assert_eq!(decoded_default_anchor, default_anchor);
        config.magnetic_rails = Some(vec![anchor.clone()]);
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("magneticRails"));
        assert!(!json.contains("pinnedClosureMountIds"));
        let decoded: MechanicalConfiguration = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.magnetic_rails, Some(vec![anchor.clone()]));
        assert_eq!(decoded.pinned_closure_mount_ids, None);

        config.pinned_closure_mount_ids = Some(vec!["closure:0".into()]);
        let pinned_json = serde_json::to_string(&config).unwrap();
        assert!(pinned_json.contains("pinnedClosureMountIds"));
        let decoded_pinned: MechanicalConfiguration = serde_json::from_str(&pinned_json).unwrap();
        assert_eq!(
            decoded_pinned.pinned_closure_mount_ids,
            Some(vec!["closure:0".into()])
        );

        let resolved = ResolvedMagneticRail {
            id: "rail:top:0".into(),
            region_id: "region:0".into(),
            outline_key: "outer:0".into(),
            anchor: 0.5,
            at: Vec2 { x: 60.0, y: 78.0 },
            channel_center: Vec2 { x: 60.0, y: 80.5 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            length: 30.0,
            channel_width: 3.2,
            pocket_depth: 2.1,
            land_width: 5.2,
            lower_z_band: (-0.4, 1.7),
            upper_z_band: (1.7, 3.8),
            profile: MagneticRailProfile::Bar {
                end_cap: MagneticRailEndCap::Auto,
            },
            disc_centers: Vec::new(),
            placement: Some(GasketPlacement::User),
            pair_id: Some("rail:top:0:mirror".into()),
            mirror_axis: Some(60.0),
            unlinked: true,
            fit_error: None,
        };
        let resolved_json = serde_json::to_string(&resolved).unwrap();
        let decoded_resolved: ResolvedMagneticRail = serde_json::from_str(&resolved_json).unwrap();
        assert_eq!(decoded_resolved, resolved);

        let kind = MechanicalFeatureKind::MagneticRail;
        let value = MechanicalFeatureValue::MagneticRail {
            rail: anchor.clone(),
        };
        assert_eq!(
            serde_json::from_str::<MechanicalFeatureKind>(&serde_json::to_string(&kind).unwrap())
                .unwrap(),
            kind
        );
        assert_eq!(
            serde_json::from_str::<MechanicalFeatureValue>(&serde_json::to_string(&value).unwrap())
                .unwrap(),
            value
        );

        let set_change = crate::mechanical::change::MechanicalChange::MagneticRail(
            crate::mechanical::change::MagneticRailChange::SetPlacement {
                rails: vec![anchor],
            },
        );
        let reset_change = crate::mechanical::change::MechanicalChange::MagneticRail(
            crate::mechanical::change::MagneticRailChange::Reset,
        );
        for change in [set_change, reset_change] {
            let wire = serde_json::to_string(&change).unwrap();
            let round: crate::mechanical::change::MechanicalChange =
                serde_json::from_str(&wire).unwrap();
            assert_eq!(round, change);
        }
    }

    #[test]
    fn legacy_battery_omits_placement_and_profile_omits_socket_layout() {
        // Wave 0 v10 gate: batteries without `placement` default to manual
        // and serialize without the key; profiles without `socketLayout`
        // default to `None`.
        let legacy = serde_json::json!({
            "size": {"x": 30.0, "y": 20.0, "z": 6.0},
            "at": {"x": 0.0, "y": 0.0},
            "cableExit": {"x": 0.0, "y": 0.0},
        });
        let battery: MechanicalBattery = serde_json::from_value(legacy).unwrap();
        assert!(battery.placement.is_manual());
        battery.placement.validate().unwrap();
        let wire = serde_json::to_value(&battery).unwrap();
        assert!(wire.get("placement").is_none());

        let mut under = battery.clone();
        under.placement = BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        };
        under.placement.validate().unwrap();
        assert!(
            under
                .placement
                .validate_target(&ProjectDoc::empty("doc", "No controller"))
                .is_err()
        );
        let wire = serde_json::to_value(&under).unwrap();
        assert_eq!(wire["placement"]["kind"], "under-controller");
        assert_eq!(
            serde_json::from_value::<MechanicalBattery>(wire).unwrap(),
            under
        );
        assert!(
            BatteryPlacement::UnderController {
                part_id: "  ".into()
            }
            .validate()
            .is_err()
        );

        let profile = MechanicalPartProfile {
            source_geometry: None,
            pcb_holes: None,
            clearance_volumes: None,
            openings: None,
            clearances: None,
            supported_thickness: None,
            switch_family: None,
            socket: None,
            socket_layout: None,
            underside_purpose: None,
            definition_id: "d".into(),
            source: "Parts library".into(),
            cutouts: vec![],
            plate_to_pcb: 0.0,
        };
        let wire = serde_json::to_value(&profile).unwrap();
        assert!(wire.get("socketLayout").is_none());
        assert_eq!(
            serde_json::from_value::<MechanicalPartProfile>(wire).unwrap(),
            profile
        );
    }
}
