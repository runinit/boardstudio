//! Case readiness derived from a document and its accepted scene.
//!
//! These checks read only document and scene data, so hosts can gate Case work without
//! linking the document engine.

use crate::model::{ProjectDoc, SceneDelta};

/// Legacy authored Case bodies were retired in formatVersion 9.
/// Retained for pre-Pass-XD compatibility; always returns `false`.
pub fn authored_case_geometry_ready(
    _document: &ProjectDoc,
    _scene: &SceneDelta,
    _board_id: &str,
) -> bool {
    false
}

fn current_outline_ready(document: &ProjectDoc, scene: &SceneDelta, board_id: &str) -> bool {
    scene.revision == document.revision
        && document.boards.iter().any(|board| board.id == board_id)
        && scene
            .board_readiness
            .iter()
            .any(|r| r.board_id == board_id && r.outline)
        && scene.board_contours.iter().any(|entry| {
            entry.board_id == board_id && entry.contours.iter().any(|contour| !contour.hole)
        })
}

/// Whether a current scene has a usable outline or the board has parts that
/// can seed a temporary Case-only envelope.
pub fn case_outline_available(document: &ProjectDoc, scene: &SceneDelta, board_id: &str) -> bool {
    if scene.revision != document.revision {
        return false;
    }
    current_outline_ready(document, scene, board_id)
        || document
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .is_some_and(|board| {
                document.parts.iter().any(|part| {
                    board.part_ids.contains(&part.id)
                        && document.definitions.iter().any(|definition| {
                            definition.id == part.definition_id
                                && part.contributes_to_outline(definition)
                        })
                })
            })
}

/// Whether Case preparation may run for a selected board (Auto | Authored vs Disabled).
pub fn case_preparation_ready(
    document: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    configured: bool,
) -> bool {
    configured && case_outline_available(document, scene, board_id)
}

/// Id of the finding raised when a Case body references a missing material.
pub fn case_material_finding_id(body_id: &str) -> String {
    format!("case:{body_id}:material")
}

/// Whether a finding id was produced by [`case_material_finding_id`].
pub fn is_case_material_finding_id(id: &str) -> bool {
    id.starts_with("case:") && id.ends_with(":material")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PartKind;
    use serde_json::{from_value, json};

    #[test]
    fn case_outline_availability_requires_current_scene_and_eligible_board_geometry() {
        let mut document = ProjectDoc::empty("d", "Fixture");
        document.revision = 5;
        document.boards.push(
            from_value(json!({
                "id": "main", "name": "Main", "outlineIds": [], "partIds": [],
                "netIds": [], "thickness": 1.6
            }))
            .unwrap(),
        );
        let mut scene: SceneDelta = from_value(json!({
            "revision": 5, "transactionId": "open", "changedIds": [],
            "transforms": [], "matrixScenes": [], "contours": [],
            "boardContours": [], "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .unwrap();

        assert!(!case_outline_available(&document, &scene, "main"));
        assert!(!case_preparation_ready(&document, &scene, "main", true));

        document.boards[0].part_ids.push("p".into());
        document.parts.push(
            from_value(json!({
                "id": "p", "definitionId": "def", "reference": "S1", "side": "front",
                "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
            }))
            .unwrap(),
        );
        document.definitions.push(
            from_value(json!({
                "id": "def", "name": "Part", "kind": "utility",
                "courtyard": [], "pads": []
            }))
            .unwrap(),
        );
        assert!(!case_outline_available(&document, &scene, "main"));

        for kind in [
            PartKind::Switch,
            PartKind::Controller,
            PartKind::Connector,
            PartKind::Encoder,
            PartKind::Passive,
            PartKind::Custom,
        ] {
            document.definitions[0].kind = kind;
            assert!(case_outline_available(&document, &scene, "main"));
        }
        assert!(case_preparation_ready(&document, &scene, "main", true));
        assert!(!case_preparation_ready(&document, &scene, "main", false));
        assert!(!case_outline_available(&document, &scene, "missing"));

        scene.revision -= 1;
        assert!(!case_outline_available(&document, &scene, "main"));
        scene.revision += 1;
        document.parts[0].outline = Some(from_value(json!({"excluded": true})).unwrap());
        assert!(!case_outline_available(&document, &scene, "main"));

        scene.board_readiness.push(
            from_value(json!({
                "boardId": "main", "outline": true, "pcb": false, "case": false
            }))
            .unwrap(),
        );
        scene.board_contours.push(
            from_value(json!({
                "boardId": "main",
                "contours": [{"hole": false, "points": [
                    {"x": 0.0, "y": 0.0}, {"x": 10.0, "y": 0.0}, {"x": 0.0, "y": 10.0}
                ]}]
            }))
            .unwrap(),
        );
        assert!(case_outline_available(&document, &scene, "main"));
    }
}
