//! Matrix reflection for evaluation and creation, and authored pose refresh.

use super::helpers::{companion_mode, validate};
use crate::{matrix, model::*};
use std::collections::BTreeMap;

pub(super) fn reflected_mirror(source: &Matrix) -> Result<Mirror, String> {
    // The pair uses a vertical reflection of the local None/X frames.
    match source.mirror {
        Some(Mirror::Y) => {
            Err("Unlink the halves before changing to a horizontal matrix mirror".into())
        }
        Some(Mirror::X) => Ok(Mirror::None),
        _ => Ok(Mirror::X),
    }
}

pub fn resolve(doc: &mut ProjectDoc) -> Result<(), String> {
    validate(doc)?;
    for matrix in &doc.matrices {
        matrix::valid_projection_matrix(matrix)?;
        if matrix.anchor.is_some() {
            matrix::evaluated(matrix, doc)?;
        }
    }
    refresh_existing(doc)?;
    Ok(())
}

pub fn refresh_existing(doc: &mut ProjectDoc) -> Result<Vec<String>, String> {
    let refresh = |doc: &mut ProjectDoc| {
        for index in matrix::evaluation::order(doc)? {
            let matrix = &doc.matrices[index];
            let evaluated = matrix::evaluated(matrix, doc)?;
            let mut poses = BTreeMap::new();
            for geometry in &evaluated.cells {
                let id = matrix::member_id(&matrix.id, geometry.row as u32, geometry.column as u32);
                if boardstudio_model::mirrored_half::derived_override_state(
                    doc,
                    MirroredItemKind::Part,
                    &id,
                ) == Some(MirroredExceptionState::Local)
                {
                    continue;
                }
                poses.insert(id.clone(), geometry.pose);
                if let Some(cell) = matrix.cells.iter().find(|cell| {
                    cell.row == geometry.row as u32 && cell.column == geometry.column as u32
                }) {
                    for assembly in &cell.assemblies {
                        let id = matrix::companion_id(&id, &assembly.id);
                        if matches!(companion_mode(doc, &id), MatrixCompanionMode::Follows) {
                            poses.insert(id, matrix::companion_pose(geometry.pose, assembly));
                        }
                    }
                }
            }
            for part in &mut doc.parts {
                if let Some(pose) = poses.get(&part.id)
                    && !matrix::overridden(part)
                {
                    part.pose = *pose;
                }
            }
        }
        Ok(vec![])
    };
    if doc
        .matrices
        .iter()
        .flat_map(|matrix| &matrix.cells)
        .any(|cell| !cell.assemblies.is_empty())
    {
        matrix::placement::carrying_authored_companions(
            doc,
            matrix::placement::Reported::PreserveEditReport,
            refresh,
        )
    } else {
        // Refresh only writes poses. Without assembly declarations it cannot
        // introduce a companion that needs the pre-refresh snapshot.
        refresh(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::matrix::fixtures::{board, part};

    fn matrix(
        id: &str,
        origin_x: f64,
        mirror: Option<Mirror>,
        cell_offset_x: Option<f64>,
    ) -> Matrix {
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
            part_ids: vec![
                format!("matrix/{id}/r0c0"),
                format!("matrix/{id}/r0c0/diode"),
            ],
            board_id: Some("board".into()),
            mirror,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![MatrixCell {
                row: 0,
                column: 0,
                enabled: true,
                deleted: false,
                shift: None,
                bend: None,
                definition_id: None,
                variant: None,
                offset: cell_offset_x.map(|x| Vec2 { x, y: 0.0 }),
                rotation: None,
                assemblies: vec![MatrixAssembly {
                    id: "diode".into(),
                    definition_id: "diode".into(),
                    offset: Vec2 { x: 2.0, y: 5.0 },
                    rotation: Some(15.0),
                    side: None,
                }],
                assemblies_local: None,
            }],
        }
    }

    fn synced_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("reflect", "Reflect");
        use boardstudio_model::mirrored_half::{
            MirrorDestination, MirroredPair, mirrored_matrix_id,
        };
        let right = mirrored_matrix_id("pair", "left_m");
        let key = matrix::member_id(&right, 0, 0);
        let diode = matrix::companion_id(&key, "diode");
        doc.boards.push(board(
            "board",
            vec![
                "matrix/left_m/r0c0",
                "matrix/left_m/r0c0/diode",
                &key,
                &diode,
            ],
        ));
        doc.matrices = vec![
            matrix("left_m", 10.0, None, Some(3.0)),
            matrix(&right, 90.0, Some(Mirror::X), Some(9.0)),
        ];
        doc.parts = vec![
            part("matrix/left_m/r0c0", "switch", 13.0, 0.0),
            part("matrix/left_m/r0c0/diode", "switch", 15.0, 5.0),
            part(&key, "switch", 81.0, 0.0),
            part(&diode, "switch", 79.0, 5.0),
        ];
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
                matrix_ids: vec![right],
                part_ids: vec![],
                mirror_link: None,
            },
        ];
        doc.mirrored_pairs.push(MirroredPair {
            id: "pair".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: super::super::axis_mapping(50.0),
            overrides: vec![],
        });
        doc
    }

    #[test]
    fn refresh_existing_updates_following_members_and_preserves_local_and_overridden() {
        let mut doc = synced_doc();
        doc.parts[0].pose.at = Vec2 { x: 999.0, y: 999.0 };
        doc.parts[2].pose.at = Vec2 { x: 777.0, y: 777.0 };
        doc.parts[3].properties = Some(BTreeMap::from([(
            matrix::OVERRIDE.into(),
            serde_json::json!(1),
        )]));
        doc.parts[3].pose.at = Vec2 { x: 555.0, y: 555.0 };
        use boardstudio_model::mirrored_half::{MirrorOverride, PartOverride};
        doc.mirrored_pairs[0].overrides.push(PartOverride {
            source_id: doc.parts[0].id.clone(),
            state: MirrorOverride::Local(Box::new(doc.parts[2].clone())),
        });

        refresh_existing(&mut doc).unwrap();

        assert_ne!(doc.parts[0].pose.at, Vec2 { x: 999.0, y: 999.0 });
        assert_eq!(doc.parts[2].pose.at, Vec2 { x: 777.0, y: 777.0 });
        assert_eq!(doc.parts[3].pose.at, Vec2 { x: 555.0, y: 555.0 });
    }
}
