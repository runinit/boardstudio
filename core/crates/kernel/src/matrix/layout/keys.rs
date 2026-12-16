//! Key moves, assembly placements, and constraint reconciliation.

use super::adoption::{evaluated_part_pose, stored_part_pose};
use super::helpers::{companion_mode, primary_member, retune_driven_constraint};
use super::reflection::{exception_state, omitted};
use crate::{matrix, model::*};
use std::collections::{BTreeMap, BTreeSet};

/// Whether `id` is a matrix key: the primary member of a cell, never a companion of one.
pub fn is_matrix_key(doc: &ProjectDoc, id: &str) -> bool {
    primary_member(doc, id).is_some()
}

/// Numeric moves and keyboard nudges must update the same parametric geometry
/// as pointer edits; absolute part overrides would break the next linked edit.
pub fn move_keys(
    doc: &mut ProjectDoc,
    positions: &[Position],
) -> Result<(Vec<String>, BTreeSet<String>), String> {
    let before: BTreeMap<_, _> = doc
        .parts
        .iter()
        .map(|part| (part.id.clone(), part.pose))
        .collect();
    let mut matrices = BTreeMap::new();
    let mut handled = BTreeSet::new();
    let mut unchanged = BTreeSet::new();
    let mut carried = Vec::new();
    let mut constrained = Vec::new();
    for position in positions {
        let Some((source, row, column)) = primary_member(doc, &position.id) else {
            continue;
        };
        let part = doc
            .parts
            .iter()
            .find(|part| part.id == position.id)
            .ok_or("Key is missing")?;
        if part.locked == Some(true) {
            return Err(format!("Part {} is locked", part.id));
        }
        if !position.at.x.is_finite() || !position.at.y.is_finite() {
            return Err("Position must be finite".into());
        }
        if position.at == part.pose.at {
            handled.insert(position.id.clone());
            unchanged.insert(position.id.clone());
            continue;
        }
        if let Some(constraint) = doc.constraint_driving_part(&position.id)? {
            if constraint.is_mirror() {
                return Err(crate::constraints::mirror_drag_refusal(&position.id));
            }
            let mut pose = part.pose;
            pose.at = position.at;
            constrained.push((position.id.clone(), pose));
        }
        let matrix = matrices
            .entry(source.id.clone())
            .or_insert_with(|| source.clone());
        let displacement = Vec2 {
            x: position.at.x - part.pose.at.x,
            y: position.at.y - part.pose.at.y,
        };
        let cell = source
            .cells
            .iter()
            .find(|cell| cell.row == row && cell.column == column);
        if let Some(cell) = cell {
            for assembly in &cell.assemblies {
                let id = matrix::companion_id(&position.id, &assembly.id);
                if positions.iter().any(|position| position.id == id)
                    || doc.constraint_driving_part(&id).ok().flatten().is_some()
                {
                    continue;
                }
                if let Some(companion) = doc.parts.iter().find(|part| part.id == id)
                    && companion.properties.as_ref().is_some_and(|properties| {
                        properties.get(matrix::OVERRIDE) == Some(&serde_json::json!(1))
                    })
                {
                    let mut pose = companion.pose;
                    pose.at.x += displacement.x;
                    pose.at.y += displacement.y;
                    carried.push((id, pose));
                }
            }
        }
        // Older absolute key moves are absorbed into the cell's parametric offset.
        let evaluated = matrix::evaluated(source, doc)?;
        let generated = matrix::evaluation::cell_pose(&evaluated, row, column)?.at;
        let delta = Vec2 {
            x: position.at.x - generated.x,
            y: position.at.y - generated.y,
        };
        let frame = &evaluated
            .cells
            .iter()
            .find(|c| c.row == row as usize && c.column == column as usize)
            .ok_or("Key frame is missing")?
            .offset_frame;
        let local = matrix::evaluation::inverse_offset(frame, delta);
        let cell = matrix::cell_mut(matrix, row, column);
        let offset = cell.offset.unwrap_or_default();
        cell.offset = Some(Vec2 {
            x: offset.x + local.x,
            y: offset.y + local.y,
        });
        handled.insert(position.id.clone());
    }
    let mut changed = vec![];
    for part in &mut doc.parts {
        if handled.contains(&part.id)
            && !unchanged.contains(&part.id)
            && let Some(properties) = &mut part.properties
        {
            properties.remove(matrix::OVERRIDE);
        }
    }
    for (id, pose) in constrained.into_iter().chain(carried) {
        let turn = doc
            .parts
            .iter()
            .find(|part| part.id == id)
            .map(|part| pose.rotation - evaluated_part_pose(doc, part).rotation);
        retune_driven_constraint(doc, &id, pose, turn)?;
        let stored = stored_part_pose(doc, &id, pose);
        if let Some(part) = doc.parts.iter_mut().find(|part| part.id == id) {
            part.pose = stored;
        }
        changed.push(id);
    }
    for matrix in matrices.values() {
        changed.extend(matrix::set_matrix(doc, matrix)?);
    }
    changed.retain(|id| {
        before.get(id).is_none_or(|pose| {
            doc.parts
                .iter()
                .find(|part| &part.id == id)
                .is_none_or(|part| part.pose != *pose)
        })
    });
    Ok((changed, handled))
}

pub struct AssemblyPlacement {
    pub parent_id: String,
    pub local_pose: Pose2,
    pub authored_pose: Option<Pose2>,
    pub mode: MatrixCompanionMode,
}

pub fn assembly_placements(
    doc: &ProjectDoc,
    explicit: &[Position],
) -> BTreeMap<String, AssemblyPlacement> {
    let parts: BTreeMap<_, _> = doc
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let mut placements = BTreeMap::new();
    for matrix in &doc.matrices {
        for cell in &matrix.cells {
            if !cell.enabled || cell.deleted {
                continue;
            }
            let parent_id = matrix::member_id(&matrix.id, cell.row, cell.column);
            let Some(parent) = parts.get(parent_id.as_str()) else {
                continue;
            };
            for assembly in &cell.assemblies {
                let id = matrix::companion_id(&parent_id, &assembly.id);
                if explicit.iter().any(|position| position.id == id) {
                    continue;
                }
                let Some(companion) = parts.get(id.as_str()) else {
                    continue;
                };
                let mode = companion_mode(doc, &id);
                let authored = matches!(mode, MatrixCompanionMode::Authored);
                let local_pose = if authored {
                    let (sin, cos) = parent.pose.rotation.to_radians().sin_cos();
                    let dx = companion.pose.at.x - parent.pose.at.x;
                    let dy = companion.pose.at.y - parent.pose.at.y;
                    Pose2 {
                        at: Vec2 {
                            x: dx * cos + dy * sin,
                            y: -dx * sin + dy * cos,
                        },
                        rotation: companion.pose.rotation - parent.pose.rotation,
                    }
                } else {
                    Pose2 {
                        at: assembly.offset,
                        rotation: assembly.rotation.unwrap_or(0.0),
                    }
                };
                placements.insert(
                    id,
                    AssemblyPlacement {
                        parent_id: parent_id.clone(),
                        local_pose,
                        authored_pose: authored.then_some(companion.pose),
                        mode,
                    },
                );
            }
        }
    }
    placements
}

pub fn reconcile_constraint_keys(
    doc: &mut ProjectDoc,
    moves: &BTreeMap<String, (Pose2, Pose2)>,
    solved: &BTreeMap<String, Pose2>,
) -> Result<Vec<String>, String> {
    let mut matrices = BTreeMap::new();
    for (id, (_, next)) in moves {
        let Some((source, row, column)) = primary_member(doc, id) else {
            continue;
        };
        let evaluated = matrix::evaluated(source, doc)?;
        let geometry = evaluated
            .cells
            .iter()
            .find(|c| c.row == row as usize && c.column == column as usize)
            .ok_or("Key frame is missing")?;
        let local = matrix::evaluation::inverse_offset(
            &geometry.offset_frame,
            Vec2 {
                x: next.at.x - geometry.pose.at.x,
                y: next.at.y - geometry.pose.at.y,
            },
        );
        let matrix = matrices
            .entry(source.id.clone())
            .or_insert_with(|| source.clone());
        let cell = matrix::cell_mut(matrix, row, column);
        let offset = cell.offset.unwrap_or_default();
        cell.offset = Some(Vec2 {
            x: offset.x + local.x,
            y: offset.y + local.y,
        });
        let sign = if matches!(source.mirror, Some(Mirror::X | Mirror::Y)) {
            -1.0
        } else {
            1.0
        };
        cell.rotation = Some(
            cell.rotation.unwrap_or_default() + sign * (next.rotation - geometry.pose.rotation),
        );
    }
    let mut changed = Vec::new();
    for matrix in matrices.values() {
        changed.extend(matrix::set_matrix(doc, matrix)?);
    }
    // The combined dependency solver owns final poses, including independently
    // constrained and explicitly positioned companions overwritten by generation.
    // Solved poses are board-space; storage converts back to the half frame.
    for index in 0..doc.parts.len() {
        let id = doc.parts[index].id.clone();
        if let Some(pose) = solved.get(&id) {
            doc.parts[index].pose = stored_part_pose(doc, &id, *pose);
        }
    }
    Ok(changed)
}

/// Ticket 21: an Omitted matrix has no independent storage state — it
/// follows its source live and rejoins to adopt it. Refuse direct storage
/// edits naming it (or its absent members) instead of silently diverging
/// the live record or losing the edit when rejoining.
pub fn refuse_omitted_storage_edit(
    doc: &ProjectDoc,
    matrix_id: &str,
    cells: &[(u32, u32)],
) -> Result<(), String> {
    if exception_state(doc, MirroredItemKind::Matrix, matrix_id)
        == Some(MirroredExceptionState::Omitted)
    {
        return Err(format!(
            "Matrix {matrix_id} is Omitted and follows its source; Rejoin it to edit"
        ));
    }
    for (row, column) in cells {
        let key_id = crate::matrix::member_id(matrix_id, *row, *column);
        if omitted(doc, matrix_id, &key_id) {
            return Err(format!(
                "Key {key_id} is Omitted and follows its source; Rejoin it to edit"
            ));
        }
    }
    Ok(())
}
