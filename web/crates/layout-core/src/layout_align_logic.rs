use boardstudio_model::model::{EditOperation, MatrixPlacementChange, Position, ProjectDoc, Vec2};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::tree::TreeContext;

pub fn workspace_route_matches(current: Workspace, owner: Workspace) -> bool {
    matches!(owner, Workspace::Layout | Workspace::Pcb) && current == owner
}

pub fn make_edit(
    document: &ProjectDoc,
    context: &TreeContext,
    moving_ids: &[String],
    delta: Vec2,
) -> Option<(EditOperation, Vec<String>)> {
    let place = |id: &str, change| {
        let matrix = crate::matrix_by_id(document, id)?;
        Some((
            EditOperation::SetMatrixPlacement {
                matrix_id: matrix.id.clone(),
                change,
            },
            vec![matrix.id.clone()],
        ))
    };
    match context {
        TreeContext::Matrix { matrix_id } => place(
            matrix_id,
            MatrixPlacementChange::MatrixTranslation { delta },
        ),
        TreeContext::Column { matrix_id, column } => place(
            matrix_id,
            MatrixPlacementChange::ColumnTranslation {
                column: *column,
                delta,
            },
        ),
        TreeContext::Row { .. } => None,
        TreeContext::Key { .. } | TreeContext::Component { .. } => {
            let positions = moving_ids
                .iter()
                .map(|id| {
                    let part = document.parts.iter().find(|part| part.id == *id)?;
                    Some(Position {
                        id: id.clone(),
                        at: Vec2 {
                            x: part.pose.at.x + delta.x,
                            y: part.pose.at.y + delta.y,
                        },
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((EditOperation::MoveParts { positions }, moving_ids.to_vec()))
        }
        TreeContext::Board { .. }
        | TreeContext::LayoutGroup { .. }
        | TreeContext::Outline { .. }
        | TreeContext::OutlineVersion { .. }
        | TreeContext::Bridge { .. }
        | TreeContext::MountedModule { .. } => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use boardstudio_model::model::{
        Board, Layout, Matrix, MatrixCell, OutlineFeature, OutlineSettings, Part, Pose2, Side,
    };

    #[test]
    fn align_route_is_exactly_scoped_to_its_workspace_owner() {
        // (workspace, owner, admitted): admission is exactly scoped to the owning workspace.
        for (workspace, owner, admitted) in [
            (Workspace::Layout, Workspace::Layout, true),
            (Workspace::Pcb, Workspace::Pcb, true),
            (Workspace::Pcb, Workspace::Layout, false),
            (Workspace::Layout, Workspace::Pcb, false),
            (Workspace::Parts, Workspace::Parts, false),
            (Workspace::Layout, Workspace::Parts, false),
        ] {
            assert_eq!(
                workspace_route_matches(workspace, owner),
                admitted,
                "route ({workspace}, {owner})"
            );
        }
    }

    fn switch_definition() -> serde_json::Value {
        serde_json::json!({
            "id": "switch:base",
            "name": "MX switch",
            "kind": "switch",
            "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
            "pads": []
        })
    }

    pub(crate) fn key_part(id: &str, reference: &str, x: f64, y: f64) -> Part {
        Part {
            keycap: None,
            outline: None,
            anchor: None,
            id: id.into(),
            definition_id: "switch:base".into(),
            reference: reference.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 0.0,
            },
            side: Side::Front,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    pub(crate) fn bent_column_document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("project", "Keyboard");
        document.outline.push(OutlineFeature::PartEnvelope {
            connections: vec![],
            settings: OutlineSettings::default(),
            id: "envelope-main".into(),
            part_ids: vec![],
            margin: 4.0,
            operation: boardstudio_model::model::Operation::Add,
        });
        document.boards.push(Board {
            id: "board-main".into(),
            name: "Main".into(),
            outline_ids: vec!["envelope-main".into()],
            part_ids: vec![
                "matrix/m/r0c0".into(),
                "matrix/m/r1c0".into(),
                "ref-part".into(),
            ],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document
            .definitions
            .push(serde_json::from_value(switch_definition()).unwrap());
        document
            .parts
            .push(key_part("matrix/m/r0c0", "SW1", 0.0, 0.0));
        document
            .parts
            .push(key_part("matrix/m/r1c0", "SW2", 0.0, 19.05));
        document.parts.push(key_part("ref-part", "REF", 40.0, 0.0));
        document.matrices.push(Matrix {
            id: "m".into(),
            name: None,
            rows: 2,
            columns: 1,
            pitch: Vec2 { x: 19.05, y: 19.05 },
            origin: Vec2::default(),
            definition_id: "switch:base".into(),
            part_ids: vec!["matrix/m/r0c0".into(), "matrix/m/r1c0".into()],
            board_id: Some("board-main".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: [0, 1]
                .map(|row| MatrixCell {
                    shift: None,
                    bend: None,
                    deleted: false,
                    row,
                    column: 0,
                    enabled: true,
                    definition_id: None,
                    variant: None,
                    offset: None,
                    rotation: None,
                    assemblies: vec![],
                    assemblies_local: None,
                })
                .into(),
        });
        document.layouts.push(Layout {
            id: "layout".into(),
            name: "Main".into(),
            board_id: "board-main".into(),
            matrix_ids: vec!["m".into()],
            part_ids: vec!["ref-part".into()],
            mirror_link: None,
        });
        document
    }

    /// Ticket 22: the Align consumer submits Core's exact edits, never client
    /// column offsets. Column goes through `ColumnTranslation`, Matrix through its
    /// frame, Row stays unavailable, and keys keep the `MoveParts` pose route.
    #[test]
    fn align_submits_the_exact_core_edits() {
        let document = bent_column_document();
        let delta = Vec2 { x: -3.0, y: 1.5 };
        let moving = ["matrix/m/r0c0".into(), "matrix/m/r1c0".into()];
        let matrix_id = "m".to_owned();
        let placement = |change| {
            Some((
                EditOperation::SetMatrixPlacement {
                    matrix_id: "m".into(),
                    change,
                },
                vec!["m".to_owned()],
            ))
        };
        // A bent column must Align rigidly with its exact translation and target.
        let column = TreeContext::Column {
            matrix_id: matrix_id.clone(),
            column: 0,
        };
        assert_eq!(
            make_edit(&document, &column, &moving, delta),
            placement(MatrixPlacementChange::ColumnTranslation {
                column: 0,
                delta: Vec2 { x: -3.0, y: 1.5 }
            })
        );
        let matrix = TreeContext::Matrix {
            matrix_id: matrix_id.clone(),
        };
        assert_eq!(
            make_edit(&document, &matrix, &moving, delta),
            placement(MatrixPlacementChange::MatrixTranslation { delta })
        );
        let row = TreeContext::Row {
            matrix_id: matrix_id.clone(),
            row: 0,
        };
        assert_eq!(make_edit(&document, &row, &moving, delta), None);
        // Keys keep the MoveParts pose route with the exact translated pose.
        let key = TreeContext::Key {
            matrix_id,
            row: 0,
            column: 0,
        };
        let positions = vec![Position {
            id: "matrix/m/r0c0".into(),
            at: Vec2 { x: -3.0, y: 1.5 },
        }];
        assert_eq!(
            make_edit(&document, &key, &moving[..1], delta),
            Some((
                EditOperation::MoveParts { positions },
                vec!["matrix/m/r0c0".into()]
            ))
        );
    }
}
