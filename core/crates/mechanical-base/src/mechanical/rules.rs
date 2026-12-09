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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosureInsertPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub thread_diameter: f64,
    pub pitch: f64,
    pub insert_length: f64,
    pub insert_diameter: f64,
}

/// Supported heat-set insert presets for internal gasket closures.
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
    config.bottom_style == Some(MechanicalBottomStyle::Sheet)
        || config.part_processes.iter().flatten().any(|process| {
            process.part_id == "bottom"
                && matches!(process.method, PlateMethod::PcbFr4 | PlateMethod::CutSheet)
        })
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
