//! Shared leaf helpers and validation for linked matrix layouts.

use crate::{matrix, model::*};
use std::collections::BTreeSet;

pub(super) const MIRRORED_COMPONENT_SOURCE: &str = "boardstudio.mirroredComponentSource";
pub(super) const MIRRORED_COMPONENT_SUBSTITUTE: &str = "boardstudio.mirroredComponentSubstitute";

pub(super) fn primary_member<'a>(doc: &'a ProjectDoc, id: &str) -> Option<(&'a Matrix, u32, u32)> {
    for matrix in &doc.matrices {
        if !matrix.part_ids.iter().any(|part| part == id) {
            continue;
        }
        if let Some(((row, column), _)) = matrix::cell_members(matrix)
            .into_iter()
            .find(|(_, member)| member == id)
        {
            return Some((matrix, row, column));
        }
    }
    None
}

/// Classify a generated companion the same way the solver places it: an explicit
/// constraint wins, then an authored pose, otherwise the companion follows its
/// key. The placement solver and the scene projection both read this mode, so the
/// precedence rule has one source.
pub fn companion_mode(doc: &ProjectDoc, companion_id: &str) -> MatrixCompanionMode {
    if let Some(constraint) = doc.constraint_driving_part(companion_id).ok().flatten() {
        return MatrixCompanionMode::Constrained {
            constraint_id: constraint.id().to_string(),
            source_part_id: constraint.source().to_string(),
        };
    }
    let authored = doc
        .parts
        .iter()
        .find(|part| part.id == companion_id)
        .is_some_and(|part| {
            part.properties.as_ref().is_some_and(|properties| {
                properties.get(matrix::OVERRIDE) == Some(&serde_json::json!(1))
            })
        });
    if authored {
        MatrixCompanionMode::Authored
    } else {
        MatrixCompanionMode::Follows
    }
}

/// Board-space position of the half frame a layout record belongs to: the split
/// axis offset by half the current spacing on the record's side. `None` for
/// unlinked layouts and legacy pairs without a stored gap. Neither record needs
/// to be in the document yet, so SetLayout can reframe against the incoming record.
pub(super) fn carrier_offset(doc: &ProjectDoc, layout: &Layout) -> Option<Vec2> {
    // A layout carrying the mirror link is always the mirror side: a link
    // source never carries a link of its own.
    if let Some(link) = layout.mirror_link.as_ref() {
        let gap = link.spacing.or(link.split_gap)?;
        return Some(Vec2 {
            x: link.axis_x + gap / 2.0,
            y: 0.0,
        });
    }
    let link = doc
        .layouts
        .iter()
        .filter_map(|other| other.mirror_link.as_ref())
        .find(|link| link.source_id == layout.id)?;
    let gap = link.spacing.or(link.split_gap)?;
    Some(Vec2 {
        x: link.axis_x - gap / 2.0,
        y: 0.0,
    })
}

pub fn validate(doc: &ProjectDoc) -> Result<(), String> {
    // Bound every matrix before any walk over its rows and columns below.
    for matrix in &doc.matrices {
        matrix::valid_dimensions(matrix)?;
    }
    if doc.layouts.is_empty() {
        return Ok(());
    }
    let mut ids = BTreeSet::new();
    let mut matrices = BTreeSet::new();
    let mut parts = BTreeSet::new();
    let mut linked = BTreeSet::new();
    for layout in &doc.layouts {
        if layout.id.trim().is_empty() || layout.name.trim().is_empty() || !ids.insert(&layout.id) {
            return Err("Layout names and identities must be present and unique".into());
        }
        let board = doc
            .boards
            .iter()
            .find(|board| board.id == layout.board_id)
            .ok_or("Layout board is missing")?;
        if layout.matrix_ids.is_empty()
            && !doc.mirrored_pairs.iter().any(|pair| {
                pair.destination
                    == boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(
                        layout.id.clone(),
                    )
            })
        {
            return Err("Layout matrix membership must be nonempty".into());
        }
        for id in &layout.matrix_ids {
            let matrix = matrix::evaluation::logical_matrix(id, doc)?;
            if !matrices.insert(matrix.id.clone()) || matrix.board_id.as_ref() != Some(&board.id) {
                return Err("Each layout must own distinct matrices on its board".into());
            }
        }
        for id in &layout.part_ids {
            if !parts.insert(id)
                || !board.part_ids.contains(id)
                || !doc.parts.iter().any(|part| &part.id == id)
                || doc
                    .matrices
                    .iter()
                    .any(|matrix| matrix.part_ids.contains(id))
            {
                return Err("Layout components must be independent parts on the same board".into());
            }
        }
        if let Some(link) = &layout.mirror_link {
            let source = doc
                .layouts
                .iter()
                .find(|other| other.id == link.source_id)
                .ok_or("Linked layout is missing")?;
            if !link.axis_x.is_finite()
                || source.id == layout.id
                || source.board_id != layout.board_id
                || source.mirror_link.is_some()
                || !linked.insert(&source.id)
                || !linked.insert(&layout.id)
            {
                return Err("A mirrored pair must link two distinct layouts on one board".into());
            }
            if link.split_gap.is_some_and(|gap| !gap.is_finite()) {
                return Err("Split gap must be finite".into());
            }
            if link.spacing.is_some_and(|spacing| !spacing.is_finite()) {
                return Err("Split spacing must be finite".into());
            }
            validate_link(doc, source, layout, link)?;
        }
    }
    for part in &doc.parts {
        if primary_member(doc, &part.id)
            .is_some_and(|(matrix, _, _)| partner(doc, &matrix.id).is_some())
            && doc.constraint_driving_part(&part.id)?.is_some()
        {
            return Err("Unlink the halves before constraining a linked key's position".into());
        }
    }
    Ok(())
}

pub(super) fn owns_member(doc: &ProjectDoc, layout: &Layout, id: &str) -> bool {
    layout.part_ids.iter().any(|member| member == id)
        || layout.matrix_ids.iter().any(|matrix_id| {
            let Ok(matrix) = matrix::evaluation::logical_matrix(matrix_id, doc) else {
                return false;
            };
            let Some(slot) = id.strip_prefix(&format!("matrix/{matrix_id}/r")) else {
                return false;
            };
            let (slot, assembly) = slot
                .split_once('/')
                .map_or((slot, None), |(slot, assembly)| (slot, Some(assembly)));
            let Some((row, column)) = slot.split_once('c') else {
                return false;
            };
            let (Ok(row), Ok(column)) = (row.parse::<u32>(), column.parse::<u32>()) else {
                return false;
            };
            row < matrix.rows
                && column < matrix.columns
                && assembly.is_none_or(|id| {
                    matrix.cells.iter().any(|cell| {
                        cell.row == row
                            && cell.column == column
                            && cell.assemblies.iter().any(|assembly| assembly.id == id)
                    })
                })
        })
}

fn validate_link(
    doc: &ProjectDoc,
    source: &Layout,
    target: &Layout,
    link: &LayoutMirrorLink,
) -> Result<(), String> {
    let mut sources = Vec::new();
    let mut targets = Vec::new();
    for record in &link.correspondences {
        let source_key = (record.kind, record.source_id.as_str());
        let target_key = (record.kind, record.mirror_id.as_str());
        if sources.contains(&source_key) || targets.contains(&target_key) {
            return Err(
                "Layout correspondences must have unique source and mirror identities".into(),
            );
        }
        sources.push(source_key);
        targets.push(target_key);
        let owned = match record.kind {
            MirroredItemKind::Matrix => {
                source.matrix_ids.contains(&record.source_id)
                    && target.matrix_ids.contains(&record.mirror_id)
            }
            MirroredItemKind::Part => {
                owns_member(doc, source, &record.source_id)
                    && owns_member(doc, target, &record.mirror_id)
            }
            _ => false,
        };
        if !owned {
            return Err("Layout correspondence has invalid ownership".into());
        }
    }
    if source
        .matrix_ids
        .iter()
        .any(|id| !sources.contains(&(MirroredItemKind::Matrix, id.as_str())))
    {
        return Err(
            "Linked Layout requires an explicit correspondence for every source matrix".into(),
        );
    }
    let mut overlays = Vec::new();
    for exception in &link.exceptions {
        let key = (exception.kind, exception.mirror_id.as_str());
        if overlays.contains(&key) {
            return Err("Layout exceptions must have unique identities".into());
        }
        overlays.push(key);
        let owned = match exception.kind {
            MirroredItemKind::Matrix => target.matrix_ids.contains(&exception.mirror_id),
            MirroredItemKind::Part => owns_member(doc, target, &exception.mirror_id),
            _ => false,
        };
        if !owned || (!targets.contains(&key) && exception.state != MirroredExceptionState::Local) {
            return Err("Layout exception has invalid ownership or no correspondence".into());
        }
    }
    Ok(())
}

pub fn partner(doc: &ProjectDoc, matrix_id: &str) -> Option<(String, f64)> {
    doc.layouts
        .iter()
        .filter_map(|layout| layout.mirror_link.as_ref())
        .find_map(|link| {
            link.correspondences.iter().find_map(|record| {
                if record.kind != MirroredItemKind::Matrix {
                    return None;
                }
                if record.source_id == matrix_id {
                    Some((record.mirror_id.clone(), link.axis_x))
                } else if record.mirror_id == matrix_id {
                    Some((record.source_id.clone(), link.axis_x))
                } else {
                    None
                }
            })
        })
}

/// The pair map of a vertical mirror line at `axis_x`: the reflection `x' = 2 * axis_x - x`.
pub fn axis_mapping(axis_x: f64) -> Pose2 {
    Pose2 {
        at: Vec2 {
            x: 2.0 * axis_x,
            y: 0.0,
        },
        rotation: 0.0,
    }
}

/// Key-edge to key-edge distance implied by board-coordinate geometry, measured
/// at the half-origin column: the source origin's key edge to its reflection.
/// This is the stored Split gap a legacy pair adopts on its first edit.
pub fn implied_gap(axis_x: f64, matrix: &Matrix) -> f64 {
    gap_from_origin(axis_x, matrix.origin.x, matrix.pitch.x, matrix.edge_gap)
}

pub(super) fn gap_from_origin(
    axis_x: f64,
    origin_x: f64,
    pitch_x: f64,
    edge_gap: Option<Vec2>,
) -> f64 {
    let edge = edge_gap
        .map(|gap| gap.x)
        .unwrap_or(crate::matrix::DEFAULT_EDGE_GAP_MM);
    2.0 * (axis_x - origin_x) - (pitch_x - edge)
}

/// The link, axis, stored gap, current spacing and side of the pair a matrix
/// belongs to: `true` when the matrix lives on the mirror layout.
/// Record-absent mirror members resolve through their correspondence.
fn pair_frame(doc: &ProjectDoc, matrix_id: &str) -> Option<(f64, Option<f64>, Option<f64>, bool)> {
    for layout in &doc.layouts {
        if let Some(link) = layout.mirror_link.as_ref()
            && layout.matrix_ids.iter().any(|id| id == matrix_id)
        {
            return Some((link.axis_x, link.split_gap, link.spacing, true));
        }
    }
    for layout in &doc.layouts {
        if layout.mirror_link.is_some() || !layout.matrix_ids.iter().any(|id| id == matrix_id) {
            continue;
        }
        let link = doc
            .layouts
            .iter()
            .filter_map(|other| other.mirror_link.as_ref())
            .find(|link| link.source_id == layout.id)?;
        return Some((link.axis_x, link.split_gap, link.spacing, false));
    }
    for layout in &doc.layouts {
        if let Some(link) = layout.mirror_link.as_ref()
            && link.correspondences.iter().any(|record| {
                record.kind == MirroredItemKind::Matrix && record.mirror_id == matrix_id
            })
        {
            return Some((link.axis_x, link.split_gap, link.spacing, true));
        }
    }
    None
}

/// The stored Split gap of the pair a matrix belongs to, if the pair has one.
pub fn pair_gap(doc: &ProjectDoc, matrix_id: &str) -> Option<f64> {
    pair_frame(doc, matrix_id).and_then(|(_, gap, _, _)| gap)
}

/// Board-space position of the half frame a matrix is placed in: the split
/// axis offset by half the current spacing (the adapted `max(stored gap,
/// minimum)`, or the stored gap before the first adaptive pass). `None` for
/// unlinked matrices and legacy pairs without a stored gap, whose origins
/// stay board-coordinate.
///
/// Ticket 17: the Layout canvas anchor badge reads this for the unanchored
/// matrix anchor (the half origin); evaluation applies the same offset.
pub fn half_offset(doc: &ProjectDoc, matrix_id: &str) -> Option<Vec2> {
    let (axis_x, gap, spacing, mirror_side) = pair_frame(doc, matrix_id)?;
    let gap = spacing.or(gap)?;
    Some(Vec2 {
        x: if mirror_side {
            axis_x + gap / 2.0
        } else {
            axis_x - gap / 2.0
        },
        y: 0.0,
    })
}

pub fn retune_driven_constraint(
    doc: &mut ProjectDoc,
    id: &str,
    board: crate::model::Pose2,
    turn: Option<f64>,
) -> Result<bool, String> {
    if !doc.parts.iter().any(|part| part.id == id) {
        return Ok(false);
    }
    match crate::constraints::retune_offset(doc, id, board.at, turn)? {
        None => Ok(false),
        Some(crate::constraints::Retune::Applied) => Ok(true),
        Some(crate::constraints::Retune::Mirror) => Err(format!(
            "Cannot move mirrored component because source {id} is controlled by a mirror constraint"
        )),
    }
}
