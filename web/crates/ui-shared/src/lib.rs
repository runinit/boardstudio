//! Page UI shared by several workspaces: panels, canvas layers, the layout camera,
//! footprint graphics, geometry scripts, model import and board-reference effects.
//! Depends on `ui-model` only, never on a workspace crate or the page shell.
//!
//! Browser-only modules are `wasm32`-only; the rest also compile natively so their
//! unit tests run under `cargo test`.
pub use boardstudio_web_host::dom::DomEventListener;

/// DOM facade re-export plus Dioxus raw-event helpers. The `raw_*` helpers
/// shadow the `web_sys`-based host functions so UI crates pass Dioxus events
/// without `cfg` (wasm downcasts via `try_as_web_event`, native no-ops).
pub mod dom {
    pub use boardstudio_web_host::dom::*;

    #[cfg(target_arch = "wasm32")]
    pub fn raw_stop_propagation<T>(event: &dioxus::prelude::Event<T>)
    where
        T: dioxus_web::WebEventExt + 'static,
        T::WebEvent: wasm_bindgen::JsCast,
    {
        use wasm_bindgen::JsCast;
        if let Some(raw) = event.data().try_as_web_event() {
            let base: &web_sys::Event = raw.unchecked_ref();
            boardstudio_web_host::dom::raw_stop_propagation(base);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn raw_stop_propagation<T>(_: &dioxus::prelude::Event<T>) {}

    #[cfg(target_arch = "wasm32")]
    pub fn raw_prevent_default<T>(event: &dioxus::prelude::Event<T>)
    where
        T: dioxus_web::WebEventExt + 'static,
        T::WebEvent: wasm_bindgen::JsCast,
    {
        use wasm_bindgen::JsCast;
        if let Some(raw) = event.data().try_as_web_event() {
            let base: &web_sys::Event = raw.unchecked_ref();
            boardstudio_web_host::dom::raw_prevent_default(base);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn raw_prevent_default<T>(_: &dioxus::prelude::Event<T>) {}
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

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(crate) use boardstudio_web_runtime::runtime;

pub mod board_layer;
pub mod board_reference_effect;
#[cfg(target_arch = "wasm32")]
pub mod canvas_layers;
#[cfg(target_arch = "wasm32")]
pub mod canvas_navigation;
#[cfg(target_arch = "wasm32")]
pub mod canvas_status_footer;
#[cfg(target_arch = "wasm32")]
pub mod canvas_surface;
pub mod case_display;
pub mod design_view_toolbar;
#[cfg(target_arch = "wasm32")]
pub mod findings_inspector;
pub mod footprint_graphics;
#[cfg(any(test, target_arch = "wasm32"))]
mod generator_preview_defaults;
pub mod inspector_fields;
pub mod keyboard;
/// Canonical browser `JsValue` error text, re-exported from `host` so presenters
/// share one copy without depending on `host` directly.
#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_host::browser::js_error;
#[cfg(target_arch = "wasm32")]
pub mod layer_dock;
pub mod layout_camera;
#[cfg(any(test, target_arch = "wasm32"))]
pub mod model_asset_import;
#[cfg(target_arch = "wasm32")]
pub mod notifications;
#[cfg(target_arch = "wasm32")]
pub mod object_options;
#[cfg(target_arch = "wasm32")]
pub mod objects_tree;
#[cfg(target_arch = "wasm32")]
pub mod panels;
#[cfg(target_arch = "wasm32")]
pub mod pcb_wiring;
#[cfg(target_arch = "wasm32")]
pub mod position_inspector;
#[cfg(target_arch = "wasm32")]
pub mod project_menu;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub mod scoped_commit;
pub mod svg_points;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub mod viewport_3d;
#[cfg(target_arch = "wasm32")]
pub mod workbench_actions;
#[cfg(target_arch = "wasm32")]
pub mod workspace_chrome;
// Vendored components include hooks that are active only in browser builds.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code, unused_imports))]
pub mod ui;

// Bounded waits for browser tests (test-support only).
#[cfg(all(target_arch = "wasm32", any(test, feature = "test-support")))]
pub mod test_wait;
// Finds controls by accessible role and name, as a user or assistive technology would (test-support only).
#[cfg(all(target_arch = "wasm32", any(test, feature = "test-support")))]
pub mod test_role;
// Panel policy is plain logic; compile it natively too so its unit tests run under `cargo test`.
#[cfg(not(target_arch = "wasm32"))]
mod panels {
    #[allow(dead_code)]
    #[path = "policy.rs"]
    mod policy;
}
