//! Canonical mechanical domain rules shared across Core, Runtime, and Case UI.
//!
//! Centralizes process inheritance, DFM constraint versions, closure insert
//! presets, switch detection, and wide-key stabilizer heuristics so every layer
//! evaluates one authoritative definition.
use std::collections::BTreeMap;

use crate::model::*;

pub const LEGACY_DFM_VERSION: &str = "2026-09-24";
pub const JLC_DFM_VERSION: &str = "2026-11-jlc-v1";

/// Minimum discrete gasket cut length (mm) for automatic placement and edits.
pub const MIN_GASKET_SUPPORT_LENGTH_MM: f64 = 20.0;
/// Fixed increment (mm) between standardized discrete gasket cut lengths.
pub const GASKET_SUPPORT_LENGTH_STEP_MM: f64 = 10.0;
/// Standardized discrete gasket cut lengths (mm) tried in descending order during auto-sizing.
pub const STANDARD_GASKET_SUPPORT_LENGTHS_MM: [f64; 7] = [80.0, 70.0, 60.0, 50.0, 40.0, 30.0, 20.0];

/// Whether a discrete gasket cut length meets the 20 mm minimum and 10 mm step standard.
pub fn is_standard_gasket_support_length(length_mm: f64) -> bool {
    length_mm.is_finite()
        && length_mm + 1e-9 >= MIN_GASKET_SUPPORT_LENGTH_MM
        && ((length_mm / GASKET_SUPPORT_LENGTH_STEP_MM).round() * GASKET_SUPPORT_LENGTH_STEP_MM
            - length_mm)
            .abs()
            < 1e-6
}

pub use crate::model::{CLOSURE_INSERT_PRESETS, ClosureInsertPreset, closure_insert_preset};

/// The preset whose thread diameter, insert length, and insert outside diameter match.
pub fn matching_closure_preset_id(hardware: &InternalClosureHardware) -> Option<&'static str> {
    CLOSURE_INSERT_PRESETS
        .iter()
        .find(|preset| {
            hardware.thread_diameter == preset.thread_diameter
                && hardware.insert_length == preset.insert_length
                && hardware.insert_diameter == preset.insert_diameter
        })
        .map(|preset| preset.id)
}

/// Whether `part_id` names a manufacturable mechanical body that accepts process overrides.
pub fn is_mechanical_process_target(part_id: &str) -> bool {
    matches!(
        part_id,
        "plate" | "plate-foam" | "bottom-foam" | "bottom" | "top-case" | "middle-frame"
    ) || part_id.starts_with("layer:")
        || part_id.starts_with("weight:")
        || part_id.starts_with("badge:")
        || part_id.starts_with("side-panel:")
        || part_id.starts_with("port-insert:")
}

/// Whether `part_id` owns an independently configurable finished thickness scalar.
///
/// Derived-height bodies (`"top-case"` / top case and `"middle-frame"`) take their
/// height from the solved enclosure envelope rather than a standalone thickness input.
pub fn has_configurable_process_thickness(part_id: &str) -> bool {
    matches!(part_id, "plate" | "plate-foam" | "bottom-foam" | "bottom")
}

/// Whether the bottom enclosure uses a flat sheet (explicit sheet style or FR-4/cut-sheet process).
pub fn uses_sheet_bottom(config: &MechanicalConfiguration) -> bool {
    matches!(
        config.architecture,
        EnclosureArchitecture::Rigid {
            bottom_style: MechanicalBottomStyle::Sheet,
            ..
        }
    ) || config.part_processes.iter().flatten().any(|process| {
        process.part_id == "bottom"
            && matches!(process.method, PlateMethod::PcbFr4 | PlateMethod::CutSheet)
    })
}

/// Rigid construction flags `(integrated_plate_frame, sheet_bottom, middle_frame)`
/// implied by the architecture; only `Rigid` and `IntegratedPlate` carry them.
pub fn rigid_flags(config: &MechanicalConfiguration) -> (bool, bool, bool) {
    let sheet_bottom = uses_sheet_bottom(config);
    match &config.architecture {
        EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            middle_frame,
            ..
        } => (*integrated_plate_frame, sheet_bottom, *middle_frame),
        EnclosureArchitecture::IntegratedPlate { .. } => (true, sheet_bottom, false),
        _ => (false, sheet_bottom, false),
    }
}

/// Whether the switch plate is integrated into the rigid frame.
pub fn integrated_plate_frame(config: &MechanicalConfiguration) -> bool {
    rigid_flags(config).0
}

/// Explicit or inherited `MechanicalPartProcess` record for a mechanical body.
pub fn body_process_record<'a>(
    config: &'a MechanicalConfiguration,
    part_id: &str,
) -> Option<&'a MechanicalPartProcess> {
    let find = |id: &str| {
        config
            .part_processes
            .iter()
            .flatten()
            .find(|process| process.part_id == id)
    };
    find(part_id).or_else(|| {
        if matches!(part_id, "top-case" | "middle-frame") || part_id.starts_with("spacer:") {
            find("plate")
        } else {
            None
        }
    })
}

/// Effective manufacturing method for a mechanical body.
pub fn body_process_method<'a>(
    config: &'a MechanicalConfiguration,
    part_id: &str,
) -> &'a PlateMethod {
    if part_id.ends_with("foam") || part_id.starts_with("gasket:") {
        return &PlateMethod::CutSheet;
    }
    body_process_record(config, part_id).map_or(&config.method, |process| &process.method)
}

/// Canonical receiver fastener installation for `body_id`: heat-set inserts on
/// FDM/SLS/MJF printed shells, direct tapping on CNC or brittle SLA resin, and
/// `None` on sheet/FR-4 bodies that cannot host blind receivers.
pub fn body_insert_installation(
    config: &MechanicalConfiguration,
    body_id: &str,
) -> Option<InsertInstallation> {
    match body_process_method(config, body_id) {
        PlateMethod::Cnc => Some(InsertInstallation::Tapped),
        PlateMethod::Printed
            if super::dfm::process_profile(config, body_id)
                == Some(ManufacturingProcessProfile::Jlc3dpSla) =>
        {
            Some(InsertInstallation::Tapped)
        }
        PlateMethod::Printed => Some(InsertInstallation::HeatSet),
        PlateMethod::CutSheet | PlateMethod::PcbFr4 => None,
    }
}

/// Iterates all active mounts: regular board mounts followed by active closure mounts.
pub fn all_active_mounts(config: &MechanicalConfiguration) -> impl Iterator<Item = &Mount> {
    config
        .mounts
        .iter()
        .chain(config.active_closure_mounts().map(|closure| &closure.mount))
}

/// Effective outer housing wall thickness (mm) taking bezel margins into account.
pub fn effective_wall_thickness(config: &MechanicalConfiguration) -> f64 {
    match &config.architecture {
        EnclosureArchitecture::TwoPiece { spec }
        | EnclosureArchitecture::TopMount { two_piece: spec }
        | EnclosureArchitecture::BottomMount { two_piece: spec }
        | EnclosureArchitecture::IntegratedPlate { two_piece: spec } => {
            config.wall_thickness.max(spec.bezel_margin)
        }
        EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        } => config.wall_thickness.max(spec.bezel_margin),
        _ => config.wall_thickness,
    }
}

/// Whether a definition (optionally specialized by a part's generator parameters) is a switch.
pub fn is_switch_definition(
    definition: &PartDefinition,
    part_parameters: Option<&BTreeMap<String, serde_json::Value>>,
) -> bool {
    matches!(definition.kind, PartKind::Switch)
        || super::profiles::generator_switch_family(definition, part_parameters).is_some()
        || definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source.ends_with("/switch_choc_v1_v2"))
}

/// Minimum keycap span (mm) that requires a stabilizer decision for the switch family.
pub fn wide_key_stabilizer_threshold(family: Option<MechanicalSwitchFamily>) -> f64 {
    // A 2u Choc v1 key can be smaller than 37 mm on its native pitch.
    if family == Some(MechanicalSwitchFamily::ChocV1) {
        33.0
    } else {
        37.0
    }
}

/// Whether a part definition is an imported MX stabilizer footprint.
pub fn is_imported_mx_stabilizer(definition: &PartDefinition) -> bool {
    definition
        .kicad_source
        .as_ref()
        .is_some_and(|source| source.source.contains("(footprint \"STAB_MX_"))
}

/// Whether the board already carries an imported MX stabilizer footprint at `at`.
pub fn board_has_imported_mx_stabilizer(
    document: &ProjectDoc,
    board_part_ids: &[String],
    at: Vec2,
) -> bool {
    document.parts.iter().any(|candidate| {
        board_part_ids.contains(&candidate.id)
            && document
                .definitions
                .iter()
                .find(|definition| definition.id == candidate.definition_id)
                .is_some_and(is_imported_mx_stabilizer)
            && crate::geometry2d::distance(candidate.pose.at, at) < 0.01
    })
}

/// Default stabilizer override derived from a wide MX keycap's nominal dimensions.
pub fn default_stabilizer_override(
    part_id: String,
    keycap_size: Vec2,
) -> (f64, MechanicalStabilizerOverride) {
    let key_units = (((keycap_size.x.max(keycap_size.y) + 1.0) / 19.05) * 4.0).round() / 4.0;
    let units = if key_units <= 2.75 { 2.0 } else { key_units };
    let rotation = Some(if keycap_size.y > keycap_size.x {
        90.0
    } else {
        0.0
    });
    (
        key_units,
        MechanicalStabilizerOverride {
            profile: None,
            part_id,
            kind: MechanicalStabilizerKind::PcbMount,
            units,
            rotation,
        },
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct StabilizerCandidate {
    pub part_id: String,
    pub reference: String,
    pub key_units: f64,
    pub default: MechanicalStabilizerOverride,
}

/// Wide MX switch parts on `board_id` not already covered by an imported stabilizer footprint.
pub fn mx_stabilizer_candidates(
    document: &ProjectDoc,
    board_id: &str,
    configuration: Option<&MechanicalConfiguration>,
) -> Vec<StabilizerCandidate> {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return Vec::new();
    };
    let threshold = wide_key_stabilizer_threshold(Some(MechanicalSwitchFamily::Mx));
    document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            let size = part.keycap.or(definition.keycap)?;
            if size.x.max(size.y) < threshold {
                return None;
            }
            let family = configuration.map_or_else(
                || super::profiles::inferred_switch_family(part, definition),
                |cfg| super::profiles::effective_family(cfg, part, definition),
            );
            if family != Some(MechanicalSwitchFamily::Mx) {
                return None;
            }
            if board_has_imported_mx_stabilizer(document, &board.part_ids, part.pose.at) {
                return None;
            }
            let (key_units, default) = default_stabilizer_override(part.id.clone(), size);
            Some(StabilizerCandidate {
                part_id: part.id.clone(),
                reference: part.reference.clone(),
                key_units,
                default,
            })
        })
        .collect()
}

/// Borrowed view of an `EnclosureArchitecture::Gasket`.
#[derive(Clone, Copy)]
pub struct GasketSpec<'a> {
    pub style: GasketStyle,
    pub carrier: GasketCarrier,
    pub plate_mode: PlateMode,
    pub compression: &'a GasketCompressionSpec,
    pub closure: &'a CaseClosureSpec,
    pub tuning: &'a GasketTuningSpec,
    pub pad: &'a GasketPadSpec,
    pub two_piece: Option<&'a TwoPieceSpec>,
}

impl<'a> GasketSpec<'a> {
    /// The gasket view of `architecture`; `None` for rigid architectures.
    pub fn of(architecture: &'a EnclosureArchitecture) -> Option<Self> {
        match architecture {
            EnclosureArchitecture::Gasket {
                style,
                carrier,
                plate_mode,
                compression,
                closure,
                tuning,
                pad,
                two_piece,
            } => Some(Self {
                style: *style,
                carrier: *carrier,
                plate_mode: *plate_mode,
                compression,
                closure,
                tuning,
                pad,
                two_piece: two_piece.as_ref(),
            }),
            _ => None,
        }
    }
}

/// Resolved gasket pad stack the internal generator plans with: shared pad sizing,
/// compression-derived thickness and preload, and this board's support anchors.
#[derive(Clone, Debug, PartialEq)]
pub struct GasketFoam {
    pub auto_size: bool,
    pub adhesive_thickness: Option<f64>,
    pub minimum_foam_thickness: Option<f64>,
    pub preset_id: Option<GasketFoamPreset>,
    pub material: Option<String>,
    pub length: f64,
    pub width: f64,
    pub thickness: f64,
    pub compression: f64,
    pub supports: Vec<MechanicalGasketAnchor>,
}

impl GasketFoam {
    pub fn resolve(spec: GasketSpec<'_>, supports: &[MechanicalGasketAnchor]) -> Self {
        let compression = spec.compression;
        Self {
            auto_size: spec.pad.auto_size,
            adhesive_thickness: spec.pad.adhesive_thickness_mm,
            minimum_foam_thickness: Some(
                compression.free_thickness_mm * (1. - compression.max_compression_ratio),
            ),
            preset_id: spec.pad.preset_id.clone(),
            material: spec.pad.material.clone(),
            length: spec.pad.length_mm,
            width: spec.pad.width_mm,
            thickness: compression.free_thickness_mm,
            compression: compression.preload_ratio,
            supports: supports.to_vec(),
        }
    }

    /// Compressed pad thickness including optional adhesive.
    pub fn compressed_thickness(&self) -> f64 {
        self.thickness * (1.0 - self.compression) + self.adhesive_thickness.unwrap_or(0.0)
    }
}

/// Resolved gasket tuning, travel tolerance, and closure hardware.
///
/// Screwless closures (magnets, rails, snaps) keep the curated screw hardware for the
/// shared bottom-shell and receiver sizing rules.
#[derive(Clone, Debug, PartialEq)]
pub struct GasketSettings {
    pub minimum_wall: f64,
    pub support_clearance: Option<f64>,
    pub tolerance: f64,
    pub support_count: usize,
    pub auto_count: bool,
    pub hardware: InternalClosureHardware,
}

impl GasketSettings {
    pub fn resolve(spec: GasketSpec<'_>) -> Self {
        Self {
            minimum_wall: spec.tuning.minimum_wall_mm,
            support_clearance: spec.tuning.support_clearance_mm,
            tolerance: spec.compression.tolerance_mm,
            support_count: spec.tuning.support_count,
            auto_count: spec.tuning.auto_count,
            hardware: spec
                .closure
                .screw_hardware()
                .cloned()
                .unwrap_or_else(InternalClosureHardware::default_m2),
        }
    }
}
