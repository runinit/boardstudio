//! Typed Core outline edits and atomic version lifecycle (typed Core edits 13).
//!
//! One `apply-outline-edit` operation carries a typed target and named change; Core owns
//! validation, identity allocation from the captured seed, mutation and the single Undo
//! step. Expectations here are hand-derived from the fixture's millimetre geometry
//! (a switch courtyard of 14x14 with margin 1 gives a 16x16 envelope centred on its pose).
use crate::support::fixture::{self, outline_snapshot as document, scene};
use boardstudio_core::outline_edit::{
    OutlineChange, OutlineEdit, OutlineEditDisposition, OutlineEditTarget, evaluate,
};
use boardstudio_core::{CommittedScene, CoreEngine, model::*};

const ENVELOPE: &str = "board:board:version:refined:contour:0";

fn settings() -> serde_json::Value {
    serde_json::json!({
        "corners": "sharp", "size": 2.0, "bridgeWidth": 10.0,
        "repair": {
            "enabled": true, "maximumGapSpan": 20.0,
            "minimumConnectionWidth": 2.0, "edgeClearance": 0.0, "keepGaps": []
        }
    })
}

fn definition() -> serde_json::Value {
    serde_json::json!({
        "id": "switch", "name": "Switch", "kind": "switch",
        "courtyard": [
            { "x": -7.0, "y": -7.0 }, { "x": 7.0, "y": -7.0 },
            { "x": 7.0, "y": 7.0 }, { "x": -7.0, "y": 7.0 }
        ],
        "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                   "size": { "x": 4.0, "y": 4.0 }, "shape": "rect" }],
    })
}

/// Board "board" owns parts a (origin) and b (14,0); board "spare" owns part c far away.
fn fixture(b_at: (f64, f64)) -> serde_json::Value {
    let mut document = serde_json::to_value(ProjectDoc::empty("edits", "Edits")).unwrap();
    document["definitions"] = serde_json::json!([definition()]);
    document["parts"] = serde_json::json!([
        { "id": "a", "definitionId": "switch", "reference": "SW1", "side": "front",
          "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 } },
        { "id": "b", "definitionId": "switch", "reference": "SW2", "side": "front",
          "pose": { "at": { "x": b_at.0, "y": b_at.1 }, "rotation": 0.0 } },
        { "id": "c", "definitionId": "switch", "reference": "SW3", "side": "front",
          "pose": { "at": { "x": 100.0, "y": 0.0 }, "rotation": 0.0 } }
    ]);
    document["boards"] = serde_json::json!([
        { "id": "board", "name": "Board", "outlineIds": ["gen"], "partIds": ["a", "b"],
          "netIds": [], "thickness": 1.6 },
        { "id": "spare", "name": "Spare", "outlineIds": ["spare-gen"], "partIds": ["c"],
          "netIds": [], "thickness": 1.6 }
    ]);
    document["outline"] = serde_json::json!([
        { "kind": "part-envelope", "id": "gen", "partIds": ["a", "b"], "margin": 1.0,
          "operation": "add", "settings": settings() },
        { "kind": "part-envelope", "id": "spare-gen", "partIds": ["c"], "margin": 1.0,
          "operation": "add", "settings": settings() }
    ]);
    document
}

/// Board "board" with no Generated envelope at all (the CreateGenerated starting state).
fn fixture_without_generated() -> serde_json::Value {
    let mut document = fixture((14.0, 0.0));
    document["outline"] = serde_json::json!([{
        "kind": "part-envelope", "id": "spare-gen", "partIds": ["c"], "margin": 1.0,
        "operation": "add", "settings": settings()
    }]);
    document["boards"][0]["outlineIds"] = serde_json::json!([]);
    document
}

fn open(b_at: (f64, f64)) -> (CoreEngine, SceneDelta) {
    let mut engine = CoreEngine::new();
    let opened = scene(engine.open(serde_json::from_value(fixture(b_at)).unwrap()));
    (engine, opened)
}

fn reply(
    engine: &mut CoreEngine,
    revision: u64,
    edit: OutlineEdit,
) -> Result<CommittedScene, String> {
    let operation = EditOperation::ApplyOutlineEdit {
        edit: Box::new(edit),
    };
    engine.commit_edit(fixture::commit(
        "outline-edit",
        "outline-edit",
        revision,
        operation,
    ))
}

fn edit(engine: &mut CoreEngine, revision: u64, edit: OutlineEdit) -> SceneDelta {
    scene(reply(engine, revision, edit))
}

/// A non-outline operation (for example a component move) submitted at the same seam.
fn raw_edit(engine: &mut CoreEngine, revision: u64, operation: EditOperation) -> SceneDelta {
    scene(engine.commit_edit(fixture::commit("raw-edit", "raw-edit", revision, operation)))
}

fn board_state(doc: &ProjectDoc) -> Option<&BoardOutline> {
    doc.board_outlines
        .iter()
        .find(|state| state.board_id == "board")
}

fn version_of<'a>(doc: &'a ProjectDoc, id: &str) -> Option<&'a OutlineVersion> {
    board_state(doc)?
        .versions
        .iter()
        .find(|version| version.id == id)
}

fn create_refined(engine: &mut CoreEngine, revision: u64) -> SceneDelta {
    let change = serde_json::json!({
        "create-linked-refinement": {"version_id": "refined", "name": "Refined"}
    });
    edit(engine, revision, board_op("board", change, 4))
}

/// Build a typed board-target outline edit. Change payloads arrive as JSON
/// fixtures and decode into the typed `OutlineChange` vocabulary here, at
/// the test-builder boundary.
fn board_op(board_id: &str, change: serde_json::Value, seed: u64) -> OutlineEdit {
    OutlineEdit {
        target: OutlineEditTarget::Board {
            board_id: board_id.into(),
        },
        change: serde_json::from_value(change).expect("outline change fixture"),
        seed,
        reviewed: None,
    }
}

fn version_op(version_id: &str, change: serde_json::Value, seed: u64) -> OutlineEdit {
    OutlineEdit {
        target: OutlineEditTarget::Version {
            board_id: "board".into(),
            version_id: version_id.into(),
        },
        change: serde_json::from_value(change).expect("outline change fixture"),
        seed,
        reviewed: None,
    }
}

fn snapshot_value(engine: &mut CoreEngine) -> serde_json::Value {
    serde_json::to_value(document(engine)).unwrap()
}

fn board_contains_outline(document: &ProjectDoc, board_id: &str, outline_id: &str) -> bool {
    document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .unwrap()
        .outline_ids
        .contains(&outline_id.to_string())
}

fn connection(id: &str, width: f64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "width": width,
        "points": [{"at": {"x": 0.0, "y": 0.0}}, {"at": {"x": 14.0, "y": 0.0}}],
    })
}

fn board_gaps(scene: &SceneDelta) -> Vec<OutlineGap> {
    scene
        .board_outline_scenes
        .iter()
        .find(|scene| scene.board_id == "board")
        .unwrap()
        .gaps
        .clone()
}

fn source_contours_of(scene: &SceneDelta) -> Vec<Contour> {
    scene
        .board_outline_scenes
        .iter()
        .find(|scene| scene.board_id == "board")
        .unwrap()
        .source_contours
        .clone()
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

fn undo(engine: &mut CoreEngine) -> SceneDelta {
    scene(engine.undo())
}

fn redo(engine: &mut CoreEngine) -> SceneDelta {
    scene(engine.redo())
}

fn board_bounds(scene: &SceneDelta, board_id: &str) -> (f64, f64, f64, f64) {
    let contours = scene
        .board_contours
        .iter()
        .find(|board| board.board_id == board_id)
        .map(|board| board.contours.as_slice())
        .unwrap_or(&[]);
    bounds(contours)
}

fn bounds(contours: &[Contour]) -> (f64, f64, f64, f64) {
    contours.iter().flat_map(|contour| &contour.points).fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(min_x, min_y, max_x, max_y), point| {
            (
                min_x.min(point.x),
                min_y.min(point.y),
                max_x.max(point.x),
                max_y.max(point.y),
            )
        },
    )
}

fn reference_generated_settings() -> OutlineSettings {
    OutlineSettings {
        corners: CornerStyle::Fillet,
        size: 2.0,
        progressive_radii: None,
        bridge_width: 10.0,
        repair: None,
    }
}

trait FixtureAccess {
    fn part_envelope_margin(&self) -> f64;
    fn connections(&self) -> Vec<OutlineConnection>;
    fn keep_gap_ids(&self) -> Vec<String>;
}

impl FixtureAccess for OutlineFeature {
    fn part_envelope_margin(&self) -> f64 {
        match self {
            OutlineFeature::PartEnvelope { margin, .. } => *margin,
            _ => panic!("expected the generated envelope"),
        }
    }
    fn connections(&self) -> Vec<OutlineConnection> {
        match self {
            OutlineFeature::PartEnvelope { connections, .. } => connections.clone(),
            _ => panic!("expected the generated envelope"),
        }
    }
    fn keep_gap_ids(&self) -> Vec<String> {
        match self {
            OutlineFeature::PartEnvelope { settings, .. } => settings
                .repair
                .iter()
                .flat_map(|repair| repair.keep_gaps.iter().map(|gap| gap.id.clone()))
                .collect(),
            _ => panic!("expected the generated envelope"),
        }
    }
}

trait ContourFromFeature {
    fn from_feature(feature: &OutlineFeature) -> Contour;
}

impl ContourFromFeature for Contour {
    fn from_feature(feature: &OutlineFeature) -> Contour {
        match feature {
            OutlineFeature::Polygon { points, .. } => Contour {
                points: points.clone(),
                hole: false,
            },
            other => panic!("expected an authored polygon, got {other:?}"),
        }
    }
}

#[path = "outline_edits/edits_generated.rs"]
mod edits_generated;
#[path = "outline_edits/edits_settings.rs"]
mod edits_settings;
#[path = "outline_edits/edits_versions.rs"]
mod edits_versions;
