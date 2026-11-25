//! Page UI shared by several workspaces: panels, canvas layers, the layout camera,
//! footprint graphics, geometry scripts, model import and board-reference effects.
//! Depends on `ui-model` only, never on a workspace crate or the page shell.
//!
//! Browser-only modules are `wasm32`-only; the rest also compile natively so their
//! unit tests run under `cargo test`.
/// RAII DOM listener: attaches in `listen`, detaches on drop (replaces
/// `Closure::wrap` + manual `use_drop`; mirrors `host::renderer_host::Listener`).
#[cfg(target_arch = "wasm32")]
pub struct DomEventListener {
    target: web_sys::EventTarget,
    name: &'static str,
    callback: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    capture: bool,
}

#[cfg(target_arch = "wasm32")]
impl DomEventListener {
    /// Attach `handler`; `None` when the browser rejects the listener.
    pub fn listen(
        target: &web_sys::EventTarget,
        name: &'static str,
        capture: bool,
        handler: impl FnMut(web_sys::Event) + 'static,
    ) -> Option<Self> {
        let callback = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(handler);
        let function = wasm_bindgen::JsCast::unchecked_ref(callback.as_ref());
        let attached = if capture {
            target.add_event_listener_with_callback_and_bool(name, function, true)
        } else {
            target.add_event_listener_with_callback(name, function)
        };
        attached.ok().map(|()| Self {
            target: target.clone(),
            name,
            callback,
            capture,
        })
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for DomEventListener {
    fn drop(&mut self) {
        let function = wasm_bindgen::JsCast::unchecked_ref(self.callback.as_ref());
        if self.capture {
            let _ = self
                .target
                .remove_event_listener_with_callback_and_bool(self.name, function, true);
        } else {
            let _ = self
                .target
                .remove_event_listener_with_callback(self.name, function);
        }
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

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(crate) use boardstudio_web_runtime::runtime;

pub mod board_layer;
pub mod board_reference_effect;
#[cfg(target_arch = "wasm32")]
pub mod canvas_layers;
#[cfg(target_arch = "wasm32")]
pub mod canvas_navigation;
pub mod case_display;
pub mod design_view_toolbar;
pub mod footprint_graphics;
#[cfg(any(test, target_arch = "wasm32"))]
mod generator_preview_defaults;
pub mod inspector_fields;
#[cfg(target_arch = "wasm32")]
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
pub mod object_options;
#[cfg(target_arch = "wasm32")]
pub mod panels;
#[cfg(target_arch = "wasm32")]
pub mod project_menu;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub mod scoped_commit;
pub mod svg_points;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub mod viewport_3d;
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

#[cfg(test)]
mod owner_generation_tests {
    use super::use_owner_generation;
    use dioxus::prelude::*;
    use std::{cell::Cell, rc::Rc};

    #[derive(Clone)]
    struct GenOut {
        key: Rc<Cell<Option<Signal<String>>>>,
        generation: Rc<Cell<u64>>,
    }

    impl PartialEq for GenOut {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.generation, &other.generation)
        }
    }

    #[component]
    fn GenProbe(out: GenOut) -> Element {
        let key = use_signal(|| "a".to_owned());
        out.key.set(Some(key));
        let generation = use_owner_generation(&key());
        out.generation.set(generation);
        rsx! {}
    }

    #[test]
    fn generation_increments_only_when_key_changes() {
        let out = GenOut {
            key: Rc::new(Cell::new(None)),
            generation: Rc::new(Cell::new(0)),
        };
        let mut dom = VirtualDom::new_with_props(GenProbe, GenProbeProps { out: out.clone() });
        dom.rebuild_in_place();
        assert_eq!(out.generation.get(), 0);
        let mut key = out.key.get().unwrap();
        key.set("b".into());
        dom.render_immediate(&mut dioxus_core::NoOpMutations);
        assert_eq!(out.generation.get(), 1);
        key.set("b".into());
        dom.render_immediate(&mut dioxus_core::NoOpMutations);
        assert_eq!(out.generation.get(), 1);
        // Returning to a previously seen key still counts as a change.
        key.set("a".into());
        dom.render_immediate(&mut dioxus_core::NoOpMutations);
        assert_eq!(out.generation.get(), 2);
    }
}
