use super::cache::{CLOSURE_PROPOSALS, CasePreparation, RESOLVED_MECHANICAL_CACHE};
use super::prepare::{preparation_inputs, prepared_case_cached};
use super::*;
use crate::test_support::TestDoc;
use boardstudio_application::{SessionEpoch, SnapshotToken};
use std::collections::BTreeSet;
use std::sync::Arc;

pub(super) fn scope(board_id: &str, instance_id: Option<&str>) -> Scope {
    Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: board_id.into(),
        instance_id: instance_id.map(str::to_owned),
    }
}

fn doc_with_reference(id: &str, sha256: &str, pose: Pose2, elevation: f64) -> ProjectDoc {
    TestDoc::new(id)
        .board("board", &[])
        .with(|document| {
            document.assets.push(
                serde_json::from_value(serde_json::json!({
                    "id": "raw", "name": "routed.kicad_pcb", "mediaType": "application/vnd.kicad.pcb",
                    "sha256": sha256
                }))
                .unwrap(),
            );
            document.board_references.push(BoardReference {
                id: "reference".into(),
                board_id: "board".into(),
                asset_id: "raw".into(),
                enabled: true,
                pose,
                elevation,
                model_assets: Default::default(),
            });
        })
        .build()
}

/// An opened one-board document plus an enabled PCB reference whose asset hash is `sha256`.
pub(super) fn snapshot_with_reference(sha256: &str, pose_x: f64) -> (AcceptedSnapshot, Scope) {
    let mut document = doc_with_reference(
        "doc",
        sha256,
        Pose2 {
            at: Vec2 { x: pose_x, y: 0. },
            rotation: 0.,
        },
        0.,
    );
    document.name = "Fixture".into();
    let opened = CoreEngine::new().open(document).expect("fixture opens");
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    };
    (snapshot, scope("board", None))
}

pub(super) fn flipped_hardware() -> HardwareConfiguration {
    serde_json::from_value(serde_json::json!({
        "instances": [{
            "id":"right", "name":"Right", "boardId":"board",
            "half":"right", "role":"central", "flipped":true
        }]
    }))
    .unwrap()
}

#[test]
fn pcb_source_capture_keeps_original_reference_and_composes_physical_reflection_once() {
    let mut document = doc_with_reference(
        "source-doc",
        &"0".repeat(64),
        Pose2 {
            at: Vec2 { x: 100., y: 200. },
            rotation: 90.,
        },
        3.,
    );
    document.name = "PCB source".into();
    document.hardware = Some(flipped_hardware());
    let opened = CoreEngine::new()
        .open(document)
        .expect("source fixture must open");
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(opened.document),
        scene: Arc::new(opened.scene),
    };
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "source-doc".into(),
        board_id: "board".into(),
        instance_id: Some("right".into()),
    };
    let before = snapshot.document.clone();
    let captured = captured_pcb_source(&snapshot, &scope).unwrap().unwrap();
    assert!(captured.flipped);
    assert_eq!(
        captured.placement,
        Pose2 {
            at: Vec2 { x: -100., y: 200. },
            rotation: -90.
        }
    );
    assert_eq!(captured.reference.pose.at.x, 100.);
    assert_eq!(captured.reference.elevation, 3.);
    assert_eq!(captured.asset.id, "raw");
    assert_eq!(
        snapshot.document, before,
        "capture must not disable or mutate the source"
    );

    let mut invalid = snapshot.clone();
    std::sync::Arc::make_mut(&mut invalid.document)
        .board_references
        .push(BoardReference {
            id: "second-reference".into(),
            ..captured.reference.clone()
        });
    assert!(matches!(
        captured_pcb_source(&invalid, &scope),
        Err(CadJobError::Blocked(_))
    ));
    let mut invalid = snapshot.clone();
    std::sync::Arc::make_mut(&mut invalid.document)
        .assets
        .clear();
    assert!(matches!(
        captured_pcb_source(&invalid, &scope),
        Err(CadJobError::Blocked(_))
    ));
    let mut invalid = snapshot.clone();
    std::sync::Arc::make_mut(&mut invalid.scene).revision += 1;
    assert!(matches!(
        captured_pcb_source(&invalid, &scope),
        Err(CadJobError::Stale(_))
    ));
    let mut authored = snapshot;
    std::sync::Arc::make_mut(&mut authored.document)
        .board_references
        .clear();
    assert!(captured_pcb_source(&authored, &scope).unwrap().is_none());
}

pub(super) fn cache_fixture() -> (AcceptedSnapshot, Scope) {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    document.boards.push(
        serde_json::from_value(serde_json::json!({
            "id": "board", "name": "Board", "outlineIds": [], "partIds": ["switch"],
            "netIds": [], "thickness": 1.6, "traces": [], "vias": []
        }))
        .unwrap(),
    );
    document.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch-def", "name": "Switch", "kind": "switch", "pads": [],
            "courtyard": [
                {"x": -8., "y": -8.}, {"x": 8., "y": -8.},
                {"x": 8., "y": 8.}, {"x": -8., "y": 8.}
            ],
        }))
        .unwrap(),
    );
    document.parts.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch", "definitionId": "switch-def", "reference": "SW1",
            "side": "front", "pose": {"at": {"x": 25., "y": 30.}, "rotation": 0.},
        }))
        .unwrap(),
    );
    let opened = CoreEngine::new()
        .open(document)
        .expect("live fixture must open");
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: std::sync::Arc::new(opened.document),
        scene: std::sync::Arc::new(opened.scene),
    };
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "board".into(),
        instance_id: None,
    };
    (snapshot, scope)
}

fn identity_miss_variants(snapshot: &AcceptedSnapshot) -> [AcceptedSnapshot; 3] {
    let mut other_token = snapshot.clone();
    other_token.token = SnapshotToken(2);
    let mut other_revision = snapshot.clone();
    Arc::make_mut(&mut other_revision.document).revision += 1;
    Arc::make_mut(&mut other_revision.scene).revision += 1;
    let mut other_doc = snapshot.clone();
    other_doc.document = Arc::new((*snapshot.document).clone());
    [other_token, other_revision, other_doc]
}

#[test]
fn live_clearance_snapshot_hits_only_the_exact_accepted_identity() {
    let (snapshot, scope) = cache_fixture();
    let first = live_clearance_snapshot_cached(&snapshot, &scope).unwrap();
    let again = live_clearance_snapshot_cached(&snapshot, &scope).unwrap();
    assert!(Rc::ptr_eq(&first, &again), "same identity reuses the build");

    for variant in identity_miss_variants(&snapshot) {
        assert!(!Rc::ptr_eq(
            &first,
            &live_clearance_snapshot_cached(&variant, &scope).unwrap()
        ));
    }

    let same_location = Scope {
        scope_epoch: 1,
        ..scope.clone()
    };
    assert!(
        Rc::ptr_eq(
            &first,
            &live_clearance_snapshot_cached(&snapshot, &same_location).unwrap()
        ),
        "same-location tab switch retains the warm build"
    );

    let new_epoch = Scope {
        session_epoch: SessionEpoch(2),
        ..scope.clone()
    };
    assert!(
        matches!(
            live_clearance_snapshot_cached(&snapshot, &new_epoch),
            Err(CadJobError::Stale(_))
        ),
        "project change evicts the warm build"
    );

    let stale = Scope {
        document_id: "other".into(),
        ..scope
    };
    assert!(matches!(
        live_clearance_snapshot_cached(&snapshot, &stale),
        Err(CadJobError::Stale(_))
    ));
}

#[test]
fn effective_inputs_and_resolved_peek_follow_the_accepted_identity() {
    let (snapshot, scope) = cache_fixture();
    assert!(try_resolved_mechanical_cached(&snapshot, &scope).is_none());
    let inputs = effective_inputs_cached(&snapshot, &scope).unwrap();
    assert!(Rc::ptr_eq(
        &inputs,
        &effective_inputs_cached(&snapshot, &scope).unwrap()
    ));
    assert!(try_resolved_mechanical_cached(&snapshot, &scope).is_none());

    let (assembly, configuration) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
    let (peeked, peeked_configuration) = try_resolved_mechanical_cached(&snapshot, &scope).unwrap();
    assert!(Rc::ptr_eq(&assembly, &peeked));
    assert_eq!(configuration, peeked_configuration);

    let new_scope = Scope {
        scope_epoch: 1,
        ..scope.clone()
    };
    for variant in identity_miss_variants(&snapshot) {
        assert!(try_resolved_mechanical_cached(&variant, &scope).is_none());
        assert!(!Rc::ptr_eq(
            &inputs,
            &effective_inputs_cached(&variant, &scope).unwrap()
        ));
    }
    // Same-location scope bumps retain the warm resolution; only a new
    // project (session epoch) evicts.
    let (retained, _) = try_resolved_mechanical_cached(&snapshot, &new_scope)
        .expect("same-location tab switch retains the warm resolution");
    assert!(Rc::ptr_eq(&assembly, &retained));
    assert!(Rc::ptr_eq(
        &inputs,
        &effective_inputs_cached(&snapshot, &new_scope).unwrap()
    ));
    let new_epoch = Scope {
        session_epoch: SessionEpoch(2),
        ..scope.clone()
    };
    assert!(try_resolved_mechanical_cached(&snapshot, &new_epoch).is_none());
    let mut stale = snapshot.clone();
    Arc::make_mut(&mut stale.scene).revision += 1;
    assert!(matches!(
        effective_inputs_cached(&stale, &scope),
        Err(CadJobError::Stale(_))
    ));
    assert!(try_resolved_mechanical_cached(&stale, &scope).is_none());
    let stale_scope = Scope {
        document_id: "other".into(),
        ..scope
    };
    assert!(matches!(
        preparation_inputs(&snapshot, &stale_scope),
        Err(CadJobError::Stale(_))
    ));
}

#[test]
fn prepared_case_cache_reuses_exact_identity_and_isolates_pcb_reference() {
    let (snapshot, scope) = cache_fixture();
    let (assembly, _) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
    let resolved = RESOLVED_MECHANICAL_CACHE.with(|cache| {
        let cache = cache.borrow();
        let entry = cache
            .iter()
            .find(|entry| entry.identity.matches(&snapshot, &scope))
            .unwrap();
        let CasePreparation::Resolved(prepared) = &entry.preparation else {
            panic!("expected the resolver's preparation");
        };
        prepared.clone()
    });
    // Subset exports still miss until a full request passes admission.
    let keep = BTreeSet::from(["plate"]);
    assert!(prepared_case_bodies_cached(&snapshot, &scope, &keep).is_none());

    // The same revision and snapshot key cannot admit a different assembly.
    let mut foreign = (*assembly).clone();
    foreign.case.bodies[0].body.id = "foreign-body".into();
    let uncached = prepared_case_cached(&snapshot, &scope, &foreign).unwrap();
    assert_eq!(uncached.bodies[0].body.id, "foreign-body");
    assert!(prepared_case_bodies_cached(&snapshot, &scope, &keep).is_none());

    let mut stale = snapshot.clone();
    Arc::make_mut(&mut stale.scene).revision += 1;
    assert!(matches!(
        prepare_captured_case(&stale, &scope, false),
        Err(CadJobError::Stale(_))
    ));

    let capture = prepare_captured_case(&snapshot, &scope, false).unwrap();
    let requested = requested_preparation(&snapshot, &scope).upgrade().unwrap();
    let first = prepared_case_cached(&snapshot, &scope, &assembly).unwrap();
    assert!(Rc::ptr_eq(&requested, &resolved));
    assert!(Rc::ptr_eq(&first, &requested));
    assert_eq!(
        prepared_case_cached(&snapshot, &scope, &foreign)
            .unwrap()
            .bodies[0]
            .body
            .id,
        "foreign-body"
    );
    let reference = CoreEngine::prepare_case(&assembly.case).unwrap();
    assert_eq!(wire(&capture.prepared), wire(&reference));
    let inputs = captured_case_inputs_cached(&snapshot, &scope).unwrap();
    let (effective, scene) = inputs.as_ref();
    let before = CoreEngine::resolve_mechanical(effective, &scene.board_contours[0].contours);
    assert_eq!(wire(&capture.mechanical_assembly.unwrap()), wire(&before));

    let mut subset = assembly.case.clone();
    subset
        .bodies
        .retain(|entry| keep.contains(entry.body.id.as_str()));
    assert_eq!(
        wire(&prepared_case_bodies_cached(&snapshot, &scope, &keep).unwrap()),
        wire(&CoreEngine::prepare_case(&subset).unwrap()),
    );

    let with_pcb = prepare_captured_case(&snapshot, &scope, true).unwrap();
    assert_eq!(with_pcb.prepared.bodies.len(), first.bodies.len() + 1);
    assert_eq!(
        with_pcb.prepared.bodies.last().unwrap().body.id,
        "pcb-reference"
    );
    assert_eq!(
        wire(&with_pcb.prepared.bodies[..first.bodies.len()]),
        wire(&first.bodies)
    );
    let reference_only = CoreEngine::prepare_case(&CaseAssemblyIR {
        revision: snapshot.document.revision,
        bodies: vec![assembly.pcb_reference.clone().unwrap()],
    })
    .unwrap();
    assert_eq!(
        wire(&with_pcb.prepared.bodies[first.bodies.len()..]),
        wire(&reference_only.bodies)
    );
    assert!(Rc::ptr_eq(
        &first,
        &prepared_case_cached(&snapshot, &scope, &assembly).unwrap()
    ));

    let mut other_token = snapshot.clone();
    other_token.token = SnapshotToken(2);
    assert!(prepared_case_bodies_cached(&other_token, &scope, &keep).is_none());
    assert!(!Rc::ptr_eq(
        &first,
        &prepared_case_cached(&other_token, &scope, &assembly).unwrap()
    ));
    let (other_assembly, _) = resolved_mechanical_cached(&other_token, &scope).unwrap();
    assert!(!Rc::ptr_eq(
        &first,
        &prepared_case_cached(&other_token, &scope, &other_assembly).unwrap()
    ));

    let mut other_doc = snapshot.clone();
    other_doc.document = std::sync::Arc::new((*snapshot.document).clone());
    let (doc_assembly, _) = resolved_mechanical_cached(&other_doc, &scope).unwrap();
    assert!(!Rc::ptr_eq(
        &first,
        &prepared_case_cached(&other_doc, &scope, &doc_assembly).unwrap()
    ));
}

#[test]
fn closure_proposals_follow_accepted_project_lifetime() {
    clear_captured_case_caches();
    let (mut snapshot, mut scope) = cache_fixture();
    let resolve = |snapshot: &AcceptedSnapshot, scope: &Scope| {
        let (assembly, _) = resolved_mechanical_cached(snapshot, scope).unwrap();
        CLOSURE_PROPOSALS.with(|cache| {
            let cache = cache.borrow();
            let owner = cache.as_ref().unwrap();
            assert_eq!(owner.document_id, scope.document_id);
            assert_eq!(owner.session_epoch, scope.session_epoch);
        });
        assembly
    };
    let before = resolve(&snapshot, &scope);
    snapshot.session_epoch.0 += 1;
    scope.session_epoch = snapshot.session_epoch;
    let reopened = resolve(&snapshot, &scope);
    assert_eq!(wire(&*before), wire(&*reopened));

    Arc::make_mut(&mut snapshot.document).id = "other-project".into();
    scope.document_id = snapshot.document.id.clone();
    let other = resolve(&snapshot, &scope);
    assert_eq!(wire(&*reopened), wire(&*other));

    clear_captured_case_caches();
    CLOSURE_PROPOSALS.with(|cache| assert!(cache.borrow().is_none()));
}

#[test]
fn carried_preparation_follows_physical_scope_and_cache_eviction() {
    let (mut snapshot, board_scope) = cache_fixture();
    Arc::make_mut(&mut snapshot.document).hardware = Some(flipped_hardware());
    let instance_scope = Scope {
        instance_id: Some("right".into()),
        scope_epoch: 1,
        ..board_scope.clone()
    };
    let (board, _) = resolved_mechanical_cached(&snapshot, &board_scope).unwrap();
    let (instance, _) = resolved_mechanical_cached(&snapshot, &instance_scope).unwrap();
    assert!(!Rc::ptr_eq(&board, &instance));
    let flipped = prepare_captured_case(&snapshot, &instance_scope, false).unwrap();
    let instance_prepared = requested_preparation(&snapshot, &instance_scope);
    assert_eq!(flipped.identity.instance_id.as_deref(), Some("right"));
    assert_eq!(
        wire(&flipped.prepared),
        wire(&CoreEngine::prepare_case(&instance.case).unwrap())
    );
    assert_ne!(
        wire(&flipped.prepared),
        wire(&CoreEngine::prepare_case(&board.case).unwrap())
    );

    let return_scope = Scope {
        scope_epoch: 2,
        ..board_scope.clone()
    };
    assert!(
        prepared_case_bodies_cached(&snapshot, &return_scope, &BTreeSet::from(["plate"])).is_none()
    );
    prepare_captured_case(&snapshot, &return_scope, false).unwrap();
    let board_prepared = requested_preparation(&snapshot, &return_scope);
    assert!(!std::rc::Weak::ptr_eq(&board_prepared, &instance_prepared));

    // Keep the accepted document and both assemblies alive. The oldest
    // cached preparation must still be released when the entry is evicted.
    for token in 2..=4 {
        let mut another = snapshot.clone();
        another.token = SnapshotToken(token);
        resolved_mechanical_cached(&another, &board_scope).unwrap();
    }
    assert!(board_prepared.upgrade().is_none());
    assert!(instance_prepared.upgrade().is_some());
    clear_captured_case_caches();
    assert!(instance_prepared.upgrade().is_none());
}

fn requested_preparation(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> std::rc::Weak<PreparedCaseAssemblyIR> {
    RESOLVED_MECHANICAL_CACHE.with(|cache| {
        let cache = cache.borrow();
        let entry = cache
            .iter()
            .find(|entry| entry.identity.matches(snapshot, scope))
            .unwrap();
        let CasePreparation::Requested(Ok(prepared)) = &entry.preparation else {
            panic!("expected requested preparation");
        };
        Rc::downgrade(prepared)
    })
}

pub(super) fn wire(value: &(impl serde::Serialize + ?Sized)) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
