//! Admission and mapping completion for the version-triggered Case model delivery
//! callback. A pure state machine over caller-supplied ports, so it runs natively.
use std::{cell::RefCell, collections::BTreeMap};

#[derive(Default)]
pub(crate) struct NativeModelDeliveryState {
    pub(crate) pending: Option<crate::case_preview::CasePreviewOwnerIdentity>,
    pub(crate) failed: Option<crate::case_preview::CasePreviewOwnerIdentity>,
    pub(crate) published: Option<(
        crate::case_preview::CasePreviewOwnerIdentity,
        crate::model_delivery::ModelDeliveryRows,
    )>,
}

/// Admission and mapping completion for the version-triggered Case delivery callback.
pub(crate) async fn resolve_native_model_paths<
    F: std::future::Future<Output = Result<Vec<Option<String>>, String>>,
>(
    state: &RefCell<NativeModelDeliveryState>,
    owner: &crate::case_preview::CasePreviewOwnerIdentity,
    paths: Vec<String>,
    is_current: impl Fn() -> bool,
    changed: impl Fn(),
    resolve: impl FnOnce(Vec<String>) -> F,
) -> Result<Option<BTreeMap<String, Option<String>>>, String> {
    if !is_current() {
        return Ok(None);
    }
    {
        let mut state = state.borrow_mut();
        if state
            .published
            .as_ref()
            .is_some_and(|(published, rows)| published == owner && rows.pending.is_empty())
            || state.pending.as_ref() == Some(owner)
            || state.failed.as_ref() == Some(owner)
        {
            return Ok(None);
        }
        state.published.take_if(|(published, _)| published != owner);
        state.failed = None;
        state.pending = Some(owner.clone());
    }
    struct ResolvePendingGuard<'a> {
        state: &'a RefCell<NativeModelDeliveryState>,
        owner: &'a crate::case_preview::CasePreviewOwnerIdentity,
        armed: bool,
    }
    impl Drop for ResolvePendingGuard<'_> {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let mut state = self.state.borrow_mut();
            if state.pending.as_ref() == Some(self.owner) {
                state.pending = None;
            }
        }
    }
    let mut pending_guard = ResolvePendingGuard {
        state,
        owner,
        armed: true,
    };
    changed();
    let result = resolve(paths.clone()).await.and_then(|ids| {
        if ids.len() == paths.len() {
            Ok(ids)
        } else {
            Err("Core returned an incomplete model path mapping".into())
        }
    });
    // Mapping imports may outlive the preview lease or a replacement request.
    // Stale completion must neither retire the replacement nor escape to global status.
    if !is_current() || state.borrow().pending.as_ref() != Some(owner) {
        let mut state = state.borrow_mut();
        if state.pending.as_ref() == Some(owner) {
            state.pending = None;
        }
        pending_guard.armed = false;
        return Ok(None);
    }
    match result {
        Ok(ids) => {
            pending_guard.armed = false;
            Ok(Some(paths.into_iter().zip(ids).collect()))
        }
        Err(error) => {
            {
                let mut state = state.borrow_mut();
                state.pending = None;
                // Runtime::report also notifies the version subscriber. Retain this exact
                // failure before notifying so it cannot automatically admit itself again.
                state.failed = Some(owner.clone());
            }
            pending_guard.armed = false;
            changed();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case_preview::CasePreviewOwnerIdentity;
    use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
    use std::{
        future::Future,
        pin::Pin,
        rc::Rc,
        task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
    };

    fn noop_waker() -> Waker {
        const VTABLE: RawWakerVTable =
            RawWakerVTable::new(|data| RawWaker::new(data, &VTABLE), |_| {}, |_| {}, |_| {});
        unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
    }

    #[test]
    fn concurrent_second_call_returns_none_without_clearing_first_pending_owner() {
        let owner = CasePreviewOwnerIdentity {
            scope: Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            snapshot_token: SnapshotToken(1),
            projection_generation: 1,
            request_token: "req-1".into(),
            content_fingerprint: [0; 32],
        };
        let state = RefCell::new(NativeModelDeliveryState::default());
        let gate = Rc::new(std::cell::Cell::new(false));
        let first_gate = gate.clone();
        let mut first = Box::pin(resolve_native_model_paths(
            &state,
            &owner,
            vec!["a.step".into()],
            || true,
            || {},
            move |_| {
                let gate = first_gate.clone();
                std::future::poll_fn(move |_| {
                    if gate.get() {
                        Poll::Ready(Ok(vec![Some("asset-a".into())]))
                    } else {
                        Poll::Pending
                    }
                })
            },
        ));
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(
            Pin::as_mut(&mut first).poll(&mut cx),
            Poll::Pending
        ));
        assert_eq!(state.borrow().pending.as_ref(), Some(&owner));

        let mut second = Box::pin(resolve_native_model_paths(
            &state,
            &owner,
            vec!["a.step".into()],
            || true,
            || {},
            |_| async { Ok(vec![Some("asset-b".into())]) },
        ));
        assert!(matches!(
            Pin::as_mut(&mut second).poll(&mut cx),
            Poll::Ready(Ok(None))
        ));
        drop(second);
        assert_eq!(state.borrow().pending.as_ref(), Some(&owner));

        gate.set(true);
        let completed = Pin::as_mut(&mut first).poll(&mut cx);
        assert!(matches!(completed, Poll::Ready(Ok(Some(_)))));
    }
}
