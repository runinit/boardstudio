//! Half-frame adoption, unadoption and evaluated part poses for linked matrix pairs.

use super::helpers::{
    MIRRORED_COMPONENT_SOURCE, MIRRORED_COMPONENT_SUBSTITUTE, carrier_offset, gap_from_origin,
};
use crate::model::*;
use std::borrow::Cow;
use std::collections::HashMap;

/// Adopt the half frame for every legacy pair (no stored gap) that has an
/// unanchored source matrix: store the implied gap and re-express unanchored
/// World origins as half-frame values. Every evaluated world pose is
/// preserved, so adoption moves nothing. Fully anchored pairs stay legacy;
/// spacing owns their envelopes (ticket 10).
pub fn adopt_half_frames(doc: &mut ProjectDoc) -> Result<Vec<String>, String> {
    let targets: Vec<String> = doc
        .layouts
        .iter()
        .filter(|layout| {
            layout
                .mirror_link
                .as_ref()
                .is_some_and(|link| link.split_gap.is_none())
        })
        .map(|layout| layout.id.clone())
        .collect();
    let mut changed = Vec::new();
    for target_id in targets {
        let (source_id, axis_x) = {
            let link = doc
                .layouts
                .iter()
                .find(|layout| layout.id == target_id)
                .and_then(|layout| layout.mirror_link.as_ref())
                .ok_or("Linked layout is missing")?;
            (link.source_id.clone(), link.axis_x)
        };
        let Some(reference) = doc
            .layouts
            .iter()
            .find(|layout| layout.id == source_id)
            .map(|layout| layout.matrix_ids.clone())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|id| doc.matrices.iter().find(|matrix| matrix.id == id))
            .find(|matrix| matrix.anchor.is_none())
            .map(|matrix| (matrix.origin.x, matrix.pitch.x, matrix.edge_gap))
        else {
            continue;
        };
        let gap = gap_from_origin(axis_x, reference.0, reference.1, reference.2);
        if !gap.is_finite() {
            return Err("Split gap must be finite".into());
        }
        let members: Vec<(String, bool)> = {
            let source_ids = doc
                .layouts
                .iter()
                .find(|layout| layout.id == source_id)
                .map(|layout| layout.matrix_ids.clone())
                .unwrap_or_default();
            let target_ids = doc
                .layouts
                .iter()
                .find(|layout| layout.id == target_id)
                .map(|layout| layout.matrix_ids.clone())
                .unwrap_or_default();
            source_ids
                .into_iter()
                .map(|id| (id, false))
                .chain(target_ids.into_iter().map(|id| (id, true)))
                .collect()
        };
        for (matrix_id, mirror_side) in members {
            if let Some(matrix) = doc
                .matrices
                .iter_mut()
                .find(|matrix| matrix.id == matrix_id)
                && matrix.anchor.is_none()
            {
                matrix.origin.x -= if mirror_side {
                    axis_x + gap / 2.0
                } else {
                    axis_x - gap / 2.0
                };
                changed.push(matrix_id);
            }
        }
        if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == target_id)
            && let Some(link) = layout.mirror_link.as_mut()
        {
            link.split_gap = Some(gap);
            changed.push(target_id.clone());
        }
        changed.extend(adopt_pair_parts(doc, &source_id, &target_id, axis_x, gap)?);
    }
    Ok(changed)
}

/// Ticket 12: adopt the half frame for a pair's independent parts: re-express
/// board-space poses as half-frame values (rotation is frame-free), preserving
/// every evaluated world pose, and record each properties-linked mirror pair
/// as a Part correspondence on the mirror link so the toggle (ticket 12) and
/// the mirror sync own them by record. Unlinked parts stay local by absence.
pub(super) fn adopt_pair_parts(
    doc: &mut ProjectDoc,
    source_id: &str,
    target_id: &str,
    axis_x: f64,
    gap: f64,
) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    let sides: Vec<(String, bool)> = [source_id, target_id]
        .into_iter()
        .map(|id| {
            let mirror_side = id == target_id;
            (id.to_string(), mirror_side)
        })
        .collect();
    for (layout_id, mirror_side) in &sides {
        let part_ids = doc
            .layouts
            .iter()
            .find(|layout| layout.id == *layout_id)
            .map(|layout| layout.part_ids.clone())
            .unwrap_or_default();
        for part_id in part_ids {
            if is_member_or_companion(doc, &part_id) {
                continue;
            }
            if let Some(part) = doc.parts.iter_mut().find(|part| part.id == part_id) {
                let offset = if *mirror_side {
                    axis_x + gap / 2.0
                } else {
                    axis_x - gap / 2.0
                };
                part.pose.at.x -= offset;
                changed.push(part_id.clone());
            }
        }
    }
    // Record the properties-linked mirrors the legacy sync maintained, so the
    // pair keeps mirroring them by correspondence under the half frame.
    for (source_part, mirror_part) in unrecorded_mirror_pairs(doc, source_id, target_id) {
        strip_substitute_flag(doc, &source_part);
        strip_substitute_flag(doc, &mirror_part);
        if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == target_id)
            && let Some(link) = layout.mirror_link.as_mut()
        {
            link.correspondences.push(LayoutLinkPair {
                kind: MirroredItemKind::Part,
                source_id: source_part.clone(),
                mirror_id: mirror_part.clone(),
            });
            changed.push(source_part);
            changed.push(mirror_part);
        }
    }
    changed.sort();
    changed.dedup();
    Ok(changed)
}

/// Ticket 12: properties-linked mirrors on a pair that carry no Part
/// correspondence yet: legacy sync output (board-space) that never passed
/// adoption, e.g. pairs created with their gap stored. Local-substitute parts
/// stay out: their flag pins them local.
pub(super) fn unrecorded_mirror_pairs(
    doc: &ProjectDoc,
    source_id: &str,
    target_id: &str,
) -> Vec<(String, String)> {
    let has_substitute = |id: &str| {
        doc.parts.iter().any(|part| {
            part.id == id
                && part.properties.as_ref().is_some_and(|properties| {
                    properties.contains_key(MIRRORED_COMPONENT_SUBSTITUTE)
                })
        })
    };
    let recorded = |source_part: &str, mirror_part: &str| {
        doc.layouts.iter().any(|layout| {
            layout.mirror_link.as_ref().is_some_and(|link| {
                link.correspondences.iter().any(|record| {
                    record.kind == MirroredItemKind::Part
                        && record.source_id == source_part
                        && record.mirror_id == mirror_part
                })
            })
        })
    };
    doc.parts
        .iter()
        .filter_map(|part| {
            let source = part
                .properties
                .as_ref()?
                .get(MIRRORED_COMPONENT_SOURCE)?
                .as_str()?;
            Some((source.to_string(), part.id.clone()))
        })
        .filter(|(source_part, mirror_part)| {
            !recorded(source_part, mirror_part)
                && !has_substitute(source_part)
                && !has_substitute(mirror_part)
                && doc
                    .layouts
                    .iter()
                    .find(|layout| layout.id == source_id)
                    .is_some_and(|layout| layout.part_ids.contains(source_part))
                && doc
                    .layouts
                    .iter()
                    .find(|layout| layout.id == target_id)
                    .is_some_and(|layout| layout.part_ids.contains(mirror_part))
        })
        .collect()
}

/// Clear the local-substitute flag from a correspondence-managed part: the
/// Part correspondence on the mirror link owns its mirroring now.
pub(super) fn strip_substitute_flag(doc: &mut ProjectDoc, part_id: &str) {
    if let Some(part) = doc.parts.iter_mut().find(|part| part.id == part_id)
        && let Some(properties) = part.properties.as_mut()
    {
        properties.remove(MIRRORED_COMPONENT_SUBSTITUTE);
        if properties.is_empty() {
            part.properties = None;
        }
    }
}

/// Set the stored Split gap on every link of the pair a layout belongs to:
/// the carrier's own link, or every mirror link pointing at a source layout.
pub fn set_pair_gap(
    doc: &mut ProjectDoc,
    layout_id: &str,
    gap: f64,
) -> Result<Vec<String>, String> {
    let carriers: Vec<String> = match doc.layouts.iter().find(|layout| layout.id == layout_id) {
        Some(layout) if layout.mirror_link.is_some() => vec![layout_id.to_string()],
        Some(_) => doc
            .layouts
            .iter()
            .filter(|layout| {
                layout
                    .mirror_link
                    .as_ref()
                    .is_some_and(|link| link.source_id == layout_id)
            })
            .map(|layout| layout.id.clone())
            .collect(),
        None => vec![],
    };
    if carriers.is_empty() {
        return Err(format!("Layout {layout_id} is not part of a mirrored pair"));
    }
    for id in &carriers {
        if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == *id)
            && let Some(link) = layout.mirror_link.as_mut()
        {
            link.split_gap = Some(gap);
        }
    }
    Ok(carriers)
}

/// Ticket 12: board-space position of the half frame an independent part is
/// placed in: the split axis offset by half the current spacing (the adapted
/// `max(stored gap, minimum)`, or the stored gap before the first adaptive
/// pass). `None` for ungrouped parts, parts on unlinked layouts, matrix
/// members/companions (whose world poses the refresh owns), and legacy pairs
/// without a stored gap, whose parts stay board-coordinate.
pub fn part_half_offset(doc: &ProjectDoc, part_id: &str) -> Option<Vec2> {
    let layout = doc
        .layouts
        .iter()
        .find(|layout| layout.part_ids.iter().any(|id| id == part_id))?;
    let offset = layout_half_offset(doc, &layout.id)?;
    // Membership only matters when the owning layout stores a half-frame offset.
    // In a flat layout there is no need to enumerate every matrix's cells for each part.
    (!is_member_or_companion(doc, part_id)).then_some(offset)
}

/// Ticket 12: evaluation offset of one layout in a stored-gap pair: the split
/// axis offset by half the current spacing on the layout's side. `None` for
/// unlinked layouts and legacy pairs without a stored gap.
pub fn layout_half_offset(doc: &ProjectDoc, layout_id: &str) -> Option<Vec2> {
    let layout = doc.layouts.iter().find(|layout| layout.id == layout_id)?;
    carrier_offset(doc, layout)
}

/// Whether `part_id` is a matrix member or a generated companion: their world
/// poses belong to the matrix refresh, never to the half frame.
///
/// Parses the `member_id` shape (`matrix/{id}/r{row}c{column}`, plus an
/// optional `/{assembly}` companion suffix) directly instead of allocating
/// every matrix's full member map, so single-part checks stay O(matrices).
pub fn is_member_or_companion(doc: &ProjectDoc, part_id: &str) -> bool {
    for matrix in &doc.matrices {
        if is_enabled_member(matrix, part_id)
            || part_id
                .rsplit_once('/')
                .is_some_and(|(head, _)| is_enabled_member(matrix, head))
        {
            return true;
        }
    }
    false
}

/// Whether `candidate` names an enabled cell of `matrix`: exact match for
/// `member_id`'s canonical `u32` rendering (no leading zeros, no suffix).
fn is_enabled_member(matrix: &Matrix, candidate: &str) -> bool {
    let rest = candidate
        .strip_prefix("matrix/")
        .and_then(|rest| rest.strip_prefix(matrix.id.as_str()))
        .and_then(|rest| rest.strip_prefix("/r"));
    let Some(rest) = rest else {
        return false;
    };
    let Some((row_digits, column_digits)) = rest.split_once('c') else {
        return false;
    };
    let (Some(row), Some(column)) = (
        parse_canonical_u32(row_digits),
        parse_canonical_u32(column_digits),
    ) else {
        return false;
    };
    if row >= matrix.rows || column >= matrix.columns {
        return false;
    }
    // Last wins, matching `cell_members`' `BTreeMap` collection.
    !matrix
        .cells
        .iter()
        .rfind(|cell| cell.row == row && cell.column == column)
        .is_some_and(|cell| !cell.enabled || cell.deleted)
}

fn parse_canonical_u32(digits: &str) -> Option<u32> {
    if digits.is_empty() || digits.len() > 1 && digits.as_bytes()[0] == b'0' {
        return None;
    }
    let mut value: u32 = 0;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

/// O(N)-built lookup index for batch part-pose evaluation.
///
/// Batch callers that resolve poses for every part (case prep, gasket
/// motion, outline envelopes) build this once per pass instead of paying
/// the per-part layout/member scans inside [`evaluated_part_pose`].
/// Indexed queries return exactly what the free functions return.
pub struct EvaluatedPartIndex<'a> {
    doc: &'a ProjectDoc,
    /// First-owner half offset per part id (`None` for ungrouped parts,
    /// parts on unlinked layouts, and members/companions).
    offsets: HashMap<&'a str, Option<Vec2>>,
}

impl<'a> EvaluatedPartIndex<'a> {
    pub fn build(doc: &'a ProjectDoc) -> Self {
        let mut offsets = HashMap::new();
        for layout in &doc.layouts {
            let offset = layout_half_offset(doc, &layout.id);
            for part_id in &layout.part_ids {
                offsets
                    .entry(part_id.as_str())
                    .or_insert_with(|| offset.filter(|_| !is_member_or_companion(doc, part_id)));
            }
        }
        Self { doc, offsets }
    }

    pub fn is_member_or_companion(&self, part_id: &str) -> bool {
        is_member_or_companion(self.doc, part_id)
    }

    pub fn part_half_offset(&self, part_id: &str) -> Option<Vec2> {
        self.offsets.get(part_id).copied().flatten()
    }

    pub fn evaluated_part_pose(&self, part: &Part) -> Pose2 {
        // Anchored parts keep the exact `part_anchors::evaluate` path (it
        // returns `None` without an anchor, so skipping the call then is
        // equivalent); the common unanchored path is one hash lookup.
        if part.anchor.is_some()
            && let Some(derived) = crate::matrix::part_anchors::evaluate(self.doc, part)
        {
            return derived;
        }
        match self.part_half_offset(&part.id) {
            Some(offset) => Pose2 {
                at: Vec2 {
                    x: part.pose.at.x + offset.x,
                    y: part.pose.at.y + offset.y,
                },
                rotation: part.pose.rotation,
            },
            None => part.pose,
        }
    }

    pub fn evaluated_part<'s>(&self, part: &'s Part) -> Cow<'s, Part> {
        let evaluated = self.evaluated_part_pose(part);
        if evaluated == part.pose {
            Cow::Borrowed(part)
        } else {
            Cow::Owned(Part {
                pose: evaluated,
                ..part.clone()
            })
        }
    }
}

/// Ticket 12: evaluated (board-space) pose of a part: the stored half-frame
/// pose plus the half offset on stored-gap pairs; the stored pose everywhere
/// else. Rotations are frame-free, so only the position shifts.
///
/// Ticket 13: an anchored independent part derives its pose from its anchor
/// key instead (the anchor column or key moving moves the part). A part whose
/// anchor no longer resolves holds its stored pose; members and companions
/// never derive.
pub fn evaluated_part_pose(doc: &ProjectDoc, part: &Part) -> Pose2 {
    if let Some(derived) = crate::matrix::part_anchors::evaluate(doc, part) {
        return derived;
    }
    match part_half_offset(doc, &part.id) {
        Some(offset) => Pose2 {
            at: Vec2 {
                x: part.pose.at.x + offset.x,
                y: part.pose.at.y + offset.y,
            },
            rotation: part.pose.rotation,
        },
        None => part.pose,
    }
}

/// Ticket 12: borrow a part viewed at its evaluated board pose. Readers that
/// need the whole [`Part`] (not just its pose) take this instead of cloning:
/// the owned shadow only materializes while a half-frame offset applies.
pub fn evaluated_part<'a>(doc: &ProjectDoc, part: &'a Part) -> Cow<'a, Part> {
    let evaluated = evaluated_part_pose(doc, part);
    if evaluated == part.pose {
        Cow::Borrowed(part)
    } else {
        Cow::Owned(Part {
            pose: evaluated,
            ..part.clone()
        })
    }
}

pub fn stored_part_pose(doc: &ProjectDoc, part_id: &str, mut pose: Pose2) -> Pose2 {
    if let Some(offset) = part_half_offset(doc, part_id) {
        pose.at.x -= offset.x;
        pose.at.y -= offset.y;
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn board(id: &str, part_ids: Vec<&str>) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: part_ids.into_iter().map(str::to_owned).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn matrix(id: &str, origin_x: f64, anchor: Option<MatrixAnchor>) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2 {
                x: origin_x,
                y: 0.0,
            },
            definition_id: "switch".into(),
            part_ids: vec![format!("matrix/{id}/r0c0")],
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor,
            cells: vec![],
        }
    }

    fn part(id: &str, x: f64, y: f64) -> Part {
        Part {
            id: id.into(),
            definition_id: "switch".into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn linked_pair_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("adopt", "Adopt");
        doc.boards.push(board(
            "board",
            vec!["matrix/left_m/r0c0", "matrix/right_m/r0c0"],
        ));
        doc.matrices.push(matrix("left_m", 0.0, None));
        let mut right_m = matrix("right_m", 200.0, None);
        right_m.mirror = Some(Mirror::X);
        doc.matrices.push(right_m);
        doc.parts.push(part("matrix/left_m/r0c0", 0.0, 0.0));
        doc.parts.push(part("matrix/right_m/r0c0", 200.0, 0.0));
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                matrix_ids: vec!["left_m".into()],
                part_ids: vec![],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                matrix_ids: vec!["right_m".into()],
                part_ids: vec![],
                mirror_link: Some(LayoutMirrorLink {
                    source_id: "left".into(),
                    axis_x: 100.0,
                    split_gap: None,
                    spacing: None,
                    correspondences: vec![LayoutLinkPair {
                        kind: MirroredItemKind::Matrix,
                        source_id: "left_m".into(),
                        mirror_id: "right_m".into(),
                    }],
                    exceptions: vec![],
                }),
            },
        ];
        doc
    }

    #[test]
    fn adopt_half_frames_sets_implied_gap_reframes_unanchored_matrices_and_skips_anchored() {
        let mut doc = linked_pair_doc();
        // Anchored pair has no unanchored source matrix -> skipped.
        doc.matrices[0].anchor = Some(MatrixAnchor {
            matrix_id: "right_m".into(),
            row: 0,
            column: 0,
            follow: Follow::default(),
            aggregate: None,
        });
        assert!(adopt_half_frames(&mut doc).unwrap().is_empty());
        assert!(
            doc.layouts[1]
                .mirror_link
                .as_ref()
                .unwrap()
                .split_gap
                .is_none()
        );

        // Unanchored source adopts implied gap (2*(100-0) - (19-1) = 182) and reframes origins.
        doc.matrices[0].anchor = None;
        let changed = adopt_half_frames(&mut doc).unwrap();
        assert!(changed.contains(&"left_m".into()));
        assert!(changed.contains(&"right_m".into()));
        assert!(changed.contains(&"right".into()));
        assert_eq!(
            doc.layouts[1].mirror_link.as_ref().unwrap().split_gap,
            Some(182.0)
        );
        assert_eq!(doc.matrices[0].origin.x, -9.0);
        assert_eq!(doc.matrices[1].origin.x, 9.0);
        assert_eq!(
            super::super::helpers::half_offset(&doc, "left_m"),
            Some(Vec2 { x: 9.0, y: 0.0 })
        );
        assert_eq!(
            super::super::helpers::half_offset(&doc, "right_m"),
            Some(Vec2 { x: 191.0, y: 0.0 })
        );
    }

    #[test]
    fn adopt_pair_parts_reframes_independent_parts_while_preserving_evaluated_poses() {
        let mut doc = linked_pair_doc();
        doc.parts.push(part("p_left", 15.0, 5.0));
        doc.parts.push(part("p_right", 185.0, 5.0));
        doc.parts.push(part("matrix/left_m/r0c0/diode", 2.0, 3.0));
        doc.boards[0].part_ids.extend([
            "p_left".into(),
            "p_right".into(),
            "matrix/left_m/r0c0/diode".into(),
        ]);
        doc.layouts[0]
            .part_ids
            .extend(["p_left".into(), "matrix/left_m/r0c0/diode".into()]);
        doc.layouts[1].part_ids.push("p_right".into());

        adopt_half_frames(&mut doc).unwrap();

        let left = doc.parts.iter().find(|p| p.id == "p_left").unwrap();
        let right = doc.parts.iter().find(|p| p.id == "p_right").unwrap();
        let companion = doc
            .parts
            .iter()
            .find(|p| p.id == "matrix/left_m/r0c0/diode")
            .unwrap();
        assert_eq!(left.pose.at, Vec2 { x: 6.0, y: 5.0 });
        assert_eq!(right.pose.at, Vec2 { x: -6.0, y: 5.0 });
        assert_eq!(companion.pose.at, Vec2 { x: 2.0, y: 3.0 });
        assert_eq!(evaluated_part_pose(&doc, left).at, Vec2 { x: 15.0, y: 5.0 });
        assert_eq!(
            evaluated_part_pose(&doc, right).at,
            Vec2 { x: 185.0, y: 5.0 }
        );
        assert!(matches!(evaluated_part(&doc, left), Cow::Owned(_)));
        assert!(matches!(evaluated_part(&doc, companion), Cow::Borrowed(_)));
    }

    #[test]
    fn adopt_half_frames_migrates_unrecorded_mirror_pairs_and_keeps_substitutes_local() {
        let mut doc = linked_pair_doc();
        let mut mirrored = part("p_right", 185.0, 0.0);
        mirrored.properties = Some(BTreeMap::from([(
            MIRRORED_COMPONENT_SOURCE.into(),
            serde_json::json!("p_left"),
        )]));
        let mut substitute = part("sub_right", 170.0, 0.0);
        substitute.properties = Some(BTreeMap::from([
            (
                MIRRORED_COMPONENT_SOURCE.into(),
                serde_json::json!("sub_left"),
            ),
            (
                MIRRORED_COMPONENT_SUBSTITUTE.into(),
                serde_json::json!(true),
            ),
        ]));
        doc.parts.extend([
            part("p_left", 15.0, 0.0),
            mirrored,
            part("sub_left", 30.0, 0.0),
            substitute,
        ]);
        doc.layouts[0]
            .part_ids
            .extend(["p_left".into(), "sub_left".into()]);
        doc.layouts[1]
            .part_ids
            .extend(["p_right".into(), "sub_right".into()]);

        adopt_half_frames(&mut doc).unwrap();

        let link = doc.layouts[1].mirror_link.as_ref().unwrap();
        assert!(link.correspondences.contains(&LayoutLinkPair {
            kind: MirroredItemKind::Part,
            source_id: "p_left".into(),
            mirror_id: "p_right".into(),
        }));
        assert!(
            !link
                .correspondences
                .iter()
                .any(|c| c.source_id == "sub_left")
        );
        let right = doc.parts.iter().find(|p| p.id == "p_right").unwrap();
        assert!(
            !right
                .properties
                .as_ref()
                .is_some_and(|p| p.contains_key(MIRRORED_COMPONENT_SUBSTITUTE))
        );
    }

    fn brute_member_or_companion(doc: &ProjectDoc, part_id: &str) -> bool {
        for matrix in &doc.matrices {
            let members = crate::matrix::cell_members(matrix);
            if members.values().any(|member| member == part_id) {
                return true;
            }
            if part_id
                .rsplit_once('/')
                .is_some_and(|(head, _)| members.values().any(|member| member == head))
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn member_or_companion_parses_member_ids_without_allocating() {
        let mut doc = ProjectDoc::empty("member", "Member");
        let mut grid = matrix("grid", 0.0, None);
        grid.rows = 2;
        grid.columns = 2;
        grid.cells.push(crate::matrix::default_cell(0, 1));
        grid.cells.last_mut().unwrap().enabled = false;
        grid.cells.push(crate::matrix::default_cell(1, 1));
        grid.cells.last_mut().unwrap().deleted = true;
        // Duplicate slot: last wins, matching `cell_members` collection.
        grid.cells.push(crate::matrix::default_cell(1, 0));
        grid.cells.last_mut().unwrap().enabled = false;
        grid.cells.push(crate::matrix::default_cell(1, 0));
        doc.matrices.push(grid);
        let mut slashed = matrix("a/r", 100.0, None);
        slashed.rows = 1;
        slashed.columns = 1;
        doc.matrices.push(slashed);

        let member = |id: &str, row: u32, column: u32| crate::matrix::member_id(id, row, column);
        let mut cases = vec![
            (member("grid", 0, 0), true),
            (format!("{}/diode", member("grid", 0, 0)), true),
            (member("grid", 1, 0), true),
            (member("grid", 0, 1), false),
            (format!("{}/diode", member("grid", 0, 1)), false),
            (member("grid", 1, 1), false),
            (member("grid", 2, 0), false),
            (member("grid", 0, 2), false),
            (member("other", 0, 0), false),
            (member("a/r", 0, 0), true),
            (format!("{}/led", member("a/r", 0, 0)), true),
            ("matrix/grid/r00c0".into(), false),
            ("matrix/grid/r0c01".into(), false),
            ("matrix/grid/r0c0/".into(), true),
            ("matrix/grid/r0c0x".into(), false),
            ("matrix/grid/r0".into(), false),
            ("matrix/grid/R0C0".into(), false),
            ("matrix/grid/r0c0/diode/extra".into(), false),
            ("matrix/grid/r4294967296c0".into(), false),
            ("matrix/grid/r0c4294967296".into(), false),
            ("matrix/grid/r-1c0".into(), false),
            ("matrix/grid/r0c0 ".into(), false),
            ("matrix//r0c0".into(), false),
            ("free-part".into(), false),
            ("".into(), false),
        ];
        for row in 0..3 {
            for column in 0..3 {
                cases.push((member("grid", row, column), row < 2 && column == 0));
            }
        }
        for (id, expected) in &cases {
            assert_eq!(brute_member_or_companion(&doc, id), *expected, "brute {id}");
            assert_eq!(is_member_or_companion(&doc, id), *expected, "parsed {id}");
        }
    }

    #[test]
    fn part_pose_index_agrees_with_free_functions() {
        let mut doc = linked_pair_doc();
        doc.parts.push(part("p_left", 15.0, 5.0));
        doc.parts.push(part("p_right", 185.0, 5.0));
        doc.parts.push(part("free", 50.0, 50.0));
        let mut anchored = part("anchored", 20.0, 6.0);
        anchored.anchor = Some(PartAnchor {
            matrix_id: "missing".into(),
            ..Default::default()
        });
        doc.parts.push(anchored);
        doc.layouts[0].part_ids.extend([
            "p_left".into(),
            "anchored".into(),
            "matrix/left_m/r0c0".into(),
        ]);
        doc.layouts[1].part_ids.push("p_right".into());
        adopt_half_frames(&mut doc).unwrap();

        let index = EvaluatedPartIndex::build(&doc);
        assert_eq!(
            index.part_half_offset("p_left"),
            Some(Vec2 { x: 9.0, y: 0.0 })
        );
        assert_eq!(
            index.part_half_offset("p_right"),
            Some(Vec2 { x: 191.0, y: 0.0 })
        );
        assert_eq!(index.part_half_offset("free"), None);
        assert_eq!(index.part_half_offset("matrix/left_m/r0c0"), None);
        for part in &doc.parts {
            assert_eq!(
                index.is_member_or_companion(&part.id),
                is_member_or_companion(&doc, &part.id),
                "membership {}",
                part.id
            );
            assert_eq!(
                index.part_half_offset(&part.id),
                part_half_offset(&doc, &part.id),
                "offset {}",
                part.id
            );
            assert_eq!(
                index.evaluated_part_pose(part),
                evaluated_part_pose(&doc, part),
                "pose {}",
                part.id
            );
            let indexed = index.evaluated_part(part);
            let free = evaluated_part(&doc, part);
            assert_eq!(indexed.pose, free.pose, "part pose {}", part.id);
            assert_eq!(
                matches!(indexed, Cow::Borrowed(_)),
                matches!(free, Cow::Borrowed(_)),
                "part borrow {}",
                part.id
            );
        }
    }
}
