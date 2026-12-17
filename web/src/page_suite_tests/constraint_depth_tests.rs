//! Browser half of the constraint-depth boundary: replays the depth-budget
//! check through the real typed `CoreEngine` entry point on `wasm32`, so the
//! packaged build enforces the same conservative budget the native
//! `constraint_depth` suite pins without trapping the WASM stack.
use boardstudio_core::CoreEngine;
use boardstudio_core::model::ProjectDoc;
use serde_json::{Value, json};
use wasm_bindgen_test::wasm_bindgen_test;

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

// Mirrors Core's private budget; this packaged-build test pins that the WASM
// boundary refuses the same inputs the native suite refuses.
const MAX_DEPENDENCY_DEPTH: usize = 256;

/// A linear chain whose lexicographically first target depends on every later
/// part, matching the native suite's hostile input shape.
fn chain_document(count: usize) -> ProjectDoc {
    let mut document: Value =
        serde_json::to_value(ProjectDoc::empty("wasm-depth", "WASM depth")).unwrap();
    document["definitions"] = json!([{
        "id":"def","name":"Switch","kind":"switch","courtyard":[],"pads":[]
    }]);
    document["parts"] = json!(
        (0..count)
            .map(|index| json!({
                "id": format!("p{index:05}"), "definitionId": "def",
                "reference": format!("SW{index}"),
                "pose": {"at": {"x": index as f64 * 10.0, "y": 0.0}, "rotation": 0.0},
                "side": "front"
            }))
            .collect::<Vec<_>>()
    );
    document["constraints"] = json!(
        (0..count.saturating_sub(1))
            .map(|index| json!({
                "kind": "framed", "id": format!("c{index:05}"),
                "source": {"kind": "part", "partId": format!("p{:05}", index + 1)},
                "target": {"kind": "part", "partId": format!("p{index:05}")},
                "relation": {"kind": "offset", "offset": {"x": 10.0, "y": 0.0}, "rotation": 0.0}
            }))
            .collect::<Vec<_>>()
    );
    serde_json::from_value(document).unwrap()
}

#[wasm_bindgen_test]
fn wasm_constraint_depth_boundary_is_conservative() {
    let mut engine = CoreEngine::new();
    engine
        .open(chain_document(MAX_DEPENDENCY_DEPTH))
        .expect("at-budget open succeeds");

    let above = engine
        .open(chain_document(MAX_DEPENDENCY_DEPTH + 1))
        .unwrap_err();
    assert!(
        above.contains("depth exceeds"),
        "one over budget is refused: {above}"
    );

    let deep = engine.open(chain_document(2_000)).unwrap_err();
    assert!(
        deep.contains("depth exceeds"),
        "a much deeper chain is refused without trapping: {deep}"
    );
}
