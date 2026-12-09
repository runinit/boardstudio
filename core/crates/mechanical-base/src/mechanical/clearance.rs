//! Component height and Case closure clearance geometry.
//!
//! The projection is a derived view: generated parts, definitions, references and
//! board/layout memberships are not another authoritative set of pair
//! relationships.

use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalTarget;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[path = "part_stack.rs"]
mod part_stack;
pub use part_stack::{
    is_mirrored_part_id, nominal_part_height_mm, part_z_offset_mm, resolve_top_interfaces,
    synthesized_component_volume,
};

pub const PART_PREFIX: &str = "case-closure/";
pub const DEFINITION_PREFIX: &str = "assembly-closure/definition/";
const MOUNTING_HOLE_SOURCE: &str = "ceoloide/mounting_hole_npth";
const MAX_SAFE_JS_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug)]
struct Hole {
    key: String,
    board_id: String,
    at: Vec2,
    diameter: f64,
}

fn boss_clearance(mount: &Mount, clearance: f64) -> f64 {
    mount.boss_diameter.unwrap_or(mount.hole_diameter) + 2.0 * clearance
}

fn is_magnetic_closure(configuration: &MechanicalConfiguration) -> bool {
    matches!(
        configuration.architecture,
        Some(EnclosureArchitecture::Gasket {
            closure: Some(CaseClosureSpec::Magnets { .. } | CaseClosureSpec::MagneticRails { .. }),
            ..
        })
    )
}

fn pcb_mounts(configuration: &MechanicalConfiguration) -> impl Iterator<Item = (&Mount, bool)> {
    let suspension = configuration
        .mounts
        .iter()
        .filter(|_| configuration.mount != MechanicalMount::Gasket);
    let magnetic_closure = is_magnetic_closure(configuration);
    configuration
        .active_closure_mounts()
        .filter(move |_| !magnetic_closure)
        .map(|mount| (mount, false))
        .chain(suspension.map(|mount| (mount, true)))
}

fn drill_diameter(mount: &Mount, configuration: &MechanicalConfiguration, suspension: bool) -> f64 {
    // Tray standoffs seat against the PCB underside. Only the fastener passes
    // through the PCB there. Closure and rigid support bosses pass through.
    if suspension && configuration.mount == MechanicalMount::Tray {
        mount.hole_diameter
    } else if mount.kind == MountKind::Boss
        || (suspension
            && configuration.mount == MechanicalMount::Rigid
            && mount.boss_diameter.is_some())
    {
        boss_clearance(mount, configuration.clearance)
    } else {
        mount.hole_diameter
    }
}

pub fn overlaps_pcb(at: Vec2, diameter: f64, contours: &[Contour]) -> bool {
    crate::geometry2d::inside_outline(at, contours)
        || contours
            .iter()
            .any(|ring| super::keepouts::edge_distance(&ring.points, at) < diameter / 2.0)
}

fn has_pcb_hole(
    document: &ProjectDoc,
    board: &Board,
    at: Vec2,
    diameter: f64,
    exclude_generated: bool,
) -> bool {
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    document.parts.iter().any(|part| {
        if (exclude_generated && part.id.starts_with(PART_PREFIX))
            || !board.part_ids.contains(&part.id)
        {
            return false;
        }
        let Some(definition) = document
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
        else {
            return false;
        };
        let override_drill = definition
            .generator
            .as_ref()
            .filter(|generator| generator.source == MOUNTING_HOLE_SOURCE)
            .and_then(|_| part.generator_parameter(definition, "hole_drill"))
            .and_then(Value::as_f64);
        definition.pads.iter().any(|pad| {
            pad.plated != Some(true)
                && override_drill
                    .or(pad.drill)
                    .is_some_and(|drill| drill + 0.001 >= diameter)
                && crate::geometry2d::distance(
                    crate::geometry::part_to_world(
                        pad.at,
                        &poses.evaluated_part_pose(part),
                        part.side.clone(),
                    ),
                    at,
                ) < 0.001
        })
    })
}

pub fn unsaved_pcb_holes(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    contours: &[Contour],
) -> Option<Finding> {
    let board_id = &configuration.board_id;
    let board = document.boards.iter().find(|board| board.id == *board_id)?;
    let missing = pcb_mounts(configuration).any(|(mount, suspension)| {
        let envelope = boss_clearance(mount, configuration.clearance);
        let drill = drill_diameter(mount, configuration, suspension);
        (mount.kind == MountKind::Boss || suspension)
            && overlaps_pcb(mount.at, envelope, contours)
            && !has_pcb_hole(document, board, mount.at, drill, false)
    });
    missing.then(|| Finding {
        id: format!("{}:{board_id}", MechanicalAssembly::UNSAVED_PCB_HOLES),
        severity: Severity::Warning,
        scope: Scope::Case,
        message: "Save automatic closure locations before PCB or manufacturing export so mounting bosses receive matching PCB holes.".into(),
        target_ids: vec![board_id.clone()],
    })
}

/// How one saved closure mount relates to the PCB, as a read-only review label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosureMountTransfer {
    /// The boss envelope overlaps the PCB: the closure fastens through a PCB mounting hole.
    TransferablePcbMount,
    /// The boss envelope lies wholly outside the PCB outline: the closure fastens the
    /// Case shells only, so the PCB has nothing to drill for it.
    CaseOnlyOutboard,
}

/// One saved closure mount with its PCB transfer label, in Board frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosureMountClassification {
    pub mount_id: String,
    pub at: Vec2,
    pub envelope_diameter: f64,
    pub transfer: ClosureMountTransfer,
}

/// Labels each saved closure mount of `configuration` as a transferable PCB mount
/// or a Case-only outboard closure.
///
/// Suspension mounts are not closures and are never listed.
pub fn classify_closure_mounts(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    configuration: &MechanicalConfiguration,
    flipped: bool,
) -> Vec<ClosureMountClassification> {
    if configuration.closure_mounts.is_none() {
        return Vec::new();
    }
    let contours =
        super::inputs::case_contours(document, board_contours, &configuration.board_id).0;
    let magnetic = is_magnetic_closure(configuration);
    configuration
        .active_closure_mounts()
        .map(|mount| {
            let at = Vec2 {
                x: if flipped { -mount.at.x } else { mount.at.x },
                y: mount.at.y,
            };
            let envelope_diameter = boss_clearance(mount, configuration.clearance);
            let transfer = if !magnetic && overlaps_pcb(at, envelope_diameter, &contours) {
                ClosureMountTransfer::TransferablePcbMount
            } else {
                ClosureMountTransfer::CaseOnlyOutboard
            };
            ClosureMountClassification {
                mount_id: mount.id.clone(),
                at,
                envelope_diameter,
                transfer,
            }
        })
        .collect()
}

/// How one desired PCB mounting hole compares with the generated holes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcbMountHoleStatus {
    /// A generated hole already matches position and drill.
    Present,
    /// A generated hole sits here with a different drill diameter.
    DrillMismatch,
    /// No generated hole exists here yet.
    Missing,
}

/// One desired PCB mounting hole in Board frame.
#[derive(Clone, Debug, PartialEq)]
pub struct PcbMountPreviewHole {
    pub at: Vec2,
    pub drill_diameter: f64,
    pub status: PcbMountHoleStatus,
}

/// Read-only review of what a mounting-hole adoption would change for one
/// accepted revision; adapters pair it with their snapshot identity.
#[derive(Clone, Debug, PartialEq)]
pub struct PcbMountReview {
    pub revision: u64,
    /// Desired holes, Board frame.
    pub holes: Vec<PcbMountPreviewHole>,
    /// Generated holes no longer desired, Board frame.
    pub stale: Vec<Vec2>,
    /// Saved closure mounts with their PCB transfer label, Board frame.
    pub closures: Vec<ClosureMountClassification>,
    /// Whether an adoption would commit a change.
    pub needs_apply: bool,
}

impl PcbMountReview {
    /// Case-only outboard closures: Case shell fasteners with no PCB transfer.
    pub fn case_only_closures(&self) -> impl Iterator<Item = &ClosureMountClassification> {
        self.closures
            .iter()
            .filter(|item| item.transfer == ClosureMountTransfer::CaseOnlyOutboard)
    }
}

/// Shared desired-hole collector used by both `pcb_mount_requirements` (Case frame)
/// and `project_with_contours` / `desired_board_holes` (Board frame).
fn collect_configuration_holes(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    flipped: bool,
    mut contours_for_board: impl FnMut(&str) -> Vec<Contour>,
    mut on_hole: impl FnMut(&str, Vec2, f64, f64),
) {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == configuration.board_id);
    let mut cached_contours: Option<Vec<Contour>> = None;
    for (mount, suspension) in pcb_mounts(configuration) {
        let drill = drill_diameter(mount, configuration, suspension);
        if drill <= 0.0 {
            continue;
        }
        let keepout = boss_clearance(mount, configuration.clearance);
        let at = Vec2 {
            x: if flipped { -mount.at.x } else { mount.at.x },
            y: mount.at.y,
        };
        if suspension {
            let Some(board) = board else {
                continue;
            };
            if !mount
                .id
                .starts_with(super::placement::AUTO_SUSPENSION_PREFIX)
            {
                let contours =
                    cached_contours.get_or_insert_with(|| contours_for_board(board.id.as_str()));
                if !overlaps_pcb(at, keepout, contours) {
                    continue;
                }
            }
        } else if let Some(board) = board {
            // Case-only outboard closures lie wholly outside the PCB outline and
            // fasten the case shells only; never project floating NPTH drills outside it.
            let contours =
                cached_contours.get_or_insert_with(|| contours_for_board(board.id.as_str()));
            if !contours.is_empty() && !overlaps_pcb(at, keepout, contours) {
                continue;
            }
        }
        if (mount.kind == MountKind::Boss || suspension)
            && board.is_some_and(|board| has_pcb_hole(document, board, at, drill, true))
        {
            continue;
        }
        on_hole(mount.id.as_str(), at, drill, keepout);
    }
}

fn push_deduped_requirement(
    requirements: &mut Vec<PcbMountRequirement>,
    index_by_key: &mut HashMap<String, usize>,
    id: &str,
    at: Vec2,
    drill: f64,
    keepout: f64,
) {
    let key = format!("{}/{}", js_to_fixed_5(at.x), js_to_fixed_5(at.y));
    if let Some(index) = index_by_key.get(&key).copied() {
        requirements[index].drill_diameter = requirements[index].drill_diameter.max(drill);
        requirements[index].keepout_diameter = requirements[index].keepout_diameter.max(keepout);
    } else {
        index_by_key.insert(key, requirements.len());
        requirements.push(PcbMountRequirement {
            id: id.to_owned(),
            at,
            drill_diameter: drill,
            keepout_diameter: keepout,
        });
    }
}

/// Reconciles Stage 3 compiled joint PCB requirements against board contours and
/// existing authored PCB holes, matching the deduplication rules of closure projection.
pub fn reconcile_pcb_requirements(
    document: &ProjectDoc,
    contours: &[Contour],
    configuration: &MechanicalConfiguration,
    raw: &[super::joints::CompiledPcbRequirement],
) -> Vec<PcbMountRequirement> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == configuration.board_id);
    let mut requirements = Vec::<PcbMountRequirement>::new();
    let mut index_by_key = HashMap::<String, usize>::new();
    for entry in raw {
        let req = &entry.requirement;
        if req.drill_diameter <= 0.0 {
            continue;
        }
        if entry.is_suspension {
            if board.is_none() {
                continue;
            }
            if !req.id.starts_with(super::placement::AUTO_SUSPENSION_PREFIX)
                && !overlaps_pcb(req.at, req.keepout_diameter, contours)
            {
                continue;
            }
        }
        if entry.is_boss_or_suspension
            && board.is_some_and(|board| {
                has_pcb_hole(document, board, req.at, req.drill_diameter, true)
            })
        {
            continue;
        }
        push_deduped_requirement(
            &mut requirements,
            &mut index_by_key,
            &req.id,
            req.at,
            req.drill_diameter,
            req.keepout_diameter,
        );
    }
    requirements
}

/// Desired generated PCB mounting holes for `board_id` in Board frame, across
/// all saved board and instance configurations (identical to projection).
pub fn desired_board_holes(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
) -> Vec<PcbMountRequirement> {
    collect_projected_holes(document, board_contours)
        .into_iter()
        .filter(|hole| hole.board_id == board_id)
        .map(|hole| PcbMountRequirement {
            id: hole.key,
            at: hole.at,
            drill_diameter: hole.diameter,
            keepout_diameter: hole.diameter,
        })
        .collect()
}

fn collect_projected_holes(document: &ProjectDoc, board_contours: &[BoardContours]) -> Vec<Hole> {
    let mut holes = Vec::<Hole>::new();
    let mut index_by_key = HashMap::<String, usize>::new();
    let mut pcb_contours = HashMap::<String, Vec<Contour>>::new();
    let mut add_configuration = |configuration: &MechanicalConfiguration, flipped: bool| {
        collect_configuration_holes(
            document,
            configuration,
            flipped,
            |board_id| {
                pcb_contours
                    .entry(board_id.to_owned())
                    .or_insert_with(|| {
                        super::inputs::case_contours(document, board_contours, board_id).0
                    })
                    .clone()
            },
            |_, at, diameter, _| {
                let key = format!(
                    "{}/{}/{}",
                    configuration.board_id,
                    js_to_fixed_5(at.x),
                    js_to_fixed_5(at.y),
                );
                if let Some(index) = index_by_key.get(&key).copied() {
                    holes[index].diameter = holes[index].diameter.max(diameter);
                    holes[index].at = at;
                } else {
                    index_by_key.insert(key.clone(), holes.len());
                    holes.push(Hole {
                        key,
                        board_id: configuration.board_id.clone(),
                        at,
                        diameter,
                    });
                }
            },
        );
    };

    if let Some(configuration) = document.mechanical.as_ref() {
        add_configuration(configuration, false);
    }
    if let Some(hardware) = document.hardware.as_ref() {
        for instance in &hardware.instances {
            // Closure drills use the member's effective construction. Gasket anchors
            // are irrelevant here and have no accepted contours in this projection.
            if instance.mechanical.is_none()
                && match instance.construction_ownership {
                    MechanicalConstructionOwnership::Legacy => {
                        hardware.shared_construction.is_none()
                            && !hardware
                                .instances
                                .iter()
                                .any(|entry| entry.mechanical.is_some())
                    }
                    MechanicalConstructionOwnership::Local => true,
                    MechanicalConstructionOwnership::Pair => !hardware
                        .pairs
                        .iter()
                        .any(|pair| pair.members.contains(&instance.id)),
                }
            {
                continue;
            }
            let target = MechanicalTarget::Instance {
                instance_id: instance.id.clone(),
            };
            if let Ok(inputs) = super::inputs::effective_inputs_inner(document, &[], &target, None)
            {
                add_configuration(&inputs.configuration, instance.flipped);
            } else if let Some(configuration) = instance.mechanical.as_ref() {
                add_configuration(configuration, instance.flipped);
            }
        }
    }
    holes
}

/// Rebuilds only the document-owned closure clearance projection.
///
/// Unsafe or exhausted MH reference ranges return an error before the caller
/// can submit a replacement document.
///
/// `mounting_hole` must be the existing normalized bundled catalogue entry for
/// `ceoloide/mounting_hole_npth`. Its source identity and unrelated normalized
/// footprint data are retained while the numeric generator parameters are set to the
/// projected diameter and the generator normalizer regenerates the pad, courtyard
/// and envelope from them.
pub fn project_owned_closure_clearance(
    document: ProjectDoc,
    mounting_hole: &PartDefinition,
) -> Result<ProjectDoc, String> {
    project_with_contours(document, &[], Some(mounting_hole))
}

/// Rebuilds the projection, optionally without a catalogue template.
///
/// Removing or re-deriving generated holes needs no template when no hole must be
/// created or updated; only a non-empty hole set requires the normalized entry.
/// The public [`project_owned_closure_clearance`] keeps its template argument so
/// existing adapters are unchanged.
pub fn project_owned_closure_clearance_with_optional_template(
    document: ProjectDoc,
    mounting_hole: Option<&PartDefinition>,
) -> Result<ProjectDoc, String> {
    project_with_contours(document, &[], mounting_hole)
}

pub fn project_with_contours(
    mut document: ProjectDoc,
    board_contours: &[BoardContours],
    mounting_hole: Option<&PartDefinition>,
) -> Result<ProjectDoc, String> {
    let old_part_ids: HashSet<String> = document
        .parts
        .iter()
        .filter(|part| part.id.starts_with(PART_PREFIX))
        .map(|part| part.id.clone())
        .collect();

    let holes = collect_projected_holes(&document, board_contours);

    let definitions = match mounting_hole {
        Some(template) => holes
            .iter()
            .map(|hole| normalized_mounting_hole(template, hole))
            .collect::<Result<Vec<_>, _>>()?,
        // No mounted holes means nothing to create or update; the old generated
        // parts and definitions are still removed below.
        None if holes.is_empty() => Vec::new(),
        None => {
            return Err(
                "A normalized mounting-hole definition is required to project the generated closure clearance."
                    .into(),
            );
        }
    };
    let next_reference = next_mounting_hole_reference(&document.parts, &old_part_ids, holes.len())?;
    let first_reference = next_reference.unwrap_or_default();
    let parts = holes
        .iter()
        .enumerate()
        .map(|(index, hole)| Part {
            id: format!("{PART_PREFIX}{}", hole.key),
            definition_id: definitions[index].id.clone(),
            reference: format!("MH{}", first_reference + index as u64),
            pose: Pose2 {
                at: hole.at,
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            outline: Some(PartOutline {
                excluded: true,
                ..PartOutline::default()
            }),
            keycap: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        })
        .collect::<Vec<_>>();

    document
        .definitions
        .retain(|definition| !definition.id.starts_with(DEFINITION_PREFIX));
    document.definitions.extend(definitions);
    document
        .parts
        .retain(|part| !old_part_ids.contains(&part.id));
    for layout in &mut document.layouts {
        layout
            .part_ids
            .retain(|part_id| !old_part_ids.contains(part_id));
    }
    for board in &mut document.boards {
        board
            .part_ids
            .retain(|part_id| !old_part_ids.contains(part_id));
        for (hole, part) in holes.iter().zip(&parts) {
            if hole.board_id == board.id {
                board.part_ids.push(part.id.clone());
            }
        }
    }
    document.parts.extend(parts);
    Ok(document)
}

/// Test adapter that keeps fixture inputs authoritative without changing them.
#[doc(hidden)]
pub fn project_closure_clearance(
    document: &ProjectDoc,
    mounting_hole: &PartDefinition,
) -> Result<ProjectDoc, String> {
    project_owned_closure_clearance(document.clone(), mounting_hole)
}

/// Builds the generated clearance definition for one hole.
///
/// The template is the normalized bundled `ceoloide/mounting_hole_npth` entry. Its
/// numeric generator parameters are written as JSON numbers and the generator
/// normalizer then regenerates the pad, courtyard and envelope from them, so the
/// generator stays the only source of that geometry.
fn normalized_mounting_hole(
    template: &PartDefinition,
    hole: &Hole,
) -> Result<PartDefinition, String> {
    let diameter = serde_json::Number::from_f64(hole.diameter).ok_or_else(|| {
        format!(
            "Closure mount diameter {} is not a finite number.",
            hole.diameter
        )
    })?;
    let mut definition = template.clone();
    definition.id = format!("{DEFINITION_PREFIX}{}", hole.key);
    let generator = definition.generator.get_or_insert_with(|| PartGenerator {
        source: MOUNTING_HOLE_SOURCE.into(),
        version: "bundled-1".into(),
        parameters: BTreeMap::new(),
    });
    generator.source = MOUNTING_HOLE_SOURCE.into();
    for name in ["hole_drill", "hole_size"] {
        generator
            .parameters
            .insert(name.into(), Value::Number(diameter.clone()));
    }
    crate::generators::normalize_definition(definition)
}

fn mounting_hole_reference_suffix(reference: &str) -> Option<&str> {
    let suffix = reference.strip_prefix("MH")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(suffix)
}

fn next_mounting_hole_reference(
    parts: &[Part],
    owned_ids: &HashSet<String>,
    generated_count: usize,
) -> Result<Option<u64>, String> {
    if generated_count == 0 {
        return Ok(None);
    }
    let mut maximum = 0_u64;
    for part in parts.iter().filter(|part| !owned_ids.contains(&part.id)) {
        let Some(suffix) = mounting_hole_reference_suffix(&part.reference) else {
            continue;
        };
        let value = suffix.parse::<u64>().map_err(|_| {
            format!(
                "Mounting-hole reference {} exceeds the supported exact numeric range.",
                part.reference
            )
        })?;
        if value > MAX_SAFE_JS_INTEGER {
            return Err(format!(
                "Mounting-hole reference {} exceeds the supported exact numeric range.",
                part.reference
            ));
        }
        maximum = maximum.max(value);
    }
    let first = maximum.checked_add(1).filter(|value| *value <= MAX_SAFE_JS_INTEGER).ok_or_else(|| {
        "There are no more exactly representable MH references available. Remove or rename existing mounting-hole references before applying this Case edit.".to_string()
    })?;
    let last_offset = u64::try_from(generated_count - 1).map_err(|_| {
        "The generated closure-hole count exceeds the supported MH reference range.".to_string()
    })?;
    first.checked_add(last_offset).filter(|value| *value <= MAX_SAFE_JS_INTEGER).ok_or_else(|| {
        "The generated closure holes exceed the supported MH reference range. Remove or rename existing mounting-hole references before applying this Case edit.".to_string()
    })?;
    Ok(Some(first))
}

/// Matches Number#toFixed(5) for accepted finite board coordinates.
///
/// The binary float is rounded as an exact rational and midpoint ties go up,
/// matching ECMAScript's rule. Negative zero renders as zero, while a small
/// negative nonzero value can still render as -0.00000.
pub fn js_to_fixed_5(value: f64) -> String {
    const DECIMAL_SCALE: u128 = 100_000;
    const FRACTION_DIGITS: usize = 5;

    if value.is_nan() {
        return "NaN".into();
    }
    if value == f64::INFINITY {
        return "Infinity".into();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    if value == 0.0 {
        return "0.00000".into();
    }
    if value.abs() >= 1e21 {
        return js_number_to_string(value);
    }

    let bits = value.abs().to_bits();
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1_u64 << 52) - 1);
    let (significand, exponent) = if exponent_bits == 0 {
        (fraction as u128, -1074)
    } else {
        (
            ((1_u64 << 52) | fraction) as u128,
            exponent_bits - 1023 - 52,
        )
    };
    let scaled = significand * DECIMAL_SCALE;
    let rounded = if exponent >= 0 {
        scaled.checked_shl(exponent as u32).unwrap_or(u128::MAX)
    } else {
        let shift = (-exponent) as u32;
        if shift >= 128 {
            0
        } else {
            let quotient = scaled >> shift;
            let remainder = scaled & ((1_u128 << shift) - 1);
            let midpoint = 1_u128 << (shift - 1);
            quotient + if remainder >= midpoint { 1 } else { 0 }
        }
    };
    let mut digits = rounded.to_string();
    if digits.len() <= FRACTION_DIGITS {
        digits.insert_str(0, &"0".repeat(FRACTION_DIGITS + 1 - digits.len()));
    }
    let decimal = digits.len() - FRACTION_DIGITS;
    let sign = if value.is_sign_negative() { "-" } else { "" };
    format!("{sign}{}.{}", &digits[..decimal], &digits[decimal..])
}

fn js_number_to_string(value: f64) -> String {
    let raw = value.to_string();
    let negative = raw.starts_with('-');
    let unsigned = raw.strip_prefix('-').unwrap_or(&raw);
    let (mantissa, exponent) = unsigned
        .split_once('e')
        .map(|(mantissa, exponent)| (mantissa, exponent.parse::<i32>().unwrap_or(0)))
        .unwrap_or((unsigned, 0));
    let decimal_index = mantissa.find('.').unwrap_or(mantissa.len()) as i32;
    let mut digits = mantissa
        .chars()
        .filter(|character| *character != '.')
        .collect::<String>();
    let leading_zeros = digits.bytes().take_while(|digit| *digit == b'0').count();
    digits.drain(..leading_zeros);
    if digits.is_empty() {
        return "0".into();
    }
    let power = decimal_index - leading_zeros as i32 - 1 + exponent;
    while digits.ends_with('0') {
        digits.pop();
    }
    let fraction = digits.get(1..).unwrap_or_default();
    let mantissa = if fraction.is_empty() {
        digits[..1].to_string()
    } else {
        format!("{}.{}", &digits[..1], fraction)
    };
    format!("{}{mantissa}e+{power}", if negative { "-" } else { "" })
}

/// Quantized board-frame mounting-hole position matching Core's fixed-5 hole keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BoardHoleKey(pub i64, pub i64);

impl BoardHoleKey {
    pub fn from_vec2(at: Vec2) -> Self {
        Self(
            (at.x * 100_000.0).round() as i64,
            (at.y * 100_000.0).round() as i64,
        )
    }

    pub fn to_vec2(self) -> Vec2 {
        Vec2 {
            x: self.0 as f64 / 100_000.0,
            y: self.1 as f64 / 100_000.0,
        }
    }
}

pub fn hole_diameter_key(diameter: f64) -> i64 {
    (diameter * 1_000.0).round() as i64
}

/// Summary of generated `case-closure/` mounting-hole parts on a board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedBoardHoles {
    /// Quantized position -> quantized drill diameter for valid generated
    /// `ceoloide/mounting_hole_npth` parts on the board.
    pub holes: BTreeMap<BoardHoleKey, i64>,
    /// True when the board carries orphaned `case-closure/` part IDs,
    /// `case-closure/` parts missing definitions, non-`ceoloide/mounting_hole_npth`
    /// `case-closure/` parts, or duplicate generated holes at the same position.
    pub has_structural_drift: bool,
}

/// Desired generated mounting holes for `board_id` in Board frame:
/// quantized position -> quantized drill diameter.
pub fn desired_board_hole_map(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    flipped: bool,
    assembly: &MechanicalAssembly,
) -> BTreeMap<BoardHoleKey, i64> {
    let mut holes = BTreeMap::<BoardHoleKey, i64>::new();
    for requirement in desired_board_holes(document, board_contours, board_id) {
        let key = BoardHoleKey::from_vec2(requirement.at);
        let drill = hole_diameter_key(requirement.drill_diameter);
        holes
            .entry(key)
            .and_modify(|existing| *existing = (*existing).max(drill))
            .or_insert(drill);
    }
    for requirement in &assembly.pcb_mount_requirements {
        let board_at = Vec2 {
            x: if flipped {
                -requirement.at.x
            } else {
                requirement.at.x
            },
            y: requirement.at.y,
        };
        let key = BoardHoleKey::from_vec2(board_at);
        let drill = hole_diameter_key(requirement.drill_diameter);
        holes
            .entry(key)
            .and_modify(|existing| *existing = (*existing).max(drill))
            .or_insert(drill);
    }
    holes
}

/// Positions, drill diameters, and structural drift of generated `case-closure/`
/// mounting-hole parts on `board_id`, in Board frame.
pub fn generated_board_holes(document: &ProjectDoc, board_id: &str) -> GeneratedBoardHoles {
    let board_parts: HashSet<&str> = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| board.part_ids.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let board_generated_count = board_parts
        .iter()
        .filter(|id| id.starts_with(PART_PREFIX))
        .count();
    let mut holes = BTreeMap::new();
    let mut valid_count = 0usize;
    let mut has_structural_drift = false;
    for part in document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()) && part.id.starts_with(PART_PREFIX))
    {
        let Some(definition) = document
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id)
        else {
            has_structural_drift = true;
            continue;
        };
        if !definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == MOUNTING_HOLE_SOURCE)
        {
            has_structural_drift = true;
            continue;
        }
        let drill = part
            .generator_parameter(definition, "hole_drill")
            .and_then(Value::as_f64)
            .or_else(|| definition.pads.iter().find_map(|pad| pad.drill))
            .unwrap_or(0.0);
        if holes
            .insert(
                BoardHoleKey::from_vec2(part.pose.at),
                hole_diameter_key(drill),
            )
            .is_some()
        {
            has_structural_drift = true;
        }
        valid_count += 1;
    }
    if board_generated_count != valid_count {
        has_structural_drift = true;
    }
    GeneratedBoardHoles {
        holes,
        has_structural_drift,
    }
}

/// Canonical hole-drift predicate shared by Core (`InitializeClosures`) and
/// Runtime (`pcb_mount_sync`).
pub fn has_projected_hole_drift(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    flipped: bool,
    assembly: &MechanicalAssembly,
) -> bool {
    let desired = desired_board_hole_map(document, board_contours, board_id, flipped, assembly);
    let existing = generated_board_holes(document, board_id);
    existing.has_structural_drift || existing.holes != desired
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{board, rectangle, rigid_configuration};

    fn mount(id: &str, x: f64, y: f64) -> Mount {
        Mount {
            id: id.into(),
            at: Vec2 { x, y },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: None,
        }
    }

    #[test]
    fn closure_classification_labels_and_skips_outboard_mounts_in_pcb_projection() {
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.boards.push(board("board", vec![], 1.6));
        let contours = [BoardContours {
            board_id: "board".into(),
            contours: vec![rectangle(0.0, 0.0, 80.0, 50.0)],
        }];
        let mut configuration = rigid_configuration("board");
        configuration.closure_mounts = Some(vec![
            mount("inside", 10.0, 10.0),
            mount("edge", 81.0, 25.0),
            mount("outboard", 95.0, 25.0),
        ]);
        document.mechanical = Some(configuration.clone());
        // Only transferable mounts overlapping the PCB outline project PCB holes;
        // CaseOnlyOutboard shell closures must never drill holes outside the PCB.
        let projected = desired_board_holes(&document, &contours, "board");
        assert_eq!(projected.len(), 2);

        let labels = classify_closure_mounts(&document, &contours, &configuration, false)
            .into_iter()
            .map(|item| (item.mount_id, item.transfer))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("inside".into(), ClosureMountTransfer::TransferablePcbMount),
                // The boss envelope still reaches the board edge.
                ("edge".into(), ClosureMountTransfer::TransferablePcbMount),
                ("outboard".into(), ClosureMountTransfer::CaseOnlyOutboard),
            ]
        );
        // A flipped instance mirrors into Board frame before classifying.
        let flipped = classify_closure_mounts(&document, &contours, &configuration, true);
        assert!(
            flipped
                .iter()
                .all(|item| item.transfer == ClosureMountTransfer::CaseOnlyOutboard)
        );
        assert_eq!(flipped[2].at, Vec2 { x: -95.0, y: 25.0 });
        assert_eq!(
            desired_board_holes(&document, &contours, "board"),
            projected
        );

        configuration.closure_mounts = None;
        assert!(classify_closure_mounts(&document, &contours, &configuration, false).is_empty());
    }
}
