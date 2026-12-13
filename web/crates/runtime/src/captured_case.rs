//! Case geometry and CAD preparation from the page's accepted snapshot.

mod cache;
mod inputs;
mod prepare;

pub use cache::clear_captured_case_caches;
pub use inputs::{
    CapturedPcbSource, captured_case_document, captured_case_inputs_cached, captured_case_scene,
    captured_pcb_source, effective_inputs_cached, try_effective_inputs_cached,
};
pub use prepare::{
    mechanical_request, prepare_captured_case, prepare_captured_case_cached,
    prepared_case_bodies_cached, publish_mechanical_resolution, publish_preview_packet,
    resolved_mechanical_cached, try_preview_bodies_cached, try_resolved_mechanical_cached,
};

use boardstudio_application::{AcceptedSnapshot, Scope};
#[cfg(test)]
use boardstudio_application::{CoreEngine, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot;
#[cfg(test)]
use boardstudio_model::model::*;
use boardstudio_web_host::cad_jobs::CadJobError;
use cache::LIVE_CLEARANCE_CACHE;
#[cfg(test)]
use cache::{CasePreparation, RESOLVED_MECHANICAL_CACHE};
#[cfg(test)]
use inputs::captured_case_inputs;
use inputs::check_scope_current;
#[cfg(test)]
use prepare::{error_messages, preparation_inputs};
use std::rc::Rc;
#[cfg(test)]
use std::sync::Arc;

/// Build and cache the live interference clearance snapshot for `scope`, sharing
/// one `build_live_snapshot` computation across every frame of a drag gesture.
/// Keyed exactly like [`resolved_mechanical_cached`] (`Weak<ProjectDoc>`
/// identity plus token, session epoch, doc/scene revision and scope, bounded
/// to four entries), so a stale snapshot is structurally impossible. Callers
/// capture the returned `Rc` at gesture start; the Move path never resolves.
/// Failures cache alongside successes so a board whose snapshot cannot build
/// never re-resolves on every drag Move; a new accepted identity naturally
/// misses and retries.
pub fn live_clearance_snapshot_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Result<Rc<LiveClearanceSnapshot>, CadJobError> {
    check_scope_current(
        snapshot,
        scope,
        "case scene scope or accepted revision changed",
    )?;
    if let Some(hit) = LIVE_CLEARANCE_CACHE.with(|cache| cache.borrow().get(snapshot, scope)) {
        return (*hit).clone();
    }
    let computed = (|| {
        let (assembly, _) = resolved_mechanical_cached(snapshot, scope)?;
        let captured = captured_case_inputs_cached(snapshot, scope)?;
        // Same effective-inputs read the compiler resolves against (already
        // mirrored for the active scope), so live hits cannot drift from commit.
        let inputs = effective_inputs_cached(snapshot, scope)?;
        Ok(Rc::new(
            boardstudio_core_mechanical::mechanical::build_live_snapshot(
                &captured.0,
                &inputs,
                &assembly,
            ),
        ))
    })();
    LIVE_CLEARANCE_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(snapshot, scope, Rc::new(computed.clone()))
    });
    computed
}

#[cfg(test)]
mod behavior_tests;
#[cfg(test)]
mod outline_projection_tests;
#[cfg(test)]
mod tests;
