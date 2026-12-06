use super::*;
use crate::test_support::{
    TestDoc, block_on, default_mech_config, in_process_support::opened_session,
};
use boardstudio_model::model::{BodyOp, ExactRing, Mount, MountKind, Vec2, Vec3};
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadReply};

fn case_document(id: &str) -> ProjectDoc {
    TestDoc::new(id)
        .board("board", &[])
        .board("other", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build()
}

fn recording_worker(requested: Rc<RefCell<Vec<String>>>) -> Rc<CadWorker> {
    Rc::new(CadWorker::mock(move |request| {
        assert_eq!(request.operation, CadOperation::Preview);
        let mut result = CadResult {
            revision: request.identity.revision,
            ..CadResult::default()
        };
        for ir in &request.prepared.as_ref().unwrap().bodies {
            let body = &ir.body;
            requested.borrow_mut().push(body.id.clone());
            if matches!(body.effective_role(), BodyRole::BottomCase | BodyRole::Foam) {
                result.preview_body_ids.push(body.id.clone());
            }
            result.bodies.push(CadBodyMesh {
                id: body.id.clone(),
                name: body.name.clone(),
                positions: vec![0., 0., 0., 1., 0., 0., 0., 1., body.thickness as f32].into(),
                normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.].into(),
                edge_starts: None,
                edge_ends: None,
            });
        }
        Ok(CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: request.identity.clone(),
            operation: request.operation,
            outcome: CadReplyOutcome::Completed,
            result: Some(result),
            error: None,
            timings: None,
        })
    }))
}

#[test]
fn case_preview_dispatches_only_changed_bodies_and_preserves_mesh_fidelity() {
    let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
    runtime.open_project(case_document("body-cache")).unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.accepted_snapshot().unwrap();
    let mut capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
    let template = capture.prepared.bodies[0].clone();
    let ids = ["case-bottom", "plate", "plate-foam", "top-case"];
    capture.prepared.bodies = ids
        .into_iter()
        .zip([
            BodyRole::BottomCase,
            BodyRole::Plate,
            BodyRole::Foam,
            BodyRole::TopCase,
        ])
        .map(|(id, role)| {
            let mut ir = template.clone();
            ir.body.id = id.into();
            ir.body.name = id.into();
            ir.body.role = Some(role);
            ir
        })
        .collect();
    let requested = Rc::new(RefCell::new(Vec::new()));
    runtime
        .workers
        .inject_case_worker(&scope, recording_worker(requested.clone()));
    let generate = |job, capture: &boardstudio_web_host::cad_jobs::PreparedCadSnapshot| {
        block_on(runtime.generate_preview_batches(
            &scope,
            job,
            &capture.identity,
            &capture.prepared,
            &|| Ok(()),
        ))
        .unwrap()
    };

    let first = generate("first", &capture);
    assert_eq!(requested.take(), ids);
    assert_eq!(first.preview_body_ids, ["case-bottom", "plate-foam"]);

    capture.identity.revision += 1;
    capture.prepared.revision += 1;
    for body in &mut capture.prepared.bodies {
        body.revision += 1;
    }
    capture.prepared.bodies[0].body.thickness += 1.;
    capture.prepared.bodies[2].body.id = "renamed-foam".into();
    capture.prepared.bodies[2].body.name = "Renamed foam".into();
    capture.prepared.bodies[2].body.material_id = Some("another-material".into());
    capture.prepared.bodies[3].body.thickness += 1.;
    let edited = generate("edited", &capture);
    assert_eq!(requested.take(), ["case-bottom", "top-case"]);
    assert_eq!(edited.revision, capture.prepared.revision);
    assert_eq!(edited.preview_body_ids, ["case-bottom", "renamed-foam"]);
    assert!(edited.bodies.iter().map(|mesh| mesh.id.as_str()).eq([
        "case-bottom",
        "plate",
        "renamed-foam",
        "top-case",
    ]));
    assert_eq!(edited.bodies[1], first.bodies[1]);
    assert_eq!(edited.bodies[2].name, "Renamed foam");
    assert_eq!(edited.bodies[2].positions, first.bodies[2].positions);
    for index in [0, 3] {
        assert_ne!(
            edited.bodies[index].positions,
            first.bodies[index].positions
        );
    }

    let cached = generate("all-hit", &capture);
    assert!(requested.take().is_empty());
    assert_eq!(cached.bodies, edited.bodies);
    assert_eq!(cached.preview_body_ids, edited.preview_body_ids);
}

#[test]
fn case_body_meshes_survive_scope_switches_and_clear_on_project_boundaries() {
    let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
    runtime
        .open_project(case_document("body-cache-owner"))
        .unwrap();
    runtime.navigate("board".into(), None).unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.accepted_snapshot().unwrap();
    let requested = Rc::new(RefCell::new(Vec::new()));
    runtime
        .workers
        .inject_case_worker(&scope, recording_worker(requested.clone()));
    let step = runtime
        .session
        .borrow_mut()
        .start_generation(runtime.operation(), scope.clone());
    let job_id = step
        .effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::RunGeneration { job_id, .. } => Some(job_id),
            _ => None,
        })
        .unwrap();
    block_on(runtime.generate_current(job_id, &scope, &snapshot, &Cell::new(false))).unwrap();
    let scene = runtime.cad_scene().unwrap();
    assert!(scene.is_fast_preview());
    assert!(!requested.take().is_empty());

    runtime.navigate("other".into(), None).unwrap();
    runtime.navigate("board".into(), None).unwrap();
    let revisited = runtime.scope().unwrap();
    assert_ne!(scope.scope_epoch, revisited.scope_epoch);
    let identity = super::super::export_bytes::snapshot_identity(&snapshot, &revisited);
    let cached = block_on(runtime.generate_preview_batches(
        &revisited,
        "revisited",
        &identity,
        &scene.prepared,
        &|| Ok(()),
    ))
    .unwrap();
    assert!(requested.take().is_empty());
    assert_eq!(cached.bodies, scene.result.bodies);
    assert_eq!(cached.preview_body_ids, scene.result.preview_body_ids);

    runtime.close();
    assert!(runtime.previews.case_body_mesh_cache.borrow().is_empty());
    runtime
        .open_project(case_document("body-cache-next"))
        .unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.accepted_snapshot().unwrap();
    let capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
    runtime
        .workers
        .inject_case_worker(&scope, recording_worker(requested.clone()));
    block_on(runtime.generate_preview_batches(
        &scope,
        "next",
        &capture.identity,
        &capture.prepared,
        &|| Ok(()),
    ))
    .unwrap();
    assert!(!requested.take().is_empty());
    runtime
        .open_project(case_document("body-cache-replacement"))
        .unwrap();
    assert!(runtime.previews.case_body_mesh_cache.borrow().is_empty());
}

#[test]
fn blocked_preparation_preserves_the_preview_worker_slot() {
    let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
    let (mut session, snapshot, scope) = opened_session();
    let start = session.start_generation(OperationId(2), scope.clone());
    let job_id = start
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::RunGeneration { job_id, .. } => Some(*job_id),
            _ => None,
        })
        .unwrap();
    *runtime.session.borrow_mut() = session;
    let worker = Rc::new(CadWorker::mock(|_| panic!("blocked work must stay local")));
    runtime.workers.inject_case_worker(&scope, worker.clone());

    block_on(runtime.generate(job_id, scope.clone(), snapshot));
    assert!(matches!(
        runtime.model().generation,
        boardstudio_application::GenerationStatus::Blocked { .. }
    ));
    let reused = runtime.workers.case_preview_worker(&scope, 0).unwrap();
    assert!(Rc::ptr_eq(&worker, &reused));
}

fn synthetic_body(id: &str, role: BodyRole, outer_points: usize) -> PreparedCaseIR {
    use boardstudio_model::model::{CaseBody, CaseKind, PreparedCaseRegion};
    PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            role: Some(role),
            explosion_group: None,
            pose: Default::default(),
            ops: Vec::new(),
            allow_multi_shell: false,
            feature_semantics: Default::default(),
            features: None,
            openings: None,
            id: id.into(),
            name: id.into(),
            board_id: "board".into(),
            kind: CaseKind::Tray,
            thickness: 2.0,
            clearance: 0.4,
            material_id: None,
            z: None,
            wall_height: None,
            wall_thickness: None,
            cavity_corner_radius: None,
            mounts: None,
            pcb_source: None,
            gasket: None,
        },
        regions: vec![PreparedCaseRegion {
            outer: vec![Vec2::default(); outer_points],
            holes: Vec::new(),
            cavities: Vec::new(),
            gaskets: Vec::new(),
            mounts: Vec::new(),
        }],
    }
}

#[test]
fn body_cost_matches_lowered_tray_and_counts_additional_ops() {
    let rectangle = |min, max| {
        [(min, min), (max, min), (max, max), (min, max)]
            .map(|(x, y)| Vec2 { x, y })
            .to_vec()
    };
    let outer = rectangle(0., 30.);
    let cavity = rectangle(2., 28.);
    let at = Vec2 { x: 10., y: 10. };
    let mount = Mount {
        id: "post".into(),
        at,
        kind: MountKind::Boss,
        hole_diameter: 2.,
        boss_diameter: Some(6.),
        height: Some(2.),
    };
    let mut legacy = synthetic_body("bottom", BodyRole::BottomCase, 0);
    legacy.body.wall_height = Some(6.);
    legacy.body.mounts = Some(vec![mount.clone()]);
    legacy.regions[0].outer = outer.clone();
    legacy.regions[0].cavities.push(cavity.clone());
    legacy.regions[0].mounts.push(mount);

    let mut exact = legacy.clone();
    exact.body.mounts = None;
    exact.regions[0].mounts.clear();
    exact.regions[0].cavities.clear();
    exact.body.ops = vec![
        BodyOp::Extrude {
            id: "stock".into(),
            outer: ExactRing::from_polygon(&outer),
            holes: vec![],
            z_min: 0.,
            z_max: 8.,
            semantic: None,
        },
        BodyOp::SubtractPrism {
            id: "cavity:0".into(),
            ring: ExactRing::from_polygon(&cavity),
            z_min: 2.,
            z_max: 8.,
            semantic: None,
        },
        BodyOp::UnionCylinder {
            id: "boss:post".into(),
            at,
            radius: 3.,
            z_min: 2.,
            z_max: 4.,
            semantic: None,
        },
        BodyOp::SubtractCylinder {
            id: "hole:post".into(),
            at,
            radius: 1.,
            z_min: 0.,
            z_max: 8.,
            semantic: None,
        },
    ];
    let cost = estimate_body_cost_ms(&legacy);
    assert!(cost > BASE_BODY_IPC_MS);
    assert_eq!(estimate_body_cost_ms(&exact), cost);
    exact.regions.clear();
    assert_eq!(estimate_body_cost_ms(&exact), cost);
    exact.body.ops.push(BodyOp::ClipPlane {
        id: "clip".into(),
        origin: Vec3 {
            x: 0.,
            y: 0.,
            z: 7.,
        },
        normal: Vec3 {
            x: 0.,
            y: 0.,
            z: 1.,
        },
        semantic: None,
    });
    assert!(estimate_body_cost_ms(&exact) > cost);
}

#[test]
fn plan_preview_batches_balances_11_body_gasket_assembly_across_ready_slots() {
    let bodies = vec![
        synthetic_body("bottom", BodyRole::BottomCase, 320),
        synthetic_body("top-case", BodyRole::TopCase, 280),
        synthetic_body("plate", BodyRole::Plate, 240),
        synthetic_body("plate-foam", BodyRole::Foam, 160),
        synthetic_body("bottom-foam", BodyRole::Foam, 120),
        synthetic_body("gasket-0", BodyRole::GasketElement, 40),
        synthetic_body("gasket-1", BodyRole::GasketElement, 40),
        synthetic_body("gasket-2", BodyRole::GasketElement, 40),
        synthetic_body("gasket-3", BodyRole::GasketElement, 40),
        synthetic_body("gasket-4", BodyRole::GasketElement, 40),
        synthetic_body("gasket-5", BodyRole::GasketElement, 40),
    ];
    let refs = bodies.iter().collect::<Vec<_>>();
    let slots = [
        WorkerSlotState::Ready,
        WorkerSlotState::Ready,
        WorkerSlotState::Ready,
    ];
    let planned = plan_preview_batches(&refs, &slots, 50.0);
    assert_eq!(planned.len(), 3);

    // Every body is assigned exactly once.
    let mut assigned = planned.iter().flatten().copied().collect::<Vec<_>>();
    assigned.sort_unstable();
    assert_eq!(assigned, (0..bodies.len()).collect::<Vec<_>>());

    // Loads are well balanced across all 3 ready slots.
    let slot_loads = planned
        .iter()
        .map(|indices| {
            indices
                .iter()
                .map(|&idx| estimate_body_cost_ms(&bodies[idx]))
                .sum::<f64>()
        })
        .collect::<Vec<_>>();
    let min_load = slot_loads.iter().copied().fold(f64::INFINITY, f64::min);
    let max_load = slot_loads.iter().copied().fold(0.0_f64, f64::max);
    assert!(min_load > 0.0, "all ready slots should receive work");
    assert!(
        max_load - min_load <= 3.0,
        "expected balanced loads across 3 ready slots, got {slot_loads:?}"
    );
}

#[test]
fn stress_plate_and_foam_use_warm_slots_at_200_and_625_keys() {
    for cutouts in [200, 625] {
        let mut bodies = vec![
            synthetic_body("bottom", BodyRole::BottomCase, 320),
            synthetic_body("top-case", BodyRole::TopCase, 280),
        ];
        for (id, role) in [
            ("plate", BodyRole::Plate),
            ("plate-foam", BodyRole::Foam),
            ("bottom-foam", BodyRole::Foam),
        ] {
            let mut body = synthetic_body(id, role, 40);
            body.regions[0].holes = vec![vec![Vec2::default(); 4]; cutouts];
            bodies.push(body);
        }
        bodies.extend(
            (0..7).map(|i| synthetic_body(&format!("gasket-{i}"), BodyRole::GasketElement, 40)),
        );
        let refs = bodies.iter().collect::<Vec<_>>();
        let all_indices = (0..bodies.len()).collect::<Vec<_>>();
        let startup_ms = super::super::worker_pool::DEFAULT_CAD_WORKER_STARTUP_MS;
        for warm in [WorkerSlotState::Ready, WorkerSlotState::Warming] {
            let slots = [warm, WorkerSlotState::Cold, WorkerSlotState::Cold];
            let [mut occupied, cold1, cold2]: [Vec<usize>; 3] =
                plan_preview_batches(&refs, &slots, startup_ms)
                    .try_into()
                    .unwrap();
            occupied.sort_unstable();
            assert_eq!(occupied, all_indices, "{cutouts} keys, {warm:?}");
            assert!(cold1.is_empty() && cold2.is_empty());
        }
        let [mut primary, helper]: [Vec<usize>; 2] = plan_preview_batches(
            &refs,
            &[WorkerSlotState::Ready, WorkerSlotState::Warming],
            startup_ms,
        )
        .try_into()
        .unwrap();
        primary.sort_unstable();
        assert_eq!(primary, all_indices, "{cutouts} keys with helper booting");
        assert!(helper.is_empty());

        let ready = plan_preview_batches(&refs, &[WorkerSlotState::Ready; 3], startup_ms);
        assert!(ready.iter().all(|batch| !batch.is_empty()));
        let mut assigned = ready.into_iter().flatten().collect::<Vec<_>>();
        assigned.sort_unstable();
        assert_eq!(assigned, all_indices);
    }
}

#[test]
fn split_42_sized_preview_uses_only_ready_workers() {
    let mut bodies = vec![
        synthetic_body("bottom", BodyRole::BottomCase, 320),
        synthetic_body("top", BodyRole::TopCase, 280),
        synthetic_body("plate", BodyRole::Plate, 240),
        synthetic_body("plate-foam", BodyRole::Foam, 160),
        synthetic_body("bottom-foam", BodyRole::Foam, 120),
    ];
    bodies.extend(
        (0..16).map(|i| synthetic_body(&format!("gasket-{i}"), BodyRole::GasketElement, 40)),
    );
    let refs = bodies.iter().collect::<Vec<_>>();
    let all_indices = (0..bodies.len()).collect::<Vec<_>>();
    let startup_ms = super::super::worker_pool::DEFAULT_CAD_WORKER_STARTUP_MS;
    for helper in [
        WorkerSlotState::Cold,
        WorkerSlotState::Warming,
        WorkerSlotState::Ready,
    ] {
        let batches = plan_preview_batches(
            &refs,
            &[WorkerSlotState::Ready, helper, WorkerSlotState::Cold],
            startup_ms,
        );
        let mut assigned = batches.iter().flatten().copied().collect::<Vec<_>>();
        assigned.sort_unstable();
        assert_eq!(assigned, all_indices, "{helper:?}");
        assert!(batches[2].is_empty(), "{helper:?}");
        if helper == WorkerSlotState::Ready {
            assert!(batches[..2].iter().all(|batch| !batch.is_empty()));
            assert!(batches[0].len().abs_diff(batches[1].len()) <= 2);
        } else {
            assert!(batches[1].is_empty(), "{helper:?}");
        }
    }
}

#[test]
fn plan_preview_batches_spills_only_work_above_twice_measured_startup() {
    let startup_ms = 350.0;
    let slots = [
        WorkerSlotState::Ready,
        WorkerSlotState::Cold,
        WorkerSlotState::Cold,
    ];
    let body = synthetic_body("complex", BodyRole::BottomCase, 60_000);
    let medium = [&body; 7];
    let heavy = [&body; 10];
    let medium_plan = plan_preview_batches(&medium, &slots, startup_ms);
    assert_eq!(medium_plan[0].len(), medium.len());
    assert!(medium_plan[1].is_empty() && medium_plan[2].is_empty());
    let heavy_plan = plan_preview_batches(&heavy, &slots, startup_ms);
    assert!(heavy_plan.iter().all(|batch| !batch.is_empty()));
}

#[test]
fn plan_preview_batches_uses_role_affinity_tiebreak_on_equal_load() {
    let bodies = [
        synthetic_body("bottom", BodyRole::BottomCase, 50),
        synthetic_body("top-case", BodyRole::TopCase, 50),
        synthetic_body("plate", BodyRole::Plate, 50),
    ];
    let refs = bodies.iter().collect::<Vec<_>>();
    let slots = [
        WorkerSlotState::Ready,
        WorkerSlotState::Ready,
        WorkerSlotState::Ready,
    ];
    let planned = plan_preview_batches(&refs, &slots, 50.0);
    assert_eq!(planned[0], vec![0]); // BottomCase -> slot 0
    assert_eq!(planned[1], vec![1]); // TopCase -> slot 1
    assert_eq!(planned[2], vec![2]); // Plate -> slot 2
}

#[test]
fn case_preview_slot_states_reports_ready_warming_and_cold() {
    let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
    runtime.open_project(case_document("slot-states")).unwrap();
    let scope = runtime.scope().unwrap();
    let ready = Rc::new(CadWorker::mock(|_| unreachable!()));
    let warming = Rc::new(CadWorker::mock_unready(|_| unreachable!()));
    let closed = Rc::new(CadWorker::mock(|_| unreachable!()));
    closed.close();
    runtime
        .workers
        .inject_case_pool(&scope, vec![ready, warming, closed]);
    assert_eq!(
        runtime.workers.case_preview_slot_states(&scope),
        vec![
            WorkerSlotState::Ready,
            WorkerSlotState::Warming,
            WorkerSlotState::Cold,
        ]
    );
}

#[test]
fn generate_preview_batches_populates_matching_body_digests() {
    let runtime = crate::runtime::test_hooks::new_runtime().unwrap();
    runtime.open_project(case_document("body-digests")).unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.accepted_snapshot().unwrap();
    let mut capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
    let template = capture.prepared.bodies[0].clone();
    capture.prepared.bodies = ["case-bottom", "plate", "top-case"]
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let mut ir = template.clone();
            ir.body.id = id.into();
            ir.body.name = id.into();
            ir.body.thickness += i as f64;
            ir
        })
        .collect();

    let observed = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
    let observed_ref = observed.clone();
    let worker = Rc::new(CadWorker::mock(move |request| {
        let prepared = request.prepared.as_ref().unwrap();
        assert_eq!(request.body_digests.len(), prepared.bodies.len());
        for (body, digest) in prepared.bodies.iter().zip(&request.body_digests) {
            assert_eq!(
                Some(digest.as_str()),
                boardstudio_web_host::cad_jobs::body_geometry_digest(body).as_deref()
            );
            observed_ref
                .borrow_mut()
                .push((body.body.id.clone(), digest.clone()));
        }
        Ok(CadReply {
            request_id: request.request_id.clone(),
            job_id: request.job_id.clone(),
            identity: request.identity.clone(),
            operation: request.operation,
            outcome: CadReplyOutcome::Completed,
            result: Some(CadResult {
                revision: request.identity.revision,
                bodies: prepared
                    .bodies
                    .iter()
                    .map(|body| CadBodyMesh {
                        id: body.body.id.clone(),
                        name: body.body.name.clone(),
                        positions: Rc::from([0.0_f32; 9]),
                        normals: Rc::from([0.0_f32, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
                        edge_starts: None,
                        edge_ends: None,
                    })
                    .collect(),
                ..CadResult::default()
            }),
            error: None,
            timings: None,
        })
    }));
    runtime.workers.inject_case_worker(&scope, worker);

    let result = block_on(runtime.generate_preview_batches(
        &scope,
        "digests-job",
        &capture.identity,
        &capture.prepared,
        &|| Ok(()),
    ))
    .unwrap();
    assert_eq!(result.bodies.len(), 3);
    assert_eq!(observed.borrow().len(), 3);
}
