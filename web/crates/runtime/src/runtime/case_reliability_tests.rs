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
fn mechanical_packages_export_from_an_incomplete_snapshot_without_preview() {
    use boardstudio_web_host::cad_jobs::{ExportMeshQuality, StlVerificationReport};

    let runtime = open(
        TestDoc::new("auto-case")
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
            .build(),
    );
    let snapshot = runtime.accepted_snapshot().unwrap();
    assert!(!snapshot.scene.readiness.pcb);
    assert!(runtime.cad_scene().is_none());

    for (mode, suffix, stl, step, full) in [
        (MechanicalPackageScope::Full, "mechanical", true, true, true),
        (
            MechanicalPackageScope::Jlc3dpStl,
            "jlc3dp-stl",
            true,
            false,
            false,
        ),
        (
            MechanicalPackageScope::JlcCncStep,
            "jlccnc-step",
            false,
            true,
            false,
        ),
    ] {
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
                        assert!(step);
                        result.step = b"ISO-10303-21;\nEND-ISO-10303-21;".to_vec();
                    }
                    CadOperation::ExportStl => {
                        assert!(stl);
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
        *runtime.test.export_worker.borrow_mut() = Some(worker.clone());
        if full {
            runtime.export_mechanical();
        } else {
            runtime.export_mechanical_package(mode);
        }
        let [download]: [_; 1] = runtime.files.take_downloads().try_into().unwrap_or_else(
            |downloads| {
                panic!(
                    "expected one download for {mode:?}, got {downloads:?}; runtime status {:?}",
                    runtime.status()
                )
            },
        );
        assert_eq!(download.filename, format!("auto-case-{suffix}.zip"));
        assert_eq!(download.media_type.as_deref(), Some("application/zip"));
        let contains = |name: &str| {
            download
                .bytes
                .windows(name.len())
                .any(|bytes| bytes == name.as_bytes())
        };
        assert!(contains("dfm-report.json") && contains("FABRICATION.md"));
        assert_eq!(contains("3d-print-stl/"), stl);
        assert_eq!(contains("cnc-step/assembly.step"), step);
        assert_eq!(contains("outlines/"), step);
        assert_eq!(contains("critical-fit.svg"), full);
        assert_eq!(contains("assembly.json"), full);
        assert_eq!(
            seen.borrow()
                .iter()
                .any(|(op, ids)| *op == CadOperation::ExportStep
                    && ids.iter().any(|id| id == "pcb-reference")),
            step
        );
        assert_eq!(
            seen.borrow()
                .iter()
                .any(|(op, ids)| *op == CadOperation::ExportStl
                    && ids.iter().any(|id| id == "plate")),
            stl
        );
        assert!(worker.is_closed());
        assert!(runtime.cad_scene().is_none());
        assert_eq!(runtime.accepted_snapshot().unwrap().token, snapshot.token);
    }
}
