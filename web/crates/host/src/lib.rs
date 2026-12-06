#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Browser host services for the BoardStudio page.

/// Shared non-Dioxus DOM facade (elements, listeners, observers, storage).
///
/// The seven Dioxus event/mount adapters (`mounted_element`, `mounted_svg_element`,
/// `raw_stop_propagation_event`, `raw_prevent_default_event`, `event_target`,
/// `focus_related_target`, `mouse_click_from_pointer`) live in
/// `boardstudio_web_ui_primitives::dom` so `host` stays free of Dioxus.
pub use boardstudio_web_dom as dom;

#[cfg(all(target_arch = "wasm32", feature = "page"))]
pub mod host;

#[cfg(all(target_arch = "wasm32", feature = "page"))]
pub mod browser;

#[cfg(feature = "page")]
pub use boardstudio_web_worker_host::cad_jobs;

#[cfg(feature = "page")]
pub use boardstudio_web_worker_host::cad_qualification;

#[cfg(all(target_arch = "wasm32", feature = "page"))]
pub use boardstudio_web_worker_host::cad_worker;

#[cfg(feature = "page")]
pub use boardstudio_web_worker_host::offline;

#[cfg(feature = "page")]
pub use boardstudio_web_worker_host::perf;

#[cfg(all(feature = "page", any(target_arch = "wasm32", test)))]
mod persistence_contract;

#[cfg(feature = "page")]
pub mod project_listing;

#[cfg(feature = "page")]
pub mod renderer_host;

#[cfg(feature = "page")]
pub use boardstudio_web_worker_host::accepted_mechanical;
