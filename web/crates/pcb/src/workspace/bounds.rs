//! Pure accepted-board bounds calculation for the PCB 2D canvas.
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::Contour;
use std::{collections::BTreeSet, rc::Rc};

fn accepted_board_contours(snapshot: &AcceptedSnapshot, board_id: &str) -> Rc<[Contour]> {
    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|board| board.board_id == board_id)
        .map(|board| board.contours.as_slice())
        .unwrap_or_else(|| {
            if snapshot.document.boards.len() == 1 {
                snapshot.scene.contours.as_slice()
            } else {
                &[]
            }
        });
    Rc::<[Contour]>::from(contours.to_vec())
}

pub fn pcb_bounds(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<(f64, f64, f64, f64)> {
    if snapshot.session_epoch != scope.session_epoch || snapshot.document.id != scope.document_id {
        return None;
    }
    let board = snapshot
        .document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)?;
    let member_ids: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    let mut include = |x: f64, y: f64| {
        bounds = Some(bounds.map_or((x, x, y, y), |(min_x, max_x, min_y, max_y)| {
            (min_x.min(x), max_x.max(x), min_y.min(y), max_y.max(y))
        }));
    };
    for contour in accepted_board_contours(snapshot, &scope.board_id).iter() {
        for point in &contour.points {
            include(point.x, point.y);
        }
    }
    for part in snapshot
        .document
        .parts
        .iter()
        .filter(|part| member_ids.contains(part.id.as_str()))
    {
        let pose = snapshot
            .scene
            .transforms
            .iter()
            .find(|transform| transform.id == part.id)
            .map(|transform| transform.pose)
            .unwrap_or(part.pose);
        include(pose.at.x, pose.at.y);
    }
    bounds
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{
        Board, BoardContours, Part, Pose2, ProjectDoc, SceneDelta, Side, Transform, Vec2,
    };
    use std::sync::Arc;

    #[test]
    fn pcb_bounds_combines_board_contours_and_transformed_member_parts() {
        let mut doc = ProjectDoc::empty("doc-1", "PCB Bounds");
        doc.boards.push(Board {
            id: "board-a".into(),
            name: "Board A".into(),
            outline_ids: vec![],
            part_ids: vec!["p1".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        doc.parts.push(Part {
            id: "p1".into(),
            definition_id: "sw".into(),
            reference: "SW1".into(),
            pose: Pose2 {
                at: Vec2 { x: 1.0, y: 2.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        doc.parts.push(Part {
            id: "other-board-part".into(),
            definition_id: "sw".into(),
            reference: "SW2".into(),
            pose: Pose2 {
                at: Vec2 { x: 500.0, y: 500.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        let mut scene: SceneDelta = serde_json::from_value(serde_json::json!({
            "revision": 0, "transactionId": "bounds", "changedIds": [],
            "transforms": [], "matrixScenes": [], "contours": [],
            "boardContours": [], "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .expect("scene delta");
        scene.board_contours.push(BoardContours {
            board_id: "board-a".into(),
            contours: vec![Contour {
                hole: false,
                points: vec![Vec2 { x: -10.0, y: -5.0 }, Vec2 { x: 20.0, y: 15.0 }],
            }],
        });
        scene.transforms.push(Transform {
            id: "p1".into(),
            pose: Pose2 {
                at: Vec2 { x: 35.0, y: -12.0 },
                rotation: 0.0,
            },
        });
        let snapshot = AcceptedSnapshot {
            session_epoch: SessionEpoch(2),
            token: SnapshotToken(7),
            document: Arc::new(doc),
            scene: Arc::new(scene),
        };
        let scope = Scope {
            session_epoch: SessionEpoch(2),
            scope_epoch: 1,
            document_id: "doc-1".into(),
            board_id: "board-a".into(),
            instance_id: None,
        };
        assert_eq!(
            pcb_bounds(&snapshot, &scope),
            Some((-10.0, 35.0, -12.0, 15.0))
        );

        let wrong_epoch = Scope {
            session_epoch: SessionEpoch(3),
            ..scope
        };
        assert_eq!(pcb_bounds(&snapshot, &wrong_epoch), None);
    }
}
