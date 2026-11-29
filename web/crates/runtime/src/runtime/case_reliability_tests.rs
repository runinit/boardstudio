use super::*;
use crate::test_support::{TestDoc, block_on};
use boardstudio_model::model::Vec2;
use boardstudio_web_host::cad_jobs::{CadReply, CadReplyOutcome};

fn authored_case_document() -> ProjectDoc {
    TestDoc::new("authored-case")
        .board("board", &[])
        .rect_outline(
            "board",
            Vec2 { x: 27.0, y: 22.0 },
            Vec2 { x: 32.0, y: 21.0 },
        )
        .with(|document| {
            document.case_bodies.push(
                serde_json::from_value(serde_json::json!({
                    "id": "plate", "name": "Plate", "boardId": "board", "kind": "plate",
                    "thickness": 2.0, "clearance": 0.0,
                }))
                .unwrap(),
            )
        })
        .build()
}

fn open(document: ProjectDoc) -> Rc<Runtime> {
    let runtime = Runtime::new().unwrap();
    runtime.open_project(document).expect("fixture opens");
    runtime
}

fn success_reply(request: &CadRequest, result: Option<CadResult>) -> CadReply {
    CadReply {
        request_id: request.request_id.clone(),
        job_id: request.job_id.clone(),
        identity: request.identity.clone(),
        operation: request.operation,
        outcome: CadReplyOutcome::Completed,
        result,
        error: None,
    }
}

#[test]
fn stale_generation_keeps_the_worker_but_malformed_success_closes_it() {
    for stale in [true, false] {
        let runtime = open(authored_case_document());
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let step = runtime
            .session
            .borrow_mut()
            .start_generation(OperationId(42), scope.clone());
        let job_id = step
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::RunGeneration { job_id, .. } => Some(*job_id),
                _ => None,
            })
            .expect("saved fixture starts generation");
        let worker = Rc::new(CadWorker::mock(move |request| {
            assert_eq!(request.operation, CadOperation::Exact);
            let mut reply = success_reply(request, None);
            if stale {
                reply.request_id.push_str("-stale");
            }
            Ok(reply)
        }));
        *runtime.workers.cad_worker.borrow_mut() = Some((scope.clone(), worker.clone()));

        let result =
            block_on(runtime.generate_current(job_id, &scope, &snapshot, &Cell::new(false)));
        if stale {
            assert!(matches!(result, Err(CadJobError::Stale(_))), "{result:?}");
            let reused = runtime.workers.case_worker(&scope, false).unwrap();
            assert!(Rc::ptr_eq(&worker, &reused));
        } else {
            assert!(matches!(result, Err(CadJobError::Failed(_))), "{result:?}");
            assert!(worker.is_closed());
        }
    }
}

#[test]
fn authored_step_worker_receives_the_same_reflected_outline_as_case_preview() {
    let mut document = authored_case_document();
    document.hardware = Some(
        serde_json::from_value(serde_json::json!({
            "topology": "unibody", "transport": "none", "boards": [], "instances": [{
                "id": "right", "name": "Right", "boardId": "board", "half": "right",
                "role": "central", "flipped": true, "constructionOwnership": "local",
            }],
        }))
        .unwrap(),
    );
    let runtime = open(document);
    runtime
        .navigate("board".into(), Some("right".into()))
        .unwrap();
    let scope = runtime.scope().unwrap();
    assert_eq!(scope.instance_id.as_deref(), Some("right"));
    let snapshot = runtime.accepted_snapshot().unwrap();

    let preview =
        crate::case_preview::capture_native_preview(&snapshot, &scope, 1, "preview".into())
            .unwrap();
    let [contour] = preview.contours.as_slice() else {
        panic!("expected one preview contour")
    };
    assert_eq!(contour.points.len(), 4);
    assert!(contour.points.iter().all(|p| p.x < 0.0));

    // Compare geometry, since preparation may choose a different loop start vertex.
    let mut expected = contour.points.clone();
    expected.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    const STEP: &[u8] = b"ISO-10303-21;\nEND-ISO-10303-21;";
    let worker = Rc::new(CadWorker::mock(move |request| {
        assert_eq!(request.operation, CadOperation::ExportStep);
        assert_eq!(request.identity.instance_id.as_deref(), Some("right"));
        let [body] = request.prepared.as_ref().unwrap().bodies.as_slice() else {
            panic!("expected one authored body")
        };
        assert_eq!(body.body.id, "plate");
        let [region] = body.regions.as_slice() else {
            panic!("expected one prepared region")
        };
        let mut actual = region.outer.clone();
        actual.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        assert_eq!(actual, expected);
        Ok(success_reply(
            request,
            Some(CadResult {
                revision: request.identity.revision,
                step: STEP.to_vec(),
                ..CadResult::default()
            }),
        ))
    }));
    *runtime.test.export_worker.borrow_mut() = Some(worker.clone());
    let operation_id = OperationId(42);
    runtime
        .session
        .borrow_mut()
        .start_export(operation_id, scope.clone());
    runtime.workers.exports.borrow_mut().insert(
        operation_id,
        ExportState {
            kind: ExportKind::Step,
            token: snapshot.token,
            scope: scope.clone(),
        },
    );
    assert_eq!(
        block_on(runtime.step_bytes(operation_id, &snapshot, &scope)).unwrap(),
        STEP
    );
    assert!(worker.is_closed(), "export releases its dedicated worker");
}

#[test]
fn mechanical_packages_export_only_the_requested_process_from_an_incomplete_snapshot() {
    use boardstudio_core_mechanical::mechanical::default_layer_process;
    use boardstudio_model::model::{ManufacturingProcessProfile, PlateMethod};

    let document = TestDoc::new("auto-case")
        .board("board", &["switch"])
        .part("switch", 20., 20.)
        .with(|doc| {
            doc.definitions[0].courtyard = vec![
                Vec2 { x: -8., y: -8. },
                Vec2 { x: 8., y: -8. },
                Vec2 { x: 8., y: 8. },
                Vec2 { x: -8., y: 8. },
            ];
        })
        .build();
    use MechanicalPackageScope::*;
    for (bottom_cnc, bottom_error, mode) in [
        (false, false, Jlc3dpStl),
        (false, false, JlcCncStep),
        (true, false, Jlc3dpStl),
        (true, false, JlcCncStep),
        (true, false, Full),
        (true, true, Jlc3dpStl),
        (true, true, JlcCncStep),
        (true, true, Full),
    ] {
        let mut document = document.clone();
        let mut configuration = crate::test_support::default_mech_config("board");
        // This fixture isolates process selection from closure adoption.
        configuration.closure_mounts = Some(Vec::new());
        if bottom_cnc {
            if bottom_error {
                configuration.bottom_thickness = 0.5;
            }
            let mut process =
                default_layer_process("bottom", PlateMethod::Cnc, configuration.bottom_thickness);
            if bottom_error {
                process.profile =
                    ManufacturingProcessProfile::from_material(&process.method, &process.material);
                assert!(process.profile.is_some());
            }
            let processes = configuration.part_processes.as_mut().unwrap();
            processes.retain(|entry| entry.part_id != "bottom");
            processes.push(process);
        }
        document.mechanical = Some(configuration);
        let runtime = open(document);
        let snapshot = runtime.accepted_snapshot().unwrap();
        assert!(!snapshot.scene.readiness.pcb);
        assert!(runtime.cad_scene().is_none());

        let (worker, seen) = recording_package_worker();
        *runtime.test.export_worker.borrow_mut() = Some(worker.clone());
        runtime.export_mechanical_package(mode);
        let downloads = runtime.files.take_downloads();
        if !bottom_cnc && mode == JlcCncStep || bottom_error && mode != Jlc3dpStl {
            assert!(downloads.is_empty(), "{mode:?}");
            assert!(seen.borrow().is_empty(), "blocked before CAD");
            if !bottom_cnc {
                assert!(
                    runtime.status().contains("No CNC parts"),
                    "{}",
                    runtime.status()
                );
            } else {
                assert!(
                    !runtime.status().contains("No CNC parts"),
                    "{}",
                    runtime.status()
                );
                assert!(runtime.status_is_alert());
            }
            continue;
        }
        let [download]: [_; 1] = downloads.try_into().unwrap_or_else(|downloads| {
            panic!(
                "expected one download for {mode:?}, got {downloads:?}; runtime status {}",
                runtime.status()
            )
        });
        let suffix = match mode {
            Full => "mechanical",
            Jlc3dpStl => "jlc3dp-stl",
            JlcCncStep => "jlccnc-step",
        };
        assert_eq!(download.filename, format!("auto-case-{suffix}.zip"));
        assert_eq!(download.media_type.as_deref(), Some("application/zip"));
        let contains = |name: &str| {
            download
                .bytes
                .windows(name.len())
                .any(|bytes| bytes == name.as_bytes())
        };
        assert!(contains("dfm-report.json") && contains("FABRICATION.md"));
        assert_eq!(contains("3d-print-stl/"), mode != JlcCncStep);
        assert_eq!(contains("cnc-step/assembly.step"), mode == JlcCncStep);
        assert_eq!(contains("parts/assembly.step"), mode == Full);
        assert_eq!(contains("outlines/"), mode != Jlc3dpStl);
        assert_eq!(contains("critical-fit.svg"), mode == Full);
        assert_eq!(contains("assembly.json"), mode == Full);
        let seen = seen.borrow();
        let stl_ids = seen
            .iter()
            .filter(|(operation, _)| *operation == CadOperation::ExportStl)
            .flat_map(|(_, bodies)| bodies.iter().map(String::as_str))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            stl_ids,
            match (mode, bottom_cnc) {
                (JlcCncStep, _) => BTreeSet::new(),
                (_, true) => BTreeSet::from(["plate"]),
                (_, false) => BTreeSet::from(["bottom", "plate"]),
            }
        );
        let steps = seen
            .iter()
            .filter(|(operation, _)| *operation == CadOperation::ExportStep)
            .map(|(_, bodies)| bodies.iter().map(String::as_str).collect::<BTreeSet<_>>())
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            match mode {
                Jlc3dpStl => vec![],
                JlcCncStep => vec![BTreeSet::from(["bottom"]); 2],
                Full => vec![
                    BTreeSet::from(["bottom", "pcb-reference", "plate"]),
                    BTreeSet::from(["bottom"])
                ],
            }
        );
        assert!(worker.is_closed());
        assert!(runtime.cad_scene().is_none());
        assert_eq!(runtime.accepted_snapshot().unwrap().token, snapshot.token);
    }
}

type PackageRequests = Rc<RefCell<Vec<(CadOperation, Vec<String>)>>>;

fn recording_package_worker() -> (Rc<CadWorker>, PackageRequests) {
    use boardstudio_web_host::cad_jobs::{ExportMeshQuality, StlVerificationReport};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let worker = Rc::new(CadWorker::mock({
        let seen = seen.clone();
        move |request| {
            let bodies = &request.prepared.as_ref().unwrap().bodies;
            let ids: Vec<_> = bodies.iter().map(|body| body.body.id.clone()).collect();
            assert!(bodies.iter().all(|body| !body.regions.is_empty()));
            let mut result = CadResult {
                revision: request.identity.revision,
                ..CadResult::default()
            };
            match request.operation {
                CadOperation::ExportStep => {
                    result.step = b"ISO-10303-21;\nEND-ISO-10303-21;".to_vec();
                }
                CadOperation::ExportStl => {
                    assert_eq!(ids.len(), 1);
                    let options = ExportMeshQuality::StandardPrint.options();
                    assert_eq!(request.stl_options, Some(options));
                    let mut bytes = vec![0; 84 + 50 * 4];
                    bytes[80..84].copy_from_slice(&4_u32.to_le_bytes());
                    result.stl = Some(bytes);
                    result.stl_report = Some(StlVerificationReport {
                        triangles: 4,
                        bounds_mm: [[0.; 3], [1.; 3]],
                        volume_cm3: 0.001,
                        watertight_f32: true,
                        manifold_f32: true,
                        deflection_mm: options.deflection_mm,
                    });
                }
                operation => panic!("unexpected export operation {operation:?}"),
            }
            seen.borrow_mut().push((request.operation, ids));
            Ok(success_reply(request, Some(result)))
        }
    }));
    (worker, seen)
}

#[test]
fn fabrication_waits_for_automatic_hole_adoption_and_draft_remains_available() {
    use boardstudio_application::Resolution;
    use boardstudio_core_mechanical::mechanical::change::{
        MechanicalChange, MechanicalEdit, MechanicalTarget,
    };
    use boardstudio_model::model::EditOperation;
    use boardstudio_web_host::cad_jobs::resolved_mechanical_cached;

    let catalogue = boardstudio_core_kernel::generators::catalogue().unwrap();
    let definition = |source: &str| {
        catalogue
            .iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)
            })
            .unwrap()
            .clone()
    };
    let hole = definition("ceoloide/mounting_hole_npth");
    let document = TestDoc::new("auto-holes")
        .board("board", &["controller", "matrix/matrix/r0c0"])
        .rect_outline("board", Vec2 { x: 0., y: 0. }, Vec2 { x: 80., y: 55. })
        .part("controller", 22., 0.)
        .part("matrix/matrix/r0c0", 0., 0.)
        .with(|document| {
            // Keep the native handoff fixture independent of hosted STEP assets.
            let mut switch = definition("ceoloide/switch_mx");
            switch.models = None;
            let parameters = &mut switch.generator.as_mut().unwrap().parameters;
            for model in ["switch", "hotswap", "keycap"] {
                parameters.insert(format!("{model}_3dmodel_filename"), serde_json::json!(""));
            }
            document.parts[1].definition_id = switch.id.clone();
            let mut controller = definition("ceoloide/mcu_nice_nano");
            controller.models = None;
            controller
                .generator
                .as_mut()
                .unwrap()
                .parameters
                .insert("mcu_3dmodel_filename".into(), serde_json::json!(""));
            document.parts[0].definition_id = controller.id.clone();
            document.matrices.push(
                serde_json::from_value(serde_json::json!({
                    "id": "matrix", "boardId": "board", "definitionId": switch.id,
                    "rows": 1, "columns": 1, "origin": {"x": 0.0, "y": 0.0},
                    "pitch": {"x": 19.0, "y": 19.0}, "partIds": ["matrix/matrix/r0c0"],
                }))
                .unwrap(),
            );
            document.definitions.extend([controller, switch]);
            document.hardware = Some(boardstudio_model::model::HardwareConfiguration {
                boards: vec![boardstudio_model::model::ElectricalBoardConfiguration {
                    board_id: "board".into(),
                    mode: ElectricalMode::Direct,
                    ..Default::default()
                }],
                ..Default::default()
            });
        })
        .build();
    let runtime = open(document);
    let scope = runtime.scope().unwrap();
    let before = runtime.accepted_snapshot().unwrap();
    assert!(
        block_on(crate::bundled_models::footprint_export_model_ids(
            &before.document
        ))
        .unwrap()
        .is_empty()
    );
    let (assembly, _) = resolved_mechanical_cached(&before, &scope).unwrap();
    assert!(
        assembly.closure_holes_blocking_fabrication(),
        "{:?}",
        assembly.diagnostics
    );
    let preview = prepare_captured_case(&before, &scope, false).unwrap();
    assert!(!preview.prepared.bodies.is_empty());

    for mode in [
        MechanicalPackageScope::Jlc3dpStl,
        MechanicalPackageScope::JlcCncStep,
        MechanicalPackageScope::Full,
    ] {
        runtime.export_mechanical_package(mode);
        assert!(runtime.files.take_downloads().is_empty());
        assert!(
            runtime
                .status()
                .contains("Save automatic closure locations"),
            "{}",
            runtime.status()
        );
    }
    runtime.export_kicad_board(false);
    assert!(runtime.files.take_downloads().is_empty());
    assert!(
        runtime.status().contains(SAVE_PCB_HOLES_MESSAGE),
        "{}",
        runtime.status()
    );
    runtime.export_kicad_board(true);
    let draft = runtime.files.take_downloads();
    assert_eq!(
        draft.len(),
        1,
        "{} {:?}",
        runtime.status(),
        runtime.take_notifications()
    );

    let adopted = runtime
        .commit_with("Save mounting holes to PCB", |_| {
            Resolution::submit(
                vec![scope.board_id.clone()],
                EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Board {
                            board_id: scope.board_id.clone(),
                        },
                        mounting_hole: Some(Box::new(hole)),
                        change: MechanicalChange::InitializeClosures,
                    }),
                },
            )
        })
        .unwrap();
    let (assembly, _) = resolved_mechanical_cached(&adopted, &scope).unwrap();
    assert!(
        !assembly.closure_holes_blocking_fabrication(),
        "{:?}",
        assembly.diagnostics
    );
    assert!(
        adopted
            .document
            .parts
            .iter()
            .any(|part| part.reference.starts_with("MH"))
    );
    let (worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker);
    runtime.export_mechanical_package(MechanicalPackageScope::Jlc3dpStl);
    assert_eq!(
        runtime.files.take_downloads().len(),
        1,
        "{}",
        runtime.status()
    );
    runtime.export_kicad_board(false);
    assert_eq!(
        runtime.files.take_downloads().len(),
        1,
        "{}",
        runtime.status()
    );
}

#[test]
fn non_draft_kicad_handoff_rejects_unsaved_pcb_holes_on_sibling_instance_of_same_board() {
    use boardstudio_application::Resolution;
    use boardstudio_core_mechanical::mechanical::change::{
        MechanicalChange, MechanicalEdit, MechanicalTarget,
    };
    use boardstudio_model::model::{
        EditOperation, MechanicalConstructionOwnership, PhysicalBoardInstance,
    };

    let catalogue = boardstudio_core_kernel::generators::catalogue().unwrap();
    let definition = |source: &str| {
        catalogue
            .iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)
            })
            .unwrap()
            .clone()
    };
    let hole = definition("ceoloide/mounting_hole_npth");
    let document = TestDoc::new("shared-pcb-holes")
        .board("board", &["controller", "matrix/matrix/r0c0"])
        .rect_outline("board", Vec2 { x: 0., y: 0. }, Vec2 { x: 80., y: 55. })
        .part("controller", 22., 0.)
        .part("matrix/matrix/r0c0", 0., 0.)
        .with(|document| {
            let mut switch = definition("ceoloide/switch_mx");
            switch.models = None;
            let parameters = &mut switch.generator.as_mut().unwrap().parameters;
            for model in ["switch", "hotswap", "keycap"] {
                parameters.insert(format!("{model}_3dmodel_filename"), serde_json::json!(""));
            }
            document.parts[1].definition_id = switch.id.clone();
            let mut controller = definition("ceoloide/mcu_nice_nano");
            controller.models = None;
            controller
                .generator
                .as_mut()
                .unwrap()
                .parameters
                .insert("mcu_3dmodel_filename".into(), serde_json::json!(""));
            document.parts[0].definition_id = controller.id.clone();
            document.matrices.push(
                serde_json::from_value(serde_json::json!({
                    "id": "matrix", "boardId": "board", "definitionId": switch.id,
                    "rows": 1, "columns": 1, "origin": {"x": 0.0, "y": 0.0},
                    "pitch": {"x": 19.0, "y": 19.0}, "partIds": ["matrix/matrix/r0c0"],
                }))
                .unwrap(),
            );
            document.definitions.extend([controller, switch]);
            document.hardware = Some(boardstudio_model::model::HardwareConfiguration {
                boards: vec![boardstudio_model::model::ElectricalBoardConfiguration {
                    board_id: "board".into(),
                    mode: ElectricalMode::Direct,
                    ..Default::default()
                }],
                instances: vec![
                    PhysicalBoardInstance {
                        id: "left".into(),
                        name: "Left".into(),
                        board_id: "board".into(),
                        half: "left".into(),
                        role: "central".into(),
                        flipped: false,
                        controller_part_id: Some("controller".into()),
                        construction_ownership: MechanicalConstructionOwnership::Local,
                        mechanical: None,
                        mechanical_disabled: false,
                        mechanical_identity_reservation: None,
                    },
                    PhysicalBoardInstance {
                        id: "right".into(),
                        name: "Right".into(),
                        board_id: "board".into(),
                        half: "right".into(),
                        role: "peripheral".into(),
                        flipped: true,
                        controller_part_id: Some("controller".into()),
                        construction_ownership: MechanicalConstructionOwnership::Local,
                        mechanical: None,
                        mechanical_disabled: false,
                        mechanical_identity_reservation: None,
                    },
                ],
                ..Default::default()
            });
        })
        .build();
    let runtime = open(document);
    // Initialize closures only on the "left" instance; "right" remains Auto with unsaved holes.
    runtime
        .commit_with("Initialize left closures", |_| {
            Resolution::submit(
                vec!["left".into()],
                EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Instance {
                            instance_id: "left".into(),
                        },
                        mounting_hole: Some(Box::new(hole)),
                        change: MechanicalChange::InitializeClosures,
                    }),
                },
            )
        })
        .unwrap();
    runtime
        .navigate("board".into(), Some("left".into()))
        .unwrap();

    runtime.export_kicad_board(false);
    assert!(runtime.files.take_downloads().is_empty());
    assert!(
        runtime.status().contains(SAVE_PCB_HOLES_MESSAGE),
        "{}",
        runtime.status()
    );
    runtime.export_kicad_board(true);
    assert_eq!(runtime.files.take_downloads().len(), 1);
}
