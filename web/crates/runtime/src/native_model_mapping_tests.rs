use crate::native_model_mapping::{NativeModelDeliveryState, PendingDelivery};
use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
use std::cell::{Cell, RefCell};

fn owner(token: u64) -> crate::case_preview::CasePreviewOwnerIdentity {
    crate::case_preview::CasePreviewOwnerIdentity {
        scope: Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "project".into(),
            board_id: "board".into(),
            instance_id: None,
        },
        snapshot_token: SnapshotToken(token),
        projection_generation: token,
        request_token: format!("preview-{token}"),
        content_fingerprint: [0; 32],
    }
}

#[test]
fn concurrent_second_call_returns_none_without_clearing_first_pending_owner() {
    let state = RefCell::new(NativeModelDeliveryState::default());
    let first = owner(1);
    let start = || PendingDelivery::begin(&state, &first, || true, || {});
    let pending = start().unwrap();
    assert!(start().is_none());
    assert!(
        start().is_none(),
        "a rejected call must leave the first pending"
    );
    drop(pending);
    let rows = crate::model_delivery::ModelDeliveryRows {
        pending: vec!["model.step".into()],
        ..Default::default()
    };
    state.borrow_mut().published = Some((first.clone(), rows));
    drop(start().expect("cached partial rows still need delivery"));
    state.borrow_mut().published = Some((first.clone(), Default::default()));
    assert!(
        start().is_none(),
        "completed rows must not trigger another batch"
    );
    assert!(PendingDelivery::begin(&state, &owner(2), || true, || {}).is_some());
    assert!(state.borrow().published.is_none());
}

#[test]
fn stale_delivery_cannot_admit_or_retire_a_replacement() {
    let state = RefCell::new(NativeModelDeliveryState::default());
    let first = owner(1);
    let next = owner(2);
    let current = Cell::new(true);
    let admit = || PendingDelivery::begin(&state, &next, || true, || {});
    let mut replacement = None;
    let stale = PendingDelivery::begin(
        &state,
        &first,
        || current.get(),
        || {
            current.set(false);
            replacement = Some(admit().unwrap());
        },
    );
    assert!(stale.is_none());
    assert!(admit().is_none(), "the replacement still owns delivery");
    drop(replacement);
    assert!(admit().is_some(), "cancellation releases the owner");
    assert!(
        PendingDelivery::begin(&state, &first, || false, || panic!("stale notification")).is_none()
    );
}
