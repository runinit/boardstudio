use crate::support::fixture::request;
use crate::support::query;
use crate::support::session::resolve_case;
use boardstudio_core::CoreEngine;
use serde_json::{Value, json};

fn document(supports: Value, above: bool) -> (Value, Value) {
    let mut doc = query::module_host_document();
    doc["moduleDefinitions"] = query::module_reference_definition(0.0, 0.0);
    doc["modules"] = json!([{
        "id":"module-1","definitionId":"reference","hostBoardId":"host","hostFace":if above {"front"} else {"back"},"facingFace":"front",
        "at":{"x":0,"y":0},"rotation":0,"gap":3,"attachment":"case","mountSupports":supports
    }]);
    doc["mechanical"] = query::rigid_mechanical("host", if above { 0.5 } else { 3.5 });
    let contours = json!([{"hole":false,"points":[{"x":-40,"y":-40},{"x":40,"y":-40},{"x":40,"y":40},{"x":-40,"y":40}]}]);
    (doc, contours)
}

#[test]
fn explicit_module_support_becomes_a_preparable_case_boss() {
    let (doc, contours) = document(
        json!([{"mountId":"mh1","outerDiameter":6,"holeDiameter":2.2,"z":-1.8,"height":1}]),
        false,
    );
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, contours);
    let assembly = &resolved["assembly"];
    assert_eq!(
        assembly["generationBlocked"], false,
        "{}",
        assembly["diagnostics"]
    );
    let bottom = assembly["case"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "bottom")
        .unwrap();
    let ops = bottom["body"]["ops"].as_array().unwrap();
    let boss = ops
        .iter()
        .find(|op| op["id"] == "boss:module:module-1:mh1")
        .unwrap();
    assert_eq!(boss["op"], "union-cylinder");
    assert!(boss["at"]["x"].as_f64().unwrap().abs() < 1e-8);
    assert!(boss["at"]["y"].as_f64().unwrap().abs() < 1e-8);
    assert!((boss["radius"].as_f64().unwrap() - 3.0).abs() < 1e-8);
    assert!(((boss["zMax"].as_f64().unwrap() - boss["zMin"].as_f64().unwrap()) - 1.0).abs() < 1e-8);
    let hole = ops
        .iter()
        .find(|op| op["id"] == "hole:module:module-1:mh1")
        .unwrap();
    assert_eq!(hole["op"], "subtract-cylinder");
    assert!((hole["radius"].as_f64().unwrap() - 1.1).abs() < 1e-8);
    assert!((bottom["body"]["z"].as_f64().unwrap() + 9.2).abs() < 1e-8);
    let prepared = request(
        &mut CoreEngine::new(),
        json!({"id":"prepare","kind":"prepare-case","ir":assembly["case"]}),
    );
    assert_eq!(prepared["kind"], "case-prepared", "{prepared}");
    let prepared_boss = prepared["ir"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "bottom")
        .unwrap()["body"]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "boss:module:module-1:mh1")
        .unwrap();
    assert_eq!(prepared_boss["op"], "union-cylinder");
}

#[test]
fn above_module_support_bridges_to_case_plate_and_prepares() {
    let (doc, contours) = document(
        json!([{"mountId":"mh1","outerDiameter":6,"holeDiameter":2.2,"z":0.8,"height":1}]),
        true,
    );
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, contours);
    let assembly = &resolved["assembly"];
    assert_eq!(
        assembly["generationBlocked"], false,
        "{}",
        assembly["diagnostics"]
    );
    let plate = assembly["case"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "plate")
        .unwrap();
    let boss = plate["body"]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "boss:module:module-1:mh1")
        .unwrap();
    assert_eq!(boss["op"], "union-cylinder");
    assert!(
        (boss["zMax"].as_f64().unwrap() - boss["zMin"].as_f64().unwrap() - 1.0).abs() < 1e-8,
        "{boss}"
    );
    assert!(
        (plate["body"]["z"].as_f64().unwrap() + plate["body"]["thickness"].as_f64().unwrap() - 2.0)
            .abs()
            < 1e-8
    );
    let prepared = request(
        &mut CoreEngine::new(),
        json!({"id":"prepare","kind":"prepare-case","ir":assembly["case"]}),
    );
    assert_eq!(prepared["kind"], "case-prepared", "{prepared}");
}

#[test]
fn case_attached_module_with_mounts_cannot_export_without_designer_supports() {
    let (doc, contours) = document(json!([]), false);
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, contours);
    let findings = resolved["assembly"]["diagnostics"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["id"] == "module/module-1/mount-support/mh1"),
        "{findings:?}"
    );
    assert_eq!(resolved["assembly"]["generationBlocked"], true);
    assert!(
        resolved["assembly"]["findingMarkers"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |marker| marker["findingId"] == "module/module-1/mount-support/mh1"
                    && marker["contours"][0]["points"].as_array().unwrap().len() == 128
            )
    );
}

#[test]
fn annular_support_must_have_uninterrupted_case_material_at_its_anchor_face() {
    let (doc, mut contours) = document(
        json!([{"mountId":"mh1","outerDiameter":6,"holeDiameter":2.2,"z":-1.8,"height":1}]),
        false,
    );
    contours
        .as_array_mut()
        .unwrap()
        .push(json!({"hole":true,"points":[
            {"x":1.8,"y":-0.2},{"x":2.3,"y":-0.2},{"x":2.3,"y":0.2},{"x":1.8,"y":0.2}
        ]}));
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, contours);
    let findings = resolved["assembly"]["diagnostics"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["id"] == "module/module-1/mount-support/mh1"),
        "{findings:?}"
    );
    assert_eq!(resolved["assembly"]["generationBlocked"], true);
}

#[test]
fn internal_gasket_keeps_the_fixed_module_support_on_the_final_floor() {
    let (mut doc, contours) = document(
        json!([{"mountId":"mh1","outerDiameter":6,"holeDiameter":2.2,"z":-1.8,"height":1}]),
        false,
    );
    // Legacy-implied gasket travel (0.2 mm each way, zero lateral): the
    // pre-ADR-0043 mount default with no explicit travel or compression spec.
    doc["mechanical"].as_object_mut().unwrap().remove("mount");
    doc["mechanical"]["architecture"] = json!({
        "kind": "gasket", "style": "poron-strip", "carrier": "plate", "plateMode": "plated",
        "compression": {"freeThicknessMm": 2.0, "preloadRatio": 0.15,
            "downwardTravelMm": 0.2, "upwardTravelMm": 0.2, "toleranceMm": 0.05,
            "maxCompressionRatio": 0.5, "lateralClearanceMm": 0.0,
            "hardStopClearanceMm": 0.4},
        "closure": {"kind": "screws", "hardware":
            serde_json::to_value(boardstudio_core::model::InternalClosureHardware::default_m2()).unwrap()},
        "tuning": {"minimumWallMm": 2.0, "supportCount": 4, "autoCount": true},
        "pad": {"autoSize": true, "lengthMm": 80.0, "widthMm": 3.0}
    });

    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, contours);
    let assembly = &resolved["assembly"];
    assert_eq!(
        assembly["generationBlocked"], false,
        "{}",
        assembly["diagnostics"]
    );
    let bottom = assembly["case"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "bottom")
        .unwrap();
    let floor =
        bottom["body"]["z"].as_f64().unwrap() + bottom["body"]["thickness"].as_f64().unwrap();
    assert!((floor + 7.2).abs() < 1e-8, "{floor}");
    let prepared = request(
        &mut CoreEngine::new(),
        json!({
            "id":"prepare","kind":"prepare-case","ir":assembly["case"]
        }),
    );
    let bottom = prepared["ir"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["body"]["id"] == "bottom")
        .unwrap();
    assert!(bottom["body"]["ops"].as_array().unwrap().iter().any(|op| {
        op["id"] == "boss:module:module-1:mh1"
            && op["op"] == "union-cylinder"
            && ((op["zMax"].as_f64().unwrap() - op["zMin"].as_f64().unwrap()) - 1.0).abs() < 1e-8
    }));
}
