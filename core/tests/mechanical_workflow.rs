use crate::support::fixture::{self, request};
use crate::support::session::resolve_case;
use boardstudio_core::{CoreEngine, model::ProjectDoc};
use serde_json::{Value, json};

fn configuration() -> Value {
    json!({"boardId":"board","method":"printed",
    "architecture":{"kind":"rigid","integratedPlateFrame":false,"bottomStyle":"shell","middleFrame":false},
    "plateThickness":1.5,"plateFoamThickness":1.0,"pcbThickness":1.6,"bottomFoamThickness":0.5,
    "bottomThickness":2.0,"plateToPcb":3.5,"wallThickness":2.0,"clearance":0.2,"profiles":[],"mounts":[]})
}
fn document() -> Value {
    let mut doc = serde_json::to_value(ProjectDoc::empty("mechanical", "Mechanical")).unwrap();
    doc["boards"] = json!([{"id":"board","name":"Board","outlineIds":[],"partIds":[],"netIds":[],"thickness":1.6,"traces":[],"vias":[]}]);
    doc
}
fn contours() -> Value {
    json!([{"hole":false,"points":[{"x":0,"y":0},{"x":60,"y":0},{"x":60,"y":40},{"x":0,"y":40}]},
    {"hole":true,"points":[{"x":10,"y":10},{"x":20,"y":10},{"x":20,"y":20},{"x":10,"y":20}]}])
}
#[test]
fn configuration_is_undoable_persistent_and_resolution_is_stateless() {
    let mut engine = CoreEngine::new();
    assert_eq!(
        request(
            &mut engine,
            json!({"kind":"open","id":"open","document":document()})
        )["kind"],
        "scene"
    );
    let changed = request(
        &mut engine,
        // Ticket 37: raw SetMechanical is deleted; Enable is the live typed establish.
        json!({"kind":"edit","id":"edit","command":{"baseRevision":0,"transactionId":"configure","phase":"commit","targetIds":[],"operation":{"kind":"apply-mechanical-edit","edit":{"target":{"kind":"board","boardId":"board"},"change":"enable"}}}}),
    );
    assert_eq!(changed["kind"], "scene");
    let established = changed["document"]["mechanical"].clone();
    assert!(established.is_object(), "{established}");
    let saved = changed["document"].clone();
    let resolved = resolve_case(&mut engine, "resolve", &saved, contours());
    assert_eq!(resolved["assembly"]["revision"], 1);
    let snapshot = fixture::wire_snapshot(&mut engine, "snapshot");
    assert_eq!(snapshot["document"], saved);
    let undone = request(&mut engine, json!({"kind":"undo","id":"undo"}));
    assert!(undone["document"].get("mechanical").is_none());
    let redone = request(&mut engine, json!({"kind":"redo","id":"redo"}));
    assert_eq!(redone["document"]["mechanical"], established);
    let reopened = fixture::wire_open(&mut CoreEngine::new(), "reopen", &saved);
    assert_eq!(reopened["document"]["mechanical"], established);
}

#[test]
fn opening_allowance_is_explicit_shared_and_preserves_nominal_geometry() {
    let mut doc = document();
    doc["mechanical"] = configuration();
    let nominal = resolve_case(&mut CoreEngine::new(), "nominal", &doc, contours());
    let mut config = configuration();
    config["openingAllowance"] = json!(0.2);
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "resolve", &doc, contours());
    let assembly = &result["assembly"];
    assert_eq!(
        assembly["nominalPlateContours"],
        nominal["assembly"]["plateContours"]
    );
    assert_eq!(
        assembly["plateContours"][0],
        nominal["assembly"]["plateContours"][0]
    );
    let points = assembly["plateContours"][1]["points"].as_array().unwrap();
    let min_x = points
        .iter()
        .map(|p| p["x"].as_f64().unwrap())
        .fold(f64::INFINITY, f64::min);
    assert!((min_x - 9.8).abs() < 0.002, "{result}");
    let plate = assembly["case"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["body"]["id"] == "plate")
        .unwrap();
    assert_eq!(plate["contours"], assembly["plateContours"]);
    assert!(
        assembly["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == "mechanical:fit-review")
    );
}

#[test]
fn negative_opening_allowance_shrinks_without_losing_nominal_dimensions() {
    let mut doc = document();
    let mut config = configuration();
    config["openingAllowance"] = json!(-0.2);
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "resolve", &doc, contours());
    let points = result["assembly"]["plateContours"][1]["points"]
        .as_array()
        .unwrap();
    let min_x = points
        .iter()
        .map(|p| p["x"].as_f64().unwrap())
        .fold(f64::INFINITY, f64::min);
    assert!((min_x - 10.2).abs() < 0.002, "{result}");
}

#[test]
fn holes_outside_the_material_are_diagnostics_not_silently_dropped() {
    let mut doc = document();
    doc["mechanical"] = configuration();
    let mut rings = contours();
    rings.as_array_mut().unwrap().push(json!({"hole":true,"points":[{"x":90,"y":90},{"x":95,"y":90},{"x":95,"y":95},{"x":90,"y":95}]}));
    let result = resolve_case(&mut CoreEngine::new(), "resolve", &doc, rings);
    assert!(
        result["assembly"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == "mechanical:process:outside:2" && f["severity"] == "error"),
        "{result}"
    );
}

#[test]
fn manual_mounts_must_leave_material_for_their_full_boss() {
    let mut doc = document();
    let mut config = configuration();
    config["mounts"] =
        json!([{"id":"edge","at":{"x":-1,"y":5},"kind":"hole","holeDiameter":3,"bossDiameter":6}]);
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "resolve", &doc, contours());
    assert!(
        result["assembly"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |f| f["id"] == "mechanical:process:mount-material:edge" && f["severity"] == "error"
            ),
        "{result}"
    );
}

#[test]
fn hardware_and_critical_fit_specs_require_real_targets_and_valid_dimensions() {
    let mut doc = document();
    let mut config = configuration();
    config["hardware"] = json!([{"id":"screw","partId":"plate","featureId":"missing","designation":"M2 screw","thread":"M2 x 0.4","length":6,"quantity":2}]);
    config["criticalFits"] = json!([{"id":"fit","partId":"missing","label":"Retention","from":{"x":0,"y":0},"to":{"x":0,"y":0},"tolerance":"+0.05/-0.00 mm"}]);
    doc["mechanical"] = config;
    let resolved = resolve_case(&mut CoreEngine::new(), "specs", &doc, contours());
    let findings = resolved["assembly"]["diagnostics"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f["id"] == "mechanical:hardware:screw")
    );
    assert!(
        findings
            .iter()
            .any(|f| f["id"] == "mechanical:critical-fit:fit")
    );
}

#[test]
fn hardware_and_critical_fit_specs_persist_and_match_generated_parts() {
    let mut doc = document();
    let mut config = configuration();
    config["mounts"] =
        json!([{"id":"m1","at":{"x":40,"y":20},"kind":"hole","holeDiameter":2.2,"bossDiameter":6}]);
    config["hardware"] = json!([{"id":"screw","partId":"plate","featureId":"m1","designation":"Socket screw","thread":"M2 x 0.4","length":6,"quantity":1,"tolerance":"6g"}]);
    config["criticalFits"] = json!([{"id":"fit","partId":"plate","label":"Opening","from":{"x":10,"y":10},"to":{"x":20,"y":10},"tolerance":"+0.05/-0.00 mm"}]);
    doc["mechanical"] = config.clone();
    let mut engine = CoreEngine::new();
    let opened = fixture::wire_open(&mut engine, "open", &doc);
    assert_eq!(
        serde_json::from_value::<boardstudio_core::model::MechanicalConfiguration>(
            opened["document"]["mechanical"].clone()
        )
        .unwrap(),
        serde_json::from_value::<boardstudio_core::model::MechanicalConfiguration>(config).unwrap()
    );
    let resolved = resolve_case(&mut engine, "specs", &opened["document"], contours());
    assert!(
        !resolved["assembly"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                let id = finding["id"].as_str().unwrap();
                id.starts_with("mechanical:hardware:") || id.starts_with("mechanical:critical-fit:")
            })
    );
}

#[test]
fn mechanical_diagnostics_keep_validation_order_before_outline_checks() {
    let mut doc = document();
    let mut config = configuration();
    config["plateThickness"] = json!(0.0);
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "order", &doc, json!([]));
    let findings = result["assembly"]["diagnostics"].as_array().unwrap();
    assert_eq!(
        findings
            .iter()
            .map(|finding| finding["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["mechanical:frame-outline", "mechanical:dimensions"]
    );
}

#[test]
fn battery_stack_and_body_preserve_declared_layer_order() {
    let mut doc = document();
    let mut config = configuration();
    config["battery"] = json!({
        "size":{"x":20,"y":10,"z":3},
        "at":{"x":30,"y":20},
        "cableExit":{"x":30,"y":20},
        "cableWidth":2
    });
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "battery", &doc, contours());
    let assembly = &result["assembly"];
    let stack = assembly["stack"].as_array().unwrap();
    let battery = stack.iter().find(|layer| layer["id"] == "battery").unwrap();
    assert!(
        (battery["z"].as_f64().unwrap() + battery["thickness"].as_f64().unwrap() + 1.6).abs()
            < 1e-9
    );
    let ids: Vec<_> = stack
        .iter()
        .map(|layer| layer["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "plate",
            "plate-foam",
            "pcb",
            "bottom-foam",
            "battery",
            "bottom"
        ]
    );
    assert_eq!(
        assembly["case"]["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|body| body["body"]["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["plate", "bottom", "plate-foam", "bottom-foam"]
    );
}

#[test]
fn mount_suggestions_search_beyond_obstructed_corners() {
    let mut doc = document();
    doc["mechanical"] = configuration();
    let mut boundary = contours().as_array().unwrap()[..1].to_vec();
    for (x, y) in [(0.0, 0.0), (50.0, 0.0), (50.0, 30.0), (0.0, 30.0)] {
        boundary.push(json!({"hole":true,"points":[{"x":x,"y":y},{"x":x+10.0,"y":y},{"x":x+10.0,"y":y+10.0},{"x":x,"y":y+10.0}]}));
    }
    let result = resolve_case(&mut CoreEngine::new(), "mounts", &doc, boundary);
    assert_eq!(
        result["assembly"]["suggestedMounts"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn closure_screws_have_matching_plate_holes_and_case_bosses() {
    let mut doc = document();
    let mut config = configuration();
    config["closureMounts"] = json!([{"closureKind":"screw","id":"closure-1","at":{"x":40,"y":25},"kind":"boss","holeDiameter":2.2,"bossDiameter":6,"height":8.1}]);
    doc["mechanical"] = config;
    let result = resolve_case(&mut CoreEngine::new(), "closure", &doc, contours());
    let bodies = result["assembly"]["case"]["bodies"].as_array().unwrap();
    let plate = bodies
        .iter()
        .find(|body| body["body"]["id"] == "plate")
        .unwrap();
    let bottom = bodies
        .iter()
        .find(|body| body["body"]["id"] == "bottom")
        .unwrap();
    let hole = plate["body"]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "hole:closure-1")
        .unwrap();
    let ops = bottom["body"]["ops"].as_array().unwrap();
    let boss = ops.iter().find(|op| op["id"] == "boss:closure-1").unwrap();
    assert_eq!(boss["op"], "union-cylinder");
    assert_eq!(boss["at"], hole["at"]);
    assert_eq!(boss["radius"], 3.0);
    let bore = ops.iter().find(|op| op["id"] == "hole:closure-1").unwrap();
    assert_eq!(bore["op"], "subtract-cylinder");
    assert_eq!(bore["at"], hole["at"]);
    assert_eq!(bore["radius"], 1.1);
}

#[test]
fn mount_suggestions_do_not_drill_through_copper_pads() {
    let mut doc = document();
    doc["mechanical"] = configuration();
    doc["definitions"] = json!([{"id":"copper", "name":"Copper keepout", "kind":"custom", "courtyard":[], "pads":[{"id":"1","number":"1","at":{"x":30,"y":20},"size":{"x":60,"y":40},"shape":"rect"}]}]);
    doc["parts"] = json!([{"id":"copper-part","definitionId":"copper","reference":"U1","pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front"}]);
    doc["boards"][0]["partIds"] = json!(["copper-part"]);
    let result = resolve_case(&mut CoreEngine::new(), "mounts", &doc, contours());
    assert_eq!(
        result["assembly"]["suggestedMounts"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn resolve_mechanical_rejects_blank_and_retired_constraints_versions() {
    for bad_version in ["", "   ", "2026-09-24"] {
        let mut doc = document();
        let mut cfg = configuration();
        cfg["partProcesses"] = json!([{
            "partId": "plate",
            "method": "printed",
            "material": "PLA",
            "thickness": 1.5,
            "constraintsVersion": bad_version
        }]);
        doc["mechanical"] = cfg;
        let result = resolve_case(&mut CoreEngine::new(), "bad-version", &doc, contours());
        let assembly = &result["assembly"];
        assert_eq!(
            assembly["generationBlocked"], true,
            "version {bad_version:?} must block export: {assembly}"
        );
        assert!(
            assembly["diagnostics"].as_array().unwrap().iter().any(|f| {
                f["id"] == "mechanical:process:version:plate" && f["severity"] == "error"
            }),
            "version {bad_version:?} must emit mechanical:process:version:plate error: {}",
            assembly["diagnostics"]
        );
    }
}
