//! Board poses for independent and anchored parts.

use crate::model::*;
use std::borrow::Cow;

// Temporary compatibility for mechanical and UI callers during integration.
pub fn layout_half_offset(_doc: &ProjectDoc, _layout_id: &str) -> Option<Vec2> {
    None
}

pub fn stored_part_pose(_doc: &ProjectDoc, _part_id: &str, pose: Pose2) -> Pose2 {
    pose
}

/// Whether `part_id` is a matrix member or a generated companion: their world
/// poses belong to the matrix refresh.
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

pub struct EvaluatedPartIndex<'a> {
    doc: &'a ProjectDoc,
}

impl<'a> EvaluatedPartIndex<'a> {
    pub fn build(doc: &'a ProjectDoc) -> Self {
        Self { doc }
    }

    pub fn is_member_or_companion(&self, part_id: &str) -> bool {
        is_member_or_companion(self.doc, part_id)
    }

    pub fn part_half_offset(&self, _part_id: &str) -> Option<Vec2> {
        None
    }

    pub fn evaluated_part_pose(&self, part: &Part) -> Pose2 {
        evaluated_part_pose(self.doc, part)
    }

    pub fn evaluated_part<'s>(&self, part: &'s Part) -> Cow<'s, Part> {
        evaluated_part(self.doc, part)
    }
}

/// An unresolved anchor holds the stored board pose.
pub fn evaluated_part_pose(doc: &ProjectDoc, part: &Part) -> Pose2 {
    crate::matrix::part_anchors::evaluate(doc, part).unwrap_or(part.pose)
}

/// Borrow unless evaluating the anchor changes the pose.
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn creation_gap_uses_enabled_key_extents_and_preserves_requested_spacing() {
        use super::super::{implied_gap, proposed_creation_gap};
        let mut doc = ProjectDoc::empty("gap", "Gap");
        let mut source = matrix("source", 0.0, None);
        assert_eq!(implied_gap(100.0, &source), 182.0);
        assert_eq!(proposed_creation_gap(&doc, &source, 100.0), Ok(182.0));
        source.cells.push(crate::matrix::default_cell(0, 0));
        source.cells[0].enabled = false;
        assert_eq!(proposed_creation_gap(&doc, &source, 19.0), Ok(40.0));
        source.cells.clear();
        source.columns = 3;
        // At x=19 the centers coincide. Widening separates the two outer edges.
        assert_eq!(proposed_creation_gap(&doc, &source, 19.0), Ok(88.0));
        // Once the source mean is on the right, widening cannot clear that side.
        assert_eq!(proposed_creation_gap(&doc, &source, 18.0), Ok(40.0));
        let mut board = board("board", vec![]);
        for (id, margin) in [("wide", 6.0), ("small", 2.0), ("other", 20.0)] {
            if id != "other" {
                board.outline_ids.push(id.into());
            }
            doc.outline.push(OutlineFeature::PartEnvelope {
                id: id.into(),
                margin,
                operation: Operation::Add,
                settings: Default::default(),
                connections: vec![],
                part_ids: vec![],
            });
        }
        doc.boards.push(board);
        assert_eq!(proposed_creation_gap(&doc, &source, 19.0), Ok(100.0));
        source.origin = Vec2 { x: 11.25, y: 5.7 };
        source.rotation = Some(37.0);
        source.column_layout.push(ColumnLayout {
            splay: -11.0,
            splay_origin: Vec2 { x: 3.0, y: -6.0 },
            ..Default::default()
        });
        source.row_layout.push(RowLayout {
            shift: Vec2 { x: 2.0, y: -1.0 },
            bend: 7.0,
            ..Default::default()
        });
        source.cells.push(crate::matrix::default_cell(0, 2));
        source.cells[0].enabled = false;
        // Pin persisted gap arithmetic with both a rotated key and a nonzero axis.
        assert_eq!(
            proposed_creation_gap(&doc, &source, 32.25),
            Ok(70.88604039027568)
        );
        source.cells[0].deleted = true;
        source.cells[0].enabled = true;
        assert_eq!(
            proposed_creation_gap(&doc, &source, 32.25),
            Ok(70.88604039027568)
        );
        source.mirror = Some(Mirror::X);
        assert_eq!(proposed_creation_gap(&doc, &source, 32.25), Ok(40.0));
        source.mirror = Some(Mirror::Y);
        assert!(proposed_creation_gap(&doc, &source, 32.25).is_err());
        source.board_id = None;
        source.mirror = None;
        assert!(proposed_creation_gap(&doc, &source, 32.25).is_err());
        source.anchor = Some(MatrixAnchor {
            matrix_id: "parent".into(),
            row: 0,
            column: 0,
            follow: Follow::default(),
            aggregate: None,
        });
        assert_eq!(proposed_creation_gap(&doc, &source, 32.25), Ok(24.0));
        assert!(proposed_creation_gap(&doc, &source, f64::NAN).is_err());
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
        let mut doc = ProjectDoc::empty("poses", "Poses");
        doc.matrices.push(matrix("m", 30.0, None));
        doc.layouts.push(Layout {
            id: "layout".into(),
            name: "Layout".into(),
            board_id: "board".into(),
            matrix_ids: vec!["m".into()],
            part_ids: vec!["anchored".into(), "missing".into()],
            mirror_link: None,
        });
        doc.parts.push(part("matrix/m/r0c0", 30.0, 0.0));
        doc.parts.push(part("matrix/m/r0c0/diode", 32.0, 3.0));
        doc.parts.push(part("free", 50.0, 50.0));
        for (id, target) in [("anchored", "m"), ("missing", "missing")] {
            let mut anchored = part(id, 20.0, 6.0);
            anchored.anchor = Some(PartAnchor {
                matrix_id: target.into(),
                ..Default::default()
            });
            doc.parts.push(anchored);
        }
        let index = EvaluatedPartIndex::build(&doc);
        assert_eq!(index.evaluated_part_pose(&doc.parts[3]).at.x, 30.0);
        assert!(matches!(evaluated_part(&doc, &doc.parts[3]), Cow::Owned(_)));
        assert!(matches!(
            evaluated_part(&doc, &doc.parts[4]),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            evaluated_part(&doc, &doc.parts[1]),
            Cow::Borrowed(_)
        ));
        for part in &doc.parts {
            assert_eq!(
                index.is_member_or_companion(&part.id),
                is_member_or_companion(&doc, &part.id),
                "membership {}",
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
