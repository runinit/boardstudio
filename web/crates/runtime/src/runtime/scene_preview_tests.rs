use super::Rc;
use crate::test_support::block_on;
use crate::test_support::{
    in_process_support::board_document, new_native_runtime,
    project_name_test_support::open_document,
};
use boardstudio_application::Resolution;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
};
use boardstudio_model::model::{
    EditOperation, HardwareConfiguration, HardwareTopology, Operation, OutlineFeature,
    PhysicalBoardInstance, Vec2,
};

#[test]
fn authored_layout_and_case_share_a_preview_for_the_same_pcb_inputs() {
    let runtime = new_native_runtime();
    let mut doc = board_document();
    doc.boards[0].outline_ids.push("edge".into());
    doc.outline.push(OutlineFeature::Rect {
        id: "edge".into(),
        center: Vec2 { x: 8., y: 5. },
        size: Vec2 { x: 12., y: 6. },
        radius: 0.,
        rotation: None,
        anchor_part_id: None,
        operation: Operation::Add,
    });
    let board_id = doc.boards[0].id.clone();
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        instances: [("left", "central", false), ("right", "peripheral", true)]
            .into_iter()
            .map(|(half, role, flipped)| PhysicalBoardInstance {
                id: half.into(),
                name: half.into(),
                board_id: board_id.clone(),
                half: half.into(),
                role: role.into(),
                flipped,
                controller_part_id: None,
                mechanical: None,
                mechanical_disabled: false,
                construction_ownership: Default::default(),
                mechanical_identity_reservation: None,
            })
            .collect(),
        ..Default::default()
    });
    block_on(open_document(&runtime, doc));
    // Prepare Layout at board scope (`instance_id: None`), then switch to
    // the unflipped `left` physical instance: `last_pcb_preview` must
    // survive the intra-project scope switch and be reused by Case.
    let layout_scope = runtime.scope().unwrap();
    let accepted = runtime.accepted_snapshot().unwrap();
    let revision = accepted.document.revision;
    block_on(runtime.prepare_layout_preview(layout_scope, accepted.token, revision)).unwrap();
    let cache = &runtime.previews.last_pcb_preview;
    let (layout_key, layout_pcb) = cache.borrow().clone().unwrap();
    runtime
        .navigate(board_id.clone(), Some("left".into()))
        .unwrap();
    assert_eq!(cache.borrow().as_ref().unwrap().0, layout_key);
    let scope = runtime.scope().unwrap();
    block_on(runtime.prepare_native_case_preview(scope.clone(), accepted.token, revision)).unwrap();
    assert_eq!(cache.borrow().as_ref().unwrap().0, layout_key);
    let initial = runtime.native_case_preview().unwrap();
    assert_eq!(initial.pcb.preview(), &layout_pcb);
    let key = runtime.native_case_preview_key().unwrap();
    runtime.set_native_model_delivery_test(&initial, Default::default());

    let mechanical = runtime
        .commit_with("Change wall thickness", |_| {
            Resolution::submit(
                vec![],
                EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Instance {
                            instance_id: "left".into(),
                        },
                        change: MechanicalChange::SetDimension {
                            field: MechanicalDimension::WallThickness,
                            value: 3.5,
                        },
                        mounting_hole: None,
                    }),
                },
            )
        })
        .unwrap();
    assert_ne!(mechanical.token, accepted.token);
    assert_eq!(runtime.native_case_preview_key().as_ref(), Some(&key));
    assert!(Rc::ptr_eq(
        &runtime.native_case_preview().unwrap(),
        &initial
    ));
    assert!(runtime.native_model_delivery(&initial).is_some());
    assert_eq!(cache.borrow().as_ref().unwrap().1.revision, revision);

    // Returning to Case keeps the published preview and its delivered models.
    runtime.cancel_pending_native_case_preview();
    block_on(runtime.prepare_native_case_preview_for_key(key)).unwrap();
    assert!(Rc::ptr_eq(
        &runtime.native_case_preview().unwrap(),
        &initial
    ));

    let revised = runtime
        .commit_with("Rename PCB preview fixture", |_| {
            Resolution::submit(
                vec![],
                EditOperation::RenameProject {
                    name: "Revised".into(),
                },
            )
        })
        .unwrap();
    assert!(cache.borrow().is_none());
    assert!(!initial.lease.is_active());
    assert!(runtime.native_case_preview().is_none());
    assert!(runtime.native_model_delivery(&initial).is_none());
    block_on(runtime.prepare_layout_preview(scope, revised.token, revised.document.revision))
        .unwrap();
    assert_eq!(
        cache.borrow().as_ref().unwrap().1.revision,
        revised.document.revision
    );

    runtime.navigate(board_id, Some("right".into())).unwrap();
    assert!(cache.borrow().is_some());
    assert!(runtime.layout_source_generation().is_none());
    let scope = runtime.scope().unwrap();
    block_on(runtime.prepare_layout_preview(
        scope.clone(),
        revised.token,
        revised.document.revision,
    ))
    .unwrap();
    let canonical = cache.borrow().as_ref().unwrap().0;
    block_on(runtime.prepare_native_case_preview(scope, revised.token, revised.document.revision))
        .unwrap();
    assert_ne!(
        runtime
            .native_case_preview()
            .unwrap()
            .pcb
            .preview()
            .contours,
        layout_pcb.contours
    );
    assert_eq!(cache.borrow().as_ref().unwrap().0, canonical);
}

fn split_case_doc() -> (boardstudio_model::model::ProjectDoc, String) {
    let mut doc = board_document();
    doc.boards[0].outline_ids.push("edge".into());
    doc.outline.push(OutlineFeature::Rect {
        id: "edge".into(),
        center: Vec2 { x: 8., y: 5. },
        size: Vec2 { x: 12., y: 6. },
        radius: 0.,
        rotation: None,
        anchor_part_id: None,
        operation: Operation::Add,
    });
    let board_id = doc.boards[0].id.clone();
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        instances: [("left", "central", false), ("right", "peripheral", true)]
            .into_iter()
            .map(|(half, role, flipped)| PhysicalBoardInstance {
                id: half.into(),
                name: half.into(),
                board_id: board_id.clone(),
                half: half.into(),
                role: role.into(),
                flipped,
                controller_part_id: None,
                mechanical: None,
                mechanical_disabled: false,
                construction_ownership: Default::default(),
                mechanical_identity_reservation: None,
            })
            .collect(),
        ..Default::default()
    });
    (doc, board_id)
}

#[test]
fn worker_pcb_preview_caching_persists_within_same_epoch_and_short_circuits_cache_hits() {
    let runtime = new_native_runtime();
    let (doc, board_id) = split_case_doc();
    block_on(open_document(&runtime, doc));

    let accepted = runtime.accepted_snapshot().unwrap();
    let revision = accepted.document.revision;
    let left_scope = boardstudio_application::Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let key = super::pcb_preview_fingerprint(&accepted, &left_scope).unwrap();
    let sample = boardstudio_model::model::PcbPreview {
        revision,
        thickness: 1.6,
        contours: Vec::new(),
        surfaces: Vec::new(),
        holes: Vec::new(),
        models: Vec::new(),
        diagnostics: Vec::new(),
    };

    // Missing key (`share_pcb_preview = false`) or mismatched revision never caches.
    assert!(!runtime.cache_worker_pcb_preview(&accepted, None, revision, &sample));
    assert!(!runtime.cache_worker_pcb_preview(&accepted, Some(key), revision + 1, &sample));
    assert!(runtime.cached_pcb_preview(key, revision).is_none());

    // Background worker completion persists `last_pcb_preview` even across intra-project scope switches.
    runtime.navigate(board_id, Some("left".into())).unwrap();
    assert!(runtime.cache_worker_pcb_preview(&accepted, Some(key), revision, &sample));
    let hit = runtime.cached_pcb_preview(key, revision + 5).unwrap();
    assert_eq!(hit.revision, revision + 5);
    assert!(runtime.cached_pcb_preview([255; 32], revision).is_none());

    // Switching to another project epoch or closing rejects stale worker completions.
    let (doc2, _) = split_case_doc();
    runtime.open_project(doc2).unwrap();
    block_on(crate::test_support::project_name_test_support::run_pending(
        &runtime,
    ));
    assert_ne!(
        runtime.accepted_snapshot().unwrap().session_epoch,
        accepted.session_epoch
    );
    assert!(!runtime.cache_worker_pcb_preview(&accepted, Some(key), revision, &sample));

    let accepted2 = runtime.accepted_snapshot().unwrap();
    let key2 = super::pcb_preview_fingerprint(&accepted2, &runtime.scope().unwrap()).unwrap();
    runtime.close();
    block_on(crate::test_support::project_name_test_support::run_pending(
        &runtime,
    ));
    assert!(!runtime.cache_worker_pcb_preview(
        &accepted2,
        Some(key2),
        accepted2.document.revision,
        &sample
    ));
}

#[test]
fn prefetched_prebuilt_board_serves_later_case_visits_until_the_project_changes() {
    use boardstudio_web_host::renderer_host::BoardMeshes;

    let runtime = new_native_runtime();
    let (doc, board_id) = split_case_doc();
    block_on(open_document(&runtime, doc));
    let accepted = runtime.accepted_snapshot().unwrap();
    let revision = accepted.document.revision;
    let left_scope = boardstudio_application::Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let key = super::pcb_preview_fingerprint(&accepted, &left_scope).unwrap();
    let metadata = boardstudio_model::model::PcbPreview {
        revision,
        thickness: 1.6,
        contours: Vec::new(),
        surfaces: Vec::new(),
        holes: Vec::new(),
        models: Vec::new(),
        diagnostics: Vec::new(),
    };
    let board = |name: &str| Rc::new(BoardMeshes { key: name.into() });

    assert!(!runtime.cache_prebuilt_board(&accepted, key, revision + 1, &metadata, board("x")));
    assert!(runtime.cached_prebuilt_board(key, revision).is_none());

    // An idle prefetch from Layout scope survives the switch to the Case half.
    let prefetched = board("prefetched");
    assert!(runtime.cache_prebuilt_board(&accepted, key, revision, &metadata, prefetched.clone()));
    runtime.navigate(board_id, Some("left".into())).unwrap();
    let (preview, hit) = runtime.cached_prebuilt_board(key, revision + 2).unwrap();
    assert!(
        Rc::ptr_eq(&hit, &prefetched),
        "Case reads the prefetched buffer"
    );
    assert_eq!(preview.revision, revision + 2);
    assert!(runtime.cached_prebuilt_board([255; 32], revision).is_none());

    // A surfaces-only cache never stands in for the prebuilt board.
    runtime.previews.last_prebuilt_board.borrow_mut().take();
    assert!(runtime.cache_worker_pcb_preview(&accepted, Some(key), revision, &metadata));
    assert!(runtime.cached_prebuilt_board(key, revision).is_none());
    assert!(runtime.cache_prebuilt_board(&accepted, key, revision, &metadata, prefetched));

    // Another project drops the board and rejects the old project's replies.
    let (doc2, _) = split_case_doc();
    runtime.open_project(doc2).unwrap();
    block_on(crate::test_support::project_name_test_support::run_pending(
        &runtime,
    ));
    assert!(runtime.cached_prebuilt_board(key, revision).is_none());
    assert!(!runtime.cache_prebuilt_board(&accepted, key, revision, &metadata, board("late")));
}

#[test]
fn has_cached_case_prefetch_tracks_mechanical_and_shared_pcb_caches() {
    let runtime = new_native_runtime();
    let (doc, _) = split_case_doc();
    block_on(open_document(&runtime, doc));

    let accepted = runtime.accepted_snapshot().unwrap();
    let layout_scope = runtime.scope().unwrap();
    let left_scope = boardstudio_application::Scope {
        instance_id: Some("left".into()),
        ..layout_scope.clone()
    };
    let right_scope = boardstudio_application::Scope {
        instance_id: Some("right".into()),
        ..layout_scope
    };

    assert!(!runtime.has_cached_case_prefetch(&accepted, &left_scope));
    crate::captured_case::resolved_mechanical_cached(&accepted, &left_scope).unwrap();
    // Unflipped half still requires its prebuilt board before prefetch is complete.
    assert!(!runtime.has_cached_case_prefetch(&accepted, &left_scope));

    let key = super::pcb_preview_fingerprint(&accepted, &left_scope).unwrap();
    let sample = boardstudio_model::model::PcbPreview {
        revision: accepted.document.revision,
        thickness: 1.6,
        contours: Vec::new(),
        surfaces: Vec::new(),
        holes: Vec::new(),
        models: Vec::new(),
        diagnostics: Vec::new(),
    };
    // Case reads only prebuilt meshes, so a surfaces preview cached by Layout
    // must leave the idle prefetch to run.
    assert!(runtime.cache_worker_pcb_preview(
        &accepted,
        Some(key),
        accepted.document.revision,
        &sample
    ));
    assert!(!runtime.has_cached_case_prefetch(&accepted, &left_scope));
    assert!(runtime.cache_prebuilt_board(
        &accepted,
        key,
        accepted.document.revision,
        &sample,
        Rc::new(boardstudio_web_host::renderer_host::BoardMeshes { key: "left".into() }),
    ));
    assert!(runtime.has_cached_case_prefetch(&accepted, &left_scope));

    // Scope epoch bumps on the same location still hit.
    let bumped_left = boardstudio_application::Scope {
        scope_epoch: left_scope.scope_epoch + 3,
        ..left_scope.clone()
    };
    assert!(runtime.has_cached_case_prefetch(&accepted, &bumped_left));

    // The flipped half needs its own prebuilt board, not the left half's.
    assert!(!runtime.has_cached_case_prefetch(&accepted, &right_scope));
    crate::captured_case::resolved_mechanical_cached(&accepted, &right_scope).unwrap();
    assert!(!runtime.has_cached_case_prefetch(&accepted, &right_scope));
    let right_key = super::pcb_preview_fingerprint(&accepted, &right_scope).unwrap();
    assert_ne!(right_key, key);
    assert!(runtime.cache_prebuilt_board(
        &accepted,
        right_key,
        accepted.document.revision,
        &sample,
        Rc::new(boardstudio_web_host::renderer_host::BoardMeshes {
            key: "right".into()
        }),
    ));
    assert!(runtime.has_cached_case_prefetch(&accepted, &right_scope));

    // Advancing the document revision invalidates the cached prefetch check.
    let revised = runtime
        .commit_with("Advance revision", |_| {
            Resolution::submit(
                vec![],
                EditOperation::RenameProject {
                    name: "Updated".into(),
                },
            )
        })
        .unwrap();
    assert!(!runtime.has_cached_case_prefetch(&revised, &left_scope));
}
