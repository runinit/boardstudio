use super::*;
use crate::test_support::{TestDoc, block_on};
use boardstudio_model::model::Vec2;
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadReply, CadReplyOutcome, CadVendorStep};
use futures_channel::oneshot;
use std::pin::pin;
use std::task::{Context, Waker};

fn generated_case_document() -> ProjectDoc {
    TestDoc::new("generated-case")
        .board("board", &[])
        .rect_outline(
            "board",
            Vec2 { x: 27.0, y: 22.0 },
            Vec2 { x: 32.0, y: 21.0 },
        )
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
        timings: None,
    }
}

fn start_job(runtime: &Runtime, scope: &Scope) -> JobId {
    runtime
        .session
        .borrow_mut()
        .start_generation(runtime.operation(), scope.clone())
        .effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::RunGeneration { job_id, .. } => Some(job_id),
            _ => None,
        })
        .expect("saved fixture starts generation")
}

fn preview_reply(request: &CadRequest) -> CadReply {
    assert_eq!(request.operation, CadOperation::Preview);
    let bodies = request
        .prepared
        .as_ref()
        .unwrap()
        .bodies
        .iter()
        .map(|body| CadBodyMesh {
            id: body.body.id.clone(),
            name: body.body.name.clone(),
            positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into(),
            normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0].into(),
            edge_starts: None,
            edge_ends: None,
        })
        .collect();
    success_reply(
        request,
        Some(CadResult {
            revision: request.identity.revision,
            bodies,
            ..CadResult::default()
        }),
    )
}

fn two_piece_document() -> ProjectDoc {
    use boardstudio_model::model::{EnclosureArchitecture, TwoPieceSpec};

    let mut document = generated_case_document();
    let mut config =
        boardstudio_core_mechanical::mechanical::edit::default_configuration(&document, "board")
            .unwrap();
    config.architecture = Some(EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        },
    });
    document.mechanical = Some(config);
    document
}

#[test]
fn accepted_mechanical_delivery_rejects_an_old_scope_visit_and_equal_revision_replacement() {
    let mut document = two_piece_document();
    document.hardware = Some(serde_json::from_value(serde_json::json!({
        "instances": [
            { "id": "left", "name": "Left", "boardId": "board", "half": "left", "role": "central", "flipped": false },
            { "id": "right", "name": "Right", "boardId": "board", "half": "right", "role": "central", "flipped": true }
        ]
    })).unwrap());
    let runtime = open(document.clone());
    runtime
        .navigate("board".into(), Some("left".into()))
        .unwrap();
    let accepted = runtime.accepted_snapshot().unwrap();
    let scope = runtime.scope().unwrap();
    let check =
        |snapshot, source| runtime.ensure_accepted_mechanical_source_current(snapshot, source);
    assert!(check(&accepted, &scope).is_ok());

    runtime
        .navigate("board".into(), Some("right".into()))
        .unwrap();
    assert!(check(&accepted, &scope).is_err());
    runtime
        .navigate("board".into(), Some("left".into()))
        .unwrap();
    let revisited = runtime.scope().unwrap();
    assert!(revisited.same_location(&scope));
    assert!(check(&accepted, &scope).is_err());
    assert!(check(&accepted, &revisited).is_ok());

    let mut wrong_scene = accepted.clone();
    wrong_scene.scene = std::sync::Arc::new((*accepted.scene).clone());
    assert!(check(&wrong_scene, &revisited).is_err());

    runtime.open_project(document).unwrap();
    runtime
        .navigate("board".into(), Some("left".into()))
        .unwrap();
    let replacement = runtime.accepted_snapshot().unwrap();
    let replacement_scope = runtime.scope().unwrap();
    assert_eq!(accepted.document.revision, replacement.document.revision);
    assert_eq!(revisited.document_id, replacement_scope.document_id);
    assert!(check(&accepted, &revisited).is_err());
    assert!(check(&replacement, &replacement_scope).is_ok());
}

#[test]
fn model_operations_share_one_worker_while_case_preview_runs_independently() {
    for scope_change in [true, false] {
        let runtime = open(two_piece_document());
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let revision = snapshot.document.revision;
        let (release_decode, decode_ready) = oneshot::channel();
        let decode_ready = RefCell::new(Some(decode_ready));
        let model_requests = Rc::new(RefCell::new(Vec::new()));
        let model = Rc::new(CadWorker::mock_async({
            let model_requests = model_requests.clone();
            move |request| {
                model_requests.borrow_mut().push(request.operation);
                let parked = (request.operation == CadOperation::ReadStep)
                    .then(|| decode_ready.borrow_mut().take().unwrap());
                async move {
                    if let Some(parked) = parked {
                        parked.await.unwrap();
                    }
                    Err("fixture model transport".into())
                }
            }
        }));
        let previews = (0..3)
            .map(|_| Rc::new(CadWorker::mock(|request| Ok(preview_reply(request)))))
            .collect::<Vec<_>>();
        runtime.workers.inject_model_worker(&scope, model.clone());
        runtime.workers.inject_case_pool(&scope, previews.clone());
        let step_bytes = b"model fixture".to_vec();
        let digest = boardstudio_core_kernel::hash::sha256_hex(&step_bytes);
        let bytes = VerifiedModelBytes::verify(step_bytes, &digest)
            .unwrap()
            .with_packaged_source();
        let mut decode = pin!(runtime.read_step_model(
            bytes,
            CadStepImportOptions::default(),
            StepReadContext {
                scope: scope.clone(),
                token: snapshot.token,
                revision,
                is_current: Rc::new(|| true),
                collision: false,
            }
        ));
        assert!(
            decode
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert_eq!(*model_requests.borrow(), [CadOperation::ReadStep]);

        assert!(runtime.start_generation(scope.clone()));
        let scene = runtime
            .cad_scene()
            .expect("preview completes while STEP is parked");
        assert!(scene.is_exact());
        assert_eq!(*model_requests.borrow(), [CadOperation::ReadStep]);
        runtime.cancel_native_case_preview();
        let cancellations = model.cancellations();
        assert!(matches!(cancellations.as_slice(), [job] if job.starts_with("case-model-step-")));
        assert!(
            previews
                .iter()
                .all(|worker| worker.cancellations().is_empty())
        );
        release_decode.send(()).unwrap();
        assert_eq!(
            block_on(decode).err().as_deref(),
            Some("fixture model transport")
        );

        let subject = |id: &str| CadCollisionSubject::VendorModel {
            id: id.into(),
            reference: id.into(),
            row_transform_f64: crate::model_delivery::IDENTITY_ROW_TRANSFORM_F64,
            vendor_step: Some(Rc::new(CadVendorStep {
                source_sha256: digest.clone(),
                ..CadVendorStep::default()
            })),
        };
        let collision = block_on(runtime.query_collision_subjects(
            &subject("left"),
            &subject("right"),
            0.2,
            None,
            super::CollisionQueryContext {
                scope: scope.clone(),
                token: snapshot.token,
                revision,
                is_current: Rc::new(|| true),
            },
        ));
        assert_eq!(collision.err().as_deref(), Some("fixture model transport"));
        let analysis =
            block_on(runtime.analyze_generated_case_body(&scene, "bottom", None, Rc::new(|| true)));
        assert_eq!(analysis.err().as_deref(), Some("fixture model transport"));
        assert_eq!(
            *model_requests.borrow(),
            [
                CadOperation::ReadStep,
                CadOperation::CollisionQuery,
                CadOperation::AnalyzeGeneratedBody
            ]
        );
        if scope_change {
            let document = TestDoc::new("new-scope").board("other", &[]).build();
            runtime.open_project(document).unwrap();
        } else {
            runtime.workers.close_all();
        }
        assert!(model.is_closed());
        assert!(previews.iter().all(|worker| worker.is_closed()));
    }
}

#[test]
fn preview_batches_run_together_publish_in_assembly_order_and_broadcast_cancel() {
    for cancel in [false, true] {
        let runtime = open(two_piece_document());
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let job_id = start_job(&runtime, &scope);
        let mut releases = Vec::new();
        let mut requests_by_slot = Vec::new();
        let workers = (0..3)
            .map(|_| {
                let (sender, receiver) = oneshot::channel();
                releases.push(sender);
                let waiting = RefCell::new(Some(receiver));
                let request_seen = Rc::new(RefCell::new(None));
                requests_by_slot.push(request_seen.clone());
                Rc::new(CadWorker::mock_async(move |request| {
                    *request_seen.borrow_mut() = Some(request.clone());
                    let receiver = waiting.borrow_mut().take().unwrap();
                    let reply = preview_reply(request);
                    async move {
                        receiver.await.unwrap();
                        Ok(reply)
                    }
                }))
            })
            .collect::<Vec<_>>();
        runtime.workers.inject_case_pool(&scope, workers.clone());
        let mut generation = pin!(runtime.generate(job_id, scope, snapshot));
        let mut context = Context::from_waker(Waker::noop());
        assert!(generation.as_mut().poll(&mut context).is_pending());
        let job = format!("case-{}", job_id.0);
        let mut dispatched_ids = Vec::new();
        for (slot, request) in requests_by_slot.iter().enumerate() {
            let request = request.borrow();
            let request = request
                .as_ref()
                .expect("each ready slot batch was dispatched before any reply");
            assert_eq!(request.job_id, job);
            assert_eq!(request.request_id, format!("{job}-Preview-w{slot}"));
            let bodies = &request.prepared.as_ref().unwrap().bodies;
            assert!(!bodies.is_empty(), "slot {slot} should receive work");
            dispatched_ids.extend(bodies.iter().map(|body| body.body.id.as_str().to_owned()));
        }
        dispatched_ids.sort_unstable();
        let mut expected = ["bottom", "top-case", "plate", "plate-foam", "bottom-foam"];
        expected.sort_unstable();
        assert_eq!(dispatched_ids, expected);
        if cancel {
            runtime.cancel_generation();
            for worker in &workers {
                assert_eq!(worker.cancellations(), [job.as_str()]);
            }
        }
        let last = releases.len() - 1;
        for (index, sender) in releases.into_iter().rev().enumerate() {
            sender.send(()).unwrap();
            assert_eq!(
                generation.as_mut().poll(&mut context).is_ready(),
                index == last
            );
            if index != last {
                assert!(
                    runtime.cad_scene().is_none(),
                    "no partially published scene"
                );
            }
        }
        if cancel {
            assert!(runtime.cad_scene().is_none());
            assert!(matches!(
                runtime.model().generation,
                boardstudio_application::GenerationStatus::Cancelled { job_id: id } if id == job_id
            ));
        } else {
            let scene = runtime.cad_scene().expect("all batches completed");
            assert!(scene.is_exact());
            assert!(scene.result.step.is_empty());
            assert!(scene.result.mesh.is_none());
            let expected = scene
                .prepared
                .bodies
                .iter()
                .map(|body| body.body.id.as_str());
            assert!(
                scene
                    .result
                    .bodies
                    .iter()
                    .map(|body| body.id.as_str())
                    .eq(expected)
            );
        }
    }
}

#[test]
fn preview_transport_fault_retires_only_its_worker_and_publishes_no_scene() {
    let runtime = open(two_piece_document());
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.accepted_snapshot().unwrap();
    let job = start_job(&runtime, &scope);
    let bottom = Rc::new(CadWorker::mock(|request| Ok(preview_reply(request))));
    let top = Rc::new(CadWorker::mock(|_| Err("fixture transport fault".into())));
    let sheets = Rc::new(CadWorker::mock(|request| Ok(preview_reply(request))));
    runtime
        .workers
        .inject_case_pool(&scope, vec![bottom.clone(), top.clone(), sheets.clone()]);
    block_on(runtime.generate(job, scope.clone(), snapshot));
    assert!(matches!(
        runtime.model().generation,
        boardstudio_application::GenerationStatus::Failed { job_id, .. } if job_id == job
    ));
    assert!(runtime.cad_scene().is_none());
    assert!(top.is_closed());
    for (index, healthy) in [(0, bottom), (2, sheets)] {
        let reused = runtime.workers.case_preview_worker(&scope, index).unwrap();
        assert!(Rc::ptr_eq(&healthy, &reused));
        assert!(block_on(reused.ready()).is_ok());
    }
}

#[test]
fn stale_generation_keeps_the_worker_but_malformed_success_closes_it() {
    for stale in [true, false] {
        let runtime = open(generated_case_document());
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.accepted_snapshot().unwrap();
        let job_id = start_job(&runtime, &scope);
        let worker = Rc::new(CadWorker::mock(move |request| {
            assert_eq!(request.operation, CadOperation::Preview);
            let mut reply = success_reply(request, None);
            if stale {
                reply.request_id.push_str("-stale");
            }
            Ok(reply)
        }));
        runtime.workers.inject_case_worker(&scope, worker.clone());

        let result =
            block_on(runtime.generate_current(job_id, &scope, &snapshot, &Cell::new(false)));
        if stale {
            assert!(matches!(result, Err(CadJobError::Stale(_))), "{result:?}");
            let reused = runtime.workers.case_preview_worker(&scope, 0).unwrap();
            assert!(Rc::ptr_eq(&worker, &reused));
        } else {
            assert!(matches!(result, Err(CadJobError::Failed(_))), "{result:?}");
            assert!(worker.is_closed());
        }
    }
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
                    BTreeSet::from([
                        "bottom",
                        "bottom-foam",
                        "pcb-reference",
                        "plate",
                        "plate-foam",
                    ]),
                    BTreeSet::from(["bottom"]),
                    BTreeSet::from(["plate-foam"]),
                    BTreeSet::from(["bottom-foam"]),
                ],
            }
        );
        assert!(!worker.is_closed());
        assert!(runtime.cad_scene().is_none());
        assert_eq!(runtime.accepted_snapshot().unwrap().token, snapshot.token);
        runtime.workers.close_all();
        assert!(worker.is_closed());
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
    use crate::captured_case::resolved_mechanical_cached;
    use boardstudio_application::Resolution;
    use boardstudio_core_mechanical::mechanical::change::{
        MechanicalChange, MechanicalEdit, MechanicalTarget,
    };
    use boardstudio_model::model::EditOperation;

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

#[test]
fn retained_export_worker_reuses_across_exports_and_closes_on_epoch_and_close_all() {
    let runtime = open(generated_case_document());
    let (worker, seen) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker.clone());

    runtime.export_mechanical_package(MechanicalPackageScope::Jlc3dpStl);
    assert_eq!(runtime.files.take_downloads().len(), 1);
    let first_count = seen.borrow().len();
    assert!(first_count > 0);
    assert!(!worker.is_closed());
    assert!(
        runtime
            .workers
            .retained_export_worker()
            .is_some_and(|retained| Rc::ptr_eq(&retained, &worker))
    );

    // Intra-project scope switch does not close the retained export worker.
    let board_id = runtime.scope().unwrap().board_id;
    runtime.navigate(board_id, None).unwrap();
    assert!(!worker.is_closed());

    // Sequential export reuses the exact same retained export worker.
    runtime.export_mechanical_package(MechanicalPackageScope::Jlc3dpStl);
    assert_eq!(runtime.files.take_downloads().len(), 1);
    assert!(seen.borrow().len() > first_count);
    assert!(!worker.is_closed());
    assert!(
        runtime
            .workers
            .retained_export_worker()
            .is_some_and(|retained| Rc::ptr_eq(&retained, &worker))
    );

    // Opening another project (session_epoch change) closes the retained export worker.
    runtime
        .open_project(generated_case_document())
        .expect("second project opens");
    assert!(worker.is_closed());
    assert!(runtime.workers.retained_export_worker().is_none());

    // A fresh export after epoch change installs a new worker, which close_all() closes.
    let (worker2, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker2.clone());
    runtime.export_mechanical_package(MechanicalPackageScope::Jlc3dpStl);
    assert_eq!(runtime.files.take_downloads().len(), 1);
    assert!(!worker2.is_closed());
    runtime.workers.close_all();
    assert!(worker2.is_closed());
    assert!(runtime.workers.retained_export_worker().is_none());
}

#[test]
fn overlapping_exports_serialize_on_retained_export_worker() {
    let runtime = open(generated_case_document());
    let (worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker.clone());

    let (gate_tx, gate_rx) = futures_channel::oneshot::channel::<()>();
    let events = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let worker_ptrs = Rc::new(RefCell::new(Vec::<*const CadWorker>::new()));
    let results = Rc::new(RefCell::new(Vec::<Result<(), String>>::new()));

    {
        let task = runtime.clone();
        let events = events.clone();
        let worker_ptrs = worker_ptrs.clone();
        let results = results.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(101), async |w| {
                    events.borrow_mut().push("first-enter");
                    worker_ptrs.borrow_mut().push(w as *const CadWorker);
                    let _ = gate_rx.await;
                    events.borrow_mut().push("first-exit");
                    Ok(())
                })
                .await;
            results.borrow_mut().push(res);
        });
    }
    {
        let task = runtime.clone();
        let events = events.clone();
        let worker_ptrs = worker_ptrs.clone();
        let results = results.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(102), async |w| {
                    events.borrow_mut().push("second-enter");
                    worker_ptrs.borrow_mut().push(w as *const CadWorker);
                    Ok(())
                })
                .await;
            results.borrow_mut().push(res);
        });
    }

    runtime.scheduler.pump();
    assert_eq!(*events.borrow(), vec!["first-enter"]);

    gate_tx.send(()).unwrap();
    runtime.scheduler.pump();

    assert_eq!(
        *events.borrow(),
        vec!["first-enter", "first-exit", "second-enter"]
    );
    assert_eq!(results.borrow().as_slice(), &[Ok(()), Ok(())]);
    let ptrs = worker_ptrs.borrow();
    assert_eq!(ptrs.len(), 2);
    assert_eq!(ptrs[0], ptrs[1]);
    assert!(!worker.is_closed());
}

#[test]
fn cancel_export_closes_shared_worker_and_fails_other_exports_retryably() {
    let runtime = open(generated_case_document());
    let (worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker.clone());

    let (gate_tx, gate_rx) = futures_channel::oneshot::channel::<()>();
    let first_result = Rc::new(RefCell::new(None::<Result<(), String>>));
    let second_result = Rc::new(RefCell::new(None::<Result<(), String>>));

    {
        let task = runtime.clone();
        let first_result = first_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(201), async |_w| {
                    let _ = gate_rx.await;
                    Ok(())
                })
                .await;
            *first_result.borrow_mut() = Some(res);
        });
    }
    {
        let task = runtime.clone();
        let second_result = second_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(202), async |_w| Ok(()))
                .await;
            *second_result.borrow_mut() = Some(res);
        });
    }

    runtime.scheduler.pump();
    assert!(!worker.is_closed());

    runtime.workers.cancel_export(OperationId(201));
    assert!(worker.is_closed());
    assert!(runtime.workers.retained_export_worker().is_none());

    let _ = gate_tx.send(());
    runtime.scheduler.pump();

    let first_err = first_result.borrow().clone().unwrap().unwrap_err();
    let second_err = second_result.borrow().clone().unwrap().unwrap_err();
    assert!(
        first_err.to_ascii_lowercase().contains("retry"),
        "expected retryable error, got: {first_err}"
    );
    assert!(
        second_err.to_ascii_lowercase().contains("retry"),
        "expected retryable error, got: {second_err}"
    );

    // Subsequent export recovers with a fresh worker.
    let (fresh_worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(fresh_worker.clone());
    let third_result = Rc::new(RefCell::new(None::<Result<(), String>>));
    {
        let task = runtime.clone();
        let third_result = third_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(203), async |_w| Ok(()))
                .await;
            *third_result.borrow_mut() = Some(res);
        });
    }
    runtime.scheduler.pump();
    assert_eq!(*third_result.borrow(), Some(Ok(())));
    assert!(!fresh_worker.is_closed());
}

#[test]
fn cancel_waiting_export_leaves_active_export_and_worker_alive() {
    let runtime = open(generated_case_document());
    let (worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker.clone());

    let (gate_tx, gate_rx) = futures_channel::oneshot::channel::<()>();
    let first_result = Rc::new(RefCell::new(None::<Result<(), String>>));
    let second_result = Rc::new(RefCell::new(None::<Result<(), String>>));

    {
        let task = runtime.clone();
        let first_result = first_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(301), async |_w| {
                    let _ = gate_rx.await;
                    Ok(())
                })
                .await;
            *first_result.borrow_mut() = Some(res);
        });
    }
    {
        let task = runtime.clone();
        let second_result = second_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(302), async |_w| Ok(()))
                .await;
            *second_result.borrow_mut() = Some(res);
        });
    }

    runtime.scheduler.pump();
    assert!(!worker.is_closed());

    // Cancel only the waiting export (302); active export (301) and shared worker stay alive.
    runtime.workers.cancel_export(OperationId(302));
    assert!(!worker.is_closed());
    assert!(
        runtime
            .workers
            .retained_export_worker()
            .is_some_and(|retained| Rc::ptr_eq(&retained, &worker))
    );

    runtime.scheduler.pump();
    let second_err = second_result.borrow().clone().unwrap().unwrap_err();
    assert!(
        second_err.to_ascii_lowercase().contains("retry"),
        "expected retryable cancellation error for waiting export, got: {second_err}"
    );
    assert!(first_result.borrow().is_none());

    let _ = gate_tx.send(());
    runtime.scheduler.pump();
    assert_eq!(*first_result.borrow(), Some(Ok(())));
    assert!(!worker.is_closed());
    assert!(
        runtime
            .workers
            .retained_export_worker()
            .is_some_and(|retained| Rc::ptr_eq(&retained, &worker))
    );
}

#[test]
fn prewarm_case_preview_worker_does_not_evict_mismatched_scope_pool() {
    let runtime = open(generated_case_document());
    let base_scope = runtime.scope().unwrap();
    let scope_a = Scope {
        instance_id: Some("left".into()),
        ..base_scope.clone()
    };
    let scope_b = Scope {
        instance_id: Some("right".into()),
        ..base_scope
    };
    let worker_a = Rc::new(CadWorker::mock(|request| Ok(preview_reply(request))));
    runtime
        .workers
        .inject_case_worker(&scope_a, worker_a.clone());
    assert!(runtime.workers.has_prewarmed_case_preview_worker(&scope_a));
    assert!(!runtime.workers.has_prewarmed_case_preview_worker(&scope_b));

    runtime.workers.prewarm_case_preview_worker(&scope_b);
    assert!(!worker_a.is_closed());
    assert!(runtime.workers.has_prewarmed_case_preview_worker(&scope_a));
    assert!(!runtime.workers.has_prewarmed_case_preview_worker(&scope_b));
    let reused = runtime.workers.case_preview_worker(&scope_a, 0).unwrap();
    assert!(Rc::ptr_eq(&worker_a, &reused));
}

#[test]
fn dropped_waiting_export_future_advances_next_waiter() {
    let runtime = open(generated_case_document());
    let (worker, _) = recording_package_worker();
    *runtime.test.export_worker.borrow_mut() = Some(worker);

    let (gate_tx, gate_rx) = futures_channel::oneshot::channel::<()>();
    let first_result = Rc::new(RefCell::new(None::<Result<(), String>>));
    let fourth_result = Rc::new(RefCell::new(None::<Result<(), String>>));

    {
        let task = runtime.clone();
        let first_result = first_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(311), async |_w| {
                    let _ = gate_rx.await;
                    Ok(())
                })
                .await;
            *first_result.borrow_mut() = Some(res);
        });
    }
    // Second waiter (312): dropped while still queued (`waiter.tx.send(...).is_ok()` skips it).
    let (cancel2_tx, cancel2_rx) = futures_channel::oneshot::channel::<()>();
    let second_cancelled = Rc::new(Cell::new(false));
    {
        let task = runtime.clone();
        let second_cancelled = second_cancelled.clone();
        runtime.scheduler.spawn(async move {
            let export = Box::pin(task.with_export_worker(OperationId(312), async |_w| Ok(())));
            if matches!(
                select_abort_first(export, cancel2_rx).await,
                EitherFirst::Second
            ) {
                second_cancelled.set(true);
            }
        });
    }
    // Third waiter (313): armed to drop its `ExportSlotGuard` on the wakeup right after 311
    // grants it `slot.active = Some(313)`, proving `ExportSlotGuard::drop` passes the slot on.
    let drop_on_grant = Rc::new(Cell::new(false));
    let third_dropped_on_grant = Rc::new(Cell::new(false));
    {
        let task = runtime.clone();
        let drop_on_grant = drop_on_grant.clone();
        let third_dropped_on_grant = third_dropped_on_grant.clone();
        runtime.scheduler.spawn(async move {
            let mut export = Some(Box::pin(
                task.with_export_worker(OperationId(313), async |_w| Ok(())),
            ));
            let res = std::future::poll_fn(|cx| {
                if drop_on_grant.get() {
                    export.take();
                    return std::task::Poll::Ready(true);
                }
                let Some(fut) = export.as_mut() else {
                    return std::task::Poll::Ready(true);
                };
                fut.as_mut().poll(cx).map(|_| false)
            })
            .await;
            third_dropped_on_grant.set(res);
        });
    }
    {
        let task = runtime.clone();
        let fourth_result = fourth_result.clone();
        runtime.scheduler.spawn(async move {
            let res = task
                .with_export_worker(OperationId(314), async |_w| Ok(()))
                .await;
            *fourth_result.borrow_mut() = Some(res);
        });
    }

    runtime.scheduler.pump();
    assert!(first_result.borrow().is_none());
    assert!(fourth_result.borrow().is_none());

    // Drop waiter 312 while still queued.
    let _ = cancel2_tx.send(());
    runtime.scheduler.pump();
    assert!(second_cancelled.get());

    // Arm waiter 313 to drop its future on the wakeup right after 311 completes and grants it
    // the slot, so the slot forwards past both 312 and 313 directly to 314.
    drop_on_grant.set(true);
    let _ = gate_tx.send(());
    runtime.scheduler.pump();
    assert_eq!(*first_result.borrow(), Some(Ok(())));
    assert!(third_dropped_on_grant.get());
    assert_eq!(*fourth_result.borrow(), Some(Ok(())));
}

enum EitherFirst<A> {
    First(A),
    Second,
}

async fn select_abort_first<'a, A, B>(
    mut a: std::pin::Pin<Box<dyn std::future::Future<Output = A> + 'a>>,
    mut b: futures_channel::oneshot::Receiver<B>,
) -> EitherFirst<A> {
    std::future::poll_fn(|cx| {
        if std::pin::Pin::new(&mut b).poll(cx).is_ready() {
            return std::task::Poll::Ready(EitherFirst::Second);
        }
        if let std::task::Poll::Ready(val) = a.as_mut().poll(cx) {
            return std::task::Poll::Ready(EitherFirst::First(val));
        }
        std::task::Poll::Pending
    })
    .await
}

#[test]
fn authored_worker_request_contours_match_case_scene_base() {
    use crate::case_preview::{CasePreviewRequest, accept_native_preview, capture_native_preview};

    let runtime = open(generated_case_document());
    let accepted = runtime.accepted_snapshot().unwrap();
    let scope = runtime.scope().unwrap();
    let capture = capture_native_preview(&accepted, &scope, 1, "contours".into()).unwrap();
    let CasePreviewRequest::Authored(request) = &capture.request else {
        panic!("the generated board is authored");
    };
    // The worker builds prebuilt meshes from `request.contours`, while the
    // renderer's live outline and fallback read the scene base's contours.
    let sent = request.contours.clone();
    assert!(!sent.is_empty());
    let preview = boardstudio_core_artifact::artifact::preview_pcb((**request).clone()).unwrap();
    let snapshot = accept_native_preview(capture, preview).unwrap();
    assert_eq!(snapshot.pcb.contours(), sent.as_slice());
}
