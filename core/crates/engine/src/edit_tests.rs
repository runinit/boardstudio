use super::apply::apply;
use super::preview::{preview_electrical_loss_findings, preview_electrical_notice_id};
use super::*;

#[test]
fn assembly_save_and_placement_each_make_one_undo_entry() {
    use serde_json::{from_value, json};

    let mut start = ProjectDoc::empty("assembly-project", "Assemblies");
    start.boards.push(
        from_value(json!({
            "id": "pcb", "name": "PCB", "outlineIds": ["edge"], "partIds": [], "netIds": [],
            "thickness": 1.6
        }))
        .unwrap(),
    );
    start.outline.push(
        from_value(json!({
            "kind": "part-envelope", "id": "edge", "partIds": [], "margin": 2, "operation": "add"
        }))
        .unwrap(),
    );
    let mut core = CoreEngine::new();
    let initial = core.open(start).unwrap().document;
    let mut asset: Asset = from_value(json!({
        "id": "model", "name": "Model", "mediaType": "model/step", "sha256": "model-digest"
    }))
    .unwrap();
    let assembly: AssemblyDefinition = from_value(json!({
        "id": "recipe", "name": "Recipe", "members": [{
            "id": "member", "definitionId": "template", "side": "front", "models": [],
            "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}
        }]
    }))
    .unwrap();
    let mut definition: PartDefinition = from_value(json!({
        "id": "template", "name": "Switch", "kind": "switch", "pads": [],
        "courtyard": [{"x": -2, "y": -2}, {"x": 2, "y": -2}, {"x": 2, "y": 2}, {"x": -2, "y": 2}]
    }))
    .unwrap();
    let save = |assembly, definitions, assets| EditOperation::UpsertAssembly {
        assembly: Box::new(assembly),
        definitions,
        assets,
    };
    let commit = |core: &mut CoreEngine, base_revision, operation| {
        core.commit_edit(EditCommand {
            base_revision,
            transaction_id: "assembly".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation,
        })
    };
    let saved_definition = definition.clone();
    let saved = commit(
        &mut core,
        0,
        save(
            assembly.clone(),
            vec![definition.clone()],
            vec![asset.clone()],
        ),
    )
    .unwrap();
    assert_eq!(saved.scene.changed_ids, ["recipe"]);
    assert_eq!(saved.document.assemblies, std::slice::from_ref(&assembly));
    assert_eq!(
        saved.document.definitions,
        std::slice::from_ref(&saved_definition)
    );

    definition.id = "placed/definition/member".into();
    let part: Part = from_value(json!({
        "id": "placed/member", "definitionId": definition.id, "reference": "Recipe member",
        "pose": {"at": {"x": 2, "y": 3}, "rotation": 0}, "side": "front"
    }))
    .unwrap();
    let place = |parts, assets| EditOperation::PlaceAssembly {
        board_id: "pcb".into(),
        placement_id: "placed".into(),
        definitions: vec![definition.clone()],
        parts,
        assets,
    };
    let placed = commit(&mut core, 1, place(vec![part.clone()], vec![asset.clone()])).unwrap();
    assert_eq!(placed.scene.changed_ids, ["pcb", "placed/member"]);
    assert_eq!(placed.document.boards[0].part_ids, ["placed/member"]);
    assert!(
        matches!(&placed.document.outline[0], OutlineFeature::PartEnvelope { part_ids, .. } if part_ids == &["placed/member"])
    );
    assert_eq!(
        placed.document.parts[0].properties.as_ref().unwrap()["assemblyId"],
        "placed"
    );
    assert_eq!(placed.document.assets, std::slice::from_ref(&asset));

    asset.sha256.push('x');
    assert!(
        commit(&mut core, 2, save(assembly.clone(), vec![], vec![asset]))
            .unwrap_err()
            .contains("conflicts")
    );
    assert_eq!(core.snapshot().unwrap().document, placed.document);
    let without_revision = |mut document: ProjectDoc| {
        document.revision = 0;
        document
    };
    assert_eq!(
        without_revision(core.undo().unwrap().document),
        without_revision(saved.document)
    );
    assert_eq!(without_revision(core.undo().unwrap().document), initial);
    core.redo().unwrap();
    let redone = core.redo().unwrap();
    let base_revision = redone.document.revision;
    assert_eq!(
        without_revision(redone.document),
        without_revision(placed.document)
    );
    let resaved = commit(
        &mut core,
        base_revision,
        save(assembly, vec![saved_definition], vec![]),
    )
    .unwrap();
    assert_eq!(resaved.document.definitions.len(), 2);
}

#[test]
fn assembly_edits_reject_unresolved_or_misscoped_inputs() {
    use serde_json::{from_value, json};

    let mut base = ProjectDoc::empty("assembly-errors", "Assembly errors");
    base.boards.push(
        from_value(json!({
            "id": "pcb", "name": "PCB", "outlineIds": ["edge"], "partIds": ["existing"],
            "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    base.outline.push(
        from_value(json!({
            "kind": "part-envelope", "id": "edge", "partIds": ["existing"], "margin": 2,
            "operation": "add"
        }))
        .unwrap(),
    );
    let template: PartDefinition = from_value(json!({
        "id": "template", "name": "Switch", "kind": "switch", "pads": [],
        "courtyard": [{"x": -2, "y": -2}, {"x": 2, "y": -2}, {"x": 2, "y": 2}, {"x": -2, "y": 2}]
    }))
    .unwrap();
    base.definitions.push(template.clone());
    base.parts.push(
        from_value(json!({
            "id": "existing", "definitionId": "template", "reference": "Recipe member",
            "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front"
        }))
        .unwrap(),
    );
    let assembly = |definition_id: Option<&str>, asset_id: Option<&str>| {
        let models = asset_id.map_or_else(Vec::new, |asset_id| {
            vec![json!({
                "assetId": asset_id, "offset": {"x": 0, "y": 0, "z": 0},
                "rotation": {"x": 0, "y": 0, "z": 0}, "scale": {"x": 1, "y": 1, "z": 1}
            })]
        });
        EditOperation::UpsertAssembly {
            assembly: Box::new(
                from_value(json!({
                    "id": "recipe", "name": "Recipe", "members": [{
                        "id": "member", "definitionId": definition_id, "side": "front",
                        "models": models, "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}
                    }]
                }))
                .unwrap(),
            ),
            definitions: Vec::new(),
            assets: Vec::new(),
        }
    };
    let scoped = |id: &str| {
        let mut definition = template.clone();
        definition.id = id.into();
        definition
    };
    let part = |id: &str, definition_id: &str, reference: &str| {
        from_value(json!({
            "id": id, "definitionId": definition_id, "reference": reference,
            "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front"
        }))
        .unwrap()
    };
    let place = |board_id: &str, definitions, parts| EditOperation::PlaceAssembly {
        board_id: board_id.into(),
        placement_id: "placed".into(),
        definitions,
        parts,
        assets: Vec::new(),
    };
    let placed = || part("placed/member", "placed/definition/member", "Placed member");
    let mut core = CoreEngine::new();
    let opened = core.open(base.clone()).unwrap().document;
    let mut reject = |operation: EditOperation, expected: &str| {
        let error = core
            .commit_edit(EditCommand {
                base_revision: opened.revision,
                transaction_id: "err".into(),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation,
            })
            .unwrap_err();
        assert!(
            error.contains(expected),
            "{error} should mention {expected}"
        );
        assert_eq!(core.snapshot().unwrap().document, opened);
    };
    reject(assembly(Some("ghost"), None), "ghost");
    reject(
        assembly(Some("template"), Some("ghost-model")),
        "ghost-model",
    );
    reject(
        place(
            "missing-board",
            vec![scoped("placed/definition/member")],
            vec![placed()],
        ),
        "missing-board",
    );
    reject(
        place(
            "pcb",
            vec![scoped("placed/definition/member")],
            vec![part(
                "placed/member",
                "placed/definition/member",
                "Recipe member",
            )],
        ),
        "already in use",
    );
    reject(
        place(
            "pcb",
            vec![
                scoped("placed/definition/member"),
                scoped("placed/definition/member"),
            ],
            vec![placed()],
        ),
        "placed/definition/member",
    );
    reject(
        place(
            "pcb",
            vec![scoped("placed/definition/member")],
            vec![part("placed/member", "ghost", "Placed member")],
        ),
        "ghost",
    );
    reject(
        place(
            "pcb",
            vec![scoped("other/definition/member")],
            vec![part(
                "placed/member",
                "other/definition/member",
                "Placed member",
            )],
        ),
        "placed",
    );
    reject(
        place(
            "pcb",
            vec![scoped("placed/definition/member")],
            vec![part(
                "other/member",
                "placed/definition/member",
                "Placed member",
            )],
        ),
        "placed",
    );
    reject(
        place(
            "pcb",
            vec![scoped("placed/definition/member")],
            vec![
                placed(),
                part("placed/member", "placed/definition/member", "Second member"),
            ],
        ),
        "unique",
    );
    let mut document = base.clone();
    apply(
        &mut document,
        &[],
        &assembly(None, Some("bundled-model:kiswitch/SW.step")),
    )
    .unwrap();
    apply(
        &mut document,
        &[],
        &assembly(None, Some("unresolved-model:lost")),
    )
    .unwrap();
    apply(
        &mut document,
        &[],
        &place(
            "pcb",
            Vec::new(),
            vec![part("placed/member", "template", "Placed member")],
        ),
    )
    .unwrap();
}

#[cfg(test)]
mod preview_electrical_loss_tests {
    use super::*;

    fn document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("project", "Test");
        document.parts.push(Part {
            anchor: None,
            keycap: None,
            outline: None,
            id: "part:one".into(),
            definition_id: "definition".into(),
            reference: "U1".into(),
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        document.nets.push(Net {
            id: "net:one".into(),
            name: "CTRL".into(),
            pins: vec![
                Pin {
                    part_id: "part:one".into(),
                    pad_id: "pad:1".into(),
                },
                Pin {
                    part_id: "part:one".into(),
                    pad_id: "pad-2".into(),
                },
            ],
        });
        document.boards.push(Board {
            id: "board:one".into(),
            name: "Right".into(),
            outline_ids: vec![],
            part_ids: vec!["part:one".into()],
            net_ids: vec!["net:one".into()],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document
    }

    #[test]
    fn whole_net_removal_reports_each_distinct_pin_net_and_registration() {
        let accepted = document();
        let mut staged = accepted.clone();
        staged.nets.clear();
        staged.boards[0].net_ids.clear();

        let findings = preview_electrical_loss_findings(&accepted, &staged);

        assert_eq!(findings.len(), 4);
        for needle in ["pad:1", "pad-2", "CTRL", "Right (board:one)"] {
            assert!(
                findings
                    .iter()
                    .any(|finding| finding.message.contains(needle)),
                "missing finding mentioning {needle}: {findings:?}"
            );
        }
        assert!(findings.iter().all(|finding| {
            finding.id.starts_with("preview:electrical:")
                && finding.severity == Severity::Info
                && finding.scope == Scope::Pcb
        }));
        assert_eq!(
            findings,
            preview_electrical_loss_findings(&accepted, &staged)
        );
    }

    #[test]
    fn retained_net_and_board_registration_report_only_the_removed_pin() {
        let accepted = document();
        let mut staged = accepted.clone();
        staged.nets[0].pins.retain(|pin| pin.pad_id != "pad:1");

        let findings = preview_electrical_loss_findings(&accepted, &staged);

        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("pad:1"));
        assert!(findings[0].message.contains("CTRL"));
        assert!(preview_electrical_loss_findings(&accepted, &accepted).is_empty());
    }

    #[test]
    fn repeated_identities_are_deduplicated_and_notice_ids_are_collision_safe() {
        let mut accepted = document();
        let repeated_pin = accepted.nets[0].pins[0].clone();
        accepted.nets[0].pins.push(repeated_pin);
        accepted.boards[0].net_ids.push("net:one".into());
        let mut staged = accepted.clone();
        staged.nets.clear();
        staged.boards[0].net_ids.clear();

        let findings = preview_electrical_loss_findings(&accepted, &staged);
        let ids: BTreeSet<_> = findings.iter().map(|finding| finding.id.as_str()).collect();
        assert_eq!(findings.len(), 4);
        assert_eq!(ids.len(), findings.len());
        assert_ne!(
            preview_electrical_notice_id("pin", &["a:b", "c"]),
            preview_electrical_notice_id("pin", &["a", "b:c"])
        );
        assert_ne!(
            preview_electrical_notice_id("pin", &["é", "pad"]),
            preview_electrical_notice_id("pin", &["e", "\u{301}pad"])
        );
    }
}

#[cfg(test)]
mod matrix_protocol_tests {
    use super::*;
    use serde_json::json;

    fn draft(id: &str, rows: u64) -> serde_json::Value {
        json!({ "id": id, "rows": rows, "columns": 2, "pitch": {"x": 19.0, "y": 19.0}, "origin": {"x": 0.0, "y": 0.0}, "definitionId": "missing", "partIds": [] })
    }

    #[test]
    fn draft_request_is_stateless_and_invalid_batches_fail_atomically() {
        let mut engine = CoreEngine::default();
        let request = json!({ "kind": "project-matrices", "id": "p", "baseRevision": 0, "matrices": [draft("ok", 1)] });
        let reply: CoreReply = serde_json::from_str(&engine.request(&request.to_string())).unwrap();
        let CoreReply::MatrixProjections {
            revision,
            matrix_scenes,
            ..
        } = reply
        else {
            panic!("expected projections")
        };
        assert_eq!(revision, 0);
        assert_eq!(matrix_scenes.len(), 1);
        let invalid = json!({ "kind": "project-matrices", "id": "p2", "baseRevision": 0, "matrices": [draft("ok", 1), draft("bad", 0)] });
        let reply: CoreReply = serde_json::from_str(&engine.request(&invalid.to_string())).unwrap();
        assert!(matches!(reply, CoreReply::Error { .. }));
        assert_eq!(engine.document.revision, 0);
        assert!(engine.undo.is_empty());
        assert!(engine.redo.is_empty());
    }
}

#[cfg(test)]
mod set_wiring_mode_tests {
    use super::*;

    fn document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("project", "Test");
        document.boards.push(Board {
            id: "left".into(),
            name: "Left".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document
    }

    fn set_mode(mode: electrical::ElectricalMode) -> EditOperation {
        EditOperation::SetWiringMode {
            board_id: "left".into(),
            mode,
        }
    }

    #[test]
    fn set_wiring_mode_transitions_and_errors() {
        for (initial_mode, pre_existing, target_mode, expected_changed) in [
            (
                None,
                false,
                electrical::ElectricalMode::Direct,
                vec!["left"],
            ),
            (
                Some(electrical::ElectricalMode::Direct),
                false,
                electrical::ElectricalMode::Direct,
                vec![],
            ),
            (None, false, electrical::ElectricalMode::Matrix, vec![]),
            (
                Some(electrical::ElectricalMode::Matrix),
                true,
                electrical::ElectricalMode::Direct,
                vec!["left"],
            ),
        ] {
            let mut doc = document();
            let mut expected_config = None;
            if let Some(mode) = initial_mode {
                if pre_existing {
                    let mut configuration = ElectricalBoardConfiguration {
                        board_id: "left".into(),
                        controller_part_id: Some("controller".into()),
                        mode,
                        ..Default::default()
                    };
                    configuration.locks.insert("row".into(), "P1".into());
                    doc.hardware
                        .get_or_insert_with(Default::default)
                        .boards
                        .push(configuration.clone());
                    configuration.mode = target_mode;
                    expected_config = Some(configuration);
                } else {
                    apply(&mut doc, &[], &set_mode(mode)).unwrap();
                }
            }
            let before = doc.clone();
            let changed = apply(&mut doc, &[], &set_mode(target_mode)).unwrap();
            assert_eq!(changed, expected_changed);
            if expected_changed.is_empty() {
                assert_eq!(doc, before);
            } else if let Some(expected) = expected_config {
                assert_eq!(doc.hardware.unwrap().boards, [expected]);
            } else {
                let configuration = doc.hardware.unwrap().boards.pop().unwrap();
                assert_eq!(
                    configuration,
                    ElectricalBoardConfiguration {
                        board_id: "left".into(),
                        mode: target_mode,
                        ..Default::default()
                    }
                );
            }
        }

        let mut doc = document();
        let err = apply(
            &mut doc,
            &[],
            &EditOperation::SetWiringMode {
                board_id: "missing".into(),
                mode: electrical::ElectricalMode::Direct,
            },
        )
        .unwrap_err();
        assert!(err.contains("missing"), "{err}");
    }
}

#[cfg(test)]
mod mechanical_edit_engine_tests {
    use super::*;
    use crate::mechanical::change::MechanicalDimension;
    use crate::mechanical::{MechanicalChange, MechanicalEdit, MechanicalTarget};

    fn board() -> Board {
        Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn configuration(board_id: &str) -> MechanicalConfiguration {
        serde_json::from_value(serde_json::json!({
            "boardId": board_id, "method": "printed",
            "architecture": {"kind": "rigid"},
            "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.4, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
            "mounts": [], "closureMounts": [], "profiles": []
        }))
        .unwrap()
    }

    fn template() -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| entry.id == "generator:ceoloide/mounting_hole_npth")
            .unwrap()
    }

    fn edit_op(board_id: &str, change: MechanicalChange, mounting_hole: bool) -> EditOperation {
        EditOperation::ApplyMechanicalEdit {
            edit: Box::new(MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: board_id.into(),
                },
                change,
                mounting_hole: mounting_hole.then(|| Box::new(template())),
            }),
        }
    }

    fn command(base: u64, operation: EditOperation) -> EditCommand {
        EditCommand {
            base_revision: base,
            transaction_id: "mechanical".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation,
        }
    }

    fn open(engine: &mut CoreEngine, document: ProjectDoc) -> SceneDelta {
        match engine.open(document) {
            Ok(committed) => committed.scene,
            Err(message) => panic!("open failed: {message}"),
        }
    }

    fn scene(result: Result<CommittedScene, String>) -> (SceneDelta, ProjectDoc) {
        match result {
            Ok(committed) => (committed.scene, committed.document),
            Err(message) => panic!("expected scene: {message}"),
        }
    }

    fn generated_parts(document: &ProjectDoc) -> Vec<&str> {
        document
            .parts
            .iter()
            .map(|part| part.id.as_str())
            .filter(|id| id.starts_with("case-closure/"))
            .collect()
    }

    fn generated_definitions(document: &ProjectDoc) -> Vec<&str> {
        document
            .definitions
            .iter()
            .map(|definition| definition.id.as_str())
            .filter(|id| id.starts_with("assembly-closure/definition/"))
            .collect()
    }

    #[test]
    fn socket_bezel_and_skirt_survive_history_and_reopen() {
        use crate::mechanical::change::PartMountingChange;
        use crate::model::*;
        let mut doc = ProjectDoc::empty("mounts", "Mounts");
        doc.boards.push(board());
        doc.boards[0].part_ids.push("mcu".into());
        doc.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id":"controller","name":"Controller","kind":"controller","courtyard":[],"pads":[]
            }))
            .unwrap(),
        );
        doc.parts.push(
            serde_json::from_value(serde_json::json!({
                "id":"mcu","definitionId":"controller","reference":"U1",
                "pose":{"at":{"x":0.0,"y":0.0},"rotation":0.0},"side":"front"
            }))
            .unwrap(),
        );
        let mut config = configuration("board");
        config.battery = Some(serde_json::from_value(serde_json::json!({
            "size":{"x":10.0,"y":20.0,"z":2.0},"at":{"x":0.0,"y":0.0},"cableExit":{"x":0.0,"y":10.0}
        })).unwrap());
        doc.mechanical = Some(config);
        let mut engine = CoreEngine::new();
        open(&mut engine, doc);
        let socket = SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        };
        let layer = |id: &str, kind, thickness| StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset: None,
        };
        let sandwich = EnclosureArchitecture::Sandwich {
            layers: vec![
                layer("base", StackLayerKind::ClosedPlate, 3.0),
                layer("mid", StackLayerKind::OpenMidFrame, 8.1),
                layer("plate", StackLayerKind::SwitchPlate, 1.5),
                layer("bezel", StackLayerKind::OpenMidFrame, 3.0),
            ],
        };
        let raised = sandwich.with_sandwich_upper_bezel_thickness(5.5).unwrap();
        let overlap = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: Some(ShellOverlapSpec {
                    drop_mm: 3.0,
                    skirt_thickness_mm: 2.0,
                    radial_clearance_mm: 0.2,
                    edge_clearance_mm: 0.5,
                    seam_gasket: None,
                }),
            },
        };
        let state = |doc: &ProjectDoc| {
            (
                doc.parts[0].socket_kind(),
                doc.mechanical.as_ref().unwrap().architecture.clone(),
                doc.mechanical
                    .as_ref()
                    .unwrap()
                    .battery
                    .as_ref()
                    .unwrap()
                    .placement
                    .clone(),
            )
        };
        let custom = SocketKind::Assembly {
            pcb: PcbSocketPreset::Custom {
                housing_height_mm: 2.375,
                seating_datum_mm: 3.125,
            },
            mcu_pin: McuPinPreset::SpringPin,
        };
        let mount = |socket| {
            MechanicalChange::PartMounting(PartMountingChange::SetSocket {
                part_id: "mcu".into(),
                socket,
            })
        };
        let battery =
            MechanicalChange::Battery(crate::mechanical::change::BatteryChange::SetPlacementMode(
                BatteryPlacement::UnderController {
                    part_id: "mcu".into(),
                },
            ));
        for (change, expected_socket) in [
            (mount(Some(custom)), Some(custom)),
            (
                MechanicalChange::SetArchitecture(raised.clone()),
                Some(custom),
            ),
            (mount(Some(SocketKind::Direct)), Some(SocketKind::Direct)),
            (mount(None), None),
            (mount(Some(socket)), Some(socket)),
            (battery, Some(socket)),
            (MechanicalChange::SetArchitecture(sandwich), Some(socket)),
            (MechanicalChange::SetArchitecture(raised), Some(socket)),
            (MechanicalChange::SetArchitecture(overlap), Some(socket)),
        ] {
            let before = state(&engine.document);
            let revision = engine.document.revision;
            let (_, committed) =
                scene(engine.commit_edit(command(revision, edit_op("board", change, false))));
            let after = state(&committed);
            assert_ne!(before, after);
            assert_eq!(after.0, expected_socket);
            assert_eq!(state(&scene(engine.undo()).1), before);
            assert_eq!(state(&scene(engine.redo()).1), after);
            let wire = serde_json::to_vec(&engine.document).unwrap();
            open(&mut engine, serde_json::from_slice(&wire).unwrap());
            assert_eq!(state(&engine.document), after);
        }
    }

    /// Case 3: a no-op mechanical edit adds no history step and no revision bump.
    #[test]
    fn a_no_op_mechanical_edit_keeps_revision_and_history() {
        let mut engine = CoreEngine::new();
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.boards.push(board());
        document.mechanical = Some(configuration("board"));
        open(&mut engine, document);

        let revision = engine.document.revision;
        let undo = engine.undo.len();
        let redo = engine.redo.len();
        let reply = engine.commit_edit(command(
            revision,
            edit_op(
                "board",
                MechanicalChange::SetDimension {
                    field: MechanicalDimension::WallThickness,
                    value: 2.0,
                },
                false,
            ),
        ));
        let Ok(CommittedScene { scene, document }) = reply else {
            panic!("expected scene")
        };
        assert!(scene.changed_ids.is_empty());
        assert_eq!(document.revision, revision, "no revision bump");
        assert_eq!(engine.document.revision, revision);
        assert_eq!(engine.undo.len(), undo, "no undo entry");
        assert_eq!(engine.redo.len(), redo, "redo is not cleared");
    }

    /// Case 2: generated clearance parts, definitions and memberships appear in
    /// the same reply and disappear together on one Undo.
    #[test]
    fn closure_projection_lands_atomically_and_undoes_in_one_step() {
        let mut engine = CoreEngine::new();
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.outline.push(OutlineFeature::Rect {
            anchor_part_id: None,
            id: "outline".into(),
            center: Vec2 { x: 0.0, y: 0.0 },
            size: Vec2 { x: 80.0, y: 60.0 },
            radius: 0.0,
            rotation: None,
            operation: Operation::Add,
        });
        let mut board = board();
        board.outline_ids = vec!["outline".into()];
        document.boards.push(board);
        // Absent closure mounts are initialized by the edit.
        document.mechanical = Some(configuration("board"));
        document.mechanical.as_mut().unwrap().closure_mounts = None;
        open(&mut engine, document);

        let revision = engine.document.revision;
        let (reply_scene, projected) = scene(engine.commit_edit(command(
            revision,
            edit_op("board", MechanicalChange::InitializeClosures, true),
        )));

        let parts = generated_parts(&projected);
        let definitions = generated_definitions(&projected);
        assert!(!parts.is_empty(), "generated clearance parts appear");
        assert!(
            !definitions.is_empty(),
            "generated clearance definitions appear"
        );
        assert!(
            projected.boards[0]
                .part_ids
                .iter()
                .any(|id| id.starts_with("case-closure/")),
            "the board membership includes the generated parts"
        );
        for id in parts.iter().chain(definitions.iter()) {
            assert!(
                reply_scene.changed_ids.contains(&(*id).to_string()),
                "changed ids name generated {id}"
            );
        }
        assert!(reply_scene.changed_ids.contains(&"board".to_string()));

        let undo_reply = engine.undo();
        let (_, undone) = scene(undo_reply);
        assert!(
            generated_parts(&undone).is_empty(),
            "one Undo removes every generated part"
        );
        assert!(
            generated_definitions(&undone).is_empty(),
            "one Undo removes every generated definition"
        );
        assert!(
            undone.boards[0]
                .part_ids
                .iter()
                .all(|id| !id.starts_with("case-closure/")),
            "one Undo removes the generated memberships"
        );
        assert_eq!(
            undone.mechanical.as_ref().unwrap().closure_mounts,
            None,
            "one Undo restores the absent closure mounts"
        );
    }

    /// Case 6: a pure settings edit does not rebuild board outlines; the
    /// outline-version recovery snapshot is the observable.
    #[test]
    fn pure_settings_edits_preserve_the_outline_recovery_snapshot() {
        let mut source: ProjectDoc = serde_json::from_str(include_str!(
            "../../../tests/fixtures/synthetic-outline.json"
        ))
        .unwrap();
        source.format_version = crate::document_format::CURRENT_VERSION;
        // Use only two authored square courtyards with a 4 mm gap. This creates
        // an independent automatic bridge pocket for the recovery contract.
        source
            .parts
            .iter_mut()
            .find(|part| part.id == "main/SW2")
            .expect("the second synthetic switch exists")
            .pose
            .at = Vec2 { x: 24.0, y: 0.0 };
        let protected_parts = vec!["main/SW1".to_string(), "main/SW2".to_string()];
        let OutlineFeature::PartEnvelope {
            part_ids,
            margin,
            settings,
            ..
        } = &mut source.outline[0]
        else {
            unreachable!("the synthetic outline is a part envelope")
        };
        *part_ids = protected_parts.clone();
        *margin = 1.0;
        settings.bridge_width = 10.0;
        source.boards[0].part_ids = protected_parts;
        // Protect a generated gap so opening the project writes a recovery snapshot.
        let mut probe = CoreEngine::new();
        let probe_scene = open(&mut probe, source.clone());
        let gap = probe_scene.board_outline_scenes[0]
            .gaps
            .first()
            .cloned()
            .expect("the repaired outline exposes a gap");
        if let OutlineFeature::PartEnvelope { settings, .. } = &mut source.outline[0] {
            settings.repair = Some(OutlineRepairSettings {
                keep_gaps: vec![ProtectedOutlineGap {
                    id: gap.id,
                    points: gap.points,
                }],
                ..Default::default()
            });
        }
        source.mechanical = Some(configuration("main"));

        let mut engine = CoreEngine::new();
        open(&mut engine, source);
        assert!(
            engine
                .document
                .board_outlines
                .iter()
                .any(|state| state.generated_last_valid.is_some()),
            "the protected outline has a recovery snapshot to observe"
        );
        let revision = engine.document.revision;
        let before = engine.document.board_outlines.clone();
        let (_, document) = scene(engine.commit_edit(command(
            revision,
            edit_op(
                "main",
                MechanicalChange::SetDimension {
                    field: MechanicalDimension::WallThickness,
                    value: 2.5,
                },
                false,
            ),
        )));
        assert_eq!(document.revision, revision + 1, "the settings edit commits");
        assert_eq!(
            document.board_outlines, before,
            "a pure settings edit leaves the outline recovery snapshot untouched"
        );
    }
}
