//! Public acceptance flow for one mixed host/module project.
//! Module envelope values below are explicit test fixtures, not upstream hardware claims.
use crate::support::fixture;
use crate::support::query;
use crate::support::session::builders::{import_module_board, resolve_modules};
use crate::support::session::resolve_case;
use boardstudio_core::CoreEngine;
use boardstudio_core::archive;
use boardstudio_core::artifact::kicad;
use boardstudio_core::firmware::FirmwareRequest;
use boardstudio_core::model::{
    CaseAssemblyIR, EditCommand, EditOperation, EditPhase, Matrix, ModuleDefinition,
    PartDefinition, Pose2, PrepareExportRequest, Side, Vec2,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const THQ_LIBRARY: &str = include_str!("../../catalogue/parts/imported-parts.json");
const VIK_LIBRARY: &str = include_str!("../../catalogue/modules/imported-modules.json");
const HAPTIC_SOURCE: &str = include_str!(
    "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/haptic-drv2605l/haptic-drv2605l.kicad_pcb"
);

fn thq_definition(id: &str) -> Value {
    serde_json::from_str::<Value>(THQ_LIBRARY).unwrap()["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["definition"]["id"] == id)
        .unwrap()["definition"]
        .clone()
}

fn vik_definition(row: &str) -> Value {
    serde_json::from_str::<Value>(VIK_LIBRARY).unwrap()["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["row"] == row)
        .unwrap()["definition"]
        .clone()
}

fn base_document() -> Value {
    let mut document = serde_json::to_value(boardstudio_core::model::ProjectDoc::empty(
        "mixed-acceptance",
        "Mixed project acceptance",
    ))
    .unwrap();
    document["boards"] = json!([{"id":"host","name":"Host PCB","partIds":[],"netIds":[],"outlineIds":["outline"],"thickness":1.6}]);
    document["outline"] = json!([{"kind":"rect","id":"outline","center":{"x":0,"y":0},"size":{"x":110,"y":80},"radius":0,"operation":"add"}]);
    let rotation = thq_definition("thqwgd001:rotation-reversible");
    document["definitions"] = json!([
        {"id":"host-switch","name":"Host MX switch","kind":"switch","courtyard":[{"x":-9,"y":-9},{"x":9,"y":-9},{"x":9,"y":9},{"x":-9,"y":9}],"pads":[]},
        rotation
    ]);
    document["matrices"] = json!([{
        "id":"matrix","name":"Switch matrix","boardId":"host","rows":1,"columns":2,
        "pitch":{"x":19.05,"y":19.05},"origin":{"x":0,"y":0},"definitionId":"host-switch","partIds":[],
        "cells":[{"row":0,"column":0,"enabled":true},{"row":0,"column":1,"enabled":true}]
    }]);
    document["mechanical"] = query::rigid_mechanical("host", 3.5);

    // Explicit synthetic design fixtures exercise the transform and case paths without
    // qualifying the pinned VIK splitter assembly, whose upstream envelope remains unknown.
    let fixture = |id: &str| {
        json!({
            "id":id,"name":"Illustrative daughterboard fixture","family":"test-fixture","variant":"designer-entered profile",
            "source":{"repository":"https://example.invalid/boardstudio-test-fixture","revision":"fixture-v1","path":id,"license":"CC0-1.0"},
            "board":{"thickness":1.6,"contours":[{"hole":false,"points":[{"x":-5,"y":-4},{"x":5,"y":-4},{"x":5,"y":4},{"x":-5,"y":4}]}]},
            "mounts":[],"volumes":[{"id":"body","purpose":"occupied","source":"test-only designer input","qualified":true,
              "geometry":{"points":[{"x":-4,"y":-3},{"x":4,"y":-3},{"x":4,"y":3},{"x":-4,"y":3}],"z":0.8,"height":2.0}}],
            "openings":[],"models":[],"candidateModels":[],"gates":[],"interfaces":[],
            "electrical":{"protocol":"pass-through","requiredSignals":[]},"constituents":[{"reference":"TEST1","name":"fixture-only part","footprint":"test:fixture"}]
        })
    };
    let above = fixture("fixture-above");
    let below = fixture("fixture-below");
    let mut rotary = vik_definition("ec11-evqwgd001");
    rotary["electrical"]["rotaryProfile"]["steps"] = json!(24);
    rotary["electrical"]["rotaryProfile"]["triggersPerRotation"] = json!(4);
    document["moduleDefinitions"] = json!([above, below, rotary]);
    document["modules"] = json!([
        {"id":"fixture/above","definitionId":"fixture-above","hostBoardId":"host","hostFace":"front","facingFace":"front","at":{"x":30,"y":20},"rotation":0,"gap":3,"attachment":"board","detached":false,"serviceClearance":0},
        {"id":"fixture/below","definitionId":"fixture-below","hostBoardId":"host","hostFace":"back","facingFace":"front","at":{"x":65,"y":20},"rotation":180,"gap":3,"attachment":"board","detached":false,"serviceClearance":0},
        {"id":"module/encoder","definitionId":rotary["id"],"hostBoardId":"host","hostFace":"front","facingFace":"back","at":{"x":96,"y":20},"rotation":0,"gap":3,"attachment":"board","detached":false,"serviceClearance":0}
    ]);
    document
}

fn import_haptic() -> Value {
    let provenance = json!({"repository":"https://github.com/sadekbaroudi/vik","revision":"cd5d16e4cd9137a229fc673412a89d75f4e64553",
        "path":"pcb/haptic-drv2605l/haptic-drv2605l.kicad_pcb","license":"CERN-OHL-S-2.0"});
    import_module_board(
        "vik:haptic-fixture",
        "DRV2605L fixture",
        HAPTIC_SOURCE,
        &provenance,
        "feedback",
        "source",
        None,
    )
}

#[test]
fn mixed_host_project_keeps_module_ownership_and_public_export_gates_together() {
    let mut engine = CoreEngine::new();
    let opened = fixture::open_json(&mut engine, &base_document()).expect("mixed document opens");
    let mut replacement = opened["document"]["matrices"][0].clone();
    let tactile = thq_definition("thqwgd001:c-2pin-reversible");
    replacement["cells"][1]["definitionId"] = json!(tactile["id"]);
    replacement["cells"][1]["variant"] = json!(tactile["id"]);
    let replaced = fixture::apply_command(
        &mut engine,
        EditCommand {
            base_revision: opened["document"]["revision"].as_u64().unwrap(),
            transaction_id: "mixed/replace-matrix".into(),
            phase: EditPhase::Commit,
            target_ids: vec!["matrix".into()],
            operation: EditOperation::SetMatrix {
                matrix: serde_json::from_value::<Matrix>(replacement)
                    .expect("replacement matrix fixture"),
                definitions: Some(
                    serde_json::from_value::<Vec<PartDefinition>>(json!([tactile]))
                        .expect("tactile definition fixture"),
                ),
            },
        },
    )
    .expect("matrix replace commits");
    assert!(
        replaced["document"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|part| part["definitionId"] == "thqwgd001:c-2pin-reversible")
    );
    assert_eq!(replaced["document"]["modules"].as_array().unwrap().len(), 3);

    let haptic = import_haptic();
    let embedded = fixture::apply_command(
        &mut engine,
        EditCommand {
            base_revision: replaced["document"]["revision"].as_u64().unwrap(),
            transaction_id: "mixed/embed-haptic".into(),
            phase: EditPhase::Commit,
            target_ids: vec!["embedded/haptic".into()],
            operation: EditOperation::EmbedModuleCircuit {
                id: "embedded/haptic".into(),
                definition: serde_json::from_value::<ModuleDefinition>(haptic)
                    .expect("haptic definition fixture"),
                host_board_id: "host".into(),
                pose: Pose2 {
                    at: Vec2 { x: 10.0, y: 30.0 },
                    rotation: 0.0,
                },
                side: Side::Front,
                joins: BTreeMap::new(),
            },
        },
    )
    .expect("haptic embed commits");
    let document = &embedded["document"];
    let circuit = &document["embeddedCircuits"][0];
    assert!(!circuit["partIds"].as_array().unwrap().is_empty());
    assert!(document["parts"].as_array().unwrap().iter().any(|part| {
        circuit["partIds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == &part["id"])
    }));
    assert!(
        document["moduleDefinitions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|definition| definition["id"] == "vik:haptic-fixture")
    );

    let resolved = resolve_modules(document);
    let layers = resolved["modules"].as_array().unwrap();
    assert!(
        layers
            .iter()
            .any(|module| module["id"] == "fixture/above" && module["flipped"] == true)
    );
    assert!(
        layers
            .iter()
            .any(|module| module["id"] == "fixture/below" && module["flipped"] == false)
    );

    let contours = json!([{"hole":false,"points":[{"x":-55,"y":-40},{"x":55,"y":-40},{"x":55,"y":40},{"x":-55,"y":40}]}]);
    let mechanical = resolve_case(document, contours.clone());
    assert_eq!(mechanical["generationBlocked"], true);
    assert!(
        mechanical["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["id"] == "module/fixture/above/case-material/plate"
                    && finding["targetIds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|id| id == "fixture/above")
            }),
        "{}",
        mechanical["diagnostics"]
    );
    assert!(
        mechanical["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|module| module["id"] == "fixture/above")
    );
    assert!(
        mechanical["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|module| module["id"] == "fixture/below")
    );
    let case = &mechanical["case"];
    let ir: CaseAssemblyIR = serde_json::from_value(case.clone()).unwrap();
    let prepared = CoreEngine::prepare_case(&ir)
        .unwrap_or_else(|message| panic!("{message}: {}", mechanical["diagnostics"]));
    let prepared = serde_json::to_value(&prepared).unwrap();
    assert!(prepared["bodies"].as_array().unwrap().len() >= 2);

    let firmware = json!({
        "controller_profile":"ceoloide/mcu_nice_nano","board_name":"host","mode":"matrix",
        "rows":[{"terminal":"P21","gpio":"P0.31"}],"columns":[{"terminal":"P20","gpio":"P0.29"}],
        "keys":[{"id":"matrix/matrix/r0c0","row":0,"column":0},{"id":"matrix/matrix/r0c1","row":0,"column":1}],
        "diode_direction":"col2row","encoders":[{"id":"module/encoder","profile":document["moduleDefinitions"][2]["electrical"]["rotaryProfile"],"aGpio":"P0.02","bGpio":"P1.15"}],
        "encoder_ids":["module/encoder"],"keymap":{"layers":[{"id":"base","name":"Base","bindings":{},"sensors":{"module/encoder":{"clockwise":{"kind":"key-press","keycode":"RIGHT"},"counterclockwise":{"kind":"key-press","keycode":"LEFT"}}}}],"macros":[]},
        "hardware":{"boardId":"host","modules":[
            {"id":"fixture/above","name":"Illustrative above","protocol":"pass-through","gates":[]},
            {"id":"fixture/below","name":"Illustrative below","protocol":"pass-through","gates":[]},
            {"id":"module/encoder","name":"EC11 VIK","catalogueRow":"ec11-evqwgd001","source":document["moduleDefinitions"][2]["source"],"protocol":"gpio","rotaryProfile":document["moduleDefinitions"][2]["electrical"]["rotaryProfile"],"gates":[]}
        ],"physicalInstances":[],"moduleFindings":[],"embeddedCircuitIds":["embedded/haptic"]}
    });
    let firmware_request: FirmwareRequest = serde_json::from_value(firmware).unwrap();
    let message = CoreEngine::generate_firmware(&firmware_request).unwrap_err();
    assert!(message.contains("Embedded module circuits"));

    // Host preview captures host-owned and explicitly embedded footprints;
    // above/below module BOMs remain separate while fabrication stays gated.
    let export_request = json!({
        "snapshotToken":"mixed-host","expectedRevision":document["revision"],"document":document,
        "target":{"kind":"board","boardId":"host"},"contours":contours,
        "modelPaths":{"bundled-model:thqwgd001/THQWGD001C [2pin] #1.stp":"models/thq-tactile.step"}
    });
    let request: PrepareExportRequest = serde_json::from_value(export_request.clone()).unwrap();
    let fabrication = kicad::export(request).unwrap_err();
    assert!(
        fabrication
            .message
            .contains("Physical encoder part identity")
    );
    // Preview still assembles host-owned and explicitly embedded footprints.
    let request: PrepareExportRequest = serde_json::from_value(export_request).unwrap();
    let preview =
        kicad::preview(request).unwrap_or_else(|error| panic!("preview: {}", error.message));
    let preview = serde_json::to_value(&preview).unwrap();
    assert!(preview["diagnostics"].as_array().is_some());

    let project_json = serde_json::to_string(document).unwrap();
    let packed = archive::pack_project(&project_json, None, &[], &[]).expect("pack project");
    let (roundtrip_json, _, _) = archive::unpack_project(&packed).expect("unpack project");
    let roundtrip: Value = serde_json::from_str(&roundtrip_json).unwrap();
    assert_eq!(roundtrip["embeddedCircuits"], document["embeddedCircuits"]);
    assert_eq!(roundtrip["modules"], document["modules"]);
    assert_eq!(roundtrip["matrices"], document["matrices"]);
}
