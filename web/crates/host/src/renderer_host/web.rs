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

/// Preload the packaged renderer JS/WASM module into the shared cache without
/// creating a canvas or WebGL2 context.
pub async fn prewarm_renderer_module() {
    let _ = renderer_module().await;
}

/// Whether an unkeyed scratch canvas is already parked in the warm pool.
pub fn has_parked_scratch_canvas() -> bool {
    WARM_POOL.with(|pool| {
        pool.borrow().iter().any(|canvas| {
            !canvas.disposed.get() && !canvas.lost.get() && canvas.scene_key.borrow().is_none()
        })
    })
}

/// Build an unkeyed scratch WebGL2 canvas, compile its shader programs across
/// a yield boundary (to keep LoAF small), and park it in `WARM_POOL` without
/// ever evicting a keyed scene canvas.
pub async fn prewarm_scratch_canvas() {
    let should_skip = WARM_POOL.with(|pool| {
        let pool = pool.borrow();
        pool.len() >= WARM_POOL_CAPACITY
            || pool.iter().any(|canvas| {
                !canvas.disposed.get() && !canvas.lost.get() && canvas.scene_key.borrow().is_none()
            })
    });
    if should_skip {
        return;
    }
    let Some(module) = cached_renderer_module() else {
        return;
    };
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(element) = document
        .create_element("canvas")
        .and_then(|el| el.dyn_into::<HtmlCanvasElement>().map_err(JsValue::from))
    else {
        return;
    };
    element.set_width(8);
    element.set_height(8);
    let Ok(constructor) = module.renderer_constructor() else {
        return;
    };
    let Ok(host) = RendererPageHost::construct(constructor, element, Rc::new(|_| {})) else {
        return;
    };
    let canvas = host.canvas.clone();
    // Yield between WebGL2 context creation and shader compilation so neither
    // task spikes LoAF on its own.
    gloo_timers::future::TimeoutFuture::new(0).await;
    let pool_full_or_has_scratch = || {
        WARM_POOL.with(|pool| {
            let pool = pool.borrow();
            pool.len() >= WARM_POOL_CAPACITY
                || pool.iter().any(|existing| {
                    !existing.disposed.get()
                        && !existing.lost.get()
                        && existing.scene_key.borrow().is_none()
                })
        })
    };
    if pool_full_or_has_scratch() || canvas.disposed.get() || canvas.lost.get() {
        let _ = dispose_canvas(&canvas);
        return;
    }
    if canvas.has_method("warmProgramsStep") {
        // One or two programs per step with a yield between them, so the
        // warm-up never lands as a single ~80 ms main-thread task.
        let mut step = 0_u32;
        loop {
            match host.call("warmProgramsStep", &[step.into()]) {
                Ok(more) if more.as_bool() == Some(true) => step += 1,
                Ok(_) => break,
                Err(_) => {
                    let _ = dispose_canvas(&canvas);
                    return;
                }
            }
            gloo_timers::future::TimeoutFuture::new(0).await;
            // Another prewarm may have parked a scratch canvas meanwhile.
            if pool_full_or_has_scratch() || canvas.disposed.get() || canvas.lost.get() {
                let _ = dispose_canvas(&canvas);
                return;
            }
        }
        if pool_full_or_has_scratch() {
            let _ = dispose_canvas(&canvas);
            return;
        }
    } else if canvas.has_method("warmPrograms") && host.call("warmPrograms", &[]).is_err() {
        let _ = dispose_canvas(&canvas);
        return;
    }
    let _ = canvas.mark("parked");
    if let Ok(listener) = canvas.listen(canvas.element.as_ref(), "webglcontextlost") {
        canvas.listeners.borrow_mut().push(listener);
    }
    canvas.parked.set(true);
    WARM_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < WARM_POOL_CAPACITY {
            pool.push(canvas);
        } else {
            canvas.parked.set(false);
            let _ = dispose_canvas(&canvas);
        }
    });
    drop(host);
}
use packets::{Canvas, clear_live_proxies};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlCanvasElement;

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
}

/// Dispose and release all parked warm WebGL2 renderer hosts.
pub fn clear_warm_pool() {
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
    loop {
        let warm = WARM_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            // 1. Exact scene_key hit: instant reuse with zero `setScene` upload.
            if let Some(key) = scene_key
                && let Some(pos) = pool
                    .iter()
                    .rposition(|canvas| canvas.scene_key.borrow().as_deref() == Some(key))
            {
                return Some(pool.remove(pos));
            }
            // A changed Case projection can reuse the complete same-location
            // scene and its GPU buffers while the new PCB is being prepared.
            if let Some(scene) = case_scene
                && let Some(pos) = pool.iter().rposition(|canvas| canvas.has_case_scene(scene))
            {
                return Some(pool.remove(pos));
            }
            // Otherwise prefer an unkeyed scratch canvas (e.g. Parts/draft) so
            //    we never clobber a keyed Case/Layout 3D canvas that is still warm.
            if let Some(pos) = pool
                .iter()
                .rposition(|canvas| canvas.scene_key.borrow().is_none())
            {
                return Some(pool.remove(pos));
            }
            // An unkeyed scratch mount leaves parked keyed scenes alone even
            // when the pool is full. It can dispose its own canvas on unmount.
            if scene_key.is_none() || pool.len() < WARM_POOL_CAPACITY {
                return None;
            }
            // 4. Pool is full of other keyed scenes: evict the oldest (LRU) slot.
            Some(pool.remove(0))
        })?;
        let reusable = Object::is(warm.constructor.as_ref(), constructor.as_ref())
            && !warm.disposed.get()
            && !warm.lost.get();
        if reusable {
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
    canvas.set_attribute("style", "width:100%;height:100%;display:block")?;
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
            let keep_state = same_ready_case
                || reuse_scene
                    && request.initial_display_state.as_ref().is_some_and(|state| {
                        canvas.last_display_state.borrow().as_ref() == Some(state)
                    });
            Self::reacquire(canvas, status, keep_state)?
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
                last_display_state: RefCell::new(None),
            }),
            lease: 1,
        })
    }

    /// Take a new lease on a parked warm canvas and forget the previous view's
    /// per-mount state: its focus, handles and camera placement (in the
    /// renderer and in the replay packets) and its debug counters. The
    /// uploaded scene and its replay source stay for warm reuse. When
    /// `keep_state` holds (a warm scene reuse with an identical display
    /// state), the renderer's display state and its replay packet are kept
    /// and `resetView`'s state wipe is skipped. The parked canvas keeps its
    /// measured CSS size so a same-size reattach resizes nothing.
    fn reacquire(canvas: Rc<Canvas>, status: Status, keep_state: bool) -> Result<Self, String> {
        let lease = canvas.lease.get().wrapping_add(1);
        canvas.lease.set(lease);
        canvas.parked.set(false);
        canvas.listeners.borrow_mut().clear();
        canvas.sequence.set(0);
        canvas.submissions.set(0);
        canvas.scene_submissions.set(0);
        canvas.body_patches.set(0);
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
        if reuse_scene || retain_case {
            self.canvas.sequence.set(sequence);
        } else {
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
        if !((reuse_scene || retain_case) && backing_warm) {
            self.canvas.resize().map_err(js_error)?;
        }
        if let Some(pose) = initial_pose {
            self.view(pose)?;
        } else {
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
