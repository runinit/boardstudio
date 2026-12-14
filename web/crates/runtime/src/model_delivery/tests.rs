use super::*;
use boardstudio_model::model::{Pose2, Side, Vec2, Vec3};
use boardstudio_web_host::cad_jobs::{
    CadCollisionObservation, CadTrianglePairProvenance, CadTriangleProvenance,
};

struct TestLease;

impl ModelSourceLease for TestLease {
    fn is_active(&self) -> bool {
        true
    }
}

fn model(id: &str, reference: &str, path: &str) -> PcbModel {
    PcbModel {
        id: id.into(),
        reference: reference.into(),
        path: path.into(),
        pose: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        offset: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        rotation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        scale: Vec3 {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
    }
}

fn valid_arrays() -> MeshArrays {
    MeshArrays {
        positions: vec![0.0; 9],
        normals: vec![1.0; 9],
        colors: None,
        step_bounds: None,
        vendor_step: None,
    }
}

fn document_asset(id: &str, sha256: &str, filename: &str) -> ResolvedModelAsset {
    ResolvedModelAsset {
        id: id.into(),
        sha256: sha256.into(),
        filename: filename.into(),
        source: ModelAssetSource::Document,
    }
}

fn archived(id: &str, sha256: &str, filename: &str) -> AssetSelection {
    AssetSelection::Archived(document_asset(id, sha256, filename))
}

/// Ports serving `bytes` for any requested digest; every decoder yields `valid_arrays`.
fn ports(bytes: Vec<u8>) -> ModelDeliveryPorts {
    ModelDeliveryPorts {
        load_verified_bytes: Rc::new(move |asset| {
            let bytes = bytes.clone();
            Box::pin(async move { Ok(Some(VerifiedModelBytes::verify(bytes, &asset.sha256)?)) })
        }),
        decode_stl: Rc::new(|_| Box::pin(async { Ok(valid_arrays()) })),
        decode_wrl: Rc::new(|_| Box::pin(async { Ok(valid_arrays()) })),
        read_step: Rc::new(|_, _| Box::pin(async { Ok(valid_arrays()) })),
    }
}

fn live() -> Rc<dyn Fn() -> bool> {
    Rc::new(|| true)
}

#[test]
fn verified_bytes_reject_wrong_digest_bounds_and_uppercase_expected_digest() {
    let bytes = b"model".to_vec();
    let digest = sha256_hex(&bytes);
    let verified = VerifiedModelBytes::verify(bytes.clone(), &digest).unwrap();
    assert_eq!(verified.bytes(), bytes);
    assert_eq!(verified.sha256(), digest);
    assert!(VerifiedModelBytes::verify(bytes.clone(), "00").is_err());
    assert!(VerifiedModelBytes::verify(Vec::new(), &digest).is_err());
    assert!(
        VerifiedModelBytes::verify(bytes, &digest.to_ascii_uppercase()).is_err(),
        "an uppercase expected hash is not the stored lowercase identity"
    );
}

#[test]
fn format_selection_is_case_insensitive_and_rejects_other_extensions() {
    for (filename, format) in [
        ("BODY.STL", ModelFormat::Stl),
        ("body.WrL", ModelFormat::Wrl),
        ("model.STP", ModelFormat::Step),
    ] {
        assert_eq!(ModelFormat::from_filename(filename).unwrap(), format);
    }
    assert!(ModelFormat::from_filename("body.obj").is_err());
}

#[test]
fn mesh_validation_requires_complete_finite_matching_buffers() {
    assert!(ValidatedMesh::try_from(valid_arrays()).is_ok());
    let invalid: [fn(&mut MeshArrays); 5] = [
        |arrays| {
            arrays.positions.pop();
        },
        |arrays| {
            arrays.normals.pop();
        },
        |arrays| arrays.positions[0] = f32::NAN,
        |arrays| arrays.colors = Some(vec![0.0; 8]),
        |arrays| arrays.colors = Some(vec![f32::INFINITY; 9]),
    ];
    for (index, mutate) in invalid.into_iter().enumerate() {
        let mut arrays = valid_arrays();
        mutate(&mut arrays);
        assert!(ValidatedMesh::try_from(arrays).is_err(), "case {index}");
    }
}

#[test]
fn batch_delivery_decodes_each_sha_once_and_keeps_model_row_ids() {
    let model_decode_count = Rc::new(std::cell::Cell::new(0));
    let decode_count = model_decode_count.clone();
    let bytes = b"same-model".to_vec();
    let digest = sha256_hex(&bytes);
    let mut ports = ports(bytes);
    ports.decode_stl = Rc::new(move |_| {
        decode_count.set(decode_count.get() + 1);
        Box::pin(async { Ok(valid_arrays()) })
    });
    let assets = ["model-1", "model-2"]
        .map(|id| (id.to_owned(), archived("asset-1", &digest, "switch.stl")))
        .into();
    let models = [
        model("model-1", "SW1", "switch.stl"),
        model("model-2", "SW2", "switch.stl"),
    ];
    let adapter = ModelDeliveryAdapter::default();

    let lease: Rc<dyn ModelSourceLease> = Rc::new(TestLease);
    let owner = ModelOwnerIdentity::capture(SnapshotToken(1), lease.clone());
    assert!(owner.is_current(SnapshotToken(1)) && !owner.is_current(SnapshotToken(2)));
    let rows = block_on(adapter.deliver_models(&models, &assets, &ports, &owner, live()))
        .expect("current model batch completes");

    assert_eq!(model_decode_count.get(), 1);
    assert_eq!(
        rows.delivered
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["model-1", "model-2"]
    );
    assert!(rows.pending.is_empty());
    assert!(rows.failures.is_empty());

    let cached = block_on(adapter.deliver_models(&models, &assets, &ports, &owner, live()))
        .expect("new batch reuses verified mesh");
    assert_eq!(model_decode_count.get(), 1);
    assert!(Rc::ptr_eq(
        &rows.delivered[0].mesh,
        &cached.delivered[1].mesh
    ));
}

#[test]
fn parametric_socket_rows_deliver_synchronously_without_asset_selection() {
    use boardstudio_model::model::{McuPinPreset, encode_mcu_spec, parametric_socket_path};

    let spec = encode_mcu_spec(
        McuPinPreset::MachinedRoundPin,
        (0.0, 5.0),
        &[],
        &[Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }],
    )
    .unwrap();
    let socket = model("U1:0", "U1", &parametric_socket_path(&spec));
    let corrupt = model("U1:1", "U1", "models/parametric/bogus.stl");
    let adapter = ModelDeliveryAdapter::default();
    // No selections at all: parametric rows never consult asset mappings.
    let rows = adapter.cached_board_models(&[socket, corrupt], &BTreeMap::new());
    assert_eq!(rows.delivered.len(), 1);
    assert_eq!(rows.delivered[0].id, "U1:0");
    assert_eq!(rows.delivered[0].mesh.positions.len(), 96 * 9);
    assert_eq!(rows.failures.len(), 1);
    assert_eq!(rows.failures[0].reference, "U1");
    assert!(rows.pending.is_empty());

    let again = adapter.cached_board_models(
        &[model("U1:0", "U1", &parametric_socket_path(&spec))],
        &BTreeMap::new(),
    );
    assert!(Rc::ptr_eq(
        &rows.delivered[0].mesh,
        &again.delivered[0].mesh
    ));
}

#[test]
fn cached_board_rows_rebind_only_matching_assets_to_current_descriptors() {
    let bytes = b"original-model".to_vec();
    let digest = sha256_hex(&bytes);
    let adapter = ModelDeliveryAdapter::default();
    let lease: Rc<dyn ModelSourceLease> = Rc::new(TestLease);
    let owner = ModelOwnerIdentity::capture(SnapshotToken(1), lease.clone());
    let old = model("old", "U1", "body.stl");
    let initial = [(old.id.clone(), archived("asset", &digest, "body.stl"))].into();
    let decoded =
        block_on(adapter.deliver_models(&[old], &initial, &ports(bytes), &owner, live())).unwrap();

    let mut current = model("mirror", "U2", "body.stl");
    current.pose.at.x = -7.0;
    let replacement = model("old", "U1", "body.stl");
    let format_changed = model("different-format", "U3", "body.stl");
    let absent = model("absent", "U4", "body.stl");
    let selections = [
        (current.id.clone(), archived("alias", &digest, "body.STL")),
        (
            replacement.id.clone(),
            archived("asset", &sha256_hex(b"changed"), "body.stl"),
        ),
        (
            format_changed.id.clone(),
            archived("asset", &digest, "body.wrl"),
        ),
    ]
    .into();
    let models = [current, replacement, format_changed, absent];
    let rows = adapter.cached_board_models(&models, &selections);
    assert_eq!(rows.delivered.len(), 1);
    assert_eq!(rows.delivered[0].id, "mirror");
    assert_eq!(rows.delivered[0].matrix, None);
    assert!(Rc::ptr_eq(
        &rows.delivered[0].mesh,
        &decoded.delivered[0].mesh
    ));
    assert_eq!(rows.pending, ["old", "different-format"]);
    assert_eq!(rows.failures[0].reference, "U4");

    adapter.clear();
    let cleared = adapter.cached_board_models(&models, &selections);
    assert!(cleared.delivered.is_empty());
    assert_eq!(cleared.pending, ["mirror", "old", "different-format"]);
}

#[derive(Default)]
struct TestWorker {
    closed: std::cell::Cell<bool>,
}

fn test_scope(board_id: &str, scope_epoch: u64) -> Scope {
    Scope {
        session_epoch: boardstudio_application::SessionEpoch(1),
        scope_epoch,
        document_id: "worker-slot-test".into(),
        board_id: board_id.into(),
        instance_id: None,
    }
}

#[test]
fn first_step_decode_creates_a_worker_without_retaining_the_cache_borrow() {
    let slot = RefCell::new(None);
    let worker = reuse_scope_worker_slot(
        &slot,
        &test_scope("left", 1),
        |_: &TestWorker| true,
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(Rc::ptr_eq(&slot.borrow().as_ref().unwrap().1, &worker));
}

#[test]
fn changed_scope_and_closed_worker_are_replaced_but_current_worker_is_reused() {
    let old = Rc::new(TestWorker::default());
    let slot = RefCell::new(Some((test_scope("left", 1), old.clone())));
    let fresh = reuse_scope_worker_slot(
        &slot,
        &test_scope("right", 1),
        |worker| !worker.closed.get(),
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(!Rc::ptr_eq(&old, &fresh));
    // Same location at a newer visit epoch reuses the worker and rebinds
    // the stored scope to the current epoch.
    let reused = reuse_scope_worker_slot(
        &slot,
        &test_scope("right", 2),
        |worker| !worker.closed.get(),
        || panic!("current worker must be reused"),
    )
    .unwrap();
    assert!(Rc::ptr_eq(&fresh, &reused));
    assert_eq!(slot.borrow().as_ref().unwrap().0.scope_epoch, 2);
    fresh.closed.set(true);
    let replacement = reuse_scope_worker_slot(
        &slot,
        &test_scope("right", 2),
        |worker| !worker.closed.get(),
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(!Rc::ptr_eq(&fresh, &replacement));
}

#[test]
fn failed_replacement_keeps_the_existing_cached_worker() {
    let original = Rc::new(TestWorker::default());
    let slot = RefCell::new(Some((test_scope("left", 1), original.clone())));
    assert!(
        reuse_scope_worker_slot(
            &slot,
            &test_scope("right", 1),
            |worker| !worker.closed.get(),
            || Err("unavailable".into())
        )
        .is_err()
    );
    assert!(Rc::ptr_eq(&slot.borrow().as_ref().unwrap().1, &original));
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(output) => return output,
            std::task::Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn unanalysed_subjects() -> [CadCollisionSubject; 2] {
    [
        CadCollisionSubject::VendorModel {
            id: "left".into(),
            reference: "SW1".into(),
            row_transform_f64: IDENTITY_ROW_TRANSFORM_F64,
            vendor_step: None,
        },
        CadCollisionSubject::GeneratedCaseBody {
            id: "right".into(),
            name: "Plate".into(),
            row_transform_f64: IDENTITY_ROW_TRANSFORM_F64,
            analysis: None,
        },
    ]
}

#[test]
fn subjects_without_source_analysis_have_no_operand_mesh_or_qualification() {
    for subject in unanalysed_subjects() {
        assert!(subject.operand().is_err(), "no analysis mesh to query");
        assert!(subject.mesh().is_none());
        assert!(subject.source_qualification().is_none());
    }
}

#[test]
fn unqualified_observations_stay_unknown_and_never_claim_clear_or_violation() {
    let [left, right] = unanalysed_subjects();
    let triangle = |triangle_index| CadTriangleProvenance {
        triangle_index,
        face_occurrence_index: 0,
    };
    let observations = [
        CadCollisionObservation::Uncertain {
            reason: "mesh query gave up".into(),
            partial_intersection: false,
        },
        CadCollisionObservation::SurfaceIntersecting {
            intersection_triangles: CadTrianglePairProvenance {
                left: triangle(0),
                right: triangle(1),
            },
            contact_witness: None,
        },
    ];
    for (observation, accuracy) in observations.into_iter().zip([None, Some(0.01)]) {
        let result = assess_subject_collision_observation(
            &left,
            &right,
            0.5,
            accuracy,
            None,
            observation.clone(),
        );
        let CadCollisionAssessment::Unknown {
            reasons,
            refinement_requested,
        } = &result.assessment
        else {
            panic!("without a validated qualifier the assessment cannot be a band");
        };
        assert!(
            !reasons.is_empty(),
            "the unknown assessment explains itself"
        );
        assert_eq!(*refinement_requested, accuracy.is_some());
        assert_eq!(result.observation, Some(observation));
        assert_eq!(result.source_interval_mm, None);
        assert!(result.left_provenance.is_none() && result.right_provenance.is_none());
    }
}

#[test]
fn physical_model_transform_tracks_side_stack_and_enabled_reference_or_refuses() {
    let translation = |matrix: [f64; 16]| [matrix[12], matrix[13], matrix[14]];
    let mut placed = model("m", "SW1", "models/SW1.step");
    placed.pose.at = Vec2 { x: 5.0, y: 6.0 };
    let thickness = 1.6;
    let transform = |model: &PcbModel, reference: Option<&BoardReference>, stack| {
        physical_pcb_model_row_transform_f64(model, thickness, reference, stack)
    };

    // A front model sits on the board top; a mechanical stack re-bases Z to the board.
    assert_eq!(
        translation(transform(&placed, None, false).unwrap()),
        [5.0, 6.0, thickness]
    );
    assert_eq!(
        translation(transform(&placed, None, true).unwrap()),
        [5.0, 6.0, 0.0]
    );
    placed.side = Side::Back;
    assert_eq!(
        translation(transform(&placed, None, false).unwrap()),
        [5.0, 6.0, 0.0]
    );

    // Only an enabled board reference moves the PCB frame.
    let mut reference = BoardReference {
        id: "ref".into(),
        board_id: "board".into(),
        asset_id: "asset".into(),
        enabled: false,
        pose: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        elevation: 2.0,
        model_assets: Default::default(),
    };
    let plain = transform(&placed, None, false).unwrap();
    assert_eq!(transform(&placed, Some(&reference), false).unwrap(), plain);
    reference.enabled = true;
    assert_eq!(
        translation(transform(&placed, Some(&reference), false).unwrap())[2],
        2.0
    );

    // A non-finite or singular placement is refused instead of reaching CAD.
    placed.scale.x = f64::NAN;
    assert!(transform(&placed, None, false).is_err());
    placed.scale.x = 0.0;
    assert!(transform(&placed, None, false).is_err());
}
