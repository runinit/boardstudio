//! Document adaptation and anchor resolution for the single layout kernel.
use super::kernel::{self, FollowBasis, KeyLayout, LayoutInput, MatrixLayout, RawAnchorContext};
use crate::model::{AggregateMethod, AnchorPart, Matrix, Pose2, ProjectDoc, Vec2};
pub use boardstudio_model::matrix::{
    cell_orientation_offset, is_north_preset_variant, parse_matrix_key_id,
};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// Switch-orientation offset (±180°) applied to `part_id` by a North-facing preset,
/// resolving omitted/derived mirrored matrices via [`logical_matrix`].
pub fn part_orientation_offset(doc: &ProjectDoc, part_id: &str) -> f64 {
    let Some((matrix_id, row, column)) = parse_matrix_key_id(part_id) else {
        return 0.0;
    };
    logical_matrix(matrix_id, doc)
        .map(|matrix| cell_orientation_offset(&matrix, row, column))
        .unwrap_or(0.0)
}

/// Omitted owners have a live logical matrix, but never recreate persisted parts.
pub fn logical_matrix<'a>(id: &str, doc: &'a ProjectDoc) -> Result<Cow<'a, Matrix>, String> {
    if let Some(matrix) = doc.matrices.iter().find(|matrix| matrix.id == id) {
        return Ok(Cow::Borrowed(matrix));
    }
    use crate::model::{MirroredExceptionState, MirroredItemKind};
    let links = doc.layouts.iter().filter_map(|layout| {
        layout.mirror_link.as_ref().map(|link| {
            (
                &link.correspondences,
                &link.exceptions,
                super::layout::axis_mapping(link.axis_x),
                link.split_gap,
            )
        })
    });
    let derived = boardstudio_model::mirrored_half::derived_matrix(doc, id).and_then(
        |(pair, source, state)| {
            let mapping = doc
                .hardware
                .iter()
                .flat_map(|hardware| &hardware.pairs)
                .find(|candidate| candidate.id == pair.id)
                .map(|candidate| candidate.mapping)
                .unwrap_or(pair.mapping);
            (state == Some(&boardstudio_model::mirrored_half::MirrorOverride::Omitted))
                .then_some((pair, source, mapping))
        },
    );
    for (records, exceptions, mapping, gap) in links {
        let Some(record) = records
            .iter()
            .find(|record| record.kind == MirroredItemKind::Matrix && record.mirror_id == id)
        else {
            continue;
        };
        if !exceptions.iter().any(|exception| {
            exception.kind == MirroredItemKind::Matrix
                && exception.mirror_id == id
                && exception.state == MirroredExceptionState::Omitted
        }) {
            continue;
        }
        let source = doc
            .matrices
            .iter()
            .find(|matrix| matrix.id == record.source_id)
            .ok_or("Omitted matrix source is missing")?;
        let mut target = source.clone();
        target.id = id.to_owned();
        target.board_id = doc
            .layouts
            .iter()
            .find(|layout| layout.matrix_ids.iter().any(|member| member == id))
            .map(|layout| layout.board_id.clone());
        if let Some(anchor) = &mut target.anchor {
            anchor.matrix_id = records
                .iter()
                .find(|record| {
                    record.kind == MirroredItemKind::Matrix && record.source_id == anchor.matrix_id
                })
                .ok_or("Omitted matrix anchor correspondence is missing")?
                .mirror_id
                .clone();
        }
        return super::layout::reflected(source, &target, mapping, false, gap.is_some())
            .map(Cow::Owned);
    }
    // A derived two-board mirror resolves from its source while omitted: the
    // derived anchor target follows the source's anchor through the same
    // deterministic naming, and the pair map orients the reflection.
    if let Some((pair, source_id, mapping)) = derived {
        let source = doc
            .matrices
            .iter()
            .find(|matrix| matrix.id == source_id)
            .ok_or("Omitted matrix source is missing")?;
        let mut target = source.clone();
        target.id = id.to_owned();
        target.board_id = doc
            .layouts
            .iter()
            .find(|layout| layout.matrix_ids.iter().any(|member| member == id))
            .map(|layout| layout.board_id.clone());
        if let Some(anchor) = &mut target.anchor {
            let source_anchor = anchor.matrix_id.clone();
            let owned = doc.matrices.iter().any(|matrix| {
                matrix.id == source_anchor
                    && boardstudio_model::mirrored_half::owns_matrix(doc, &pair.source, matrix)
            });
            if !owned {
                return Err("Omitted matrix anchor correspondence is missing".into());
            }
            anchor.matrix_id =
                boardstudio_model::mirrored_half::mirrored_matrix_id(&pair.id, &source_anchor);
        }
        return super::layout::reflected(source, &target, mapping, false, false).map(Cow::Owned);
    }
    Err(format!("Logical matrix {id} is missing"))
}

pub fn order(doc: &ProjectDoc) -> Result<Vec<usize>, String> {
    fn visit(
        index: usize,
        doc: &ProjectDoc,
        visiting: &mut BTreeSet<usize>,
        done: &mut BTreeSet<usize>,
        result: &mut Vec<usize>,
    ) -> Result<(), String> {
        if done.contains(&index) {
            return Ok(());
        }
        if !visiting.insert(index) {
            return Err(format!("Matrix anchor cycle at {}", doc.matrices[index].id));
        }
        // Dependency order runs over the union of part targets, so aggregate
        // dependants evaluate after every contributing matrix regardless of
        // document list order. Cycles through any part refuse naming the
        // re-entered matrix, exactly as for single-key anchors.
        if let Some(anchor) = &doc.matrices[index].anchor {
            for part in anchor.targets() {
                if let Some(target) = doc
                    .matrices
                    .iter()
                    .position(|matrix| matrix.id == part.matrix_id)
                {
                    visit(target, doc, visiting, done, result)?;
                }
            }
        }
        visiting.remove(&index);
        done.insert(index);
        result.push(index);
        Ok(())
    }
    let mut result = Vec::new();
    let mut visiting = BTreeSet::new();
    let mut done = BTreeSet::new();
    for index in 0..doc.matrices.len() {
        visit(index, doc, &mut visiting, &mut done, &mut result)?;
    }
    Ok(result)
}

pub fn input(matrix: &Matrix) -> LayoutInput {
    LayoutInput {
        column_layout: matrix.column_layout.clone(),
        row_layout: matrix.row_layout.clone(),
        cells: matrix
            .cells
            .iter()
            .map(|cell| KeyLayout {
                row: cell.row as usize,
                column: cell.column as usize,
                shift: cell.shift.unwrap_or_default(),
                bend: cell.bend.unwrap_or_default(),
                offset: cell.offset.unwrap_or_default(),
                rotation: cell.rotation.unwrap_or_default(),
            })
            .collect(),
        origin: matrix.origin,
        rotation: matrix.rotation.unwrap_or_default(),
        mirror: matrix.mirror.unwrap_or(crate::model::Mirror::None),
        edge_gap: matrix
            .edge_gap
            .map_or(super::DEFAULT_EDGE_GAP_MM, |gap| gap.x.min(gap.y)),
        rows: matrix.rows as usize,
        columns: matrix.columns as usize,
        pitch: matrix.pitch,
    }
}

pub fn evaluate(matrix: &Matrix, doc: &ProjectDoc) -> Result<MatrixLayout, String> {
    resolve(matrix, doc, &mut BTreeSet::new())
}

/// Resolve one single-key part to its actual final world pose: the
/// same-board/same-Layout, live-key and constraint-driven guards as the
/// single-key path, applied per part. Callers combine the poses.
fn resolve_part(
    matrix: &Matrix,
    part: &AnchorPart,
    doc: &ProjectDoc,
    visiting: &mut BTreeSet<String>,
) -> Result<Pose2, String> {
    let target = logical_matrix(&part.matrix_id, doc).map_err(|_| {
        format!(
            "Matrix {} anchor target {} is missing",
            matrix.id, part.matrix_id
        )
    })?;
    let owner = doc
        .layouts
        .iter()
        .find(|l| l.matrix_ids.contains(&matrix.id))
        .ok_or_else(|| format!("Anchored matrix {} must belong to a Layout", matrix.id))?;
    if !owner.matrix_ids.contains(&target.id) || target.board_id != matrix.board_id {
        return Err(format!(
            "Matrix {} anchor must stay on the same board and Layout",
            matrix.id
        ));
    }
    let key_id = super::member_id(&target.id, part.row, part.column);
    if doc.constraint_driving_part(&key_id)?.is_some() {
        return Err(format!(
            "Matrix {} anchor key {} is constraint-driven",
            matrix.id, key_id
        ));
    }
    let target_layout = resolve(&target, doc, visiting)?;
    let logical = target_layout
        .cells
        .iter()
        .find(|cell| cell.row == part.row as usize && cell.column == part.column as usize)
        .ok_or_else(|| format!("Matrix {} anchor key {} is missing", matrix.id, key_id))?;
    let mut pose = doc
        .parts
        .iter()
        .find(|part| part.id == key_id)
        .map_or(logical.pose, |part| part.pose);
    pose.rotation -= cell_orientation_offset(&target, part.row, part.column);
    Ok(pose)
}

fn resolve(
    matrix: &Matrix,
    doc: &ProjectDoc,
    visiting: &mut BTreeSet<String>,
) -> Result<MatrixLayout, String> {
    if !visiting.insert(matrix.id.clone()) {
        return Err(format!("Matrix anchor cycle at {}", matrix.id));
    }
    let context = if let Some(anchor) = &matrix.anchor {
        let pose = match &anchor.aggregate {
            None => resolve_part(matrix, &anchor.targets()[0], doc, visiting)?,
            Some(aggregate) => {
                let mut poses = Vec::with_capacity(aggregate.parts.len());
                for part in &aggregate.parts {
                    poses.push(resolve_part(matrix, part, doc, visiting)?);
                }
                match aggregate.method {
                    AggregateMethod::Average => kernel::aggregate_average(&poses)
                        .map_err(|message| format!("Matrix {} {message}", matrix.id))?,
                    AggregateMethod::Intersect => {
                        if poses.len() != 2 {
                            return Err(format!(
                                "Matrix {} intersect aggregate needs exactly two parts, got {}",
                                matrix.id,
                                poses.len()
                            ));
                        }
                        kernel::aggregate_intersection(poses[0], poses[1])
                            .map_err(|message| format!("Matrix {} {message}", matrix.id))?
                    }
                }
            }
        };
        RawAnchorContext::Key {
            pose,
            follow: anchor.follow,
            basis: follow_basis(matrix, doc),
        }
    } else {
        RawAnchorContext::World
    };
    let mut layout_input = input(matrix);
    if matrix.anchor.is_none()
        && let Some(offset) = super::layout::half_offset(doc, &matrix.id)
    {
        // Half-frame origins place each half from the split axis by the stored
        // gap. Anchored matrices inherit their anchor's offset instead.
        layout_input.origin.x += offset.x;
        layout_input.origin.y += offset.y;
    }
    let result = kernel::evaluate(&layout_input, context).map_err(str::to_owned);
    visiting.remove(&matrix.id);
    result
}

fn follow_basis(matrix: &Matrix, doc: &ProjectDoc) -> FollowBasis {
    use crate::model::MirroredItemKind;
    for layout in &doc.layouts {
        if let Some(link) = &layout.mirror_link
            && link
                .correspondences
                .iter()
                .any(|c| c.kind == MirroredItemKind::Matrix && c.mirror_id == matrix.id)
        {
            return FollowBasis::Reflected {
                translation: Vec2 {
                    x: 2.0 * link.axis_x,
                    y: 0.0,
                },
                rotation: 0.0,
            };
        }
    }
    if let Some((derived, _, _)) = boardstudio_model::mirrored_half::derived_matrix(doc, &matrix.id)
        && let Some(pair) = doc
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.pairs)
            .find(|pair| pair.id == derived.id)
    {
        return FollowBasis::Reflected {
            translation: pair.mapping.at,
            rotation: pair.mapping.rotation,
        };
    }
    FollowBasis::World
}

pub fn inverse_offset(frame: &kernel::ComposedFrame, delta: Vec2) -> Vec2 {
    frame.inverse_vector(delta)
}

pub fn origin_delta(matrix: &Matrix, doc: &ProjectDoc, delta: Vec2) -> Result<Vec2, String> {
    if !delta.x.is_finite() || !delta.y.is_finite() {
        return Err("Matrix translation must be finite".into());
    }
    let base = evaluate(matrix, doc)?.frame.origin;
    let mut x = matrix.clone();
    x.origin.x += 1.0;
    let mut y = matrix.clone();
    y.origin.y += 1.0;
    let px = evaluate(&x, doc)?.frame.origin;
    let py = evaluate(&y, doc)?.frame.origin;
    let ax = Vec2 {
        x: px.x - base.x,
        y: px.y - base.y,
    };
    let ay = Vec2 {
        x: py.x - base.x,
        y: py.y - base.y,
    };
    let determinant = ax.x * ay.y - ax.y * ay.x;
    let result = if determinant.abs() >= 1e-12 {
        Vec2 {
            x: (delta.x * ay.y - delta.y * ay.x) / determinant,
            y: (ax.x * delta.y - ax.y * delta.x) / determinant,
        }
    } else {
        let norm = ax.x * ax.x + ax.y * ax.y + ay.x * ay.x + ay.y * ay.y;
        if norm > 1e-12 {
            Vec2 {
                x: (ax.x * delta.x + ax.y * delta.y) / norm,
                y: (ay.x * delta.x + ay.y * delta.y) / norm,
            }
        } else {
            Vec2::default()
        }
    };
    let mut candidate = matrix.clone();
    candidate.origin.x += result.x;
    candidate.origin.y += result.y;
    let moved = evaluate(&candidate, doc)?.frame.origin;
    if (moved.x - base.x - delta.x).abs() > 1e-9 || (moved.y - base.y - delta.y).abs() > 1e-9 {
        return Err(
            "Exact translation requires enabling the missing Follow component or explicit Detach"
                .into(),
        );
    }
    Ok(result)
}

pub fn cell_pose(layout: &MatrixLayout, row: u32, column: u32) -> Result<Pose2, String> {
    layout
        .cell(row as usize, column as usize)
        .map(|c| c.pose)
        .ok_or_else(|| "Matrix cell is out of bounds".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Matrix, Part, ProjectDoc};

    fn json_matrix(val: serde_json::Value) -> Matrix {
        serde_json::from_value(val).expect("valid Matrix JSON")
    }

    #[test]
    fn north_facing_preset_orientation_does_not_rotate_anchors() {
        let main = json_matrix(serde_json::json!({
            "id": "left-main",
            "rows": 1,
            "columns": 1,
            "pitch": { "x": 19.05, "y": 19.05 },
            "origin": { "x": 0.0, "y": 0.0 },
            "rotation": 12.0,
            "definitionId": "switch_mx",
            "partIds": ["matrix/left-main/r0c0"],
            "boardId": "b1",
            "cells": [{
                "deleted": false,
                "row": 0,
                "column": 0,
                "enabled": true,
                "rotation": 180.0,
                "variant": "preset/mx-hotswap-rgb/north"
            }]
        }));
        let thumb = json_matrix(serde_json::json!({
            "id": "left-thumb",
            "rows": 1,
            "columns": 1,
            "pitch": { "x": 19.05, "y": 19.05 },
            "origin": { "x": 20.0, "y": 20.0 },
            "definitionId": "switch_mx",
            "partIds": [],
            "boardId": "b1",
            "anchor": {
                "matrixId": "left-main",
                "row": 0,
                "column": 0,
                "follow": ["x", "y", "rotation"]
            }
        }));
        let mirror_main = json_matrix(serde_json::json!({
            "id": "right-main",
            "rows": 1,
            "columns": 1,
            "pitch": { "x": 19.05, "y": 19.05 },
            "origin": { "x": 100.0, "y": 0.0 },
            "rotation": -12.0,
            "mirror": "x",
            "definitionId": "switch_mx",
            "partIds": [],
            "boardId": "b1",
            "cells": [{
                "deleted": false,
                "row": 0,
                "column": 0,
                "enabled": true,
                "rotation": 180.0,
                "variant": "preset/mx-hotswap-rgb/north"
            }]
        }));
        let mirror_thumb = json_matrix(serde_json::json!({
            "id": "right-thumb",
            "rows": 1,
            "columns": 1,
            "pitch": { "x": 19.05, "y": 19.05 },
            "origin": { "x": 20.0, "y": 20.0 },
            "mirror": "x",
            "definitionId": "switch_mx",
            "partIds": [],
            "boardId": "b1",
            "anchor": {
                "matrixId": "right-main",
                "row": 0,
                "column": 0,
                "follow": ["x", "y", "rotation"]
            }
        }));

        let empty = ProjectDoc::empty("test", "Test");
        let main_layout = evaluate(&main, &empty).unwrap();
        let mirror_layout = evaluate(&mirror_main, &empty).unwrap();
        assert!((main_layout.cells[0].pose.rotation - 192.0).abs() < 1e-6);
        assert!((mirror_layout.cells[0].pose.rotation - (-192.0)).abs() < 1e-6);

        let main_key: Part = serde_json::from_value(serde_json::json!({
            "id": "matrix/left-main/r0c0",
            "definitionId": "switch_mx",
            "reference": "SW1",
            "pose": main_layout.cells[0].pose,
            "side": "front"
        }))
        .unwrap();
        let anchored_part: Part = serde_json::from_value(serde_json::json!({
            "id": "mcu-left",
            "definitionId": "mcu",
            "reference": "U1",
            "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
            "side": "front",
            "anchor": {
                "matrixId": "left-main",
                "row": 0,
                "column": 0,
                "follow": ["x", "y", "rotation"]
            }
        }))
        .unwrap();

        let mut doc = ProjectDoc::empty("test", "Test");
        doc.matrices = vec![main, thumb.clone(), mirror_main, mirror_thumb.clone()];
        doc.parts = vec![main_key, anchored_part.clone()];
        doc.layouts.push(crate::model::Layout {
            id: "layout-left".into(),
            name: "Left".into(),
            board_id: "b1".into(),
            matrix_ids: vec![
                "left-main".into(),
                "left-thumb".into(),
                "right-main".into(),
                "right-thumb".into(),
            ],
            part_ids: vec!["mcu-left".into()],
            mirror_link: None,
        });

        let evaluated_thumb = evaluate(&thumb, &doc).unwrap();
        assert!(
            (evaluated_thumb.cells[0].pose.rotation - 12.0).abs() < 1e-6,
            "left-thumb should keep main layout angle 12°, got {}",
            evaluated_thumb.cells[0].pose.rotation
        );
        let evaluated_mirror_thumb = evaluate(&mirror_thumb, &doc).unwrap();
        assert!(
            (evaluated_mirror_thumb.cells[0].pose.rotation - (-12.0)).abs() < 1e-6,
            "right-thumb should keep mirrored layout angle -12°, got {}",
            evaluated_mirror_thumb.cells[0].pose.rotation
        );
        let part_pose = crate::matrix::part_anchors::evaluate(&doc, &anchored_part).unwrap();
        assert!(
            (part_pose.rotation - 12.0).abs() < 1e-6,
            "anchored component should keep 12°, got {}",
            part_pose.rotation
        );
        assert!((part_orientation_offset(&doc, "matrix/left-main/r0c0") - 180.0).abs() < 1e-6);
    }
}
