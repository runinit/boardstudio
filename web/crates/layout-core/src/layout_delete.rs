//! Pure deletion planning for any selected Layout object (parts, gasket tabs,
//! matrices, rows, columns, keys, and cross-matrix key selections).
use crate::{canonical_matrix_member, matrix_by_id, scene_by_id};
use boardstudio_application::{AcceptedSnapshot, ReadModel, resolved_document};
use boardstudio_model::model::EditOperation;
use boardstudio_web_ui_model::tree::TreeContext;
use std::collections::{BTreeMap, BTreeSet};

/// One resolved, undoable Layout delete operation.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutDeletePlan {
    pub label: &'static str,
    pub targets: Vec<String>,
    pub operation: EditOperation,
}

/// Matrix `(row, column)` coordinates selected in `matrix_id`, combining
/// `selected_part_ids` with an optional focused cell coordinate.
pub fn selected_matrix_cells(
    snapshot: &AcceptedSnapshot,
    matrix_id: &str,
    ids: &[String],
    focused: Option<(u32, u32)>,
) -> Vec<(u32, u32)> {
    let mut cells: Vec<_> = scene_by_id(&snapshot.scene.matrix_scenes, matrix_id)
        .into_iter()
        .flat_map(|scene| &scene.cells)
        .filter(|cell| {
            ids.iter().any(|id| {
                cell.member_id.as_ref() == Some(id)
                    || *id == canonical_matrix_member(matrix_id, cell.row, cell.column)
            })
        })
        .map(|cell| (cell.row, cell.column))
        .collect();
    if let Some((row, column)) = focused
        && !cells.contains(&(row, column))
    {
        cells.push((row, column));
    }
    cells
}

#[derive(Clone, PartialEq, Eq)]
pub struct CrossMatrixKeys {
    pub cells: BTreeMap<String, Vec<(u32, u32)>>,
    // A resize invalidates a retained action even if the selected coordinates survive.
    shapes: BTreeMap<String, (u32, u32)>,
}

/// Require primary keys on at least two matrices. Disabled cells retain their
/// generated IDs so the same selection can re-enable them.
pub fn cross_matrix_key_targets(
    accepted: &AcceptedSnapshot,
    board_id: &str,
    ids: &[String],
) -> Option<CrossMatrixKeys> {
    if ids.len() < 2 {
        return None;
    }
    let mut shapes = BTreeMap::new();
    let mut by_matrix: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    for id in ids {
        let (scene, cell) = accepted.scene.matrix_scenes.iter().find_map(|scene| {
            scene
                .cells
                .iter()
                .find(|cell| {
                    cell.member_id.as_ref() == Some(id)
                        || (!cell.enabled
                            && *id
                                == canonical_matrix_member(&scene.matrix_id, cell.row, cell.column))
                })
                .map(|cell| (scene, cell))
        })?;
        let matrix = accepted.document.matrices.iter().find(|matrix| {
            matrix.id == scene.matrix_id && matrix.board_id.as_deref() == Some(board_id)
        })?;
        if matrix
            .cells
            .iter()
            .any(|saved| saved.row == cell.row && saved.column == cell.column && saved.deleted)
        {
            return None;
        }
        shapes.insert(matrix.id.clone(), (matrix.rows, matrix.columns));
        by_matrix
            .entry(matrix.id.clone())
            .or_default()
            .push((cell.row, cell.column));
    }
    if by_matrix.len() <= 1 {
        return None;
    }
    for cells in by_matrix.values_mut() {
        cells.sort_unstable();
        cells.dedup();
    }
    Some(CrossMatrixKeys {
        cells: by_matrix,
        shapes,
    })
}

fn board_matrix<'a>(
    accepted: &'a AcceptedSnapshot,
    board_id: &str,
    matrix_id: &str,
) -> Option<&'a boardstudio_model::model::Matrix> {
    matrix_by_id(&accepted.document, matrix_id)
        .filter(|matrix| matrix.board_id.as_deref() == Some(board_id))
}

fn plan_part_deletion(
    accepted: &AcceptedSnapshot,
    board_id: &str,
    selected_part_ids: &[String],
    fallback_part_id: Option<&str>,
) -> Option<LayoutDeletePlan> {
    let resolved = resolved_document(&accepted.document);
    let board = resolved.boards.iter().find(|board| board.id == board_id)?;
    let board_parts: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let live_parts: BTreeSet<&str> = resolved.parts.iter().map(|part| part.id.as_str()).collect();
    let is_live_board_part = |id: &str| board_parts.contains(id) && live_parts.contains(id);

    let mut ids: Vec<String> = Vec::new();
    if !selected_part_ids.is_empty() && selected_part_ids.iter().all(|id| is_live_board_part(id)) {
        for id in selected_part_ids {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    } else if let Some(part_id) = fallback_part_id.filter(|id| is_live_board_part(id)) {
        ids.push(part_id.to_owned());
    }
    if ids.is_empty() {
        return None;
    }
    let label = if ids.len() > 1 {
        "Delete parts"
    } else {
        "Delete part"
    };
    Some(LayoutDeletePlan {
        label,
        targets: ids.clone(),
        operation: EditOperation::RemoveParts { ids },
    })
}

/// Resolve the single shared delete action for the active Layout selection.
///
/// Covers any independent or mirrored part (including `BoardStudio:GasketTab`
/// gasket tabs), matrices, rows, columns, keys, and cross-matrix key selections.
pub fn plan_layout_delete(
    model: &ReadModel,
    selected_context: Option<&TreeContext>,
) -> Option<LayoutDeletePlan> {
    plan_delete_at(
        model.accepted.as_ref()?,
        &model.active_board_id,
        &model.selected_part_ids,
        selected_context,
    )
}

pub fn plan_delete_at(
    accepted: &AcceptedSnapshot,
    board_id: &str,
    ids: &[String],
    selected_context: Option<&TreeContext>,
) -> Option<LayoutDeletePlan> {
    if let Some(CrossMatrixKeys { cells, .. }) = cross_matrix_key_targets(accepted, board_id, ids) {
        return Some(LayoutDeletePlan {
            label: "Delete keys",
            targets: cells.keys().cloned().collect(),
            operation: EditOperation::RemoveSelectedMatrixCells { cells },
        });
    }

    match selected_context {
        Some(TreeContext::Matrix { matrix_id }) => {
            let matrix = board_matrix(accepted, board_id, matrix_id)?;
            Some(LayoutDeletePlan {
                label: "Delete matrix",
                targets: vec![matrix.id.clone()],
                operation: EditOperation::RemoveMatrix {
                    id: matrix.id.clone(),
                },
            })
        }
        Some(TreeContext::Row { matrix_id, row }) => {
            let matrix = board_matrix(accepted, board_id, matrix_id)?;
            (*row < matrix.rows).then(|| LayoutDeletePlan {
                label: "Delete row",
                targets: vec![matrix.id.clone()],
                operation: EditOperation::RemoveMatrixRow {
                    matrix_id: matrix.id.clone(),
                    row: *row,
                },
            })
        }
        Some(TreeContext::Column { matrix_id, column }) => {
            let matrix = board_matrix(accepted, board_id, matrix_id)?;
            (*column < matrix.columns).then(|| LayoutDeletePlan {
                label: "Delete column",
                targets: vec![matrix.id.clone()],
                operation: EditOperation::RemoveMatrixColumn {
                    matrix_id: matrix.id.clone(),
                    column: *column,
                },
            })
        }
        Some(TreeContext::Key {
            matrix_id,
            row,
            column,
        }) => {
            let matrix = board_matrix(accepted, board_id, matrix_id)?;
            if *row >= matrix.rows || *column >= matrix.columns {
                return None;
            }
            let cells: Vec<(u32, u32)> =
                selected_matrix_cells(accepted, matrix_id, ids, Some((*row, *column)))
                    .into_iter()
                    .filter(|&(r, c)| {
                        r < matrix.rows
                            && c < matrix.columns
                            && !matrix
                                .cells
                                .iter()
                                .any(|saved| saved.row == r && saved.column == c && saved.deleted)
                    })
                    .collect();
            if cells.is_empty() {
                return None;
            }
            let label = if cells.len() > 1 {
                "Delete keys"
            } else {
                "Delete key"
            };
            Some(LayoutDeletePlan {
                label,
                targets: vec![matrix.id.clone()],
                operation: EditOperation::RemoveMatrixCells {
                    matrix_id: matrix.id.clone(),
                    cells,
                },
            })
        }
        Some(TreeContext::Component {
            part_id: Some(part_id),
            ..
        }) => plan_part_deletion(accepted, board_id, ids, Some(part_id.as_str())),
        None => plan_part_deletion(accepted, board_id, ids, None),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_test_support::{edit_engine, open_engine};
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{
        Board, Matrix, Part, PartDefinition, PartGenerator, PartKind, Pose2, ProjectDoc,
        SceneDelta, Side, Vec2,
    };
    use std::sync::Arc;

    fn snapshot_of(document: ProjectDoc, scene: SceneDelta) -> AcceptedSnapshot {
        AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: Arc::new(document),
            scene: Arc::new(scene),
        }
    }

    fn part(id: &str, def_id: &str, x: f64) -> Part {
        Part {
            id: id.into(),
            definition_id: def_id.into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn definition(id: &str, generator_source: Option<&str>) -> PartDefinition {
        PartDefinition {
            id: id.into(),
            name: id.into(),
            kind: PartKind::Utility,
            hardware_profile: None,
            input_profile: None,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: generator_source.map(|source| PartGenerator {
                source: source.into(),
                version: "1.0.0".into(),
                parameters: Default::default(),
            }),
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        }
    }

    fn gasket_and_matrix_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("layout-delete-test", "Delete test");
        doc.definitions.push(definition(
            "generator:boardstudio/gasket_tab",
            Some("boardstudio/gasket_tab"),
        ));
        doc.definitions.push(definition("switch-def", None));
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![
                "gasket-tab-1".into(),
                "part-1".into(),
                "matrix/m/r0c0".into(),
                "matrix/m/r0c1".into(),
            ],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        doc.parts.push(part(
            "gasket-tab-1",
            "generator:boardstudio/gasket_tab",
            -10.0,
        ));
        doc.parts.push(part("part-1", "switch-def", 30.0));
        doc.matrices.push(Matrix {
            id: "m".into(),
            name: Some("Main".into()),
            rows: 1,
            columns: 2,
            pitch: Vec2 { x: 19.05, y: 19.05 },
            origin: Vec2::default(),
            definition_id: "switch-def".into(),
            part_ids: vec!["matrix/m/r0c0".into(), "matrix/m/r0c1".into()],
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![],
        });
        doc
    }

    #[test]
    fn gasket_tab_and_part_selections_resolve_to_undoable_remove_parts() {
        let doc = gasket_and_matrix_doc();
        let (mut engine, scene, doc) = open_engine(doc);
        let snapshot = snapshot_of(doc.clone(), scene);
        let model = ReadModel {
            accepted: Some(snapshot),
            active_board_id: "board".into(),
            selected_part_ids: vec!["gasket-tab-1".into()],
            ..ReadModel::default()
        };
        let context = TreeContext::Component {
            part_id: Some("gasket-tab-1".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        };
        let plan = plan_layout_delete(&model, Some(&context)).expect("gasket tab delete plan");
        assert_eq!(plan.label, "Delete part");
        assert_eq!(
            plan.operation,
            EditOperation::RemoveParts {
                ids: vec!["gasket-tab-1".into()]
            }
        );

        let (_after_scene, after_doc) = edit_engine(&mut engine, &doc, plan.operation);
        assert!(!after_doc.parts.iter().any(|p| p.id == "gasket-tab-1"));
        let undone = engine.undo().expect("undo gasket tab deletion");
        assert_eq!(undone.document.parts, doc.parts);
    }

    #[test]
    fn matrix_row_column_key_and_non_deletable_contexts_resolve_cleanly() {
        let (_engine, scene, doc) = open_engine(gasket_and_matrix_doc());
        let snapshot = snapshot_of(doc, scene);
        let model = ReadModel {
            accepted: Some(snapshot),
            active_board_id: "board".into(),
            selected_part_ids: vec!["matrix/m/r0c0".into()],
            ..ReadModel::default()
        };
        assert_eq!(
            plan_layout_delete(
                &model,
                Some(&TreeContext::Matrix {
                    matrix_id: "m".into()
                })
            )
            .expect("matrix")
            .operation,
            EditOperation::RemoveMatrix { id: "m".into() }
        );
        assert_eq!(
            plan_layout_delete(
                &model,
                Some(&TreeContext::Row {
                    matrix_id: "m".into(),
                    row: 0
                })
            )
            .expect("row")
            .operation,
            EditOperation::RemoveMatrixRow {
                matrix_id: "m".into(),
                row: 0
            }
        );
        assert_eq!(
            plan_layout_delete(
                &model,
                Some(&TreeContext::Column {
                    matrix_id: "m".into(),
                    column: 1
                })
            )
            .expect("column")
            .operation,
            EditOperation::RemoveMatrixColumn {
                matrix_id: "m".into(),
                column: 1
            }
        );
        assert_eq!(
            plan_layout_delete(
                &model,
                Some(&TreeContext::Key {
                    matrix_id: "m".into(),
                    row: 0,
                    column: 0
                })
            )
            .expect("key")
            .operation,
            EditOperation::RemoveMatrixCells {
                matrix_id: "m".into(),
                cells: vec![(0, 0)]
            }
        );
        assert!(
            plan_layout_delete(
                &model,
                Some(&TreeContext::Board {
                    board_id: "board".into()
                })
            )
            .is_none()
        );
    }
}
