use crate::support::fixture;
use crate::support::query::{self, any, arr, module_host_document};
use crate::support::session::{
    builders::{import_module_board, resolve_modules},
    commit_to, module_engine, resolve_case,
};
use boardstudio_core::CoreEngine;
use boardstudio_core::electrical::ElectricalPlanRequest;
use boardstudio_core::model::{
    CaseAssemblyIR, EditOperation, ModuleDefinition, MountedModule, Pose2, ProjectDoc, Side, Vec2,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn definition() -> Value {
    json!({"id":"reference","name":"Reference daughterboard","family":"expansion","variant":"bare board",
        "source":{"repository":"https://github.com/sadekbaroudi/vik","revision":"cd5d16e4cd9137a229fc673412a89d75f4e64553","path":"pcb/vik-splitter","license":"CC-BY-SA-4.0"},
        "board":{"thickness":1.6,"contours":[{"hole":false,"points":[{"x":-12.5,"y":-12.5},{"x":12.5,"y":-12.5},{"x":12.5,"y":12.5},{"x":-12.5,"y":12.5}]}]},
        "mounts":[],"volumes":[],"openings":[],"models":[],"gates":[],
        "interfaces":[{"id":"input","role":"module","signals":["sclk","miso","cs","gpio2","mosi","gpio1","v5","rgb","scl","sda","gnd","v3v3"]}],
        "electrical":{"protocol":"pass-through","requiredSignals":[],"logicVoltage":3.3},"constituents":[]
    })
}

fn placement(face: &str, facing: &str, gap: f64) -> Value {
    json!({"id":"module-1","definitionId":"reference","hostBoardId":"host","hostFace":face,"facingFace":facing,
        "at":{"x":15,"y":7},"rotation":30,"gap":gap,"attachment":"board"})
}

/// A host document carrying one module definition and its instances.
fn mounted_doc(definition: Value, modules: Value) -> Value {
    let mut doc = module_host_document();
    doc["moduleDefinitions"] = json!([definition]);
    doc["modules"] = modules;
    doc
}

fn haptic() -> Value {
    let source = include_str!(
        "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/haptic-drv2605l/haptic-drv2605l.kicad_pcb"
    );
    import_module_board(
        "vik:haptic",
        "DRV2605L",
        source,
        &definition()["source"],
        "feedback",
        "source",
        None,
    )
}

#[test]
fn haptic_pullup_repair_is_an_explicit_source_preserving_variant() {
    let original = haptic();
    let source = include_str!(
        "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/haptic-drv2605l/haptic-drv2605l.kicad_pcb"
    );
    let repaired = import_module_board(
        "vik:haptic:repaired",
        "DRV2605L · repaired pullups",
        source,
        &definition()["source"],
        "feedback",
        "3V3 pullups with JP1 bridged",
        Some("drv2605l-pullups3v3"),
    );
    let repaired = &repaired;
    let nets = arr(&repaired["circuit"]["nets"]);
    let supply = nets.iter().find(|net| net["name"] == "+3V3").unwrap();
    for reference in ["R1", "R2", "JP1"] {
        assert!(
            any(supply, "pins", |pin| pin["partId"] == reference),
            "{reference} pullup supply must reach 3.3V"
        );
    }
    assert!(
        !nets
            .iter()
            .any(|net| net["name"] == "VCC" || net["name"] == "I2C_3V3")
    );
    assert_eq!(repaired["source"]["sha256"], original["source"]["sha256"]);
    assert!(!arr(&repaired["circuit"]["adaptations"]).is_empty());
    assert!(any(&original["circuit"], "nets", |net| net["name"] == "VCC"));
}

#[test]
fn invalid_model_scale_cannot_enter_a_project_module_snapshot() {
    for scale in [0.0, -1.0] {
        let mut engine = module_engine();
        let mut invalid = definition();
        invalid["models"] = json!([{"assetId":"source.step","offset":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0},"scale":{"x":scale,"y":1,"z":1}}]);
        fixture::commit_op(
            &mut engine,
            "invalid",
            0,
            &[],
            EditOperation::SetModuleDefinition {
                definition: serde_json::from_value::<ModuleDefinition>(invalid)
                    .expect("module definition fixture"),
            },
        )
        .expect_err("Invalid scale must leave the document unchanged");
    }
}

#[test]
fn removing_unknown_assembly_gate_requires_reviewed_geometry() {
    let mut engine = module_engine();
    let mut gated = definition();
    gated["gates"] = json!([{"output":"mechanical","code":"assembled-envelope","message":"Assembly dimensions remain unknown"}]);
    fixture::commit_op(
        &mut engine,
        "attach",
        0,
        &[],
        EditOperation::SetMountedModule {
            instance: Box::new(
                serde_json::from_value::<MountedModule>(placement("front", "back", 3.0))
                    .expect("mounted module fixture"),
            ),
            definition: Some(Box::new(
                serde_json::from_value::<ModuleDefinition>(gated.clone())
                    .expect("module definition fixture"),
            )),
            host_connector_definition: None,
        },
    )
    .expect("attach");
    gated["gates"] = json!([]);
    fixture::commit_op(
        &mut engine,
        "clear",
        1,
        &[],
        EditOperation::SetModuleDefinition {
            definition: serde_json::from_value::<ModuleDefinition>(gated)
                .expect("module definition fixture"),
        },
    )
    .expect_err("Missing assembly dimensions cannot become a qualified bare PCB");
    let undo = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(undo["document"]["revision"], 2);
    assert!(
        undo["document"]
            .get("modules")
            .is_none_or(|m| m.as_array().unwrap().is_empty())
    );
}

#[test]
fn project_module_profiles_are_editable_and_undoable_without_rewriting_provenance() {
    let mut engine = module_engine();
    let before = fixture::commit_op(
        &mut engine,
        "attach",
        0,
        &[],
        EditOperation::SetMountedModule {
            instance: Box::new(
                serde_json::from_value::<MountedModule>(placement("front", "back", 3.0))
                    .expect("mounted module fixture"),
            ),
            definition: Some(Box::new(
                serde_json::from_value::<ModuleDefinition>(definition())
                    .expect("module definition fixture"),
            )),
            host_connector_definition: None,
        },
    )
    .expect("attach");
    let mut changed = before["document"]["moduleDefinitions"][0].clone();
    changed["volumes"] = json!([{"id":"body","purpose":"occupied","source":"Measured actuator drawing, revision A","qualified":true,"geometry":{"points":[{"x":-5,"y":-3},{"x":5,"y":-3},{"x":5,"y":3},{"x":-5,"y":3}],"z":0.8,"height":2.0}}]);
    let edited = commit_to(
        &mut engine,
        "profile",
        1,
        &["reference"],
        EditOperation::SetModuleDefinition {
            definition: serde_json::from_value::<ModuleDefinition>(changed.clone())
                .expect("module definition fixture"),
        },
    )
    .expect("profile");
    assert_eq!(arr(&edited["scene"]["moduleScenes"][0]["volumes"]).len(), 1);
    let mut invalid = changed.clone();
    invalid["source"]["revision"] = json!("unrelated-new-source");
    fixture::commit_op(
        &mut engine,
        "invalid",
        2,
        &[],
        EditOperation::SetModuleDefinition {
            definition: serde_json::from_value::<ModuleDefinition>(invalid)
                .expect("module definition fixture"),
        },
    )
    .unwrap_err();
    let undo = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(
        undo["document"]["moduleDefinitions"],
        before["document"]["moduleDefinitions"]
    );
}

#[test]
fn module_preview_uses_the_resolved_frame_and_preserves_board_holes() {
    let mut def = definition();
    def["mounts"] = json!([{"sourceId":"MH1","at":{"x":0,"y":0},"diameter":2.2}]);
    def["models"] = json!([{"assetId":"model","offset":{"x":2,"y":3,"z":4},"rotation":{"x":0,"y":0,"z":0},"scale":{"x":1,"y":1,"z":1}}]);
    let mut instance = placement("back", "back", 3.0);
    instance["rotation"] = json!(0);
    let doc = mounted_doc(def, json!([instance]));
    let typed: ProjectDoc = serde_json::from_value(doc).expect("test document model");
    let reply = serde_json::to_value(
        CoreEngine::resolve_modules(&typed, "host", Some(1.6)).expect("modules resolve"),
    )
    .expect("modules JSON");
    let preview = &reply["preview"];
    let body = &preview["bodies"][0];
    assert!((body["body"]["z"].as_f64().unwrap() + 4.6).abs() < 1e-9);
    // BodyOp preview carries the mount drill as an Extrude hole.
    let ops = arr(&body["body"]["ops"]);
    let extrude = ops
        .iter()
        .find(|op| op["op"] == "extrude")
        .expect("preview board has an Extrude");
    assert_eq!(arr(&extrude["holes"]).len(), 1, "{body}");
    let transform = arr(&reply["modelPlacements"][0]["matrix"]);
    // Independent rigid-frame expectation: flipped X/Z, translated host-top frame + view offset.
    assert_eq!(transform[0], -1.0);
    assert_eq!(transform[5], 1.0);
    assert_eq!(transform[10], -1.0);
    assert_eq!(transform[12], 13.0);
    assert_eq!(transform[13], 10.0);
    assert!((transform[14].as_f64().unwrap() + 7.8).abs() < 1e-9);
}

#[test]
fn two_embedded_circuits_own_their_definitions_and_internal_nets_and_undo_atomically() {
    let mut engine = module_engine();
    let circuit = haptic();
    let first = commit_to(
        &mut engine,
        "first",
        0,
        &["first"],
        EditOperation::EmbedModuleCircuit {
            id: "first".into(),
            definition: serde_json::from_value::<ModuleDefinition>(circuit.clone())
                .expect("module definition fixture"),
            host_board_id: "host".into(),
            pose: Pose2 {
                at: Vec2 { x: -20.0, y: 0.0 },
                rotation: 90.0,
            },
            side: Side::Front,
            joins: BTreeMap::new(),
        },
    )
    .expect("first");
    let second = commit_to(
        &mut engine,
        "second",
        1,
        &["second"],
        EditOperation::EmbedModuleCircuit {
            id: "second".into(),
            definition: serde_json::from_value::<ModuleDefinition>(circuit)
                .expect("module definition fixture"),
            host_board_id: "host".into(),
            pose: Pose2 {
                at: Vec2 { x: 20.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Back,
            joins: BTreeMap::new(),
        },
    )
    .expect("second");
    let doc = &second["document"];
    let parts = arr(&doc["parts"]);
    let one = parts
        .iter()
        .find(|p| p["id"] == "embedded/first/U1")
        .unwrap();
    let two = parts
        .iter()
        .find(|p| p["id"] == "embedded/second/U1")
        .unwrap();
    assert_ne!(one["id"], two["id"]);
    assert_ne!(one["definitionId"], two["definitionId"]);
    assert_ne!(
        one["reference"], two["reference"],
        "Host PCB references must be unique across circuit copies"
    );
    assert_eq!(one["properties"]["moduleSourceReference"], "U1");
    assert_eq!(two["properties"]["moduleSourceReference"], "U1");
    let references: std::collections::BTreeSet<_> = parts
        .iter()
        .map(|p| p["reference"].as_str().unwrap())
        .collect();
    assert_eq!(references.len(), parts.len());
    let nets = arr(&doc["nets"]);
    for prefix in ["embedded/first/", "embedded/second/"] {
        let vdd = nets
            .iter()
            .find(|n| n["id"].as_str().unwrap().starts_with(prefix) && n["name"] == "+3V3")
            .unwrap();
        // Independent source pin expectations: U1 pin10, C1 pin1 and U1 EN pin5.
        let u1id = if prefix.contains("first") {
            &one["definitionId"]
        } else {
            &two["definitionId"]
        };
        let u1def = arr(&doc["definitions"])
            .iter()
            .find(|d| &d["id"] == u1id)
            .unwrap();
        for number in ["5", "10"] {
            let physical = &u1def["terminals"][number][0];
            assert!(any(vdd, "pins", |p| p["partId"] == format!("{prefix}U1")
                && p["padId"] == *physical));
        }
        assert!(
            arr(&vdd["pins"])
                .iter()
                .all(|p| p["partId"].as_str().unwrap().starts_with(prefix))
        );
    }
    assert!(
        doc.get("modules")
            .is_none_or(|m| m.as_array().unwrap().is_empty())
    );
    let undone = fixture::undo_json(&mut engine).expect("undo");
    assert_eq!(undone["document"]["parts"], first["document"]["parts"]);
    assert_eq!(undone["document"]["nets"], first["document"]["nets"]);
}

#[test]
fn copying_the_unrepaired_haptic_retains_its_precise_electrical_blocker() {
    let mut engine = module_engine();
    let reply = fixture::commit_op(
        &mut engine,
        "copy",
        0,
        &[],
        EditOperation::EmbedModuleCircuit {
            id: "source".into(),
            definition: serde_json::from_value::<ModuleDefinition>(haptic())
                .expect("module definition fixture"),
            host_board_id: "host".into(),
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            joins: BTreeMap::new(),
        },
    )
    .expect("copy");
    let finding = arr(&reply["scene"]["findings"])
        .iter()
        .find(|finding| finding["id"].as_str().unwrap().ends_with("pullup-supply"))
        .expect("Copying a circuit must not erase the source pullup defect");
    assert_eq!(finding["scope"], "pcb");
    assert_eq!(finding["severity"], "error");
    let marker = arr(&reply["scene"]["findingMarkers"])
        .iter()
        .find(|marker| marker["findingId"] == finding["id"])
        .unwrap();
    assert_eq!(
        arr(&marker["contours"]).len(),
        3,
        "Focus R1, R2 and JP1 rather than the whole copied circuit"
    );
}

#[test]
fn catalogue_retains_all_twenty_nine_rows_and_real_source_variants() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../catalogue/modules/imported-modules.json");
    let catalogue: Value = serde_json::from_str(
        &std::fs::read_to_string(file).expect("Generated module catalogue is missing"),
    )
    .unwrap();
    let entries = arr(&catalogue["modules"]);
    let rows: std::collections::BTreeSet<_> =
        entries.iter().map(|e| e["row"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), 29);
    assert!(entries.len() >= 36);
    assert!(
        entries
            .iter()
            .all(|e| e["definition"]["source"]["sha256"].as_str().unwrap().len() == 64)
    );
    assert!(
        rows.contains("vik-splitter") && rows.contains("nice!view") && rows.contains("pmw3610-xxs")
    );
    let splitter = entries.iter().find(|e| e["row"] == "vik-splitter").unwrap();
    assert_eq!(
        splitter["definition"]["source"]["upstreamStatus"],
        "Untested"
    );
    assert!(any(&splitter["definition"], "gates", |g| g["output"]
        == "mechanical"));
}

#[test]
fn modules_on_the_same_physical_i2c_contacts_report_address_conflicts_with_local_markers() {
    let mut def = definition();
    def["electrical"] = json!({"protocol":"i2c","requiredSignals":["gnd","v3v3","scl","sda"],"logicVoltage":3.3,"i2cAddress":90,"pullupOhms":4700});
    let mut a = placement("front", "back", 3.0);
    let mut b = a.clone();
    a["at"] = json!({"x":-20,"y":0});
    b["at"] = json!({"x":20,"y":0});
    b["id"] = json!("module-2");
    a["connection"] = json!({"hostConnectorPartId":"connector","modulePortId":"input","busId":"bus-a","assignments":{"scl":"P1","sda":"P0","v3v3":"VCC","gnd":"GND"},"cableType":"type-a-12-0.5"});
    b["connection"] = a["connection"].clone();
    b["connection"]["busId"] = json!("different-label-same-wires");
    let doc = mounted_doc(def, json!([a, b]));
    let mut engine = CoreEngine::new();
    let reply = fixture::open_json(&mut engine, &doc).expect("open");
    let finding = arr(&reply["scene"]["findings"])
        .iter()
        .find(|f| f["id"].as_str().unwrap().ends_with("/i2c-address"))
        .expect("Two 0x5A devices on the same wires must conflict");
    assert!(
        arr(&finding["targetIds"]).contains(&json!("module-1"))
            && arr(&finding["targetIds"]).contains(&json!("module-2"))
    );
    let marker = arr(&reply["scene"]["findingMarkers"])
        .iter()
        .find(|m| m["findingId"] == finding["id"])
        .expect("Conflict must focus the two modules");
    assert_eq!(arr(&marker["contours"]).len(), 2);
    assert!(arr(&marker["contours"]).iter().all(|c| {
        arr(&c["points"])
            .iter()
            .all(|p| p["y"].as_f64().unwrap().abs() < 18.0)
    }));
    let mut scoped = reply["document"].clone();
    scoped["physicalInstanceId"] = json!("left");
    scoped["modules"][0]["hostInstanceId"] = json!("left");
    scoped["modules"][1]["hostInstanceId"] = json!("right");
    scoped["hardware"] = json!({"topology":"split","transport":"wireless","boards":[],"instances":[{"id":"left","name":"Left","boardId":"host","half":"left","role":"central","flipped":false,"constructionLinked":false},{"id":"right","name":"Right","boardId":"host","half":"right","role":"peripheral","flipped":false,"constructionLinked":false}]});
    let isolated = fixture::open_json(&mut engine, &scoped).expect("scoped");
    assert!(
        !any(&isolated["scene"], "findings", |finding| finding["id"]
            .as_str()
            .unwrap()
            .ends_with("/i2c-address")),
        "Separate physical MCU instances must not share an address ledger"
    );
    scoped.as_object_mut().unwrap().remove("physicalInstanceId");
    scoped["definitions"] = json!([{"id":"controller","name":"Controller","kind":"controller","courtyard":[],"pads":[],"terminals":{"P1":["clock"],"P0":["data"]}}]);
    scoped["parts"] = json!([{"id":"mcu","definitionId":"controller","reference":"U1","pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front"}]);
    scoped["boards"][0]["partIds"] = json!(["mcu"]);
    let electrical_request: ElectricalPlanRequest = serde_json::from_value(
        json!({"document":scoped,"boardId":"host","instanceId":"left","mode":"matrix","locks":{},"controllerPartId":"mcu","controllerProfile":"ceoloide/mcu_nice_nano"}),
    )
    .expect("electrical request model");
    let plan = serde_json::to_value(CoreEngine::resolve_electrical(electrical_request))
        .expect("electrical plan JSON");
    assert_eq!(plan["controllerPartId"], "mcu");
    assert!(
        !any(&plan, "diagnostics", |finding| finding["code"]
            .as_str()
            .unwrap()
            .ends_with("/i2c-address")),
        "The public electrical request must scope modules by its validated physical instance"
    );
}

#[test]
fn private_module_contacts_use_actual_wires_across_mounted_and_embedded_devices() {
    let mut mounted = definition();
    mounted["electrical"] = json!({"protocol":"spi","requiredSignals":["cs"],"logicVoltage":3.3});
    let mut doc = mounted_doc(mounted, json!([]));
    doc["definitions"] = json!([{"id":"mcu","name":"Controller","kind":"controller","courtyard":[],"pads":[],"terminals":{"P1":["first"],"P0":["second"]}}]);
    doc["parts"] = json!([{"id":"mcu","definitionId":"mcu","reference":"U1","pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front"}]);
    doc["boards"][0]["partIds"] = json!(["mcu"]);
    doc["boards"][0]["netIds"] = json!(["shared-wire"]);
    doc["nets"] = json!([{"id":"shared-wire","name":"CS","pins":[{"partId":"mcu","padId":"first"},{"partId":"mcu","padId":"second"}]}]);
    let mut first = placement("front", "back", 3.0);
    first["connection"] = json!({"hostConnectorPartId":"connector","modulePortId":"input","busId":"first","assignments":{"cs":"P1"},"cableType":"type-a-12-0.5"});
    let mut second = first.clone();
    second["id"] = json!("module-2");
    second["connection"]["assignments"]["cs"] = json!("P0");
    doc["modules"] = json!([first, second]);
    let mut engine = CoreEngine::new();
    let opened = fixture::open_json(&mut engine, &doc).expect("open");
    let conflict = arr(&opened["scene"]["findings"])
        .iter()
        .find(|finding| {
            finding["id"]
                .as_str()
                .unwrap()
                .ends_with("/shared-private-contact")
        })
        .expect("Different terminal names joined to one wire cannot provide independent CS");
    for id in ["module-1", "module-2"] {
        assert!(arr(&conflict["targetIds"]).contains(&json!(id)));
    }
    doc["modules"].as_array_mut().unwrap().pop();
    fixture::open_json(&mut engine, &doc).expect("reopen");
    let mut embedded = haptic();
    embedded["electrical"] = json!({"protocol":"spi","requiredSignals":["cs"],"logicVoltage":3.3});
    embedded["circuit"]["ports"]["cs"] = embedded["circuit"]["ports"]["scl"].clone();
    let copied = fixture::commit_op(
        &mut engine,
        "copy",
        0,
        &[],
        EditOperation::EmbedModuleCircuit {
            id: "driver".into(),
            definition: serde_json::from_value::<ModuleDefinition>(embedded)
                .expect("module definition fixture"),
            host_board_id: "host".into(),
            pose: Pose2 {
                at: Vec2 { x: -20.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            joins: BTreeMap::from([("cs".to_owned(), "shared-wire".to_owned())]),
        },
    )
    .expect("copy");
    let conflict = arr(&copied["scene"]["findings"])
        .iter()
        .find(|finding| {
            finding["id"]
                .as_str()
                .unwrap()
                .ends_with("/shared-private-contact")
        })
        .expect("Embedded and mounted devices cannot privately consume one CS wire");
    for id in ["module-1", "driver"] {
        assert!(arr(&conflict["targetIds"]).contains(&json!(id)));
    }
}

#[test]
fn mounted_and_embedded_fixed_addresses_share_the_actual_wire_ledger() {
    let mut mounted = definition();
    mounted["electrical"] = json!({"protocol":"i2c","requiredSignals":["scl","sda"],"logicVoltage":3.3,"i2cAddress":90});
    let mut module = placement("front", "back", 3.0);
    module["connection"] = json!({"hostConnectorPartId":"connector","modulePortId":"input","busId":"local","assignments":{"scl":"P1","sda":"P0"},"cableType":"type-a-12-0.5"});
    let mut doc = mounted_doc(mounted, json!([module]));
    doc["definitions"] = json!([{"id":"mcu","name":"Controller","kind":"controller","courtyard":[],"pads":[],"terminals":{"P1":["clock"],"P0":["data"]}}]);
    doc["parts"] = json!([{"id":"mcu","definitionId":"mcu","reference":"U1","pose":{"at":{"x":0,"y":0},"rotation":0},"side":"front"}]);
    doc["boards"][0]["partIds"] = json!(["mcu"]);
    doc["boards"][0]["netIds"] = json!(["clock-net", "data-net"]);
    doc["nets"] = json!([{"id":"clock-net","name":"SCL","pins":[{"partId":"mcu","padId":"clock"}]},{"id":"data-net","name":"SDA","pins":[{"partId":"mcu","padId":"data"}]}]);
    let mut engine = CoreEngine::new();
    fixture::open_json(&mut engine, &doc).expect("open");
    let mut driver = haptic();
    driver["electrical"]["i2cAddress"] = json!(90);
    let reply = fixture::commit_op(
        &mut engine,
        "copy",
        0,
        &[],
        EditOperation::EmbedModuleCircuit {
            id: "driver".into(),
            definition: serde_json::from_value::<ModuleDefinition>(driver)
                .expect("module definition fixture"),
            host_board_id: "host".into(),
            pose: Pose2 {
                at: Vec2 { x: -20.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            joins: BTreeMap::from([
                ("scl".to_owned(), "clock-net".to_owned()),
                ("sda".to_owned(), "data-net".to_owned()),
            ]),
        },
    )
    .expect("copy");
    let finding = arr(&reply["scene"]["findings"])
        .iter()
        .find(|f| f["id"].as_str().unwrap().ends_with("/i2c-address"))
        .expect("Mounted and embedded 0x5A devices on the same wires must conflict");
    assert!(arr(&finding["targetIds"]).contains(&json!("module-1")));
    assert!(arr(&finding["targetIds"]).contains(&json!("driver")));
}

#[test]
fn case_preparation_accounts_for_the_same_below_module_extent_and_function_opening() {
    let mut def = definition();
    def["openings"] = json!([{"id":"access","geometry":{"points":[{"x":-3,"y":-3},{"x":3,"y":-3},{"x":3,"y":3},{"x":-3,"y":3}],"z":-8,"height":20},"purpose":"service","source":"fixture","qualified":true}]);
    let mut instance = placement("back", "front", 3.0);
    instance["at"] = json!({"x":0,"y":0});
    instance["rotation"] = json!(0);
    instance["serviceClearance"] = json!(1.0);
    let mut doc = mounted_doc(def, json!([instance]));
    doc["mechanical"] = query::rigid_mechanical("host", 3.5);
    let contours = json!([{"hole":false,"points":[{"x":-40,"y":-40},{"x":40,"y":-40},{"x":40,"y":40},{"x":-40,"y":40}]}]);
    let resolved = resolve_case(&doc, contours);
    let bottom = arr(&resolved["case"]["bodies"])
        .iter()
        .find(|b| b["body"]["id"] == "bottom")
        .unwrap();
    assert!(
        (bottom["body"]["z"].as_f64().unwrap() + 9.2).abs() < 1e-9,
        "Module bottom −6.2, authored service 1 and bottom thickness 2 must produce bottom −9.2"
    );
    let opening = arr(&bottom["body"]["ops"])
        .iter()
        .find(|op| {
            op["op"] == "subtract-prism"
                && op["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("opening:"))
                && op["ring"]["segments"]
                    .as_array()
                    .is_some_and(|s| s.len() == 4)
        })
        .unwrap();
    let segments = arr(&opening["ring"]["segments"]);
    assert!(segments.iter().all(|s| {
        (s["end"]["x"].as_f64().unwrap().abs() - 3.0).abs() < 1e-9
            && (s["end"]["y"].as_f64().unwrap().abs() - 3.0).abs() < 1e-9
    }));
    assert!((resolved["modules"][0]["board"][0]["z"].as_f64().unwrap() + 6.2).abs() < 1e-9);
    assert_eq!(doc["outline"][0]["size"], json!({"x":80,"y":80}));
    let ir: CaseAssemblyIR =
        serde_json::from_value(resolved["case"].clone()).expect("case IR model");
    let prepared = CoreEngine::prepare_case(&ir).expect("case prepares");
    let prepared_json = serde_json::to_value(&prepared).expect("prepared case JSON");
    assert_eq!(prepared_json["revision"], doc["revision"]);
}

#[test]
fn module_clearance_cannot_pass_through_solid_case_material() {
    let contours = json!([{"hole":false,"points":[{"x":-40,"y":-40},{"x":40,"y":-40},{"x":40,"y":40},{"x":-40,"y":40}]}]);
    for (face, x, clearance, aperture, boss, blocked) in [
        ("front", 0.0, 0.0, false, false, true),
        ("front", 0.0, 0.0, true, false, false),
        ("back", 0.0, 0.0, false, false, false),
        ("back", 27.0, 1.0, false, false, true),
        ("back", 0.0, 0.0, false, true, true),
    ] {
        let mut def = definition();
        if aperture {
            def["openings"] = json!([{"id":"plate-access","purpose":"opening","source":"Measured test aperture","qualified":true,"geometry":{"points":[{"x":-14,"y":-14},{"x":14,"y":-14},{"x":14,"y":14},{"x":-14,"y":14}],"z":-2,"height":6}}]);
        }
        let mut instance = placement(face, "back", 3.0);
        instance["at"] = json!({"x":x,"y":0});
        instance["rotation"] = json!(0);
        instance["serviceClearance"] = json!(clearance);
        let mut doc = mounted_doc(def, json!([instance]));
        doc["mechanical"] = query::rigid_mechanical("host", 3.5);
        if boss {
            doc["mechanical"]["mounts"] = json!([{"id":"user-boss","at":{"x":0,"y":0},"kind":"boss","holeDiameter":2.2,"bossDiameter":6,"height":8}]);
        }
        let reply = resolve_case(&doc, contours.clone());
        let collisions = arr(&reply["diagnostics"])
            .iter()
            .filter(|finding| finding["id"].as_str().unwrap().contains("case-material"))
            .collect::<Vec<_>>();
        assert_eq!(
            !collisions.is_empty(),
            blocked,
            "{face}, aperture {aperture}, x {x}: {}",
            reply["diagnostics"]
        );
        if blocked {
            assert!(collisions.iter().all(|finding| {
                finding["severity"] == "error"
                    && arr(&finding["targetIds"]).contains(&json!("module-1"))
            }));
            assert_eq!(reply["generationBlocked"], true);
            let markers = reply["findingMarkers"]
                .as_array()
                .expect("Case failures need localized Rust geometry");
            assert!(collisions.iter().all(|finding| {
                markers.iter().any(|marker| {
                    marker["findingId"] == finding["id"] && marker["boardId"] == "host"
                })
            }));
            if face == "back" && x > 0.0 {
                assert!(
                    markers
                        .iter()
                        .flat_map(|marker| arr(&marker["contours"]))
                        .flat_map(|contour| arr(&contour["points"]))
                        .all(|point| point["x"].as_f64().unwrap() > 39.5),
                    "Highlight the intersecting wall strip, not the whole module or host board"
                );
            }
        }
    }
}

#[test]
fn a_module_follows_only_its_selected_host_instance_and_physical_flip_once() {
    let mut m = placement("front", "back", 3.0);
    m["hostInstanceId"] = json!("right");
    let mut doc = mounted_doc(definition(), json!([m]));
    doc["hardware"] = json!({"topology":"split","transport":"wireless","boards":[],"instances":[{"id":"right","name":"Right","boardId":"host","half":"right","role":"peripheral","flipped":true,"constructionLinked":false},{"id":"left","name":"Left","boardId":"host","half":"left","role":"central","flipped":false,"constructionLinked":false}]});
    doc["physicalInstanceId"] = json!("right");
    let result = resolve_modules(&doc);
    let module = &result["modules"][0];
    assert_eq!(module["at"]["x"].as_f64(), Some(-15.0));
    assert_eq!(module["at"]["y"].as_f64(), Some(7.0));
    assert_eq!(module["rotation"].as_f64(), Some(-30.0));
    assert_eq!(module["flipped"], true);
    assert_eq!(module["midplaneZ"], json!(-4.6));
    doc["physicalInstanceId"] = json!("left");
    let other = resolve_modules(&doc);
    assert_eq!(other["modules"], json!([]));
}

#[test]
fn module_service_clearance_checks_both_axes_and_host_pcb_material() {
    let mut doc = mounted_doc(definition(), json!([]));
    let mut a = placement("front", "back", 3.0);
    a["at"] = json!({"x":0,"y":0});
    a["rotation"] = json!(0);
    a["serviceClearance"] = json!(0.4);
    let mut b = a.clone();
    b["id"] = json!("module-2");
    b["gap"] = json!(5.3);
    doc["modules"] = json!([a, b]);
    let vertical = resolve_modules(&doc);
    assert!(
        any(&vertical, "findings", |f| f["id"]
            .as_str()
            .unwrap()
            .contains("/collision/")),
        "Two 0.4 mm service envelopes cannot fit into a 0.7 mm vertical gap"
    );
    doc["modules"][0]["serviceClearance"] = json!(0.6);
    doc["modules"][1]["serviceClearance"] = json!(0.6);
    doc["modules"][1]["gap"] = json!(3);
    doc["modules"][1]["at"]["x"] = json!(26);
    let lateral = resolve_modules(&doc);
    assert!(
        any(&lateral, "findings", |f| f["id"]
            .as_str()
            .unwrap()
            .contains("/collision/")),
        "Two 0.6 mm service envelopes cannot fit into a 1 mm lateral gap"
    );
    doc["modules"] = json!([a]);
    doc["modules"][0]["serviceClearance"] = json!(0);
    doc["moduleDefinitions"][0]["volumes"] = json!([{"id":"body","purpose":"occupied","source":"fixture","qualified":true,"geometry":{"points":[{"x":-3,"y":-3},{"x":3,"y":-3},{"x":3,"y":3},{"x":-3,"y":3}],"z":-4.5,"height":1}}]);
    let host = resolve_modules(&doc);
    assert!(
        any(&host, "findings", |f| f["id"]
            .as_str()
            .unwrap()
            .ends_with("/host-pcb")),
        "An attached component cannot pass through the solid host PCB"
    );
}

#[test]
fn module_collision_checks_include_z_and_focus_the_intersection() {
    let a = placement("front", "back", 3.0);
    let mut b = placement("back", "front", 3.0);
    b["id"] = json!("module-2");
    let mut doc = mounted_doc(definition(), json!([a, b]));
    let mut engine = CoreEngine::new();
    let clear = resolve_modules(&doc);
    assert!(!any(&clear, "findings", |f| f["id"]
        .as_str()
        .unwrap()
        .contains("collision")));
    doc["modules"][1]["hostFace"] = json!("front");
    doc["modules"][1]["facingFace"] = json!("back");
    doc["modules"][1]["at"]["x"] = json!(35.0);
    let clash = fixture::open_json(&mut engine, &doc).expect("clash");
    let finding = arr(&clash["scene"]["findings"])
        .iter()
        .find(|f| f["id"].as_str().unwrap().contains("collision"))
        .expect("Overlapping occupied volumes must conflict");
    let marker = arr(&clash["scene"]["findingMarkers"])
        .iter()
        .find(|m| m["findingId"] == finding["id"])
        .unwrap();
    assert_eq!(
        arr(&marker["contours"]).len(),
        1,
        "Highlight the intersection, not both whole outlines"
    );
}

#[test]
fn case_fixed_modules_check_relative_gasket_travel_against_host_components() {
    let mut instance = placement("front", "back", 2.5);
    instance["rotation"] = json!(0);
    instance["attachment"] = json!("case");
    let mut doc = mounted_doc(definition(), json!([instance]));
    doc["definitions"] = json!([{"id":"component","name":"Measured component","kind":"custom","pads":[],"courtyard":[{"x":-3,"y":-3},{"x":3,"y":-3},{"x":3,"y":3},{"x":-3,"y":3}],"mechanicalProfile":{"definitionId":"component","source":"Measured drawing A","plateToPcb":0,"cutouts":[],"clearanceVolumes":[{"points":[{"x":-3,"y":-3},{"x":3,"y":-3},{"x":3,"y":3},{"x":-3,"y":3}],"z":0,"height":2}]}}]);
    doc["parts"] = json!([{"id":"body","definitionId":"component","reference":"U1","pose":{"at":{"x":15,"y":7},"rotation":0},"side":"front"}]);
    doc["boards"][0]["partIds"] = json!(["body"]);
    // The pre-ADR-0043 mount implied a shared travel value: 0.6 mm each way here.
    doc["mechanical"] = json!({"boardId":"host","method":"printed",
        "architecture":{"kind":"gasket","style":"poron-strip","carrier":"plate","plateMode":"plated",
        "compression":{"freeThicknessMm":2.0,"preloadRatio":0.15,"downwardTravelMm":0.6,"upwardTravelMm":0.6,
        "toleranceMm":0.05,"maxCompressionRatio":0.5,"lateralClearanceMm":0.0,"hardStopClearanceMm":0.4},
        "closure":serde_json::to_value(boardstudio_core::model::CaseClosureSpec::default_screws()).unwrap(),
        "tuning":{"minimumWallMm":2.0,"supportCount":4,"autoCount":true},
        "pad":{"autoSize":true,"lengthMm":80.0,"widthMm":3.0}},
        "plateThickness":1.5,"plateFoamThickness":0,"pcbThickness":1.6,"bottomFoamThickness":0,
        "bottomThickness":2,"plateToPcb":3.5,"wallThickness":2,"clearance":0.2,"profiles":[],"mounts":[]});
    let reply = resolve_modules(&doc);
    let finding = arr(&reply["findings"])
        .iter()
        .find(|finding| finding["id"].as_str().unwrap().contains("host-component"))
        .expect(
            "The PCB can travel 0.6mm into a case-fixed module across the 0.5mm static clearance",
        );
    assert!(arr(&finding["targetIds"]).contains(&json!("body")));
    doc["modules"][0]["attachment"] = json!("board");
    let together = resolve_modules(&doc);
    assert!(
        !any(&together, "findings", |finding| finding["id"]
            .as_str()
            .unwrap()
            .contains("host-component")),
        "PCB-attached parts move together and retain the static clearance"
    );
}

#[test]
fn module_attachment_is_atomic_and_resolves_facing_surface_gap_above_and_below() {
    let mut engine = CoreEngine::new();
    let original = module_host_document();
    fixture::open_json(&mut engine, &original).expect("open");
    let reply = commit_to(
        &mut engine,
        "attach",
        0,
        &["module-1"],
        EditOperation::SetMountedModule {
            instance: Box::new(
                serde_json::from_value::<MountedModule>(placement("front", "back", 3.0))
                    .expect("mounted module fixture"),
            ),
            definition: Some(Box::new(
                serde_json::from_value::<ModuleDefinition>(definition())
                    .expect("module definition fixture"),
            )),
            host_connector_definition: None,
        },
    )
    .expect("attach");
    let above = reply["document"].clone();
    assert_eq!(
        above["parts"],
        json!([]),
        "Mounted copper must stay out of the host"
    );
    let resolved = resolve_modules(&above);
    assert_eq!(resolved["modules"][0]["midplaneZ"], json!(4.6));
    assert_eq!(resolved["modules"][0]["flipped"], false);
    // Existing mechanical consumers use host top at zero: module bottom = gap.
    assert_eq!(resolved["modules"][0]["board"][0]["z"], json!(3.0));
    commit_to(
        &mut engine,
        "bad",
        1,
        &["module-1"],
        EditOperation::SetMountedModule {
            instance: Box::new(
                serde_json::from_value::<MountedModule>(placement("back", "front", -1.0))
                    .expect("mounted module fixture"),
            ),
            definition: None,
            host_connector_definition: None,
        },
    )
    .unwrap_err();
    assert_eq!(
        fixture::snapshot_json(&mut engine).expect("snapshot")["document"],
        above
    );
    let below = commit_to(
        &mut engine,
        "below",
        1,
        &["module-1"],
        EditOperation::SetMountedModule {
            instance: Box::new(
                serde_json::from_value::<MountedModule>(placement("back", "front", 3.0))
                    .expect("mounted module fixture"),
            ),
            definition: None,
            host_connector_definition: None,
        },
    )
    .expect("below");
    let resolved = resolve_modules(&below["document"]);
    assert_eq!(resolved["modules"][0]["midplaneZ"], json!(-4.6));
    assert!((resolved["modules"][0]["board"][0]["z"].as_f64().unwrap() + 6.2).abs() < 1e-9);
    assert_eq!(
        fixture::undo_json(&mut engine).expect("undo")["document"]["modules"],
        above["modules"]
    );
}

#[test]
fn pinned_splitter_import_preserves_real_outline_mounts_and_reversed_interface_contacts() {
    let source = include_str!(
        "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/vik-splitter/vik-splitter.kicad_pcb"
    );
    let imported = import_module_board(
        "vik:splitter",
        "VIK splitter",
        source,
        &definition()["source"],
        "expansion",
        "source population",
        None,
    );
    let nets = arr(&imported["circuit"]["nets"]);
    // Preserve the literal source net name; the interface role is separate.
    let sclk = nets.iter().find(|n| n["name"] == "SCLK_IN").unwrap();
    assert_eq!(arr(&sclk["pins"]).len(), 4);
    assert_eq!(imported["circuit"]["ports"]["sclk"], sclk["id"]);
}
