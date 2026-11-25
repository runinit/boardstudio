use super::*;
use boardstudio_model::model::{Pose2, Side, Vec2, Vec3};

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

#[derive(Default)]
struct TestWorker {
    closed: std::cell::Cell<bool>,
}

#[test]
fn first_step_decode_creates_a_worker_without_retaining_the_cache_borrow() {
    let slot = RefCell::new(None);
    let worker = reuse_worker_slot(
        &slot,
        &1,
        |_: &TestWorker| true,
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(Rc::ptr_eq(&slot.borrow().as_ref().unwrap().1, &worker));
}

#[test]
fn changed_scope_and_closed_worker_are_replaced_but_current_worker_is_reused() {
    let old = Rc::new(TestWorker::default());
    let slot = RefCell::new(Some((1, old.clone())));
    let fresh = reuse_worker_slot(
        &slot,
        &2,
        |worker| !worker.closed.get(),
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(!Rc::ptr_eq(&old, &fresh));
    let reused = reuse_worker_slot(
        &slot,
        &2,
        |worker| !worker.closed.get(),
        || panic!("current worker must be reused"),
    )
    .unwrap();
    assert!(Rc::ptr_eq(&fresh, &reused));
    fresh.closed.set(true);
    let replacement = reuse_worker_slot(
        &slot,
        &2,
        |worker| !worker.closed.get(),
        || Ok(Rc::new(TestWorker::default())),
    )
    .unwrap();
    assert!(!Rc::ptr_eq(&fresh, &replacement));
}

#[test]
fn failed_replacement_keeps_the_existing_cached_worker() {
    let original = Rc::new(TestWorker::default());
    let slot = RefCell::new(Some((1, original.clone())));
    assert!(
        reuse_worker_slot(
            &slot,
            &2,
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
