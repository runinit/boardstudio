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

fn unset_mechanical_dimension() -> f64 {
    -1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalMount {
    Tray,
    Rigid,
    Gasket,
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
    pub definition_id: String,
    pub source: String,
    pub cutouts: Vec<Vec<Vec2>>,
    pub plate_to_pcb: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalGasketLayout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_size: Option<bool>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adhesive_thickness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_foam_thickness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<GasketFoamPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    pub length: f64,
    pub width: f64,
    pub thickness: f64,
    pub compression: f64,
    #[serde(default)]
    pub supports: Vec<MechanicalGasketAnchor>,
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
    #[serde(default)]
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
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalConfiguration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_gasket: Option<InternalGasketConfiguration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket_layout: Option<MechanicalGasketLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<Vec<MechanicalHardwareSpecification>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical_fits: Option<Vec<MechanicalCriticalFit>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_style: Option<MechanicalBottomStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub middle_frame: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_profile: Option<TrayProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_rim_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket_travel: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openings: Option<Vec<MechanicalOpening>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_auto_ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_allowance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilizers: Option<Vec<MechanicalStabilizerOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_processes: Option<Vec<MechanicalPartProcess>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gasket: Option<Gasket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure_mounts: Option<Vec<Mount>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_closure_mount_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnetic_rails: Option<Vec<MagneticRailAnchor>>,
    pub board_id: String,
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
    #[serde(default)]
    pub integrated_plate_frame: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<MechanicalBattery>,
    #[serde(default)]
    pub mounts: Vec<Mount>,
    pub method: PlateMethod,
    pub mount: MechanicalMount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<EnclosureArchitecture>,
    #[serde(default, skip_serializing_if = "ModularAttachments::is_empty")]
    pub attachments: ModularAttachments,
    #[serde(default, skip_serializing_if = "ExteriorProfileSpec::is_default")]
    pub exterior_profile: ExteriorProfileSpec,
    pub plate_thickness: f64,
    pub plate_foam_thickness: f64,
    pub pcb_thickness: f64,
    pub bottom_foam_thickness: f64,
    pub battery_height: f64,
    pub bottom_thickness: f64,
    pub plate_to_pcb: f64,
    pub wall_thickness: f64,
    pub clearance: f64,
    pub profiles: Vec<MechanicalPartProfile>,
}

// Field-wise clone identical to the former derive, kept out of line for the
// same reason as ProjectDoc: configurations are cloned in every core crate.
impl Clone for MechanicalConfiguration {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            internal_gasket: self.internal_gasket.clone(),
            gasket_layout: self.gasket_layout.clone(),
            hardware: self.hardware.clone(),
            critical_fits: self.critical_fits.clone(),
            bottom_style: self.bottom_style.clone(),
            middle_frame: self.middle_frame,
            tray_profile: self.tray_profile,
            tray_rim_height: self.tray_rim_height,
            gasket_travel: self.gasket_travel,
            openings: self.openings.clone(),
            disabled_auto_ports: self.disabled_auto_ports.clone(),
            opening_allowance: self.opening_allowance,
            stabilizers: self.stabilizers.clone(),
            part_processes: self.part_processes.clone(),
            gasket: self.gasket.clone(),
            closure_mounts: self.closure_mounts.clone(),
            pinned_closure_mount_ids: self.pinned_closure_mount_ids.clone(),
            magnetic_rails: self.magnetic_rails.clone(),
            board_id: self.board_id.clone(),
            next_opening_identity: self.next_opening_identity,
            next_critical_fit_identity: self.next_critical_fit_identity,
            next_hardware_identity: self.next_hardware_identity,
            next_mount_identity: self.next_mount_identity,
            integrated_plate_frame: self.integrated_plate_frame,
            battery: self.battery.clone(),
            mounts: self.mounts.clone(),
            method: self.method.clone(),
            mount: self.mount.clone(),
            architecture: self.architecture.clone(),
            attachments: self.attachments.clone(),
            exterior_profile: self.exterior_profile.clone(),
            plate_thickness: self.plate_thickness,
            plate_foam_thickness: self.plate_foam_thickness,
            pcb_thickness: self.pcb_thickness,
            bottom_foam_thickness: self.bottom_foam_thickness,
            battery_height: self.battery_height,
            bottom_thickness: self.bottom_thickness,
            plate_to_pcb: self.plate_to_pcb,
            wall_thickness: self.wall_thickness,
            clearance: self.clearance,
            profiles: self.profiles.clone(),
        }
    }
}

impl MechanicalConfiguration {
    /// Saved `closure_mounts` entries belonging to the active enclosure/closure architecture.
    pub fn active_closure_mounts(&self) -> impl Iterator<Item = &Mount> {
        self.closure_mounts.iter().flatten().filter(|mount| {
            closure_mount_matches_architecture(self.architecture.as_ref(), &mount.id)
        })
    }

    /// Authored `closure_mounts` filtered for `architecture`.
    /// Returns `None` when unauthored or when all saved entries belong to a different closure kind,
    /// while preserving an explicitly authored empty list (`Some(vec![])`).
    pub fn effective_closure_mounts_for(
        &self,
        architecture: Option<&EnclosureArchitecture>,
    ) -> Option<Vec<Mount>> {
        let mounts = self.closure_mounts.as_ref()?;
        if mounts.is_empty() {
            return Some(Vec::new());
        }
        let active: Vec<Mount> = mounts
            .iter()
            .filter(|mount| closure_mount_matches_architecture(architecture, &mount.id))
            .cloned()
            .collect();
        (!active.is_empty()).then_some(active)
    }

    /// Authored `closure_mounts` filtered for this configuration's active architecture.
    pub fn effective_closure_mounts(&self) -> Option<Vec<Mount>> {
        self.effective_closure_mounts_for(self.architecture.as_ref())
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalAssembly {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finding_markers: Vec<FindingMarker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ResolvedModule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generated_materials: Vec<MechanicalMaterialSpecification>,
    #[serde(default)]
    pub gasket_supports: Vec<MechanicalGasketSupport>,
    #[serde(default)]
    pub gasket_tracks: Vec<MechanicalGasketTrack>,
    /// Runtime-only eligible gasket closure sites; never persisted in `ProjectDoc`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closure_sites: Vec<MechanicalClosureSite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
    #[serde(default)]
    pub generated_hardware: Vec<MechanicalHardwareSpecification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcb_reference: Option<CaseIR>,
    pub suggested_mounts: Vec<Mount>,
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
    #[serde(default)]
    pub generation_blocked: bool,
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
    /// case. Defaults to `true` (and is omitted in v9 JSON when `true`).
    #[serde(
        default = "crate::model::components::default_true",
        skip_serializing_if = "crate::model::components::is_true"
    )]
    pub recess_in_wedge: bool,
    /// Whether solid wedged/tented cases tilt the battery pocket floor and cell
    /// parallel to the sloped underside plane instead of cutting a horizontal pocket.
    #[serde(default, skip_serializing_if = "crate::model::components::is_false")]
    pub follow_underside: bool,
    /// The [`BATTERY_PRESETS`](crate::model::BATTERY_PRESETS) id this size came
    /// from; `None` is a custom size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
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
    #[serde(default)]
    pub method: PlateMethod,
    #[serde(default)]
    pub material: String,
    #[serde(default = "unset_mechanical_dimension")]
    pub thickness: f64,
    #[serde(default)]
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MechanicalBottomStyle {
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

/// Opt-in construction; absence retains the legacy gasket generator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GasketConstructionVersion {
    InternalV1,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InternalGasketConfiguration {
    pub version: GasketConstructionVersion,
    #[serde(default = "default_internal_minimum_wall")]
    pub minimum_wall: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_clearance: Option<f64>,
    pub tolerance: f64,
    pub support_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_count: Option<bool>,
    pub hardware: InternalClosureHardware,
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

fn default_internal_minimum_wall() -> f64 {
    2.0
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
            "mount": "tray",
            "plateThickness": 1.5,
            "plateFoamThickness": 0.0,
            "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0,
            "batteryHeight": 0.0,
            "bottomThickness": 3.0,
            "plateToPcb": 3.5,
            "wallThickness": 2.0,
            "clearance": 0.4,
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

        let set_change = crate::mechanical::change::MechanicalChange::SetMagneticRailPlacement {
            rails: vec![anchor],
        };
        let reset_change = crate::mechanical::change::MechanicalChange::ResetMagneticRailPlacement;
        for change in [set_change, reset_change] {
            let wire = serde_json::to_string(&change).unwrap();
            let round: crate::mechanical::change::MechanicalChange =
                serde_json::from_str(&wire).unwrap();
            assert_eq!(round, change);
        }
    }
}
