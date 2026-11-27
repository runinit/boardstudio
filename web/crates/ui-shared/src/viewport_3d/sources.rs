//! Shared reactive preview sources for the 3D viewport: the canonical layout
//! board preview and the keycap CAD preview. Case, Layout and Keycaps all load
//! through these hooks so cancellation and staleness behave identically.

use boardstudio_web_runtime::layout_viewer_source::LayoutPreviewSnapshot;
use boardstudio_web_runtime::runtime::{KeycapsCadPreview, KeycapsPreviewInput, Runtime};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub struct KeycapsCadPreviewState {
    pub preview: Option<KeycapsCadPreview>,
    pub pending: bool,
    pub error: Option<String>,
    pub retry: EventHandler<()>,
}

/// Request keycap CAD for `input`; a newer input (or unmount) cancels the
/// in-flight request and its late result is dropped.
pub fn use_keycaps_cad_preview(
    runtime: Rc<Runtime>,
    input: Option<KeycapsPreviewInput>,
) -> KeycapsCadPreviewState {
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let alive = alive.clone();
        let runtime = runtime.clone();
        move || {
            alive.set(false);
            runtime.cancel_keycaps_cad_preview();
        }
    });
    let mut preview = use_signal(|| None::<KeycapsCadPreview>);
    let mut pending = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut sequence = use_signal(|| 0_u64);
    let mut retry_generation = use_signal(|| 0_u64);
    use_effect(use_reactive((&input, &retry_generation()), {
        let runtime = runtime.clone();
        let alive = alive.clone();
        move |(input, _retry)| {
            // This effect owns the sequence; reading it reactively here would make its
            // own write restart the effect and continually cancel the CAD request.
            let next = sequence.peek().saturating_add(1);
            sequence.set(next);
            runtime.cancel_keycaps_cad_preview();
            preview.set(None);
            error.set(None);
            let Some(input) = input else {
                pending.set(false);
                return;
            };
            pending.set(true);
            let runtime = runtime.clone();
            let alive = alive.clone();
            spawn(async move {
                let result = runtime.request_keycaps_cad_preview(input).await;
                if !alive.get() || sequence.peek().ne(&next) {
                    return;
                }
                pending.set(false);
                match result {
                    Ok(ready) => {
                        preview.set(Some(ready));
                        error.set(None);
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        }
    }));
    KeycapsCadPreviewState {
        preview: preview(),
        pending: pending(),
        error: error(),
        retry: EventHandler::new(move |_| retry_generation.set(retry_generation() + 1)),
    }
}

/// Prewarm the packaged renderer JS/WASM module in the background while in 2D
/// so entering 3D avoids cold module fetch/compilation latency.
pub fn prewarm_renderer_module() {
    spawn(async {
        let _ = boardstudio_web_host::renderer_host::renderer_module().await;
    });
}

thread_local! {
    /// Mounted workspaces that keep the canonical Layout preview warm.
    static LAYOUT_PREVIEW_RETAINERS: Cell<usize> = const { Cell::new(0) };
}

/// Drop the warm 3D projection payload and the parked WebGL2 renderer.
pub fn release_warm_3d() {
    crate::viewport_3d::clear_warm_projection_cache();
    boardstudio_web_host::renderer_host::clear_warm_pool();
}

/// Own warm 3D pool and projection cache release at the app-shell scope boundary
/// so switching boards/projects or closing a project from any workspace (including
/// Case and Parts) never leaves multi-MB meshes or a parked WebGL2 context behind.
pub fn use_warm_3d_scope_lifetime(scope: Signal<Option<boardstudio_application::Scope>>) {
    let previous = use_hook(|| Rc::new(RefCell::new(scope.peek().clone())));
    use_effect(move || {
        let current = scope.read().clone();
        if *previous.borrow() != current {
            *previous.borrow_mut() = current.clone();
            release_warm_3d();
            if current.is_none() {
                // Child `MountedCanvas::use_drop` may park during this same unmount;
                // flush once more on the next frame if no project reopened.
                boardstudio_web_host::dom::request_frame(move || {
                    if scope.try_peek().ok().is_none_or(|s| s.is_none()) {
                        release_warm_3d();
                    }
                });
            }
        }
    });
}

/// Called by every workspace root that shows the canonical Layout preview in 3D
/// (Layout, PCB, Keymap, Keycaps). While one is mounted, a same-board preview stays
/// warm across its 2D <-> 3D toggles; a board/project switch retires it at once, and
/// leaving for a workspace that holds no retention (Case, Parts, …) retires it on
/// the next frame so multi-MB meshes are not held indefinitely.
pub fn use_layout_preview_retention(runtime: Rc<Runtime>) {
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
    }
    let key = runtime.scope().zip(
        runtime
            .model()
            .accepted
            .as_ref()
            .map(|accepted| accepted.token),
    );
    use_hook(|| LAYOUT_PREVIEW_RETAINERS.with(|count| count.set(count.get() + 1)));
    use_drop({
        let runtime = runtime.clone();
        move || {
            LAYOUT_PREVIEW_RETAINERS.with(|count| count.set(count.get().saturating_sub(1)));
            // The next workspace root mounts in the same diff; check once it has.
            boardstudio_web_host::dom::request_frame(move || {
                if LAYOUT_PREVIEW_RETAINERS.with(Cell::get) == 0 {
                    runtime.reconcile_layout_source_request(None);
                    release_warm_3d();
                }
            });
        }
    });
    let retained_scope = use_hook(|| Rc::new(RefCell::new(runtime.scope())));
    use_effect(use_reactive((&key,), move |(key,)| {
        // A board/project switch or close retires the cached payload and the parked
        // renderer still holding the old board's meshes. Same-scope edits only
        // replace the single cache slot (and the parked renderer's next `setScene`
        // replaces its meshes); clearing on them would also evict the entry a
        // mounted 3D view just projected, so its next 2D <-> 3D toggle re-projects.
        let scope = key.as_ref().map(|(scope, _)| scope.clone());
        if retained_scope.replace(scope.clone()) != scope {
            release_warm_3d();
        }
        runtime.reconcile_layout_source_request(key.as_ref().map(|(scope, token)| (scope, *token)));
    }));
}

/// Reconcile the runtime's canonical layout preview with the accepted
/// snapshot and request it when missing. `defer_prepare` holds the request back
/// (e.g. while a 2D <-> 3D morph animates over the procedural scene) and sends it
/// as soon as it clears.
pub fn use_layout_preview_source(
    runtime: Rc<Runtime>,
    defer_prepare: bool,
) -> (Option<Rc<LayoutPreviewSnapshot>>, bool) {
    // Targeted store subscriptions (downward ui-shared -> ui-model only). When
    // mounted without an `AppStore` (standalone examples), skip them and rely
    // on parent re-renders as before.
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
        let _ = store.previews.layout_preview.read();
        let _ = store.previews.model_delivery_tick.read();
    }
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let alive = alive.clone();
        move || {
            alive.set(false);
        }
    });
    let model = runtime.model();
    let request = runtime.scope().and_then(|scope| {
        model
            .accepted
            .as_ref()
            .map(|accepted| (scope, accepted.token, accepted.document.revision))
    });
    use_effect(use_reactive((&request, &defer_prepare), {
        let runtime = runtime.clone();
        let alive = alive.clone();
        move |(request, defer_prepare)| {
            runtime.reconcile_layout_source_request(
                request.as_ref().map(|(scope, token, _)| (scope, *token)),
            );
            let Some((scope, token, revision)) = request else {
                return;
            };
            if defer_prepare
                || runtime.layout_preview().is_some()
                || runtime.layout_preview_pending()
            {
                return;
            }
            let runtime = runtime.clone();
            let alive = alive.clone();
            spawn(async move {
                if !alive.get() {
                    return;
                }
                let _ = runtime.prepare_layout_preview(scope, token, revision).await;
            });
        }
    }));
    (runtime.layout_preview(), request.is_some())
}
