#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! The page's non-UI layer: the browser runtime (workers, storage, CAD and renderer
//! hosts), model delivery and the operation/projection logic the presentation drives.
//! No Dioxus. Split from the `boardstudio-web` bin so presentation edits do not
//! recompile it.
//!
//! Modules that only run in the browser are `wasm32`-only; the rest also compile
//! natively so their unit tests run under `cargo test`. The real `Runtime`
//! compiles on every target behind the [`platform`] ports: browser services on
//! wasm, in-memory or unavailable backends natively.

pub mod archive_export {
    pub fn archive_filename(project_name: &str) -> String {
        format!("{project_name}.boardstudio")
    }
}
pub mod bundled_models;
pub mod captured_case;
pub mod case_generation_lifecycle;
pub mod case_preview;
pub mod firmware_position_projection;
#[cfg(any(test, feature = "test-support"))]
pub mod gate_driver;
pub(crate) mod keycap_package;
pub mod layout_viewer_source;
pub(crate) mod mechanical_package;
pub(crate) mod mechanical_worker;
pub mod model_delivery;
pub(crate) mod native_model_mapping;
#[cfg(test)]
mod native_model_mapping_tests;
pub mod operation_outcomes;
pub mod parametric_sockets;
pub mod parts_preview;
pub mod perf;
mod physical_pcb;
pub mod platform;
pub mod portable_archive;
#[cfg(test)]
mod qualification_assessment_tests;
#[cfg(test)]
mod source_pcb_export_tests;

pub mod export_footprints;
pub(crate) mod fingerprint;
pub mod firmware_request_adapter;
pub mod pcb_handoff;
pub mod renderer_host_page;
pub mod runtime;
pub use runtime::{MechanicalPackageScope, MechanicalPreviewPatch, ParametricPreviewFrame};
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub(crate) mod types;

mod runtime_report;
