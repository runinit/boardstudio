//! Synchronous field-edit resolution and `MatrixTransformFields` projection.

use crate::matrix_setup_operation::next_matrix_id;
use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    build_operation, key_half_exception, key_half_exception_omitted, set_cells_enabled,
};
use crate::objects::{
    TreeContext,
    matrix_preset::{missing_definitions, switch_choices},
};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::mirrored_half::{derived_matrix, matrix_in_same_board_pair};
use boardstudio_model::model::{
    EditOperation, Follow, Matrix, MatrixAnchor, MatrixScene, MatrixSplayAffect, PartDefinition,
    ProjectDoc, Vec2, convert_offset_available,
};
use boardstudio_web_catalogue::bundled::reversible_layout;
use boardstudio_web_layout_core::{matrix_by_id, scene_by_id, scene_cell_in};
use std::collections::HashSet;

pub(super) fn resolver(f: impl Fn(&AcceptedSnapshot) -> Resolution + 'static) -> EditResolver {
    EditResolver::new("layout-matrix-transform", f)
}

pub(super) struct EditSpec {
    pub matrix_id: String,
    pub board_id: String,
    pub context: TreeContext,
    pub cells: Vec<(u32, u32)>,
    pub field: Field,
    pub value: Value,
    pub affect: MatrixSplayAffect,
    pub catalogue: Vec<PartDefinition>,
}

/// Resolve one field edit against the accepted document when the edit runs.
pub(super) fn edit_resolver(spec: EditSpec) -> EditResolver {
    let EditSpec {
        matrix_id,
        board_id,
        context,
        cells,
        field,
        value,
        affect,
        catalogue,
    } = spec;
    resolver(move |accepted| {
        let doc = &accepted.document;
        let Some(matrix) = matrix_by_id(doc, &matrix_id) else {
            if derived_matrix(doc, &matrix_id).is_some() {
                return Resolution::Retire(
                    "This matrix follows its linked source half. Edit the source half or unlink the pair."
                        .into(),
                );
            }
            return Resolution::Retire("The selected matrix no longer exists.".into());
        };
        if let (Field::KeyEnabled, Value::Bool(en), TreeContext::Key { .. }) =
            (field, &value, &context)
        {
            if scene_by_id(&accepted.scene.matrix_scenes, &matrix_id).is_none()
                || cells
                    .iter()
                    .any(|&(r, c)| r >= matrix.rows || c >= matrix.columns)
            {
                return Resolution::Retire("A selected key no longer exists.".into());
            }
            return match set_cells_enabled(matrix, &cells, *en) {
                EditOperation::SetMatrix { matrix: n, .. } if n == *matrix => Resolution::Unchanged,
                op => Resolution::submit(vec![matrix.id.clone()], op),
            };
        }
        if let (Field::KeyAddAnchoredMatrix, TreeContext::Key { row, column, .. }) =
            (field, &context)
        {
            if *row >= matrix.rows || *column >= matrix.columns {
                return Resolution::Retire("The selected key no longer exists.".into());
            }
            let id = next_matrix_id(
                &doc.matrices,
                &doc.definitions,
                &doc.parts,
                "anchored",
                reversible_layout(doc),
            );
            let anchor = MatrixAnchor {
                matrix_id: matrix_id.clone(),
                row: *row,
                column: *column,
                follow: Follow::default(),
                aggregate: None,
            };
            let op = EditOperation::AddAnchoredMatrix {
                id: id.clone(),
                anchor,
            };
            return Resolution::submit(vec![matrix_id.clone(), id], op);
        }
        let Some(fields) = transform_fields(
            &accepted.document,
            &accepted.scene.matrix_scenes,
            &board_id,
            &context,
            matrix,
            &[],
        ) else {
            return Resolution::Retire("The selected row, column or key no longer exists.".into());
        };
        let mut op = match build_operation(matrix, &fields, field, value.clone(), affect.clone()) {
            Ok(op) => op,
            Err(msg) => return Resolution::Retire(msg),
        };
        let wanted: Vec<&str> = match &value {
            Value::Text(id) if field == Field::KeyAssembly => vec![id.as_str()],
            Value::Attached(list) if field == Field::KeyAttached => {
                list.iter().map(|(_, id)| id.as_str()).collect()
            }
            _ => Vec::new(),
        };
        // An assembly or attachment the document lacks arrives with its catalogue definition.
        let missing = missing_definitions(doc, &catalogue, &wanted);
        if wanted
            .iter()
            .any(|id| !doc.definitions.iter().chain(&missing).any(|d| d.id == *id))
        {
            return Resolution::Retire(
                "The component catalogue is not ready yet. Try this change again when it finishes loading."
                    .into(),
            );
        }
        if let EditOperation::SetMatrix { definitions, .. } = &mut op
            && !missing.is_empty()
        {
            *definitions = Some(missing);
        }
        Resolution::submit(vec![matrix.id.clone()], op)
    })
}

/// The field projection of the selected matrix, row, column or key.
pub(super) fn transform_fields(
    doc: &ProjectDoc,
    scenes: &[MatrixScene],
    board_id: &str,
    context: &TreeContext,
    matrix: &Matrix,
    catalogue: &[PartDefinition],
) -> Option<MatrixTransformFields> {
    let z = Vec2::default();
    let scene = || scene_by_id(scenes, &matrix.id);
    use MatrixTransformFields as F;
    Some(match context {
        TreeContext::Matrix { .. } => F::Matrix {
            origin: matrix.origin,
            rotation: matrix.rotation.unwrap_or(0.0),
            mirror: matrix.mirror,
            mirror_y_locked: matrix_in_same_board_pair(doc, board_id, &matrix.id),
            rotation_followed: matrix.anchor.as_ref().is_none_or(|a| a.follow.rotation),
            anchor: matrix.anchor.clone(),
        },
        TreeContext::Row { row, .. } => {
            let r = matrix.row_layout.get(*row as usize);
            F::Row {
                row: *row,
                offset: r.map_or(z, |r| r.offset),
                shift: r.map_or(z, |r| r.shift),
                bend: r.map_or(0.0, |r| r.bend),
                padding: r.and_then(|r| r.padding),
                pitch: matrix.pitch.y,
            }
        }
        TreeContext::Column { column, .. } => {
            let b = scene()?.columns.iter().find(|b| b.column == *column)?;
            let r = matrix.column_layout.get(*column as usize);
            F::Column {
                column: *column,
                offset: r.map_or(z, |r| r.offset),
                stagger: r.map_or(0.0, |r| r.stagger),
                spread: r.and_then(|r| r.spread),
                pitch: matrix.pitch.x,
                splay_angle: b.splay_angle,
                rotation: b.rotation,
                splay_origin: b.splay_origin,
                custom_origin: b.custom_origin,
                convert: convert_offset_available(matrix, *column),
            }
        }
        TreeContext::Key { row, column, .. } => {
            let member =
                scene_cell_in(scene()?, *row, *column).and_then(|c| c.member_id.as_deref());
            let half_exception = match member {
                Some(id) => key_half_exception(doc, id),
                None => key_half_exception_omitted(doc, &matrix.id, *row, *column),
            };
            let cell = matrix
                .cells
                .iter()
                .find(|c| c.row == *row && c.column == *column);
            let def_id = cell
                .and_then(|c| c.definition_id.clone())
                .unwrap_or_else(|| matrix.definition_id.clone());
            let mut seen = HashSet::new();
            let component_choices: Vec<_> = doc
                .definitions
                .iter()
                .chain(catalogue)
                .filter(|d| seen.insert(d.id.as_str()))
                .cloned()
                .collect();
            let assemblies = cell
                .into_iter()
                .flat_map(|c| &c.assemblies)
                .map(|a| (a.id.clone(), a.definition_id.clone()))
                .collect();
            F::Key {
                row: *row,
                column: *column,
                enabled: cell.is_none_or(|c| c.enabled),
                choices: switch_choices(doc, catalogue, &def_id),
                definition_id: def_id,
                assemblies,
                component_choices,
                mirror_target: derived_matrix(doc, &matrix.id).is_some(),
                assemblies_local: cell.and_then(|c| c.assemblies_local).unwrap_or(false),
                offset: cell.and_then(|c| c.offset).unwrap_or(z),
                rotation: cell.and_then(|c| c.rotation).unwrap_or(0.0),
                shift: cell.and_then(|c| c.shift).unwrap_or(z),
                bend: cell.and_then(|c| c.bend).unwrap_or(0.0),
                half_exception,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_core::CoreEngine;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair, mirrored_matrix_id};
    use boardstudio_model::model::{
        Board, EditCommand, EditPhase, Layout, MatrixCell, Mirror, Pose2, ProjectDoc,
    };
    use std::sync::Arc;

    fn snap(doc: ProjectDoc, scene: boardstudio_model::model::SceneDelta) -> AcceptedSnapshot {
        AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: Arc::new(doc),
            scene: Arc::new(scene),
        }
    }

    fn matrix_with_cell(id: &str) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2 { x: -40.0, y: 0.0 },
            definition_id: "switch".into(),
            part_ids: vec![],
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            column_layout: vec![],
            row_layout: vec![],
            anchor: None,
            cells: vec![MatrixCell {
                shift: None,
                bend: None,
                deleted: false,
                row: 0,
                column: 0,
                enabled: true,
                definition_id: None,
                variant: None,
                offset: None,
                rotation: None,
                assemblies: vec![],
                assemblies_local: None,
            }],
        }
    }

    #[test]
    fn mirror_y_lock_and_mirror_target_follow_canonical_mirrored_pairs() {
        let mut initial = ProjectDoc::empty("doc", "Doc");
        initial.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        initial.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch", "name": "Switch", "kind": "switch",
                "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
                "pads": []
            }))
            .unwrap(),
        );
        let mut engine = CoreEngine::new();
        engine.open(initial).expect("open doc");
        engine
            .commit_edit(EditCommand {
                base_revision: 0,
                transaction_id: "create-m-left".into(),
                phase: EditPhase::Commit,
                target_ids: vec!["m-left".into()],
                operation: EditOperation::SetMatrix {
                    matrix: matrix_with_cell("m-left"),
                    definitions: None,
                },
            })
            .expect("create m-left");
        let mut paired_doc = engine
            .commit_edit(EditCommand {
                base_revision: 1,
                transaction_id: "create-m-free".into(),
                phase: EditPhase::Commit,
                target_ids: vec!["m-free".into()],
                operation: EditOperation::SetMatrix {
                    matrix: matrix_with_cell("m-free"),
                    definitions: None,
                },
            })
            .expect("create m-free")
            .document;
        paired_doc.layouts.push(Layout {
            id: "left".into(),
            name: "Left".into(),
            board_id: "board".into(),
            matrix_ids: vec!["m-left".into()],
            part_ids: vec![],
            mirror_link: None,
        });
        paired_doc.layouts.push(Layout {
            id: "right".into(),
            name: "Right".into(),
            board_id: "board".into(),
            matrix_ids: vec![],
            part_ids: vec![],
            mirror_link: None,
        });
        paired_doc.mirrored_pairs.push(MirroredPair {
            id: "pair-1".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 100.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        let reopened = engine.open(paired_doc).expect("reopen paired doc");
        let accepted = snap(reopened.document.clone(), reopened.scene.clone());

        let m_left = matrix_by_id(&accepted.document, "m-left").unwrap();
        let fields_left = transform_fields(
            &accepted.document,
            &accepted.scene.matrix_scenes,
            "board",
            &TreeContext::Matrix {
                matrix_id: "m-left".into(),
            },
            m_left,
            &[],
        )
        .unwrap();
        assert!(matches!(
            fields_left,
            MatrixTransformFields::Matrix {
                mirror_y_locked: true,
                ..
            }
        ));
        assert!(
            build_operation(
                m_left,
                &fields_left,
                Field::MatrixMirror,
                Value::Mirror(Some(Mirror::Y)),
                MatrixSplayAffect::Column,
            )
            .is_err()
        );

        let m_free = matrix_by_id(&accepted.document, "m-free").unwrap();
        let fields_free = transform_fields(
            &accepted.document,
            &accepted.scene.matrix_scenes,
            "board",
            &TreeContext::Matrix {
                matrix_id: "m-free".into(),
            },
            m_free,
            &[],
        )
        .unwrap();
        assert!(matches!(
            fields_free,
            MatrixTransformFields::Matrix {
                mirror_y_locked: false,
                ..
            }
        ));
        assert!(
            build_operation(
                m_free,
                &fields_free,
                Field::MatrixMirror,
                Value::Mirror(Some(Mirror::Y)),
                MatrixSplayAffect::Column,
            )
            .is_ok()
        );

        let resolved = boardstudio_application::resolved_document(&reopened.document);
        let derived_id = mirrored_matrix_id("pair-1", "m-left");
        let derived_m = matrix_by_id(&resolved, &derived_id).unwrap();
        let derived_matrix_fields = transform_fields(
            &resolved,
            &reopened.scene.matrix_scenes,
            "board",
            &TreeContext::Matrix {
                matrix_id: derived_id.clone(),
            },
            derived_m,
            &[],
        )
        .unwrap();
        assert!(matches!(
            derived_matrix_fields,
            MatrixTransformFields::Matrix {
                mirror_y_locked: true,
                ..
            }
        ));
        let derived_key = transform_fields(
            &resolved,
            &reopened.scene.matrix_scenes,
            "board",
            &TreeContext::Key {
                matrix_id: derived_id.clone(),
                row: 0,
                column: 0,
            },
            derived_m,
            &[],
        )
        .unwrap();
        assert!(matches!(
            derived_key,
            MatrixTransformFields::Key {
                mirror_target: true,
                ..
            }
        ));
        let source_key = transform_fields(
            &resolved,
            &reopened.scene.matrix_scenes,
            "board",
            &TreeContext::Key {
                matrix_id: "m-left".into(),
                row: 0,
                column: 0,
            },
            m_left,
            &[],
        )
        .unwrap();
        assert!(matches!(
            source_key,
            MatrixTransformFields::Key {
                mirror_target: false,
                ..
            }
        ));

        let unlinked = engine
            .commit_edit(EditCommand {
                base_revision: reopened.document.revision,
                transaction_id: "unlink".into(),
                phase: EditPhase::Commit,
                target_ids: vec!["pair-1".into()],
                operation: EditOperation::UnlinkHalves {
                    pair_id: "pair-1".into(),
                },
            })
            .expect("unlink halves");
        let unlinked_snap = snap(unlinked.document, unlinked.scene);
        let m_left_after = matrix_by_id(&unlinked_snap.document, "m-left").unwrap();
        let fields_after = transform_fields(
            &unlinked_snap.document,
            &unlinked_snap.scene.matrix_scenes,
            "board",
            &TreeContext::Matrix {
                matrix_id: "m-left".into(),
            },
            m_left_after,
            &[],
        )
        .unwrap();
        assert!(matches!(
            fields_after,
            MatrixTransformFields::Matrix {
                mirror_y_locked: false,
                ..
            }
        ));
    }
}
