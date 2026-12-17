//! Dedicated host for the separately built Monstertruck CAD WASM package.

mod analysis_storage;
mod client;
mod dispatch;
mod protocol;
mod queue;
mod runtime;
mod transfers;
mod types;

pub use client::CadWorker;
pub use queue::WorkerQueue;
pub use runtime::{post_owned_result, receive_worker_message, start_cad_worker};
pub use transfers::result_transfers;
pub use types::{
    CadEnvelope, CadWorkerError, KEYCAP_STEP_UNSUPPORTED, KeycapsInput, OwnedAnalysis, WireReply,
    WireRequest, js_message, keycap_operation_error, worker_message,
};

// Test seam for the page suite's CAD worker tests: re-exports the wire envelope,
// queue, and validation helpers the migrated browser tests drive.
// The re-exported items live in the private submodules, so they stay
// crate-internal unless the page suite reaches them through here.
#[cfg(any(test, feature = "test-support"))]
pub mod test_hooks {
    pub use super::dispatch::{run_request, yield_to_worker};
    pub use super::protocol::{
        decode_result, decode_result_for, strict_metadata, strict_step_accuracy,
        validate_analysis_buffers, validate_generated_payload_fields,
    };
    pub use super::queue::WorkerQueue;
    pub use super::runtime::{post_owned_result, receive_worker_message};
    pub use super::transfers::result_transfers;
    pub use super::types::{
        CadEnvelope, KEYCAP_STEP_UNSUPPORTED, OwnedAnalysis, WireReply, WireRequest, js_message,
        keycap_operation_error, worker_message,
    };

    pub fn worker_client(peer: web_sys::Worker) -> super::CadWorker {
        super::CadWorker::from_worker(peer)
    }
}
