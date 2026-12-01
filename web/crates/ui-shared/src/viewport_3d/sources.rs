//! Shared reactive preview sources for the 3D viewport: the canonical layout
//! board preview and the keycap CAD preview. Case, Layout and Keycaps all load
//! through these hooks so cancellation and staleness behave identically.

use boardstudio_web_runtime::layout_viewer_source::LayoutPreviewSnapshot;
use boardstudio_web_runtime::runtime::{KeycapsCadPreview, KeycapsPreviewInput, Runtime};
use dioxus::{core::Task, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub struct KeycapsCadPreviewState {
    pub preview: Option<Rc<KeycapsCadPreview>>,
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
    let active = use_hook(|| Rc::new(Cell::new(None::<Task>)));
    // Seed from the runtime MRU on mount so a warm `Case ↔ Keycaps` return
    // skips the redundant `preview.set` re-render inside the effect below.
    let mut preview = use_signal(|| {
        input
            .as_ref()
            .and_then(|input| runtime.cached_keycaps_cad_preview(input))
    });
    let mut error = use_signal(|| None::<(KeycapsPreviewInput, String)>);
    let mut retry_generation = use_signal(|| 0_u64);
    use_effect(use_reactive((&input, &retry_generation()), {
        let runtime = runtime.clone();
        move |(input, _retry)| {
            let ready = input
                .as_ref()
                .and_then(|input| runtime.cached_keycaps_cad_preview(input));
            if let Some(task) = active.take() {
                task.cancel();
            }
            if error.peek().is_some() {
                error.set(None);
            }
            if let Some(ready) = ready {
                if !preview
                    .peek()
                    .as_ref()
                    .is_some_and(|previous| Rc::ptr_eq(previous, &ready))
                {
                    preview.set(Some(ready));
                }
                return;
            }
            if preview.peek().is_some() {
                preview.set(None);
            }
            let Some(input) = input else { return };
            let runtime = runtime.clone();
            // Dioxus drops the task on unmount, which cancels just this worker job.
            active.set(Some(spawn(async move {
                match runtime.request_keycaps_cad_preview(input.clone()).await {
                    Ok(ready) => preview.set(Some(ready)),
                    Err(message) => error.set(Some((input, message))),
                }
            })));
        }
    }));
    let retry = use_callback(move |_| retry_generation += 1);
    let preview = preview()
        .filter(|ready| {
            input
                .as_ref()
                .is_some_and(|input| ready.scope == input.scope && ready.specs == input.specs)
        })
        .or_else(|| runtime.cached_keycaps_cad_preview(input.as_ref()?));
    let error =
        error().and_then(|(failed, message)| (input.as_ref() == Some(&failed)).then_some(message));
    KeycapsCadPreviewState {
        pending: input.is_some() && preview.is_none() && error.is_none(),
        preview,
        error,
        retry,
    }
}

/// Prewarm the packaged renderer JS/WASM module in the background while in 2D
/// so entering 3D avoids cold module fetch/compilation latency, deferred past
/// first paint and a brief settle delay so rapid tab switches cancel cleanly.
pub fn prewarm_renderer_module() {
    if boardstudio_web_host::renderer_host::cached_renderer_module().is_some() {
        return;
    }
    spawn(async {
        boardstudio_web_runtime::platform::yield_for_paint().await;
        #[cfg(target_arch = "wasm32")]
        boardstudio_web_runtime::platform::sleep(250).await;
        let _ = boardstudio_web_host::renderer_host::renderer_module().await;
    });
}

/// Drop the warm 3D projection payload and the parked WebGL2 renderer.
fn release_warm_3d() {
    crate::viewport_3d::clear_warm_projection_cache();
    boardstudio_web_host::renderer_host::clear_warm_pool();
}

/// Own warm 3D pool and projection cache release at the app-shell project boundary
/// so switching projects or closing a project from any workspace (including
/// Case and Parts) never leaves multi-MB meshes or parked WebGL2 contexts behind,
/// while intra-project scope switches (such as Split 42 Layout/Keycaps <-> Case)
/// keep warm scenes and parked renderers alive for instant tab switching.
pub fn use_warm_3d_scope_lifetime(scope: Signal<Option<boardstudio_application::Scope>>) {
    let store = boardstudio_web_ui_model::try_use_app_store();
    let lifecycle = store.map(|store| store.lifecycle);
    let snapshot_meta = store.map(|store| store.snapshot_meta);
    let release_after_close = move || {
        // Canvas cleanup can park during the same diff that drops the Editor.
        boardstudio_web_host::dom::request_frame(move || {
            if scope.try_peek().ok().is_none_or(|value| value.is_none())
                || lifecycle.is_some_and(|state| {
                    state
                        .try_peek()
                        .ok()
                        .is_none_or(|value| *value == boardstudio_application::Lifecycle::Closed)
                })
            {
                release_warm_3d();
            }
        });
    };
    use_drop(move || {
        release_warm_3d();
        release_after_close();
    });
    let current_epoch = move || {
        let closed = lifecycle
            .is_some_and(|state| *state.read() == boardstudio_application::Lifecycle::Closed);
        if closed || scope.read().is_none() {
            return None;
        }
        Some(snapshot_meta.and_then(|meta| (*meta.read()).map(|meta| meta.session_epoch)))
    };
    let previous = use_hook(|| {
        let initial = scope
            .peek()
            .is_some()
            .then(|| snapshot_meta.and_then(|meta| (*meta.peek()).map(|meta| meta.session_epoch)));
        Rc::new(RefCell::new(initial))
    });
    use_effect(move || {
        let current = current_epoch();
        if *previous.borrow() != current {
            *previous.borrow_mut() = current;
            release_warm_3d();
            if current.is_none() {
                release_after_close();
            }
        }
    });
}

/// Reconcile the Layout preview with the accepted source even in 2D mode.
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
    use_effect(use_reactive((&key,), move |(key,)| {
        // Same-scope edits only replace the single cache slot (and the parked
        // renderer's next `setScene` replaces its meshes); clearing on them would
        // also evict the entry a mounted 3D view just projected.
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
