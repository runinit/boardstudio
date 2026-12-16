//! Core-owned single-key anchor transactions: Add, change and Detach.
//!
//! Evaluation order, Follow filtering and pose materialization live in
//! `evaluation`/`kernel`; this module owns the stored graph. Validation refuses
//! self-references, cycles, cross-board/cross-Layout targets, missing keys and
//! constraint-driven anchor keys before any mutation, so a refused edit leaves
//! the document, revision and history unchanged. Removal and compaction keep
//! dependants attached to their physical key or detach them with their frame.

use super::{evaluation, layout, member_id};
use crate::model::*;
use std::collections::BTreeSet;

fn part_key_id(part: &AnchorPart) -> String {
    member_id(&part.matrix_id, part.row, part.column)
}

/// Matrices depending on `target_id` through any anchor target: the single
/// key, or any aggregate part. Per-part index remapping stays with the
/// lifecycle slice; the guards below only find (and safely detach)
/// aggregate dependants so part edits never dangle them silently.
fn dependants(doc: &ProjectDoc, target_id: &str) -> Vec<(String, MatrixAnchor)> {
    doc.matrices
        .iter()
        .filter_map(|matrix| {
            let anchor = matrix.anchor.clone()?;
            anchor
                .targets()
                .iter()
                .any(|part| part.matrix_id == target_id)
                .then(|| (matrix.id.clone(), anchor))
        })
        .collect()
}

fn owning_layout<'a>(doc: &'a ProjectDoc, owner_id: &str) -> Option<&'a Layout> {
    doc.layouts
        .iter()
        .find(|layout| layout.matrix_ids.iter().any(|id| id == owner_id))
}

/// Refuse anything that is not a same-board, same-Layout, live, non-driven key
/// outside the owner's own anchor chain. `owner_layout` is `None` while an Add
/// has not joined a Layout yet; the owner then joins its target's Layout.
fn validate_target(
    doc: &ProjectDoc,
    owner_id: &str,
    owner_layout: Option<&str>,
    anchor: &MatrixAnchor,
) -> Result<(), String> {
    // Every guard runs per part: the single key, or each aggregate part.
    // Empty lists and intersect arity refuse here, before any mutation, in
    // the ticket-19 atomic style (ref+aggregate coexistence and unknown
    // methods stay refused at admission, which every public route passes
    // through); the cycle walk below already covers part edges so a 2-cycle
    // or self-part through any part refuses atomically here.
    if let Some(aggregate) = &anchor.aggregate {
        if aggregate.parts.is_empty() {
            return Err(format!(
                "Matrix {owner_id} aggregate anchor needs at least one part"
            ));
        }
        if aggregate.method == AggregateMethod::Intersect && aggregate.parts.len() != 2 {
            return Err(format!(
                "Matrix {owner_id} intersect aggregate needs exactly two parts, got {}",
                aggregate.parts.len()
            ));
        }
    }
    for part in anchor.targets() {
        if part.matrix_id == owner_id {
            return Err(format!("Matrix {owner_id} cannot anchor to itself"));
        }
        let target = evaluation::logical_matrix(&part.matrix_id, doc).map_err(|_| {
            format!(
                "Matrix {owner_id} anchor target {} is missing",
                part.matrix_id
            )
        })?;
        match owner_layout {
            Some(layout_id) => {
                let owner_board = doc
                    .matrices
                    .iter()
                    .find(|matrix| matrix.id == owner_id)
                    .and_then(|matrix| matrix.board_id.clone());
                let same_layout = doc
                    .layouts
                    .iter()
                    .find(|layout| layout.id == layout_id)
                    .is_some_and(|layout| layout.matrix_ids.contains(&target.id));
                if !same_layout || target.board_id != owner_board {
                    return Err(format!(
                        "Matrix {owner_id} anchor must stay on the same board and Layout"
                    ));
                }
            }
            None => {
                if owning_layout(doc, &target.id).is_none() {
                    return Err(format!(
                        "Anchored matrix {owner_id} must belong to a Layout"
                    ));
                }
            }
        }
        if part.row >= target.rows || part.column >= target.columns {
            return Err(format!(
                "Matrix {owner_id} anchor key {} is missing",
                part_key_id(&part)
            ));
        }
        let key_id = part_key_id(&part);
        if doc.constraint_driving_part(&key_id)?.is_some() {
            return Err(format!(
                "Matrix {owner_id} anchor key {key_id} is constraint-driven"
            ));
        }
    }
    // Cycle walk over the union of part targets: any path back to the owner
    // through single keys or aggregate parts refuses naming the owner.
    let mut stack: Vec<String> = anchor
        .targets()
        .iter()
        .map(|part| part.matrix_id.clone())
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(cursor) = stack.pop() {
        if cursor == owner_id {
            return Err(format!("Matrix anchor cycle at {owner_id}"));
        }
        if !seen.insert(cursor.clone()) {
            continue;
        }
        if let Some(next) = doc
            .matrices
            .iter()
            .find(|matrix| matrix.id == cursor)
            .and_then(|matrix| matrix.anchor.as_ref())
        {
            stack.extend(next.targets().iter().map(|part| part.matrix_id.clone()));
        }
    }
    Ok(())
}

/// Create a 1x3 matrix in the anchor target's Layout and board at relative
/// Origin (0, -pitch.y) with every Follow component, then materialize it.
pub fn add(doc: &mut ProjectDoc, id: &str, anchor: &MatrixAnchor) -> Result<Vec<String>, String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err("Matrix ID must use letters, digits, _ or -".into());
    }
    if doc.matrices.iter().any(|matrix| matrix.id == id) {
        return Err(format!("Duplicate matrix identity {id:?}"));
    }
    validate_target(doc, id, None, anchor)?;
    // The board/pitch/template come from the first part; validation above
    // already proved every part lives on the same board and Layout (and that
    // an aggregate list is non-empty).
    let template = anchor.targets()[0].clone();
    let target = evaluation::logical_matrix(&template.matrix_id, doc).map_err(|_| {
        format!(
            "Matrix {id} anchor target {} is missing",
            template.matrix_id
        )
    })?;
    let layout_id = owning_layout(doc, &target.id)
        .ok_or_else(|| format!("Matrix anchor target {} has no owning layout", target.id))?
        .id
        .clone();
    // Only the source is stored. Projection supplies the counterpart and
    // maps the anchor to the derived matrix in the destination layout.
    let matrix = Matrix {
        id: id.into(),
        name: None,
        rows: 1,
        columns: 3,
        pitch: target.pitch,
        origin: Vec2 {
            x: 0.0,
            y: -target.pitch.y,
        },
        definition_id: target.definition_id.clone(),
        part_ids: vec![],
        board_id: target.board_id.clone(),
        mirror: None,
        rotation: None,
        edge_gap: target.edge_gap,
        diode_direction: target.diode_direction,
        row_layout: vec![],
        column_layout: vec![],
        anchor: Some(anchor.clone()),
        cells: vec![],
    };
    let layout = doc
        .layouts
        .iter_mut()
        .find(|layout| layout.id == layout_id)
        .ok_or_else(|| format!("Matrix layout {layout_id} is missing"))?;
    layout.matrix_ids.push(id.into());
    super::set_matrix(doc, &matrix)
}

/// Re-target one matrix's anchor and Follow subset atomically.
pub fn set_anchor(
    doc: &mut ProjectDoc,
    matrix_id: &str,
    anchor: &MatrixAnchor,
) -> Result<Vec<String>, String> {
    let current = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == matrix_id)
        .ok_or("Matrix not found")?;
    if current.anchor.as_ref() == Some(anchor) {
        return Ok(vec![]);
    }
    let layout_id = owning_layout(doc, matrix_id)
        .ok_or_else(|| format!("Anchored matrix {matrix_id} must belong to a Layout"))?
        .id
        .clone();
    validate_target(doc, matrix_id, Some(&layout_id), anchor)?;
    let mut next = current.clone();
    next.anchor = Some(anchor.clone());
    super::set_matrix(doc, &next)
}

/// Clear the anchor while preserving the evaluated world frame.
pub fn detach(doc: &mut ProjectDoc, matrix_id: &str) -> Result<Vec<String>, String> {
    let current = doc
        .matrices
        .iter()
        .find(|matrix| matrix.id == matrix_id)
        .ok_or("Matrix not found")?
        .clone();
    if current.anchor.is_none() {
        return Err(format!("Matrix {matrix_id} has no anchor to detach"));
    }
    let frame = evaluation::evaluate(&current, doc)
        .map_err(|message| message.to_string())?
        .frame;
    let mut next = current.clone();
    next.anchor = None;
    // The evaluated frame is board-space; half-frame storage is relative to
    // the half offset, so a stored-gap detach keeps the world pose by
    // re-expressing it.
    next.origin = match layout::half_offset(doc, matrix_id) {
        Some(offset) => Vec2 {
            x: frame.origin.x - offset.x,
            y: frame.origin.y - offset.y,
        },
        None => frame.origin,
    };
    next.rotation = if frame.rotation == 0.0 {
        None
    } else {
        Some(frame.rotation)
    };
    super::set_matrix(doc, &next)
}

/// Detach every matrix anchored to `target_id`, keeping each current world
/// frame. Call before the target matrix disappears.
pub fn detach_dependants(doc: &mut ProjectDoc, target_id: &str) -> Result<Vec<String>, String> {
    let mut changed = vec![];
    for (id, _) in dependants(doc, target_id) {
        changed.extend(detach(doc, &id)?);
    }
    Ok(changed)
}

/// Detach dependants with any part past the shrunk grid: a single key out of
/// range, or any aggregate part. Parts naming other matrices keep their own
/// grid, so only parts on the shrunk matrix count. A wholesale replacement
/// never retargets an anchor onto a new key at an old coordinate.
pub fn detach_out_of_range(
    doc: &mut ProjectDoc,
    matrix_id: &str,
    rows: u32,
    columns: u32,
) -> Result<Vec<String>, String> {
    let mut changed = vec![];
    for (id, anchor) in dependants(doc, matrix_id) {
        let stranded = anchor.targets().iter().any(|part| {
            part.matrix_id == matrix_id && (part.row >= rows || part.column >= columns)
        });
        if stranded {
            changed.extend(detach(doc, &id)?);
        }
    }
    Ok(changed)
}

/// Remap anchors into a compacted matrix: any dependant with a part exactly
/// on the removed slot detaches with its frame first, then parts past the
/// slot follow their surviving physical key in `shift_compacted`. Only the
/// `==`-slot detaches, never `>=`: parts past the slot remap, per research
/// §1.4.5. Only parts on the compacted matrix count.
pub fn remap_compacted(
    doc: &mut ProjectDoc,
    matrix_ids: &[String],
    index: u32,
    row_axis: bool,
) -> Result<Vec<String>, String> {
    let mut changed = vec![];
    for target in matrix_ids {
        for (id, anchor) in dependants(doc, target) {
            let removed = anchor.targets().iter().any(|part| {
                part.matrix_id == *target
                    && (if row_axis { part.row } else { part.column }) == index
            });
            if removed {
                changed.extend(detach(doc, &id)?);
            }
        }
    }
    Ok(changed)
}

/// Shift stored anchors past a removed axis onto the surviving key, then
/// refresh their poses. Every part past the slot on a compacted matrix
/// follows its physical key down by one; parts before the slot stay. Call
/// after the axis removal is stored.
pub fn shift_compacted(
    doc: &mut ProjectDoc,
    matrix_ids: &[String],
    index: u32,
    row_axis: bool,
) -> Result<Vec<String>, String> {
    let mut changed = vec![];
    let mut moved: Vec<(String, MatrixAnchor)> = vec![];
    for target in matrix_ids {
        for (id, anchor) in dependants(doc, target) {
            if moved.iter().any(|(moved_id, _)| moved_id == &id) {
                continue;
            }
            let mut next = anchor.clone();
            let mut shifted = false;
            let shift_part = |row: &mut u32, column: &mut u32| {
                let axis = if row_axis { row } else { column };
                if *axis > index {
                    *axis -= 1;
                    true
                } else {
                    false
                }
            };
            match &mut next.aggregate {
                Some(aggregate) => {
                    for part in &mut aggregate.parts {
                        if matrix_ids.iter().any(|id| id == &part.matrix_id)
                            && shift_part(&mut part.row, &mut part.column)
                        {
                            shifted = true;
                        }
                    }
                }
                None => {
                    if shift_part(&mut next.row, &mut next.column) {
                        shifted = true;
                    }
                }
            }
            if shifted {
                moved.push((id, next));
            }
        }
    }
    for (id, anchor) in moved {
        let mut next = doc
            .matrices
            .iter()
            .find(|matrix| matrix.id == id)
            .ok_or("Anchored matrix is missing")?
            .clone();
        next.anchor = Some(anchor);
        changed.extend(super::set_matrix(doc, &next)?);
    }
    Ok(changed)
}

/// Refuse a constraint that would drive a key a matrix anchors to.
pub fn constraining_refusal(doc: &ProjectDoc, constraint: &Constraint) -> Option<String> {
    let target = constraint.target();
    for matrix in &doc.matrices {
        if let Some(anchor) = &matrix.anchor
            && anchor
                .targets()
                .iter()
                .any(|part| part_key_id(part) == target)
        {
            return Some(format!(
                "Cannot constrain {target} because matrix {} anchors to it; detach the matrix first",
                matrix.id
            ));
        }
    }
    None
}

/// Refuse a stored Origin/Rotation change on an anchored matrix that its Follow
/// subset cannot express. The evaluated frame would be identical, so accepting
/// would silently keep geometry while recording a new value.
pub fn check_anchored_frame_change(
    doc: &ProjectDoc,
    previous: &Matrix,
    incoming: &Matrix,
) -> Result<(), String> {
    let Some(anchor) = &incoming.anchor else {
        return Ok(());
    };
    if previous.anchor.as_ref() != Some(anchor) {
        return Ok(());
    }
    if previous.origin == incoming.origin && previous.rotation == incoming.rotation {
        return Ok(());
    }
    let before = evaluation::evaluate(previous, doc).map_err(|message| message.to_string())?;
    let after = evaluation::evaluate(incoming, doc).map_err(|message| message.to_string())?;
    if before.frame == after.frame {
        return Err(
            "Matrix Origin/Rotation is not followed; enable the missing Follow component or Detach first".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remap_and_shift_compacted_detaches_removed_slot_and_shifts_survivors() {
        let mut doc = ProjectDoc::empty("anchors", "Anchors");
        doc.definitions.push(PartDefinition {
            id: "switch".into(),
            name: "Switch".into(),
            kind: PartKind::Switch,
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: None,
        });
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let main = Matrix {
            id: "main".into(),
            name: None,
            rows: 1,
            columns: 3,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2::default(),
            definition_id: "switch".into(),
            part_ids: vec![],
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![],
        };
        doc.layouts.push(Layout {
            id: "layout".into(),
            name: "Layout".into(),
            board_id: "board".into(),
            matrix_ids: vec!["main".into()],
            part_ids: vec![],
            mirror_link: None,
        });
        super::super::set_matrix(&mut doc, &main).unwrap();

        add(
            &mut doc,
            "on_removed",
            &MatrixAnchor {
                matrix_id: "main".into(),
                row: 0,
                column: 1,
                follow: Follow::default(),
                aggregate: None,
            },
        )
        .unwrap();
        add(
            &mut doc,
            "on_survivor",
            &MatrixAnchor {
                matrix_id: "main".into(),
                row: 0,
                column: 2,
                follow: Follow::default(),
                aggregate: None,
            },
        )
        .unwrap();

        remap_compacted(&mut doc, &["main".into()], 1, false).unwrap();
        assert!(
            doc.matrices
                .iter()
                .find(|m| m.id == "on_removed")
                .unwrap()
                .anchor
                .is_none()
        );
        assert!(
            doc.matrices
                .iter()
                .find(|m| m.id == "on_survivor")
                .unwrap()
                .anchor
                .is_some()
        );

        // Shrink main to 2 columns and shift anchors past removed column 1.
        let mut shrunk = doc.matrices[0].clone();
        shrunk.columns = 2;
        super::super::set_matrix(&mut doc, &shrunk).unwrap();
        shift_compacted(&mut doc, &["main".into()], 1, false).unwrap();
        assert_eq!(
            doc.matrices
                .iter()
                .find(|m| m.id == "on_survivor")
                .unwrap()
                .anchor
                .as_ref()
                .unwrap()
                .column,
            1
        );
    }
}
