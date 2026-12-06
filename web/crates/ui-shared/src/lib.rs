#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Page UI shared by several workspaces: panels, canvas layers, the layout camera,
//! footprint graphics, geometry scripts, model import and board-reference effects.
//! Depends on `ui-model` only, never on a workspace crate or the page shell.
//!
//! Every module compiles on all targets against the real `Runtime` and the
//! `host::dom` facade; unit tests run under `cargo test`.
pub use boardstudio_web_ui_primitives::dom::DomEventListener;

/// DOM facade re-export plus Dioxus raw-event helpers. The `raw_*` helpers
/// forward keyboard events to the host backend (wasm downcasts to the raw
/// event, native no-ops) so UI crates pass them without `cfg`.
pub mod dom {
    pub use boardstudio_web_ui_primitives::dom::*;

    pub fn raw_stop_propagation(event: &dioxus::prelude::KeyboardEvent) {
        boardstudio_web_ui_primitives::dom::raw_stop_propagation_event(event);
    }

    pub fn raw_prevent_default(event: &dioxus::prelude::KeyboardEvent) {
        boardstudio_web_ui_primitives::dom::raw_prevent_default_event(event);
    }
}

/// Distinguish a return to a previous owner from the original editing session.
///
/// Shared replacement for the duplicated helpers in the layout and parts
/// crates: returns a generation counter that increments whenever `key` changes.
pub fn use_owner_generation<K: PartialEq + Clone + 'static>(key: &K) -> u64 {
    use dioxus::prelude::*;
    let mut previous = use_hook(|| CopyValue::new((key.clone(), 0_u64)));
    let mut state = previous.write();
    if &state.0 != key {
        *state = (key.clone(), state.1.wrapping_add(1));
    }
    state.1
}

pub(crate) use boardstudio_web_runtime::runtime;

pub mod board_layer;
pub mod board_reference_effect;
pub mod canvas_layers;
pub mod canvas_navigation;
pub mod canvas_status_footer;
pub mod canvas_surface;
pub mod case_display;
pub mod findings_inspector;
pub mod footprint_graphics;
mod generator_preview_defaults;
pub mod inspector_fields;
pub use boardstudio_web_ui_primitives::{
    inspector_primitives, keyboard, layer_dock, stage_toolbar,
};
pub mod layout_camera;
pub mod local_pan_zoom;
pub mod model_asset_import;
pub mod notifications;
pub mod objects_tree;
pub mod panels;
pub mod pcb_wiring;
pub mod position_inspector;
pub mod project_menu;
pub mod scoped_commit;
pub mod svg_points;
pub mod viewport_3d;
pub mod workbench_actions;
pub mod workspace_chrome;
// Vendored components include hooks that are active only in browser builds.
pub mod ui;

// Bounded waits for browser tests (test-support only).
#[cfg(any(test, feature = "test-support"))]
pub mod test_wait;
// Finds controls by accessible role and name, as a user or assistive technology would (test-support only).
#[cfg(any(test, feature = "test-support"))]
pub mod test_role;
