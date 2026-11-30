//! Component height and Case closure clearance geometry.
//!
//! The projection is a derived view: generated parts, definitions, references and
//! board/layout memberships are not another authoritative set of pair
//! relationships.

use super::{MechanicalTarget, keepouts::Band};
use crate::model::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const PART_PREFIX: &str = "case-closure/";
const DEFINITION_PREFIX: &str = "assembly-closure/definition/";
const MOUNTING_HOLE_SOURCE: &str = "ceoloide/mounting_hole_npth";
const MAX_SAFE_JS_INTEGER: u64 = 9_007_199_254_740_991;

/// Declared top-face interfaces for one part: authored `definition.top_interfaces`
/// win; generator-backed definitions that predate the metadata fall back to the
/// live footprint registry with merged (definition + part-override) parameters.
pub(super) fn resolve_top_interfaces(
    part: &Part,
    definition: &PartDefinition,
) -> Vec<TopInterface> {
    if !definition.top_interfaces.is_empty() {
        return definition.top_interfaces.clone();
    }
    let Some(generator) = definition.generator.as_ref() else {
        return Vec::new();
    };
    let mut parameters = generator.parameters.clone();
    if let Some(overrides) = &part.generator_parameters {
        parameters.extend(
            overrides
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
    }
    boardstudio_footprints::registry::top_interfaces(&generator.source, &parameters)
}

pub(super) fn nominal_part_height_mm(part: &Part, definition: &PartDefinition) -> Option<f64> {
    fn highest_top(bands: impl Iterator<Item = (f64, f64)>) -> Option<f64> {
        bands
            .filter(|(bottom, height)| bottom.is_finite() && height.is_finite() && *height > 0.0)
            .map(|(bottom, height)| bottom + height)
            .filter(|top| top.is_finite() && *top > 0.0)
            .reduce(f64::max)
    }

    let top_interfaces = resolve_top_interfaces(part, definition);
    highest_top(top_interfaces.iter().map(|i| (i.z_bottom, i.height)))
        // The MCU body height excludes the plug and fit space in its USB port interface.
        .or_else(|| super::ports::is_controller(definition).then_some(4.8))
        .or_else(|| {
            highest_top(
                definition
                    .port_interfaces
                    .iter()
                    .map(|i| (i.z_bottom, i.height)),
            )
        })
        .or_else(|| {
            let volumes = definition
                .mechanical_profile
                .as_ref()?
                .clearance_volumes
                .as_ref()?;
            highest_top(volumes.iter().map(|v| (v.z, v.height)))
        })
}

/// Return the length-prefixed mirror namespace of a projected standalone part.
fn mirrored_part_prefix(id: &str) -> Option<&str> {
    let (length, rest) = id.split_once('/')?;
    let after_pair = rest.get(length.parse::<usize>().ok()?..)?;
    let source = after_pair.strip_prefix("/part/")?;
    id.get(..id.len() - source.len())
}

pub(super) fn is_mirrored_part_id(id: &str) -> bool {
    mirrored_part_prefix(id).is_some()
}

pub(super) fn part_z_offset_mm(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<f64, String> {
    let mut current = part;
    let mut layers: Vec<(&str, &Part, f64, f64)> = Vec::new();
    let base = loop {
        if let Some(start) = layers.iter().position(|(id, ..)| *id == current.id) {
            let cycle: Vec<_> = layers[start..]
                .iter()
                .map(|(id, ..)| *id)
                .chain(std::iter::once(current.id.as_str()))
                .collect();
            return Err(format!("Part stack cycle: {}.", cycle.join(" -> ")));
        }
        let has_property = |key| {
            current
                .properties
                .as_ref()
                .is_some_and(|p| p.contains_key(key))
        };
        let standoff = match current.socket_kind() {
            Some(socket) => {
                socket
                    .validate()
                    .map_err(|reason| format!("Part {}: {reason}", current.id))?;
                socket.standoff_height_mm()
            }
            None if has_property("socket") => {
                return Err(format!(
                    "Part {} has an invalid socket specification.",
                    current.id
                ));
            }
            None => 0.0,
        };
        let Some(stack) = current.stacked_on() else {
            if has_property("stackedOn") {
                return Err(format!(
                    "Part {} has an invalid stacking specification.",
                    current.id
                ));
            }
            break standoff;
        };
        stack
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", current.id))?;
        let board = document.boards.iter().find(|board| board.id == board_id);
        let on_board = |id: &str| {
            board
                .filter(|board| board.part_ids.iter().any(|part_id| part_id == id))
                .and_then(|_| document.parts.iter().find(|part| part.id == id))
        };
        // On a board containing both halves, prefer the parent in the child's mirror namespace.
        let parent = mirrored_part_prefix(&current.id)
            .and_then(|prefix| on_board(&format!("{prefix}{}", stack.parent_part_id)))
            .or_else(|| on_board(&stack.parent_part_id))
            .ok_or_else(|| {
                format!(
                    "Part {} has missing stack parent {} on board {board_id}.",
                    current.id, stack.parent_part_id
                )
            })?;
        let current_band = definitions
            .get(current.definition_id.as_str())
            .map(|def| super::keepouts::component_band(current, def));
        let parent_band = definitions
            .get(parent.definition_id.as_str())
            .map(|def| super::keepouts::component_band(parent, def));
        if let (Some(cb), Some(pb)) = (current_band, parent_band)
            && cb != pb
        {
            return Err(format!(
                "Part {} cannot stack on parent {} on the opposite PCB face.",
                current.id, parent.id
            ));
        }
        layers.push((&current.id, parent, stack.clearance_z_mm, standoff));
        current = parent;
    };
    let offset =
        layers
            .into_iter()
            .rev()
            .try_fold(base, |offset, (_, parent, gap, standoff)| {
                let height = definitions
                    .get(parent.definition_id.as_str())
                    .and_then(|definition| nominal_part_height_mm(parent, definition))
                    .ok_or_else(|| format!("Stack parent {} has no nominal height.", parent.id))?;
                Ok::<_, String>(offset + height + gap + standoff)
            })?;
    if offset.is_finite() {
        Ok(offset)
    } else {
        Err(format!("Part {} has a non-finite stack height.", part.id))
    }
}

pub(super) fn synthesized_component_volume(
    part: &Part,
    definition: &PartDefinition,
    pcb_thickness: f64,
    offset: f64,
) -> Option<CaseOpening> {
    let height = nominal_part_height_mm(part, definition)?;
    let top_interfaces = resolve_top_interfaces(part, definition);
    let mut local_points: Vec<Vec2> = top_interfaces
        .iter()
        .filter(|interface| crate::geometry2d::is_finite_polygon(&interface.body))
        .flat_map(|interface| interface.body.iter().copied())
        .collect();
    let courtyard = definition.effective_courtyard(part.keycap);
    let points = if !local_points.is_empty() {
        if crate::geometry2d::is_finite_polygon(&courtyard.points) {
            local_points.extend(courtyard.points.iter().copied());
        }
        super::transform_part_points(part, &super::convex_envelope(local_points))
    } else if crate::geometry2d::is_finite_polygon(&courtyard.points) {
        super::transform_part_points(part, &courtyard.points)
    } else {
        return None;
    };
    let z = match super::keepouts::component_band(part, definition) {
        Band::PcbTop => offset,
        Band::PcbBottom => -pcb_thickness - offset - height,
    };
    (crate::geometry2d::is_finite_polygon(&points) && z.is_finite() && (z + height).is_finite())
        .then_some(CaseOpening { points, z, height })
}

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

fn pcb_mounts(configuration: &MechanicalConfiguration) -> impl Iterator<Item = (&Mount, bool)> {
    let suspension = configuration
        .mounts
        .iter()
        .filter(|_| configuration.mount != MechanicalMount::Gasket);
    configuration
        .closure_mounts
        .iter()
        .flatten()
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

pub(super) fn overlaps_pcb(at: Vec2, diameter: f64, contours: &[Contour]) -> bool {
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
                        &crate::matrix::layout::evaluated_part_pose(document, part),
                        part.side.clone(),
                    ),
                    at,
                ) < 0.001
        })
    })
}

pub(super) fn unsaved_pcb_holes(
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
pub(super) fn reconcile_pcb_requirements(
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
            if let Ok(inputs) = super::inputs::effective_inputs_inner(document, &[], &target, false)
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

pub(super) fn project_with_contours(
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
#[cfg(test)]
fn project_closure_clearance(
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
fn js_to_fixed_5(value: f64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        HardwareConfiguration, Layout, MechanicalConfiguration, MechanicalConstructionOwnership,
        Mount, PhysicalBoardInstance,
    };
    use crate::test_support::*;

    fn catalogue_part(source: &str) -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|definition| definition.id.strip_prefix("generator:") == Some(source))
            .unwrap()
    }

    #[test]
    fn mirrored_nice_view_stacks_on_the_mill_max_nice_nano_on_its_half() {
        use super::super::{MechanicalResolver, empty_assembly, keepouts::KeepoutKind};

        let nano = catalogue_part("ceoloide/mcu_nice_nano");
        let view = catalogue_part("ceoloide/display_nice_view");
        let original = part_at("mcu", &nano.id, 20.0, 30.0);
        let mut mirrored = part_at("5/right/part/mcu", &nano.id, 50.0, 30.0);
        mirrored.set_socket_kind(Some(SocketKind::MillMaxLow));
        let mut display = part_at("5/right/part/display", &view.id, 50.0, 30.0);
        display.set_stacked_on(Some(PartStackSpec {
            parent_part_id: original.id.clone(),
            clearance_z_mm: 0.5,
        }));
        let document = switch_document(vec![original, mirrored, display], vec![nano, view]);
        let mut config = rigid_configuration("board");
        config.disabled_auto_ports = vec!["mcu".into(), "5/right/part/mcu".into()];
        let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
        let mut resolver = MechanicalResolver {
            document: &document,
            config: &config,
            result: empty_assembly(document.revision, &contours),
        };
        let placement = resolver.prepare_placement(&document.boards[0], &contours, &contours);
        let display_id = &document.parts[2].id;
        let (_, volume) = placement
            .part_geometry
            .component_volumes
            .iter()
            .find(|(id, _)| id == display_id)
            .unwrap();
        assert_eq!((volume.z, volume.height), (2.5 + 4.8 + 0.5, 3.2));
        let ranges: Vec<_> = placement
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.owner == *display_id && entry.kind == KeepoutKind::ComponentBody)
            .map(|entry| entry.z_range)
            .collect();
        assert_eq!(ranges, [(2.5 + 4.8 + 0.5, 2.5 + 4.8 + 0.5 + 3.2)]);
    }

    #[test]
    fn invalid_part_stacks_emit_targeted_findings() {
        let nano = catalogue_part("ceoloide/mcu_nice_nano");
        let mut first = part_at("first", &nano.id, 30.0, 30.0);
        let mut second = part_at("second", &nano.id, 60.0, 30.0);
        second.set_stacked_on(Some(PartStackSpec {
            parent_part_id: first.id.clone(),
            clearance_z_mm: 0.0,
        }));
        let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
        for (parent, socket, fragments) in [
            (Some("missing"), None, ["missing", "board"]),
            (Some("second"), None, ["cycle", "first -> second -> first"]),
            (
                None,
                Some(SocketKind::Custom { height_mm: -0.5 }),
                ["socket", "height"],
            ),
        ] {
            first.set_stacked_on(parent.map(|parent| PartStackSpec {
                parent_part_id: parent.into(),
                clearance_z_mm: 0.0,
            }));
            first.set_socket_kind(socket);
            let mut document =
                switch_document(vec![first.clone(), second.clone()], vec![nano.clone()]);
            document.mechanical = Some(rigid_configuration("board"));
            let assembly = super::super::resolve(&document, &contours);
            assert!(
                assembly.diagnostics.iter().any(|finding| {
                    finding.id == "mechanical:part-stack:first"
                        && finding.severity == Severity::Error
                        && finding.target_ids == ["first"]
                        && fragments.iter().all(|text| finding.message.contains(text))
                }),
                "{:?}",
                assembly.diagnostics
            );
        }
    }

    fn case_floor(assembly: &MechanicalAssembly) -> f64 {
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .unwrap();
        bottom.body.z.unwrap() + bottom.body.thickness
    }

    #[test]
    fn backside_direct_mcu_lowers_the_floor_and_detects_an_overlapping_battery() {
        let nano = catalogue_part("ceoloide/mcu_nice_nano");
        let mut mcu = part_at("mcu", &nano.id, 50.0, 35.0);
        mcu.set_socket_kind(Some(SocketKind::Direct));
        let mut document = switch_document(vec![mcu], vec![nano]);
        let mut config = crate::test_support::configuration("board");
        config.architecture = Some(EnclosureArchitecture::Tray);
        config.disabled_auto_ports = vec!["mcu".into()];
        document.mechanical = Some(config);
        let contours = [rectangle(0.0, 0.0, 100.0, 70.0)];
        let front = super::super::resolve(&document, &contours);
        document.parts[0].side = Side::Back;
        let back = super::super::resolve(&document, &contours);
        assert!(!back.generation_blocked, "{:?}", back.diagnostics);
        assert_close(case_floor(&back), -1.6 - 4.8);
        assert!(case_floor(&back) < case_floor(&front));

        let at = document.parts[0].pose.at;
        document.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
            at,
            cable_exit: Vec2 {
                x: at.x + 8.0,
                y: at.y,
            },
            size: Vec3 {
                x: 12.0,
                y: 12.0,
                z: 3.0,
            },
            cable_width: None,
        });
        let blocked = super::super::resolve(&document, &contours);
        assert!(
            blocked.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:component-battery:mcu"
                    && finding.target_ids == ["mcu", "battery"]
            }),
            "{:?}",
            blocked.diagnostics
        );
    }

    #[test]
    fn floating_pcb_gasket_floor_clears_backside_mcu_during_travel() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
        ))
        .unwrap();
        let mut document: ProjectDoc = serde_json::from_value(fixture["document"].clone()).unwrap();
        let contours: Vec<Contour> = serde_json::from_value(fixture["contours"].clone()).unwrap();
        let nano = catalogue_part("ceoloide/mcu_nice_nano");
        let mut mcu = part_at("mcu", &nano.id, 50.0, 35.0);
        mcu.side = Side::Back;
        document.boards[0].part_ids.push(mcu.id.clone());
        document.parts.push(mcu);
        document.definitions.push(nano);
        let config = document.mechanical.as_mut().unwrap();
        config.disabled_auto_ports = vec!["mcu".into()];
        let expected_floor = -document.boards[0].thickness
            - 4.8
            - config.gasket_travel.unwrap()
            - config.internal_gasket.as_ref().unwrap().tolerance;
        let assembly = super::super::resolve(&document, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert_close(case_floor(&assembly), expected_floor);
    }

    fn configuration(
        board_id: &str,
        mounts: Vec<Mount>,
        clearance: f64,
    ) -> MechanicalConfiguration {
        let mut configuration = rigid_configuration(board_id);
        configuration.battery_height = 0.0;
        configuration.bottom_foam_thickness = 0.5;
        configuration.bottom_thickness = 2.0;
        configuration.plate_to_pcb = 3.0;
        configuration.clearance = clearance;
        configuration.closure_mounts = Some(mounts);
        configuration
    }

    fn mount(at: Vec2, kind: MountKind, hole: f64, boss: Option<f64>) -> Mount {
        Mount {
            id: "mount".into(),
            at,
            kind,
            hole_diameter: hole,
            boss_diameter: boss,
            height: None,
        }
    }

    fn flipped_instance(mechanical: Option<MechanicalConfiguration>) -> PhysicalBoardInstance {
        PhysicalBoardInstance {
            mechanical_disabled: false,
            mechanical_identity_reservation: None,
            id: "right".into(),
            name: "Right".into(),
            board_id: "board".into(),
            half: "right".into(),
            role: "peripheral".into(),
            flipped: true,
            controller_part_id: None,
            construction_ownership: MechanicalConstructionOwnership::Legacy,
            mechanical,
        }
    }

    #[test]
    fn key_rounding_matches_javascript_fixed_decimal_behavior() {
        assert_eq!(js_to_fixed_5(-0.0), "0.00000");
        assert_eq!(js_to_fixed_5(-0.0000001), "-0.00000");
        assert_eq!(js_to_fixed_5(0.015625), "0.01563");
        assert_eq!(js_to_fixed_5(-0.015625), "-0.01563");
        assert_eq!(js_to_fixed_5(1e21), "1e+21");
        assert_eq!(js_to_fixed_5(-1e21), "-1e+21");
    }

    #[test]
    fn projects_canonical_and_flipped_instance_union_and_preserves_other_parts() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.boards.push(board(
            "board",
            vec!["authored".into(), "case-closure/stale".into()],
            1.6,
        ));
        document
            .boards
            .push(board("other-board", vec!["other-authored".into()], 1.6));
        document.definitions.push(mounting_hole_template());
        document
            .parameters
            .insert("unrelated".into(), serde_json::json!({"preserve": true}));
        document.parts.push(part_full(
            "authored",
            "authored-def",
            "MH4294967295",
            4.0,
            5.0,
            0.0,
            Side::Front,
        ));
        document.layouts.push(Layout {
            id: "layout".into(),
            name: "Layout".into(),
            board_id: "board".into(),
            matrix_ids: vec!["matrix".into()],
            part_ids: vec!["authored".into(), "case-closure/stale".into()],
            mirror_link: None,
        });
        document.parts.push(part_full(
            "case-closure/stale",
            "stale",
            "MH88",
            0.0,
            0.0,
            0.0,
            Side::Front,
        ));
        document.mechanical = Some(configuration(
            "board",
            vec![mount(
                Vec2 { x: 10.0, y: 20.0 },
                MountKind::Boss,
                2.2,
                Some(5.0),
            )],
            0.3,
        ));
        document.hardware = Some(HardwareConfiguration {
            instances: vec![flipped_instance(Some(configuration(
                "board",
                vec![mount(
                    Vec2 {
                        x: -10.000001,
                        y: 20.000001,
                    },
                    MountKind::Boss,
                    2.2,
                    Some(7.0),
                )],
                0.3,
            )))],
            ..HardwareConfiguration::default()
        });

        let template = mounting_hole_template();
        let projected = project_closure_clearance(&document, &template).unwrap();
        let generated = projected
            .parts
            .iter()
            .find(|part| part.id.starts_with(PART_PREFIX))
            .unwrap();
        assert_eq!(
            generated.pose.at,
            Vec2 {
                x: 10.000001,
                y: 20.000001
            }
        );
        assert_eq!(generated.reference, "MH4294967296");
        let definition = projected
            .definitions
            .iter()
            .find(|definition| definition.id == generated.definition_id)
            .unwrap();
        let expected_definition = serde_json::from_value::<PartDefinition>(serde_json::json!({
            "id": generated.definition_id.clone(),
            "name": "mounting hole npth",
            "kind": "custom",
            "pads": [{"id":"pad-0", "number":"", "at":{"x":0,"y":0},
                "size":{"x":7.6,"y":7.6}, "shape":"circle", "drill":7.6,
                "plated":false, "rotation":0}],
            "courtyard": definition.courtyard,
            "envelopeSource":{"courtyard":"generated"},
            "generator":{"source":"ceoloide/mounting_hole_npth", "version":"bundled-1",
                "parameters":{"hole_drill":7.6, "hole_size":7.6}}
        }))
        .unwrap();
        assert_eq!(definition, &expected_definition);
        assert!(definition.courtyard.len() > 4);
        assert!(
            definition
                .courtyard
                .iter()
                .all(|point| { (4.05..4.061).contains(&point.x.hypot(point.y)) })
        );
        assert!(projected.definitions.contains(&template));
        assert_eq!(projected.boards[0].part_ids.len(), 2);
        assert_eq!(projected.boards[0].part_ids[0], "authored");
        assert_eq!(projected.boards[0].part_ids[1], generated.id);
        assert_eq!(projected.boards[1].part_ids.len(), 1);
        assert_eq!(projected.boards[1].part_ids[0], "other-authored");
        assert_eq!(projected.layouts[0].part_ids.len(), 1);
        assert_eq!(projected.layouts[0].part_ids[0], "authored");
        assert_eq!(projected.parameters, document.parameters);
        assert!(
            document
                .parts
                .iter()
                .any(|part| part.id == "case-closure/stale")
        );
        assert_eq!(
            projected
                .parts
                .iter()
                .filter(|part| part.id.starts_with(PART_PREFIX))
                .count(),
            1
        );
    }

    #[test]
    fn screw_clearance_uses_hole_diameter_and_empty_mounts_remove_owned_projection() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.boards.push(board("board", vec![], 1.6));
        document.mechanical = Some(configuration(
            "board",
            vec![mount(
                Vec2 { x: 1.0, y: 2.0 },
                MountKind::Hole,
                2.7,
                Some(9.0),
            )],
            4.0,
        ));
        let first = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
        let part = first
            .parts
            .iter()
            .find(|part| part.id.starts_with(PART_PREFIX))
            .unwrap();
        assert_eq!(
            first
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
                .unwrap()
                .pads[0]
                .drill,
            Some(2.7)
        );
        let mut explicit_empty = first.clone();
        explicit_empty.mechanical.as_mut().unwrap().closure_mounts = Some(vec![]);
        let empty = project_closure_clearance(&explicit_empty, &mounting_hole_template()).unwrap();
        assert!(
            empty
                .parts
                .iter()
                .all(|part| !part.id.starts_with(PART_PREFIX))
        );
        assert!(
            empty
                .definitions
                .iter()
                .all(|definition| !definition.id.starts_with(DEFINITION_PREFIX))
        );
        assert!(empty.boards[0].part_ids.is_empty());
    }

    #[test]
    fn an_unresolvable_instance_does_not_abort_other_boards_clearance_projection() {
        use crate::model::HardwareTransport;

        let mut document = ProjectDoc::empty("doc", "Fixture");
        let healthy = [("left", "board-left", 3.0), ("right", "board-right", 7.0)];
        document.boards = healthy
            .iter()
            .map(|(_, board_id, _)| board(board_id, vec![], 1.6))
            .collect();
        let mut instances = healthy
            .map(|(id, board_id, x)| {
                instance(
                    id,
                    board_id,
                    MechanicalConstructionOwnership::Local,
                    Some(configuration(
                        board_id,
                        vec![mount(Vec2 { x, y: 2.0 }, MountKind::Hole, 2.2, None)],
                        0.0,
                    )),
                )
            })
            .to_vec();
        // A legacy member can use another instance's construction, so this
        // member reaches input resolution even without saved local settings.
        instances.insert(
            1,
            instance(
                "broken",
                "missing-board",
                MechanicalConstructionOwnership::Legacy,
                None,
            ),
        );
        document.hardware = Some(hardware(instances, None, HardwareTransport::None));

        let projected = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
        assert_eq!(projected.parts.len(), 2);
        for (board, x) in projected.boards.iter().zip([3.0, 7.0]) {
            let [part_id] = board.part_ids.as_slice() else {
                panic!("expected one clearance part for {}", board.id);
            };
            assert!(part_id.starts_with(&format!("{PART_PREFIX}{}/", board.id)));
            let part = projected
                .parts
                .iter()
                .find(|part| part.id == *part_id)
                .unwrap();
            assert_eq!(part.pose.at, Vec2 { x, y: 2.0 });
        }
    }

    #[test]
    fn positive_and_negative_zero_deduplicate_to_one_js_compatible_key() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.boards.push(board("board", vec![], 1.6));
        document.mechanical = Some(configuration(
            "board",
            vec![mount(Vec2 { x: -0.0, y: 0.0 }, MountKind::Hole, 2.2, None)],
            0.0,
        ));
        document.hardware = Some(HardwareConfiguration {
            instances: vec![flipped_instance(Some(configuration(
                "board",
                vec![mount(Vec2 { x: 0.0, y: 0.0 }, MountKind::Hole, 2.2, None)],
                0.0,
            )))],
            ..HardwareConfiguration::default()
        });

        let projected = project_closure_clearance(&document, &mounting_hole_template()).unwrap();
        let generated = projected
            .parts
            .iter()
            .filter(|part| part.id.starts_with(PART_PREFIX))
            .collect::<Vec<_>>();
        assert_eq!(generated.len(), 1);
        assert_eq!(generated[0].id, "case-closure/board/0.00000/0.00000");
    }

    #[test]
    fn suspension_hole_mounts_project_pcb_holes_for_tray_and_rigid() {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.outline.push(OutlineFeature::Rect {
            anchor_part_id: None,
            id: "outline".into(),
            center: Vec2 { x: 10.0, y: 10.0 },
            size: Vec2 { x: 20.0, y: 20.0 },
            radius: 0.0,
            rotation: None,
            operation: Operation::Add,
        });
        document.boards.push(board("board", vec![], 1.6));
        document.boards[0].outline_ids = vec!["outline".into()];
        let mut tray = configuration("board", vec![], 0.2);
        tray.mount = MechanicalMount::Tray;
        tray.closure_mounts = Some(vec![]);
        tray.mounts = vec![mount(
            Vec2 { x: 2.0, y: 3.0 },
            MountKind::Hole,
            2.2,
            Some(4.8),
        )];
        document.mechanical = Some(tray);
        let contours = [Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 20.0, y: 0.0 },
                Vec2 { x: 20.0, y: 20.0 },
                Vec2 { x: 0.0, y: 20.0 },
            ],
        }];
        assert!(
            unsaved_pcb_holes(&document, document.mechanical.as_ref().unwrap(), &contours)
                .is_some()
        );
        let projected_tray =
            project_closure_clearance(&document, &mounting_hole_template()).unwrap();
        let tray_part = projected_tray
            .parts
            .iter()
            .find(|part| part.id.starts_with(PART_PREFIX))
            .unwrap();
        assert_eq!(
            projected_tray
                .definitions
                .iter()
                .find(|def| def.id == tray_part.definition_id)
                .unwrap()
                .pads[0]
                .drill,
            Some(2.2)
        );
        assert!(
            unsaved_pcb_holes(
                &projected_tray,
                projected_tray.mechanical.as_ref().unwrap(),
                &contours
            )
            .is_none()
        );

        let mut rigid = configuration("board", vec![], 0.2);
        rigid.closure_mounts = Some(vec![]);
        rigid.mounts = vec![mount(
            Vec2 { x: 4.0, y: 5.0 },
            MountKind::Hole,
            2.2,
            Some(4.8),
        )];
        document.mechanical = Some(rigid);
        let projected_rigid =
            project_closure_clearance(&document, &mounting_hole_template()).unwrap();
        let rigid_part = projected_rigid
            .parts
            .iter()
            .find(|part| part.id.starts_with(PART_PREFIX))
            .unwrap();
        assert_eq!(
            projected_rigid
                .definitions
                .iter()
                .find(|def| def.id == rigid_part.definition_id)
                .unwrap()
                .pads[0]
                .drill,
            Some(5.2)
        );
    }
}
