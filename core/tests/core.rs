use crate::support::fixture::{self, matrix_document as matrix_doc, scene_and_document as scene};
use crate::support::session::{
    builders::{move_key, move_parts, set_row_offsets},
    open_engine,
};
use boardstudio_core::CoreEngine;
use boardstudio_core::EditOutcome;
use boardstudio_core::model::*;

#[path = "core/core_chunk0.rs"]
mod core_chunk0;
#[path = "core/core_chunk1.rs"]
mod core_chunk1;
#[path = "core/core_chunk2.rs"]
mod core_chunk2;
#[path = "core/core_chunk3.rs"]
mod core_chunk3;
fn preview(result: Result<EditOutcome, String>) -> SceneDelta {
    match result {
        Ok(EditOutcome::Preview(scene)) => scene,
        other => panic!("expected preview: {other:?}"),
    }
}
fn edit(base: u64, phase: EditPhase, op: EditOperation) -> EditCommand {
    fixture::edit("request", "drag-1", base, phase, op)
}

fn commit(
    engine: &mut CoreEngine,
    base: u64,
    operation: EditOperation,
) -> (SceneDelta, ProjectDoc) {
    scene(engine.commit_edit(edit(base, EditPhase::Commit, operation)))
}

fn preview_edit(engine: &mut CoreEngine, base: u64, operation: EditOperation) -> SceneDelta {
    preview(engine.apply_edit(edit(base, EditPhase::Preview, operation)))
}

fn fresh() -> (CoreEngine, ProjectDoc) {
    (CoreEngine::new(), ProjectDoc::empty("p", "Project"))
}

fn pad(id: &str, number: &str, shape: PadShape) -> Pad {
    Pad {
        id: id.into(),
        number: number.into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        size: Vec2 { x: 1.0, y: 1.0 },
        shape,
        drill: None,
        plated: None,
        side: None,
        rotation: None,
        net_id: None,
    }
}

fn net(id: &str, name: &str, part_id: &str, pad_id: &str) -> Net {
    Net {
        id: id.into(),
        name: name.into(),
        pins: vec![Pin {
            part_id: part_id.into(),
            pad_id: pad_id.into(),
        }],
    }
}

fn envelope(id: &str, part_ids: Vec<String>, margin: f64) -> OutlineFeature {
    OutlineFeature::PartEnvelope {
        connections: vec![],
        id: id.into(),
        part_ids,
        settings: Default::default(),
        margin,
        operation: Operation::Add,
    }
}

fn add_part(
    part: Part,
    board_id: Option<String>,
    definition: Option<PartDefinition>,
    layout_id: Option<String>,
) -> EditOperation {
    EditOperation::AddPart {
        part,
        board_id,
        definition,
        layout_id,
    }
}

fn mirrored_pair_request(base: u64, phase: &str) -> String {
    serde_json::json!({
        "kind": "edit", "id": "pair",
        "command": {"baseRevision": base, "transactionId": "pair", "phase": phase, "targetIds": [],
            "operation": {"kind": "create-mirrored-pair",
                "matrix": {"id": "left-matrix", "rows": 2, "columns": 3, "pitch": {"x": 19, "y": 19},
                    "origin": {"x": -20, "y": 5}, "mirror": "x", "definitionId": "switch", "boardId": "board", "partIds": []},
                "left": {"id": "left-layout", "name": "Left half", "boardId": "board", "matrixIds": ["left-matrix"], "partIds": []},
                "right": {"id": "right-layout", "name": "Right half", "boardId": "board", "matrixIds": ["right-matrix"], "partIds": [],
                    "mirrorLink": {"sourceId": "left-layout", "axisX": 10}}
            }
        }
    }).to_string()
}

fn linked_pair() -> (CoreEngine, ProjectDoc) {
    let mut engine = CoreEngine::new();
    engine.open(matrix_doc()).unwrap();
    let response = engine.request(&mirrored_pair_request(0, "commit"));
    let reply: CoreReply = serde_json::from_str(&response).unwrap();
    let CoreReply::Scene { document, .. } = reply else {
        panic!("expected scene: {reply:?}")
    };
    (engine, *document)
}

fn matrix(rows: u32, columns: u32) -> Matrix {
    fixture::matrix("main", rows, columns)
}
