#[path = "module_import/board_source.rs"]
mod board_source;
#[path = "module_import/case_preview.rs"]
mod case_preview;
#[path = "module_import/circuit_identity.rs"]
mod circuit_identity;
#[path = "module_import/imported_geometry.rs"]
mod imported_geometry;

use boardstudio_core::CoreEngine;
use boardstudio_core::model::{
    ArtifactError, ArtifactErrorCode, HardwareSource, Pose2, ProjectDoc,
};
use serde_json::{Value, json};

const FRONT_SLOT: &str = include_str!("fixtures/pcb_front_slot.kicad_pcb");
const VIK_SPLITTER: &str = include_str!(
    "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/vik-splitter/vik-splitter.kicad_pcb"
);

fn import(source: String, id: &str) -> Result<Value, ArtifactError> {
    let provenance: HardwareSource = serde_json::from_value(json!({
        "repository":"https://example.invalid/repo","revision":"abc",
        "path":"board.kicad_pcb","license":"MIT"
    }))
    .unwrap();
    boardstudio_core::artifact::import_module_board(
        &source,
        id,
        "Fixture module",
        provenance,
        "fixture".into(),
        "source".into(),
        None,
    )
    .map(|definition| serde_json::to_value(&definition).expect("module definition JSON"))
}

fn source_board_with(extra: &str) -> String {
    let source = FRONT_SLOT.trim_end();
    format!("{}\n{extra}\n)", source.strip_suffix(')').unwrap())
}

fn resolve_source_modules(definitions: Vec<Value>) -> Value {
    let mut document =
        serde_json::to_value(ProjectDoc::empty("source-preview", "Source preview")).unwrap();
    document["boards"] = json!([{"id":"host","name":"Host","partIds":[],"netIds":[],"outlineIds":["outline"],"thickness":1.6}]);
    document["outline"] = json!([{"kind":"rect","id":"outline","center":{"x":0,"y":0},"size":{"x":200,"y":200},"radius":0,"operation":"add"}]);
    document["modules"] = definitions.iter().enumerate().map(|(index, definition)| json!({
        "id":format!("mounted-{index}"),"definitionId":definition["id"],"hostBoardId":"host",
        "hostFace":"front","facingFace":"back","at":{"x":index*60,"y":0},"rotation":0,
        "gap":3,"attachment":"board","detached":false,"serviceClearance":0
    })).collect();
    document["moduleDefinitions"] = definitions.into();
    let document: ProjectDoc = serde_json::from_value(document).expect("test document model");
    let resolution = CoreEngine::resolve_modules(&document, "host", None).expect("modules resolve");
    serde_json::to_value(&resolution).expect("modules JSON")
}

fn read_source(source: &str) -> Result<Value, ArtifactError> {
    read_placed_source(source, (0, 0), 0, false)
}

fn read_placed_source(
    source: &str,
    (x, y): (i32, i32),
    rotation: i32,
    flipped: bool,
) -> Result<Value, ArtifactError> {
    let placement: Pose2 =
        serde_json::from_value(json!({"at":{"x":x,"y":y},"rotation":rotation})).unwrap();
    boardstudio_core::artifact::read_board_source(source, placement, flipped)
        .map(|board| serde_json::to_value(&board).expect("board JSON"))
}

fn preview(source: &str, revision: u64) -> Result<Value, ArtifactError> {
    boardstudio_core::artifact::preview_board(source, revision)
        .map(|preview| serde_json::to_value(&preview).expect("preview JSON"))
}

fn error_code(error: &ArtifactError) -> String {
    match error.code {
        ArtifactErrorCode::ParseError => "parse-error",
        ArtifactErrorCode::Validation => "validation",
        ArtifactErrorCode::Unsupported => "unsupported",
        ArtifactErrorCode::StaleResult => "stale-result",
        ArtifactErrorCode::NotFound => "not-found",
        ArtifactErrorCode::Internal => "internal",
    }
    .to_owned()
}

fn error_of(result: &Result<Value, ArtifactError>) -> (String, String) {
    match result {
        Err(error) => (error_code(error), error.message.clone()),
        Ok(value) => panic!("expected an error, got {value}"),
    }
}
