//! Admission for Case mesh delivery. A cancelled task releases only its own preview.
use crate::{case_preview::CasePreviewOwnerIdentity, model_delivery::ModelDeliveryRows};
use std::cell::RefCell;

#[derive(Default)]
pub(crate) struct NativeModelDeliveryState {
    pending: Option<CasePreviewOwnerIdentity>,
    pub(crate) published: Option<(CasePreviewOwnerIdentity, ModelDeliveryRows)>,
}

pub(crate) struct PendingDelivery<'a> {
    state: &'a RefCell<NativeModelDeliveryState>,
    owner: &'a CasePreviewOwnerIdentity,
}

impl<'a> PendingDelivery<'a> {
    pub(crate) fn begin(
        state: &'a RefCell<NativeModelDeliveryState>,
        owner: &'a CasePreviewOwnerIdentity,
        is_current: impl Fn() -> bool,
        changed: impl FnOnce(),
    ) -> Option<Self> {
        if !is_current() {
            return None;
        }
        {
            let mut state = state.borrow_mut();
            if state.pending.as_ref() == Some(owner)
                || state
                    .published
                    .as_ref()
                    .is_some_and(|(published, rows)| published == owner && rows.pending.is_empty())
            {
                return None;
            }
            state.published.take_if(|(published, _)| published != owner);
            state.pending = Some(owner.clone());
        }
        let guard = Self { state, owner };
        changed();
        // Preview subscribers may replace the owner synchronously.
        let current = is_current() && state.borrow().pending.as_ref() == Some(owner);
        current.then_some(guard)
    }
}

impl Drop for PendingDelivery<'_> {
    fn drop(&mut self) {
        self.state
            .borrow_mut()
            .pending
            .take_if(|pending| pending == self.owner);
    }
}
