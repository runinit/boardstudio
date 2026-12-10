//! Packaged renderer initialization and lifetime of a canvas attachment.

#[path = "web/canvas.rs"]
mod canvas;
#[path = "web/module.rs"]
mod module;
#[path = "web/packets.rs"]
mod packets;
#[path = "web/scene.rs"]
mod scene;

use super::{
    CanvasAttributes, CaseCanvasScene, ParkPlacement, RendererStatus, Status, WARM_POOL_CAPACITY,
    park_placement, parked_case_hit, parked_scene_hit,
};
use crate::dom::js_error;
use canvas::{release_context, release_renderer};
use js_sys::{Array, Function, Object, Reflect};
pub use module::{RendererModule, cached_renderer_module, renderer_module, renderer_module_js};

use packets::{Canvas, clear_live_proxies};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlCanvasElement;

/// Preload the packaged renderer JS/WASM module into the shared cache without
/// creating a canvas or WebGL2 context.
pub async fn prewarm_renderer_module() {
    let _ = renderer_module().await;
}

/// Whether a mount can adopt a scratch context immediately, including one
/// parked between shader steps. The mount still waits for layout to paint.
pub fn has_parked_scratch_canvas() -> bool {
    WARM_POOL.with_borrow(|pool| pool.iter().any(is_parked_scratch))
        || SCRATCH_WARMING.with_borrow(|slot| {
            slot.as_ref()
                .is_some_and(|scratch| scratch.host.canvas.active())
        })
}

/// Whether a Case 3D canvas is currently mounted and active in the DOM.
/// The Case automatic-generation effect reads this synchronously at effect
/// time to decide whether it may skip its post-paint settle delay: on fresh
/// Case entry (no canvas mounted yet) exact CAD generation starts
/// immediately so it can win the race to first upload, while a mounted
/// canvas keeps the delay so exact delivery never collides with paint.
pub fn has_mounted_case_canvas() -> bool {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return false;
    };
    document
        .query_selector("canvas[data-case-viewer-canvas][data-renderer-state=active]")
        .is_ok_and(|canvas| canvas.is_some())
}

fn is_parked_scratch(canvas: &Rc<Canvas>) -> bool {
    !canvas.disposed.get() && !canvas.lost.get() && canvas.scene_key.borrow().is_none()
}

fn scratch_pool_has_room() -> bool {
    WARM_POOL
        .with_borrow(|pool| pool.len() < WARM_POOL_CAPACITY && !pool.iter().any(is_parked_scratch))
}

struct ScratchWarming {
    host: RendererPageHost,
    next_step: u32,
}

impl ScratchWarming {
    fn new(constructor: Function) -> Result<Self, JsValue> {
        let element: HtmlCanvasElement = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("Renderer document unavailable")?
            .create_element("canvas")?
            .dyn_into()?;
        element.set_width(8);
        element.set_height(8);
        let host = RendererPageHost::construct(constructor, element, Rc::new(|_| {}))
            .map_err(|error| JsValue::from_str(&error))?;
        let canvas = &host.canvas;
        let listener = canvas.listen(canvas.element.as_ref(), "webglcontextlost")?;
        canvas.listeners.borrow_mut().push(listener);
        Ok(Self { host, next_step: 0 })
    }

    fn advance(&mut self) -> Result<bool, String> {
        self.host
            .call("warmProgramsStep", &[self.next_step.into()])
            .map(|more| {
                self.next_step += 1;
                more.as_bool() == Some(true)
            })
    }

    fn into_canvas(self) -> Result<Rc<Canvas>, String> {
        // The warm-up stages a synthetic scene. Keep the context and its
        // compiled programs, and let the first real draw compile any misses.
        if self.next_step != 0 {
            self.host.call("resetWarmScene", &[])?;
        }
        self.host.canvas.parked.set(true);
        Ok(Rc::clone(&self.host.canvas))
    }
}

/// Warm a scratch canvas while Case waits for its viewport.
pub async fn prewarm_scratch_canvas() {
    prewarm_scratch_canvas_while(|| !has_mounted_case_canvas()).await;
}

/// Warm an unkeyed WebGL2 canvas across tasks. The scratch slot owns it across
/// yields, so a mount can claim it while the router task is still running.
pub async fn prewarm_scratch_canvas_while(still_live: impl Fn() -> bool) {
    if !scratch_pool_has_room() || !still_live() {
        return;
    }
    let Some(constructor) =
        cached_renderer_module().and_then(|module| module.renderer_constructor().ok())
    else {
        return;
    };
    warm_scratch_canvas(constructor, still_live).await;
}

async fn warm_scratch_canvas(constructor: Function, still_live: impl Fn() -> bool) {
    let canvas = SCRATCH_WARMING.with_borrow_mut(|slot| {
        if !slot.as_ref().is_some_and(|scratch| {
            let canvas = &scratch.host.canvas;
            canvas.active() && Object::is(canvas.constructor.as_ref(), constructor.as_ref())
        }) {
            *slot = ScratchWarming::new(constructor).ok();
        }
        slot.as_ref()
            .map(|scratch| Rc::downgrade(&scratch.host.canvas))
    });
    let Some(canvas) = canvas else { return };

    loop {
        // Keep context creation and individual shader steps in separate tasks.
        gloo_timers::future::TimeoutFuture::new(0).await;
        if !still_live() {
            return;
        }
        let scratch = SCRATCH_WARMING.with_borrow_mut(|slot| {
            slot.take_if(|scratch| Rc::as_ptr(&scratch.host.canvas) == canvas.as_ptr())
        });
        let Some(mut scratch) = scratch else { return };
        let live = scratch.host.canvas.active();
        if !scratch_pool_has_room() || !live {
            // The pool filled mid-warm (3 keyed scenes parked) or the canvas
            // died: keep a live partial warmup in the single bounded
            // `SCRATCH_WARMING` slot (at most 1 extra context outside the
            // 3-slot `WARM_POOL`, released on `take_warm` or `clear_warm_pool`
            // on project close) so the next 3D mount adopts it instead of
            // restarting shader compilation at step 0 without evicting keyed
            // Case canvases.
            if live {
                SCRATCH_WARMING.with_borrow_mut(|slot| *slot = Some(scratch));
            }
            return;
        }
        match scratch.advance() {
            Ok(true) => SCRATCH_WARMING.with_borrow_mut(|slot| *slot = Some(scratch)),
            Ok(false) => {
                let _ = scratch.host.park();
                return;
            }
            Err(_) => return,
        }
    }
}

/// A view's lease on a (possibly pooled) renderer canvas. Parking returns the
/// canvas to the warm pool; once another view re-acquires it, the canvas lease
/// moves on and every call through this stale wrapper — including `Drop`,
/// `park` and `dispose` — leaves the new view's live renderer alone.
pub struct RendererPageHost {
    canvas: Rc<Canvas>,
    lease: u64,
}

thread_local! {
    static WARM_POOL: RefCell<Vec<Rc<Canvas>>> = const { RefCell::new(Vec::new()) };
    static SCRATCH_WARMING: RefCell<Option<ScratchWarming>> = const { RefCell::new(None) };
}

/// Dispose and release all parked and warming WebGL2 renderer hosts.
pub fn clear_warm_pool() {
    drop(SCRATCH_WARMING.take());
    let parked: Vec<_> = WARM_POOL.with(|pool| pool.borrow_mut().drain(..).collect());
    for canvas in parked {
        canvas.parked.set(false);
        let _ = dispose_canvas(&canvas);
    }
}

/// A parked canvas can skip its next upload only while its projection key is retained.
/// Disposed and context-lost canvases are never warm hits.
pub fn has_parked_scene(key: &str) -> bool {
    WARM_POOL.with(|pool| {
        pool.borrow().iter().any(|canvas| {
            parked_scene_hit(
                canvas.scene_key.borrow().as_deref(),
                key,
                canvas.disposed.get(),
                canvas.lost.get(),
            )
        })
    })
}

/// A parked Case canvas already holds a ready scene for this location and the
/// incoming projection has `!pcb_ready` (so `Canvas::defer_case_scene` retains
/// it without calling `submit_scene` or `resize()`). Disposed and context-lost
/// canvases are never warm hits.
pub fn has_parked_case_scene(case_scene: CaseCanvasScene<'_>) -> bool {
    WARM_POOL.with(|pool| {
        pool.borrow().iter().any(|canvas| {
            parked_case_hit(
                canvas.scene_key.borrow().as_deref(),
                canvas.case_scope.borrow().as_ref(),
                canvas.case_pcb_ready.get(),
                case_scene,
                canvas.disposed.get(),
                canvas.lost.get(),
            )
        })
    })
}

fn take_warm(
    constructor: &Function,
    scene_key: Option<&str>,
    case_scene: Option<CaseCanvasScene<'_>>,
) -> Option<Rc<Canvas>> {
    let reusable = |canvas: &Canvas| {
        Object::is(canvas.constructor.as_ref(), constructor.as_ref())
            && !canvas.disposed.get()
            && !canvas.lost.get()
    };
    loop {
        let parked = WARM_POOL.with_borrow_mut(|pool| {
            // Prefer the exact scene, then a retained same-location Case
            // scene, then a parked unkeyed canvas.
            let exact = scene_key.and_then(|key| {
                pool.iter()
                    .rposition(|canvas| canvas.scene_key.borrow().as_deref() == Some(key))
            });
            exact
                .or_else(|| {
                    let scene = case_scene?;
                    pool.iter().rposition(|canvas| canvas.has_case_scene(scene))
                })
                .or_else(|| {
                    pool.iter()
                        .rposition(|canvas| canvas.scene_key.borrow().is_none())
                })
                .map(|pos| pool.remove(pos))
        });
        let warm = if let Some(parked) = parked {
            parked
        } else {
            if let Some(scratch) = SCRATCH_WARMING.take()
                && reusable(&scratch.host.canvas)
                && let Ok(canvas) = scratch.into_canvas()
            {
                return Some(canvas);
            }
            // An unkeyed mount leaves other keyed scenes in the pool, even
            // at capacity. A keyed mount can recycle the oldest slot.
            WARM_POOL.with_borrow_mut(|pool| {
                (scene_key.is_some() && pool.len() >= WARM_POOL_CAPACITY).then(|| pool.remove(0))
            })?
        };
        if reusable(&warm) {
            return Some(warm);
        }
        warm.parked.set(false);
        let _ = dispose_canvas(&warm);
    }
}

fn apply_canvas_attrs(
    canvas: &HtmlCanvasElement,
    attrs: CanvasAttributes<'_>,
) -> Result<(), JsValue> {
    canvas.set_attribute(
        "style",
        "width:100%;height:100%;display:block;touch-action:none",
    )?;
    canvas.set_attribute("tabindex", "0")?;
    canvas.set_attribute("role", "img")?;
    canvas.set_attribute("aria-label", attrs.accessible_name)?;
    if attrs.case_viewer {
        canvas.set_attribute("data-case-viewer-canvas", "true")?;
    } else {
        canvas.remove_attribute("data-case-viewer-canvas")?;
    }
    Ok(())
}

fn attach_canvas_to_container(
    container: &web_sys::Element,
    canvas: &HtmlCanvasElement,
) -> Result<(), JsValue> {
    while let Some(child) = container.first_child() {
        container.remove_child(&child)?;
    }
    container.append_child(canvas)?;
    Ok(())
}

impl RendererPageHost {
    /// Test seam for the page suite's renderer tests: attach synchronously to an
    /// existing `<canvas>` without the warm pool.
    pub fn mount(
        module: &RendererModule,
        element: crate::dom::Element,
        input: serde_json::Value,
        sequence: u64,
        status: Status,
    ) -> Result<Self, String> {
        let element: HtmlCanvasElement = element
            .as_web_sys()
            .clone()
            .dyn_into()
            .map_err(|_| "3D canvas element is not a canvas".to_string())?;
        let host = Self::construct(module.renderer_constructor()?, element, status)?;
        host.canvas.install().map_err(js_error)?;
        host.start(
            super::PooledSceneRequest {
                input,
                meshes: None,
                sequence,
                scene_key: None,
                case_scene: None,
                initial_pose: None,
                initial_display_state: None,
            },
            false,
        )
    }

    /// Acquire a warm pooled WebGL2 `<canvas>` (or create a fresh one), attach it
    /// inside `container`, and skip `setScene` when `scene_key` matches the scene
    /// already uploaded on the warm renderer.
    pub fn acquire_pooled_with_meshes(
        module: &RendererModule,
        container: crate::dom::Element,
        attrs: CanvasAttributes<'_>,
        request: super::PooledSceneRequest<'_>,
        status: Status,
    ) -> Result<Self, String> {
        let constructor = module.renderer_constructor()?;
        // Wrap the canvas in its leased host before any fallible step so an early
        // `Err` disposes the renderer and its WebGL2 context instead of leaking them.
        let mut retained_camera = None;
        let host = if let Some(canvas) = take_warm(
            &constructor,
            request.scene_key.as_deref(),
            request.case_scene,
        ) {
            let reuse_scene =
                request.scene_key.is_some() && *canvas.scene_key.borrow() == request.scene_key;
            let same_ready_case = request
                .case_scene
                .is_some_and(|scene| canvas.has_ready_case_scene(scene));
            if same_ready_case {
                retained_camera = canvas.camera_command();
            }
            Self::reacquire(canvas, status, same_ready_case || reuse_scene)?
        } else {
            let element: HtmlCanvasElement = web_sys::window()
                .and_then(|window| window.document())
                .ok_or("Renderer document unavailable")?
                .create_element("canvas")
                .map_err(js_error)?
                .dyn_into()
                .map_err(|_| "Created 3D element is not a canvas".to_string())?;
            Self::construct(constructor, element, status)?
        };
        let reuse_scene =
            request.scene_key.is_some() && *host.canvas.scene_key.borrow() == request.scene_key;
        host.set_canvas_attributes(attrs)?;
        attach_canvas_to_container(container.as_web_sys(), &host.canvas.element)
            .map_err(js_error)?;
        host.canvas.install().map_err(js_error)?;
        let initial_pose = request.initial_pose.or(retained_camera.as_deref());
        host.start(
            super::PooledSceneRequest {
                initial_pose,
                ..request
            },
            reuse_scene,
        )
    }

    /// Construct a fresh renderer on `element` under the first lease.
    fn construct(
        constructor: Function,
        element: HtmlCanvasElement,
        status: Status,
    ) -> Result<Self, String> {
        let window = web_sys::window().ok_or("Renderer window unavailable")?;
        let renderer = Reflect::construct(&constructor, &Array::of1(&element)).map_err(js_error)?;
        Ok(Self {
            canvas: Rc::new(Canvas {
                window,
                element,
                constructor,
                renderer: RefCell::new(renderer),
                status: RefCell::new(status),
                saved_scene_source: RefCell::new(None),
                packets: RefCell::new([None, None, None, None]),
                scene_base_valid: Cell::new(false),
                live_proxies: RefCell::new(None),
                live_proxy_ptrs: RefCell::new(Vec::new()),
                lease: Cell::new(1),
                sequence: Cell::new(0),
                renderer_sequence: Cell::new(0),
                scene_key: RefCell::new(None),
                case_scope: RefCell::new(None),
                case_pcb_ready: Cell::new(false),
                disposed: Cell::new(false),
                parked: Cell::new(false),
                lost: Cell::new(false),
                submissions: Cell::new(0),
                scene_submissions: Cell::new(0),
                body_patches: Cell::new(0),
                frame: Cell::new(None),
                frame_callback: RefCell::new(None),
                observer: RefCell::new(None),
                listeners: RefCell::new(Vec::new()),
                dpr: RefCell::new(None),
                last_css_size: Cell::new((0.0, 0.0)),
                interactive: Cell::new(false),
                coarse_pointer_synced: Cell::new(None),
                last_display_state: RefCell::new(None),
            }),
            lease: 1,
        })
    }

    /// Take a new lease on a parked warm canvas and forget the previous view's
    /// per-mount state: its focus, handles and camera placement (in the
    /// renderer and in the replay packets) and its debug counters. The
    /// uploaded scene and its replay source stay for warm reuse. A reused
    /// scene retains its display state until `start` applies any new state.
    /// The parked canvas keeps its CSS size for same-size reattachment.
    fn reacquire(canvas: Rc<Canvas>, status: Status, keep_state: bool) -> Result<Self, String> {
        let lease = canvas.lease.get().wrapping_add(1);
        canvas.lease.set(lease);
        canvas.parked.set(false);
        canvas.listeners.borrow_mut().clear();
        canvas.sequence.set(0);
        canvas.submissions.set(0);
        canvas.scene_submissions.set(0);
        canvas.body_patches.set(0);
        canvas.interactive.set(false);
        *canvas.status.borrow_mut() = status;
        let host = Self { canvas, lease };
        let c = &host.canvas;
        {
            let mut packets = c.packets.borrow_mut();
            if !keep_state {
                packets[1] = None;
            }
            packets[2] = None;
            packets[3] = None;
        }
        clear_live_proxies(c);
        for name in [
            "data-render-submissions",
            "data-scene-submissions",
            "data-body-patches",
        ] {
            c.element.remove_attribute(name).map_err(js_error)?;
        }
        if keep_state {
            c.call("resetTransientView", &[]).map_err(js_error)?;
        } else {
            c.last_display_state.borrow_mut().take();
            c.call("resetView", &[]).map_err(js_error)?;
        }
        // A lease taken over mid-gesture must not leave the renderer stuck in
        // interactive mode (which would permanently disable its SSAA pass).
        if c.has_method("setInteractive") {
            c.call("setInteractive", &[false.into()])
                .map_err(js_error)?;
        }
        Ok(host)
    }

    /// Upload (or reuse) the first scene, size the backing buffer, place the
    /// camera and mark the canvas active.
    fn start(
        self,
        request: super::PooledSceneRequest<'_>,
        reuse_scene: bool,
    ) -> Result<Self, String> {
        let super::PooledSceneRequest {
            input,
            meshes,
            sequence,
            scene_key,
            case_scene,
            initial_pose,
            initial_display_state,
        } = request;
        let retain_case = self.canvas.defer_case_scene(case_scene);
        let reused = reuse_scene || retain_case;
        let keep_camera =
            input.get("keepCamera").and_then(serde_json::Value::as_bool) == Some(true);
        // An empty renderer fits its first scene even when later updates to
        // that scene should preserve the camera.
        let needs_fit = reused || (keep_camera && self.canvas.scene_base_valid.get());
        if reused {
            self.canvas.sequence.set(sequence);
            if !retain_case {
                let state = initial_display_state.or_else(|| {
                    self.canvas
                        .last_display_state
                        .borrow()
                        .is_some()
                        .then(|| serde_json::json!({}))
                });
                if let Some(state) = state
                    && !self.display_matches(&state)
                {
                    self.set_display_state(state)?;
                }
            }
        } else {
            // The renderer's initial fit uses the backing buffer's aspect ratio.
            self.canvas.resize().map_err(js_error)?;
            // Apply the initial display state on an empty renderer before
            // `setScene` so `accept_scene` runs `apply_state` once in the real
            // mode instead of twice (default state then `use_renderer_updates`).
            if let Some(state) = initial_display_state {
                self.set_display_state(state)?;
            }
            if !self
                .submit_scene_with_meshes_keyed(input, meshes, sequence, scene_key, case_scene)?
            {
                return Err("The renderer rejected its initial scene".into());
            }
        }
        // Zero-reflow warm mount: a reused scene keeps its valid backing
        // buffer, so skip the synchronous `resize()` here. The installed
        // `ResizeObserver` (and its pre-draw follow-up) still corrects any
        // size drift without forcing layout inside the Dioxus mount.
        let backing_warm = self.canvas.element.width() > 1 && self.canvas.element.height() > 1;
        if reused && !backing_warm {
            self.canvas.resize().map_err(js_error)?;
        }
        if let Some(pose) = initial_pose {
            self.view(pose)?;
        } else if needs_fit {
            self.fit()?;
        }
        self.canvas.mark("active").map_err(js_error)?;
        Ok(self)
    }

    /// Detach the `<canvas>` from the DOM and keep the WebGL2 context, compiled
    /// shaders, and uploaded GPU meshes warm in a bounded 3-slot
    /// (`WARM_POOL_CAPACITY`) pool for instant reattach on the next 3D mount.
    /// Falls back to `dispose()` if the context is lost or already disposed,
    /// and leaves a canvas another view has since re-acquired alone. An
    /// unkeyed scratch canvas (Parts/draft) never evicts a keyed warm scene:
    /// when the pool is already full of keyed canvases it is disposed
    /// immediately instead of parking.
    pub fn park(&self) -> Result<(), String> {
        let c = &self.canvas;
        if !self.current() || c.disposed.get() || c.parked.get() {
            return Ok(());
        }
        if c.lost.get() {
            return self.dispose();
        }
        // Decide before touching the DOM: an unkeyed scratch canvas must not
        // clobber keyed warm scenes when the pool is already full of them.
        let dispose_instead = WARM_POOL.with(|pool| {
            let pool = pool.borrow();
            let keyed: Vec<bool> = pool
                .iter()
                .filter(|existing| !Rc::ptr_eq(existing, c))
                .map(|canvas| canvas.scene_key.borrow().is_some())
                .collect();
            matches!(
                park_placement(&keyed, c.scene_key.borrow().is_some()),
                ParkPlacement::Dispose
            )
        });
        if dispose_instead {
            return self.dispose();
        }
        c.parked.set(true);
        if let Some((observer, _)) = c.observer.borrow_mut().take() {
            observer.disconnect();
        }
        c.listeners.borrow_mut().clear();
        c.dpr.borrow_mut().take();
        let _ = c.cancel_frame();
        c.frame_callback.borrow_mut().take();
        *c.status.borrow_mut() = Rc::new(|_| {});
        c.element.remove();
        let _ = c.mark("parked");
        if let Ok(listener) = c.listen(c.element.as_ref(), "webglcontextlost") {
            c.listeners.borrow_mut().push(listener);
        }
        let evicted = WARM_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            pool.retain(|existing| !Rc::ptr_eq(existing, c));
            let keyed: Vec<bool> = pool
                .iter()
                .map(|canvas| canvas.scene_key.borrow().is_some())
                .collect();
            // Re-checked above on an unmodified pool; only a keyed park with
            // room, or an eviction choice, can reach this insert.
            let evict = match park_placement(&keyed, c.scene_key.borrow().is_some()) {
                ParkPlacement::Park { evict } => evict,
                ParkPlacement::Dispose => None,
            };
            let evicted = evict.map(|pos| pool.remove(pos));
            pool.push(Rc::clone(c));
            evicted
        });
        if let Some(previous) = evicted {
            previous.parked.set(false);
            let _ = dispose_canvas(&previous);
        }
        Ok(())
    }

    pub fn dispose(&self) -> Result<(), String> {
        if !self.current() {
            return Ok(());
        }
        if self.canvas.parked.replace(false) {
            WARM_POOL.with(|pool| {
                pool.borrow_mut()
                    .retain(|warm| !Rc::ptr_eq(warm, &self.canvas));
            });
        }
        dispose_canvas(&self.canvas)
    }

    /// Test seam for the page suite's renderer tests: the DPR media query listener,
    /// so tests can replace it without reaching into the private host tuple field.
    pub fn dpr_media_query(&self) -> Option<web_sys::MediaQueryList> {
        self.canvas
            .dpr
            .borrow()
            .as_ref()
            .and_then(|entry| entry.0.clone().dyn_into().ok())
    }
}

fn dispose_canvas(c: &Canvas) -> Result<(), String> {
    if c.disposed.replace(true) {
        return Ok(());
    }
    if let Some((observer, _)) = c.observer.borrow_mut().take() {
        observer.disconnect();
    }
    c.listeners.borrow_mut().clear();
    c.dpr.borrow_mut().take();
    c.scene_key.borrow_mut().take();
    c.case_scope.borrow_mut().take();
    c.case_pcb_ready.set(false);
    c.last_display_state.borrow_mut().take();
    c.scene_base_valid.set(false);
    c.saved_scene_source.borrow_mut().take();
    c.packets.replace([None, None, None, None]);
    clear_live_proxies(c);
    let errors: Vec<_> = [
        c.cancel_frame(),
        release_renderer(&c.renderer.borrow()),
        release_context(&c.element),
    ]
    .into_iter()
    .filter_map(Result::err)
    .map(js_error)
    .collect();
    c.frame_callback.borrow_mut().take();
    c.mark(if errors.is_empty() {
        "disposed"
    } else {
        "dispose-failed"
    })
    .map_err(js_error)?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

impl Drop for RendererPageHost {
    fn drop(&mut self) {
        if !self.current() || self.canvas.parked.get() {
            return;
        }
        if let Err(error) = self.dispose() {
            self.canvas.emit_status(RendererStatus::Error(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::poll;
    use gloo_timers::future::TimeoutFuture;
    use wasm_bindgen_test::wasm_bindgen_test;

    struct EmptyPool;

    impl Drop for EmptyPool {
        fn drop(&mut self) {
            clear_warm_pool();
        }
    }

    fn test_constructor() -> Function {
        Function::new_with_args(
            "canvas",
            r#"
            this.steps = [];
            this.resets = this.disposals = 0;
            this.warmProgramsStep = step => {
                this.steps.push(step);
                return step < 7;
            };
            this.resetWarmScene = () => { ++this.resets; };
            this.dispose = () => { ++this.disposals; };
            this.free = this.resetView = this.resetTransientView = () => {};
            this.calls = [];
            this.setScene = () => { this.calls.push("scene"); return true; };
            this.resize = () => this.calls.push("resize");
            this.fit = () => this.calls.push("fit");
            this.view = () => this.calls.push("view");
            "#,
        )
    }

    fn property(value: &JsValue, name: &str) -> JsValue {
        Reflect::get(value, &name.into()).unwrap()
    }

    fn test_host(constructor: &Function) -> RendererPageHost {
        ScratchWarming::new(constructor.clone()).unwrap().host
    }

    fn park_scene(constructor: &Function, key: &str) -> Rc<Canvas> {
        let host = test_host(constructor);
        *host.canvas.scene_key.borrow_mut() = Some(key.into());
        host.park().unwrap();
        Rc::clone(&host.canvas)
    }

    #[wasm_bindgen_test]
    async fn mount_claims_partial_warmup_after_keyed_hits_and_before_eviction() {
        clear_warm_pool();
        let _pool = EmptyPool;
        let constructor = test_constructor();
        let mut warming = std::pin::pin!(warm_scratch_canvas(constructor.clone(), || true));
        assert!(poll!(&mut warming).is_pending());
        TimeoutFuture::new(0).await;
        assert!(poll!(&mut warming).is_pending());

        let scratch =
            SCRATCH_WARMING.with_borrow(|slot| Rc::clone(&slot.as_ref().unwrap().host.canvas));
        let renderer = scratch.renderer.borrow().clone();
        let steps: Array = property(&renderer, "steps").unchecked_into();
        assert_eq!(steps.to_vec(), [JsValue::from(0)]);
        assert!(has_parked_scratch_canvas());

        let layout = park_scene(&constructor, "layout");
        park_scene(&constructor, "keycaps");
        park_scene(&constructor, "old-case");
        let exact = take_warm(&constructor, Some("layout"), None).unwrap();
        assert!(Rc::ptr_eq(&exact, &layout));
        let exact = RendererPageHost::reacquire(exact, Rc::new(|_| {}), true).unwrap();
        exact.park().unwrap();

        let adopted = take_warm(&constructor, Some("new-case"), None).unwrap();
        assert!(Rc::ptr_eq(&adopted, &scratch));
        let adopted = RendererPageHost::reacquire(adopted, Rc::new(|_| {}), false).unwrap();
        warming.await;
        assert!(!has_parked_scratch_canvas());
        assert_eq!(steps.to_vec(), [JsValue::from(0)]);
        assert_eq!(property(&renderer, "resets").as_f64(), Some(1.0));
        assert_eq!(property(&renderer, "disposals").as_f64(), Some(0.0));

        adopted.park().unwrap();
        for key in ["layout", "keycaps", "old-case"] {
            assert!(has_parked_scene(key));
        }
        assert_eq!(property(&renderer, "disposals").as_f64(), Some(1.0));
        drop(adopted);
        assert_eq!(property(&renderer, "disposals").as_f64(), Some(1.0));
    }

    #[wasm_bindgen_test]
    async fn project_close_stops_shader_steps_and_releases_scratch() {
        clear_warm_pool();
        let _pool = EmptyPool;
        let constructor = test_constructor();
        let live = Cell::new(true);
        let mut warming = Box::pin(warm_scratch_canvas(constructor, || live.get()));
        assert!(poll!(&mut warming).is_pending());
        live.set(false);
        warming.await;

        let renderer = SCRATCH_WARMING
            .with_borrow(|slot| slot.as_ref().unwrap().host.canvas.renderer.borrow().clone());
        let steps: Array = property(&renderer, "steps").unchecked_into();
        assert_eq!(steps.length(), 0);
        assert!(has_parked_scratch_canvas());
        clear_warm_pool();
        assert!(!has_parked_scratch_canvas());
        assert_eq!(property(&renderer, "disposals").as_f64(), Some(1.0));
    }

    #[wasm_bindgen_test]
    async fn full_pool_preserves_partial_warmup_for_later_adoption() {
        clear_warm_pool();
        let _pool = EmptyPool;
        let constructor = test_constructor();
        let mut warming = std::pin::pin!(warm_scratch_canvas(constructor.clone(), || true));
        assert!(poll!(&mut warming).is_pending());
        TimeoutFuture::new(0).await;
        assert!(poll!(&mut warming).is_pending());
        let scratch =
            SCRATCH_WARMING.with_borrow(|slot| Rc::clone(&slot.as_ref().unwrap().host.canvas));

        // The pool fills with keyed scenes mid-warm (rapid 3D tab toggles).
        for key in ["layout", "keycaps", "case"] {
            park_scene(&constructor, key);
        }
        // The next warm step ends this task but keeps the partial warmup in
        // the slot instead of disposing it...
        TimeoutFuture::new(0).await;
        assert!(poll!(&mut warming).is_ready());
        let kept = SCRATCH_WARMING
            .with_borrow(|slot| slot.as_ref().map(|kept| Rc::clone(&kept.host.canvas)));
        assert!(kept.is_some_and(|kept| Rc::ptr_eq(&kept, &scratch)));
        // ...without touching the parked keyed scenes.
        for key in ["layout", "keycaps", "case"] {
            assert!(has_parked_scene(key));
        }
        assert!(has_parked_scratch_canvas());

        // A later keyed mount (e.g. Layout 3D) still adopts the partial
        // warmup despite the full pool.
        let adopted = take_warm(&constructor, Some("procedural-layout"), None).unwrap();
        assert!(Rc::ptr_eq(&adopted, &scratch));
    }

    #[wasm_bindgen_test]
    fn initial_scene_fits_at_the_canvas_size_and_explicit_camera_requests_still_work() {
        for (existing_scene, keep_camera, pose, expected) in [
            (false, false, None, vec!["resize", "scene"]),
            (false, true, None, vec!["resize", "scene"]),
            (true, true, None, vec!["resize", "scene", "fit"]),
            (false, true, Some("top"), vec!["resize", "scene", "view"]),
        ] {
            let host = test_host(&test_constructor());
            host.canvas.scene_base_valid.set(existing_scene);
            let host = host
                .start(
                    super::super::PooledSceneRequest {
                        input: serde_json::json!({"keepCamera": keep_camera}),
                        meshes: None,
                        sequence: 1,
                        scene_key: None,
                        case_scene: None,
                        initial_pose: pose,
                        initial_display_state: None,
                    },
                    false,
                )
                .unwrap();
            let renderer = host.canvas.renderer.borrow();
            let calls: Array = property(&renderer, "calls").unchecked_into();
            assert_eq!(
                calls
                    .iter()
                    .map(|value| value.as_string().unwrap())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}
