//! Packaged renderer initialization and lifetime of a canvas attachment.
use super::{
    CanvasAttributes, CaseCanvasScene, CaseSceneBase, HighlightSeverity, LivePreviewBuffers,
    ParkPlacement, ProjectedPoint, RendererStatus, SceneMeshBuffers, SceneMeshEntry, Status,
    WARM_POOL_CAPACITY, body_patch::BodyPatch, model_reuse::retained_models, park_placement,
    parse_css_color,
};
use crate::dom::js_error;
use boardstudio_application::Scope;
use boardstudio_model::model::{Contour, PcbModel, PcbSurface, Pose2, Vec2};
use js_sys::{Array, Float32Array, Function, JSON, Object, Promise, Reflect};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Event, EventTarget, HtmlCanvasElement, ResizeObserver, Window};

type Callback = Closure<dyn FnMut(Event)>;
type Observer = (ResizeObserver, Closure<dyn FnMut()>);
type Frame = Closure<dyn FnMut()>;
type SavedScene = (Value, SceneMeshBuffers, u64);

/// A view's lease on a (possibly pooled) renderer canvas. Parking returns the
/// canvas to the warm pool; once another view re-acquires it, the canvas lease
/// moves on and every call through this stale wrapper — including `Drop`,
/// `park` and `dispose` — leaves the new view's live renderer alone.
pub struct RendererPageHost {
    canvas: Rc<Canvas>,
    lease: u64,
}

struct Canvas {
    element: HtmlCanvasElement,
    window: Window,
    constructor: Function,
    renderer: RefCell<JsValue>,
    status: RefCell<Status>,
    // Rebuild typed scene packets from Rust on context restoration. Slot zero
    // keeps legacy meshless submissions, followed by state, handles and preview.
    saved_scene_source: RefCell<Option<SavedScene>>,
    packets: RefCell<[Option<JsValue>; 4]>,
    scene_base_valid: Cell<bool>,
    // Last live-preview `proxies` array sent this gesture, re-attached to the
    // saved replay packet when pose-only wire frames omit it (renderer retains
    // the upload), so context restoration still replays a self-contained frame.
    live_proxies: RefCell<Option<JsValue>>,
    // Pointer identity of the last uploaded proxy buffers (positions/normals
    // data pointers plus ids). Move frames whose proxies are pointer-identical
    // omit `"proxies"` from the wire packet so GPU buffers are reused with
    // zero TypedArray copies. Cleared wherever `live_proxies` is.
    live_proxy_ptrs: RefCell<Vec<LiveProxyIdentity>>,
    // Bumped on every (re-)acquire; only the `RendererPageHost` holding the
    // current lease may drive, park or dispose this canvas.
    lease: Cell<u64>,
    // Per-mount caller sequence guard (resets on warm reattach).
    sequence: Cell<u64>,
    // Strictly monotonic revision stamped for the underlying WASM `Renderer` across warm reattaches.
    renderer_sequence: Cell<u64>,
    // Identity of the last accepted scene uploaded to this `Renderer`.
    scene_key: RefCell<Option<String>>,
    // Physical owner of the accepted, complete Case PCB currently on this canvas.
    case_scope: RefCell<Option<Scope>>,
    disposed: Cell<bool>,
    parked: Cell<bool>,
    lost: Cell<bool>,
    submissions: Cell<u32>,
    // Accepted full scenes and patches under the current lease.
    scene_submissions: Cell<u32>,
    body_patches: Cell<u32>,
    frame: Cell<Option<i32>>,
    frame_callback: RefCell<Option<Frame>>,
    observer: RefCell<Option<Observer>>,
    listeners: RefCell<Vec<Listener>>,
    dpr: RefCell<Option<Listener>>,
    last_css_size: Cell<(f64, f64)>,
    /// Last display state accepted by the pooled renderer. A warm reattach
    /// whose incoming display state matches skips `resetView`'s state wipe
    /// and the redundant `setState`, so warm mounts cost zero state uploads.
    last_display_state: RefCell<Option<Value>>,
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
pub fn has_parked_scene(key: &str) -> bool {
    WARM_POOL.with(|pool| {
        pool.borrow()
            .iter()
            .any(|canvas| canvas.scene_key.borrow().as_deref() == Some(key))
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

const PACKETS: [&str; 4] = ["setScene", "setState", "setHandles", "setLivePreview"];

struct Listener(EventTarget, &'static str, Callback);

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self
            .0
            .remove_event_listener_with_callback(self.1, self.2.as_ref().unchecked_ref());
    }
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
        host.start(input, None, sequence, None, None, false, None)
    }

    /// Acquire a warm pooled WebGL2 `<canvas>` (or create a fresh one), attach it
    /// inside `container`, and skip `setScene` when `scene_key` matches the scene
    /// already uploaded on the warm renderer.
    #[allow(clippy::too_many_arguments)]
    pub fn acquire_pooled_with_meshes(
        module: &RendererModule,
        container: crate::dom::Element,
        attrs: CanvasAttributes<'_>,
        input: serde_json::Value,
        meshes: Option<&SceneMeshBuffers>,
        sequence: u64,
        scene_key: Option<String>,
        case_scene: Option<CaseCanvasScene<'_>>,
        initial_pose: Option<&str>,
        initial_display_state: Option<Value>,
        status: Status,
    ) -> Result<Self, String> {
        let constructor = module.renderer_constructor()?;
        // Wrap the canvas in its leased host before any fallible step so an early
        // `Err` disposes the renderer and its WebGL2 context instead of leaking them.
        let mut retained_camera = None;
        let host = if let Some(canvas) = take_warm(&constructor, scene_key.as_deref(), case_scene) {
            let reuse_scene = scene_key.is_some() && *canvas.scene_key.borrow() == scene_key;
            let same_case = case_scene.is_some_and(|scene| canvas.has_case_scene(scene));
            if same_case {
                retained_camera = canvas.camera_command();
            }
            let keep_state = same_case
                || reuse_scene
                    && initial_display_state.as_ref().is_some_and(|state| {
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
        let reuse_scene = scene_key.is_some() && *host.canvas.scene_key.borrow() == scene_key;
        host.set_canvas_attributes(attrs)?;
        attach_canvas_to_container(container.as_web_sys(), &host.canvas.element)
            .map_err(js_error)?;
        host.canvas.install().map_err(js_error)?;
        host.start(
            input,
            meshes,
            sequence,
            scene_key,
            case_scene,
            reuse_scene,
            initial_pose.or(retained_camera.as_deref()),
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
    #[allow(clippy::too_many_arguments)]
    fn start(
        self,
        input: serde_json::Value,
        meshes: Option<&SceneMeshBuffers>,
        sequence: u64,
        scene_key: Option<String>,
        case_scene: Option<CaseCanvasScene<'_>>,
        reuse_scene: bool,
        initial_pose: Option<&str>,
    ) -> Result<Self, String> {
        let retain_case = self.canvas.defer_case_scene(case_scene);
        if reuse_scene || retain_case {
            self.canvas.sequence.set(sequence);
        } else if !self
            .submit_scene_with_meshes_keyed(input, meshes, sequence, scene_key, case_scene)?
        {
            return Err("The renderer rejected its initial scene".into());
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

    /// Keep the canvas's accessible name and Case marker in step with the view
    /// that currently holds it.
    pub fn set_canvas_attributes(&self, attrs: CanvasAttributes<'_>) -> Result<(), String> {
        if !self.current() {
            return Ok(());
        }
        apply_canvas_attrs(&self.canvas.element, attrs).map_err(js_error)
    }

    /// At mount, a keyed scene with zero submissions was retained from the pool.
    pub fn reused_initial_scene(&self) -> bool {
        self.canvas.scene_submissions.get() == 0 && self.scene_key().is_some()
    }

    /// The uploaded scene identity, when this host still holds the canvas lease.
    pub fn scene_key(&self) -> Option<String> {
        self.current()
            .then(|| self.canvas.scene_key.borrow().clone())
            .flatten()
    }

    pub fn submit_scene(&self, input: serde_json::Value, sequence: u64) -> Result<bool, String> {
        self.submit_scene_with_meshes_keyed(input, None, sequence, None, None)
    }

    pub fn submit_scene_with_meshes_keyed(
        &self,
        input: serde_json::Value,
        meshes: Option<&SceneMeshBuffers>,
        sequence: u64,
        scene_key: Option<String>,
        case_scene: Option<CaseCanvasScene<'_>>,
    ) -> Result<bool, String> {
        self.ensure_active()?;
        if sequence <= self.canvas.sequence.get() {
            return Err("Renderer scene sequence must increase".into());
        }
        self.canvas.sequence.set(sequence);
        if self.canvas.defer_case_scene(case_scene) {
            return Ok(false);
        }
        let renderer_sequence = self
            .canvas
            .renderer_sequence
            .get()
            .saturating_add(1)
            .max(sequence);
        self.canvas.renderer_sequence.set(renderer_sequence);
        let c = &self.canvas;
        let base_valid = c.scene_base_valid.replace(false);
        let patch = if base_valid && c.has_method("patchBodies") {
            let saved = c.saved_scene_source.borrow();
            saved
                .as_ref()
                .zip(meshes)
                .and_then(|((old_input, old_meshes, _), next)| {
                    BodyPatch::plan(old_input, old_meshes, &input, next)
                })
                .and_then(|delta| body_patch_packet(&input, delta, renderer_sequence).ok())
        } else {
            None
        };
        // Keep admission closed until a submission or context replay succeeds.
        c.scene_key.borrow_mut().take();
        let patched = patch.as_ref().is_some_and(|packet| {
            self.call("patchBodies", std::slice::from_ref(packet))
                .is_ok_and(|reply| reply.as_bool() == Some(true))
        });
        let retained =
            if base_valid && patch.is_none() && c.has_method("setSceneWithRetainedModels") {
                let saved = c.saved_scene_source.borrow();
                saved
                    .as_ref()
                    .zip(meshes)
                    .and_then(|((old_input, old_meshes, revision), next)| {
                        retained_models(old_input, old_meshes, &input, next)
                            .and_then(|retained| {
                                scene_packet(&input, meshes, renderer_sequence, &retained).ok()
                            })
                            .map(|packet| (packet, *revision))
                    })
            } else {
                None
            };
        let retained = retained.is_some_and(|(packet, revision)| {
            self.call(
                "setSceneWithRetainedModels",
                &[packet, (revision as f64).into()],
            )
            .is_ok_and(|reply| reply.as_bool() == Some(true))
        });
        let mut full_packet = None;
        let accepted = if patched || retained {
            true
        } else {
            let packet = scene_packet(&input, meshes, renderer_sequence, &[])?;
            let reply = self.call("setScene", std::slice::from_ref(&packet))?;
            full_packet = Some(packet);
            reply
                .as_bool()
                .ok_or("Renderer setScene returned no scene acceptance result")?
        };
        if accepted {
            *c.scene_key.borrow_mut() = scene_key;
            *c.case_scope.borrow_mut() = case_scene
                .filter(|case| case.pcb_ready)
                .map(|case| case.scope.clone());
            c.scene_base_valid.set(true);
            *c.saved_scene_source.borrow_mut() =
                meshes.map(|meshes| (input, meshes.clone(), renderer_sequence));
            // Scene acceptance returns live objects to their authored placement.
            {
                let mut packets = c.packets.borrow_mut();
                packets[0] = full_packet.filter(|_| meshes.is_none());
                packets[3] = None;
            }
            clear_live_proxies(c);
            let count = c.scene_submissions.get().saturating_add(1);
            c.scene_submissions.set(count);
            c.element
                .set_attribute("data-scene-submissions", &count.to_string())
                .map_err(js_error)?;
            if patched {
                let count = c.body_patches.get().saturating_add(1);
                c.body_patches.set(count);
                c.element
                    .set_attribute("data-body-patches", &count.to_string())
                    .map_err(js_error)?;
            }
            c.schedule().map_err(js_error)?;
        }
        Ok(accepted)
    }

    /// Whether the pooled renderer already holds `state` as its display
    /// state, so a warm mount can seed its tracking without a `setState`
    /// round-trip.
    pub fn display_matches(&self, state: &serde_json::Value) -> bool {
        self.current() && self.canvas.last_display_state.borrow().as_ref() == Some(state)
    }

    pub fn set_display_state(&self, state: serde_json::Value) -> Result<(), String> {
        let js_state = json_to_js(&state)?;
        self.call("setState", std::slice::from_ref(&js_state))?;
        *self.canvas.last_display_state.borrow_mut() = Some(state);
        self.canvas.save(1, js_state)
    }

    pub fn set_handles(&self, handles: serde_json::Value) -> Result<(), String> {
        let handles = json_to_js(&handles)?;
        self.call("setHandles", std::slice::from_ref(&handles))?;
        self.canvas.save(2, handles)
    }

    /// Pose the accepted scene for one live drag frame, or (`None`) return it to
    /// its accepted placement. The matrices cross as a copied `Float32Array`, never
    /// a view into WASM memory, so the replay packet survives memory growth.
    pub fn set_live_preview(&self, preview: Option<&LivePreviewBuffers>) -> Result<(), String> {
        let Some(preview) = preview else {
            self.call("setLivePreview", &[JsValue::NULL])?;
            self.canvas.packets.borrow_mut()[3] = None;
            clear_live_proxies(&self.canvas);
            return self.canvas.schedule().map_err(js_error);
        };
        let packet = Object::new();
        let ids = preview
            .ids
            .iter()
            .map(|id| JsValue::from_str(id))
            .collect::<Array>();
        Reflect::set(&packet, &"ids".into(), &ids).map_err(js_error)?;
        Reflect::set(
            &packet,
            &"matrices".into(),
            &Float32Array::from(preview.matrices.as_slice()),
        )
        .map_err(js_error)?;
        if let Some(outline) = &preview.board_outline {
            let contours = outline
                .contours
                .iter()
                .map(|contour| {
                    serde_json::json!({
                        "points": contour
                            .points
                            .iter()
                            .map(|[x, y]| serde_json::json!({ "x": x, "y": y }))
                            .collect::<Vec<_>>(),
                        "hole": contour.hole,
                    })
                })
                .collect::<Vec<_>>();
            let outline = json_to_js(&serde_json::json!({
                "contours": contours,
                "keepHoles": outline.keep_holes,
            }))?;
            Reflect::set(&packet, &"boardOutline".into(), &outline).map_err(js_error)?;
        }
        // Empty highlights/proxies stay off the wire: Layout packets keep their
        // pre-Wave-H shape, the renderer reads a missing `highlights` as no
        // tints, and a missing `proxies` as "keep the uploaded set" so pose-only
        // frames never resend mesh bytes.
        // A theme-token failure degrades to an untinted frame rather than
        // dropping the whole live frame (poses/proxies still land).
        let mut proxies_on_wire = false;
        // Proxy identity is only recorded after the renderer accepts the
        // frame; a rejected upload must not make later frames omit proxies.
        let mut uploaded_proxy_identity: Option<Vec<LiveProxyIdentity>> = None;
        if !preview.highlights.is_empty()
            && let Ok((red, amber)) = highlight_colors()
        {
            let highlights = Array::new_with_length(preview.highlights.len() as u32);
            for (index, highlight) in preview.highlights.iter().enumerate() {
                let entry = Object::new();
                Reflect::set(&entry, &"id".into(), &JsValue::from_str(&highlight.id))
                    .map_err(js_error)?;
                let color = match highlight.severity {
                    HighlightSeverity::Red => red,
                    HighlightSeverity::Amber => amber,
                };
                Reflect::set(
                    &entry,
                    &"color".into(),
                    &Float32Array::from(color.as_slice()),
                )
                .map_err(js_error)?;
                highlights.set(index as u32, entry.into());
            }
            Reflect::set(&packet, &"highlights".into(), &highlights).map_err(js_error)?;
        }
        if !preview.proxies.is_empty() {
            let identity = proxy_upload_identity(preview);
            let unchanged = self.canvas.live_proxy_ptrs.borrow().as_slice() == identity.as_slice();
            if !unchanged {
                let proxies = Array::new_with_length(preview.proxies.len() as u32);
                for (index, proxy) in preview.proxies.iter().enumerate() {
                    let entry = mesh_entry_to_js(&proxy.mesh, None, None).map_err(js_error)?;
                    // The mesh can name its source stack layer while the proxy
                    // id still addresses its independent live pose.
                    if proxy.mesh.id != proxy.id {
                        Reflect::set(
                            &entry,
                            &"explosionLayer".into(),
                            &proxy.mesh.id.as_str().into(),
                        )
                        .map_err(js_error)?;
                    }
                    Reflect::set(
                        entry.unchecked_ref::<Object>(),
                        &"id".into(),
                        &JsValue::from_str(&proxy.id),
                    )
                    .map_err(js_error)?;
                    proxies.set(index as u32, entry);
                }
                *self.canvas.live_proxies.borrow_mut() = Some(proxies.clone().into());
                uploaded_proxy_identity = Some(identity);
                Reflect::set(&packet, &"proxies".into(), &proxies).map_err(js_error)?;
                proxies_on_wire = true;
            }
        }
        let wire: JsValue = packet.clone().into();
        self.call("setLivePreview", std::slice::from_ref(&wire))?;
        if let Some(identity) = uploaded_proxy_identity {
            *self.canvas.live_proxy_ptrs.borrow_mut() = identity;
        }
        // Replay after context loss targets a fresh renderer with no retained
        // upload, so the saved packet re-attaches this gesture's proxies
        // whenever the wire frame omitted them (empty or pointer-identical).
        let saved =
            if !proxies_on_wire && let Some(proxies) = self.canvas.live_proxies.borrow().clone() {
                let replay = Object::assign(&Object::new(), &packet);
                Reflect::set(&replay, &"proxies".into(), &proxies).map_err(js_error)?;
                replay.into()
            } else {
                wire
            };
        self.canvas.save(3, saved)
    }

    pub fn orbit(&self, x: f64, y: f64) -> Result<(), String> {
        self.update("orbit", &[x.into(), y.into()]).map(|_| ())
    }

    pub fn pan(&self, dx_css: f64, dy_css: f64) -> Result<(), String> {
        let (_, css_height) = self.canvas_css_size();
        let scale = f64::from(self.canvas.element.height()) / css_height.max(1.0);
        self.update("pan", &[(dx_css * scale).into(), (dy_css * scale).into()])
            .map(|_| ())
    }

    pub fn space_pan_listeners(held: Rc<Cell<bool>>) -> [Option<crate::dom::DomEventListener>; 3] {
        use crate::dom;
        let keydown = dom::listen_window("keydown", false, {
            let held = held.clone();
            move |event| {
                let event: web_sys::KeyboardEvent = event.unchecked_into();
                if event.code() == "Space" {
                    let editing = dom::document_active_element().is_some_and(|element| {
                        dom::closest(&element, "input, textarea, select, [contenteditable]")
                            .is_some()
                    });
                    held.set(!editing && !event.default_prevented());
                }
            }
        });
        // Clear even if a focused control consumes the keyup.
        let keyup = dom::listen_window("keyup", true, {
            let held = held.clone();
            move |event| {
                let event: web_sys::KeyboardEvent = event.unchecked_into();
                if event.code() == "Space" {
                    held.set(false);
                }
            }
        });
        let blur = dom::listen_window("blur", false, move |_| held.set(false));
        [keydown, keyup, blur]
    }

    pub fn zoom(&self, factor: f64) -> Result<(), String> {
        self.update("zoom", &[factor.into()]).map(|_| ())
    }

    pub fn view(&self, preset: &str) -> Result<(), String> {
        self.update("view", &[preset.into()]).map(|_| ())
    }

    pub fn fit(&self) -> Result<(), String> {
        self.update("fit", &[]).map(|_| ())
    }

    /// The renderer's live camera as `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]`,
    /// or `None` when the renderer is inactive or reports a malformed pose.
    pub fn camera_pose(&self) -> Option<[f32; 7]> {
        self.active().then(|| self.canvas.camera_pose()).flatten()
    }

    pub fn focus_objects(&self, ids: &[String]) -> Result<bool, String> {
        let ids: Array = ids.iter().map(|id| JsValue::from_str(id)).collect();
        self.update("focusObjects", &[ids.into()])?
            .as_bool()
            .ok_or_else(|| "Renderer returned an invalid focus result".into())
    }

    pub fn pick_at_client(&self, x: f64, y: f64) -> Result<Option<String>, String> {
        let coords = self.coordinates(x, y)?;
        let hit = self.call("pick", &coords)?;
        if hit.is_null() || hit.is_undefined() {
            Ok(None)
        } else {
            hit.as_string()
                .map(Some)
                .ok_or_else(|| "Invalid renderer pick result".into())
        }
    }

    pub fn point_on_plane_at_client(
        &self,
        x: f64,
        y: f64,
        z: f32,
    ) -> Result<Option<[f32; 3]>, String> {
        let [x, y] = self.coordinates(x, y)?;
        let hit = self
            .call("pointOnPlane", &[x, y, z.into()])?
            .dyn_into::<Float32Array>()
            .map_err(|_| "Invalid renderer world point")?;
        match hit.length() {
            0 => Ok(None),
            3 => {
                let p = [hit.get_index(0), hit.get_index(1), hit.get_index(2)];
                p.iter()
                    .all(|v| v.is_finite())
                    .then_some(Some(p))
                    .ok_or_else(|| "Non-finite renderer world point".into())
            }
            _ => Err("Invalid renderer world point length".into()),
        }
    }

    pub fn project_points(&self, points: &[[f32; 3]]) -> Result<Vec<ProjectedPoint>, String> {
        if points.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_active()?;
        let canvas = &self.canvas.element;
        let rect = canvas.get_bounding_client_rect();
        let css_w = rect.width();
        let css_h = rect.height();
        let px_w = f64::from(canvas.width());
        let px_h = f64::from(canvas.height());
        if !css_w.is_finite()
            || !css_h.is_finite()
            || css_w <= 0.0
            || css_h <= 0.0
            || px_w <= 0.0
            || px_h <= 0.0
        {
            return Ok(vec![
                ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                };
                points.len()
            ]);
        }
        let mut coords = Vec::with_capacity(points.len() * 3);
        for p in points {
            coords.extend_from_slice(p);
        }
        let coords_js = Float32Array::from(coords.as_slice());
        let projected = self
            .call("projectPoints", &[coords_js.into()])?
            .dyn_into::<Float32Array>()
            .map_err(|_| "Invalid renderer projected points")?;
        let values = projected.to_vec();
        if values.len() != points.len().saturating_mul(3) {
            return Err("Invalid renderer projected points length".into());
        }
        let scale_x = css_w / px_w;
        let scale_y = css_h / px_h;
        let mut result = Vec::with_capacity(points.len());
        for chunk in values.as_chunks::<3>().0 {
            let px = f64::from(chunk[0]);
            let py = f64::from(chunk[1]);
            let visible = chunk[2] > 0.5 && px.is_finite() && py.is_finite();
            if visible {
                result.push(ProjectedPoint {
                    x: px * scale_x,
                    y: py * scale_y,
                    visible: true,
                });
            } else {
                result.push(ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                });
            }
        }
        Ok(result)
    }

    pub fn canvas_css_size(&self) -> (f64, f64) {
        if !self.active() {
            return (0.0, 0.0);
        }
        let rect = self.canvas.element.get_bounding_client_rect();
        let width = rect.width();
        let height = rect.height();
        if width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0 {
            (width, height)
        } else {
            (0.0, 0.0)
        }
    }

    fn coordinates(&self, x: f64, y: f64) -> Result<[JsValue; 2], String> {
        let canvas = &self.canvas.element;
        let rect = canvas.get_bounding_client_rect();
        let x = (x - rect.left()) * f64::from(canvas.width()) / rect.width();
        let y = (y - rect.top()) * f64::from(canvas.height()) / rect.height();
        (x.is_finite() && y.is_finite())
            .then(|| [x.into(), y.into()])
            .ok_or_else(|| "Renderer pointer coordinates are invalid".into())
    }

    /// Whether this wrapper still holds the canvas lease (a re-acquire moves it on).
    fn current(&self) -> bool {
        self.lease == self.canvas.lease.get()
    }

    fn active(&self) -> bool {
        self.current() && self.canvas.active()
    }

    fn ensure_active(&self) -> Result<(), String> {
        self.active()
            .then_some(())
            .ok_or_else(|| "3D view is unavailable".into())
    }

    fn call(&self, method: &str, args: &[JsValue]) -> Result<JsValue, String> {
        self.ensure_active()?;
        self.canvas.call(method, args).map_err(js_error)
    }

    fn update(&self, method: &str, args: &[JsValue]) -> Result<JsValue, String> {
        let value = self.call(method, args)?;
        self.canvas.schedule().map_err(js_error)?;
        Ok(value)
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

impl RendererPageHost {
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

impl Canvas {
    fn has_case_scene(&self, scene: CaseCanvasScene<'_>) -> bool {
        self.scene_key.borrow().is_some()
            && self
                .case_scope
                .borrow()
                .as_ref()
                .is_some_and(|scope| scope.same_location(scene.scope))
    }

    fn defer_case_scene(&self, scene: Option<CaseCanvasScene<'_>>) -> bool {
        scene.is_some_and(|scene| !scene.pcb_ready && self.has_case_scene(scene))
    }

    fn camera_pose(&self) -> Option<[f32; 7]> {
        let pose = self
            .call("cameraPose", &[])
            .ok()?
            .dyn_into::<Float32Array>()
            .ok()?;
        let pose: [f32; 7] = pose.to_vec().try_into().ok()?;
        pose.iter().all(|value| value.is_finite()).then_some(pose)
    }

    fn camera_command(&self) -> Option<String> {
        let [x, y, z, yaw, pitch, distance, fov] = self.camera_pose()?;
        Some(format!("pose:{x},{y},{z},{yaw},{pitch},{distance},{fov}"))
    }

    fn emit_status(&self, event: RendererStatus) {
        let cb = self.status.borrow().clone();
        cb(event);
    }

    fn active(&self) -> bool {
        !self.disposed.get() && !self.parked.get() && !self.lost.get()
    }

    fn call(&self, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
        call(&self.renderer.borrow(), name, args)
    }

    fn has_method(&self, method: &str) -> bool {
        Reflect::get(&self.renderer.borrow(), &method.into()).is_ok_and(|value| value.is_function())
    }

    fn save(&self, slot: usize, value: JsValue) -> Result<(), String> {
        self.packets.borrow_mut()[slot] = Some(value);
        self.schedule().map_err(js_error)
    }

    fn mark(&self, state: &str) -> Result<(), JsValue> {
        self.element.set_attribute("data-renderer-state", state)
    }

    fn weak_callback(self: &Rc<Self>, run: impl Fn(&Self) + 'static) -> Frame {
        let weak = Rc::downgrade(self);
        Frame::new(move || weak.upgrade().map_or((), |canvas| run(&canvas)))
    }

    fn install(self: &Rc<Self>) -> Result<(), JsValue> {
        *self.frame_callback.borrow_mut() = Some(self.weak_callback(|canvas| {
            canvas.frame.set(None);
            if canvas.active()
                && let Err(error) = canvas.draw()
            {
                canvas.fail_frame(error);
            }
        }));
        let callback = self.weak_callback(|canvas| canvas.report(canvas.resize()));
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())?;
        observer.observe(&self.element);
        *self.observer.borrow_mut() = Some((observer, callback));
        for (target, event) in [
            (self.window.as_ref(), "resize"),
            (self.element.as_ref(), "webglcontextlost"),
            (self.element.as_ref(), "webglcontextrestored"),
        ] {
            self.listeners
                .borrow_mut()
                .push(self.listen(target, event)?);
        }
        self.watch_dpr()
    }

    fn listen(
        self: &Rc<Self>,
        target: &EventTarget,
        name: &'static str,
    ) -> Result<Listener, JsValue> {
        let weak = Rc::downgrade(self);
        let callback = Callback::new(move |event: Event| {
            if let Some(c) = weak.upgrade() {
                c.report(match name {
                    "webglcontextlost" => {
                        event.prevent_default();
                        c.lost.set(true);
                        c.emit_status(RendererStatus::ContextLost);
                        c.cancel_frame().and(c.mark("context-lost"))
                    }
                    "webglcontextrestored" => c.restore(),
                    "change" => {
                        c.report(c.resize());
                        c.watch_dpr()
                    }
                    _ => c.resize(),
                });
            }
        });
        target.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref())?;
        Ok(Listener(target.clone(), name, callback))
    }

    fn report(&self, result: Result<(), JsValue>) {
        if let Err(error) = result {
            self.emit_status(RendererStatus::Error(js_error(error)));
        }
    }

    fn watch_dpr(self: &Rc<Self>) -> Result<(), JsValue> {
        let query = format!("(resolution: {}dppx)", self.window.device_pixel_ratio());
        let query = self
            .window
            .match_media(&query)?
            .ok_or("DPR query unavailable")?;
        let listener = self.listen(query.as_ref(), "change")?;
        self.dpr.borrow_mut().replace(listener);
        Ok(())
    }

    /// Park the canvas after a failed draw: no further frames are scheduled and
    /// input is refused until a `webglcontextrestored` replay succeeds.
    fn fail_frame(&self, error: JsValue) {
        self.lost.set(true);
        let _ = self.mark("frame-failed");
        self.emit_status(RendererStatus::Error(format!(
            "Renderer submission failed: {}",
            js_error(error)
        )));
    }

    fn draw(&self) -> Result<(), JsValue> {
        self.call("render", &[])?;
        let count = self.submissions.get().saturating_add(1);
        self.submissions.set(count);
        self.element
            .set_attribute("data-render-submissions", &count.to_string())
    }

    fn schedule(&self) -> Result<(), JsValue> {
        if self.active()
            && self.frame.get().is_none()
            && let Some(callback) = self.frame_callback.borrow().as_ref()
        {
            self.frame
                .set(Some(self.window.request_animation_frame(
                    callback.as_ref().unchecked_ref(),
                )?));
        }
        Ok(())
    }

    fn cancel_frame(&self) -> Result<(), JsValue> {
        self.frame
            .take()
            .map_or(Ok(()), |id| self.window.cancel_animation_frame(id))
    }

    fn resize(&self) -> Result<(), JsValue> {
        if !self.active() {
            return Ok(());
        }
        let canvas = &self.element;
        let dpr = self.window.device_pixel_ratio().max(1.0);
        // Single forced-layout read: the client rect feeds both the backing
        // buffer size and the CSS size, instead of probing `client_width` /
        // `client_height` (a second synchronous layout) plus the rect.
        let rect = canvas.get_bounding_client_rect();
        let css_size = (rect.width(), rect.height());
        let backing = |length: f64| (length * dpr).round().max(1.0) as u32;
        let (width, height) = (backing(rect.width()), backing(rect.height()));
        let pixel_changed = (canvas.width(), canvas.height()) != (width, height);
        let css_changed = self.last_css_size.get() != css_size;
        if pixel_changed {
            canvas.set_width(width);
            canvas.set_height(height);
            self.call("resize", &[width.into(), height.into()])?;
            if self.submissions.get() > 0 {
                // Resizing a WebGL2 canvas synchronously clears its drawing buffer;
                // redraw in the same turn so panel/window resizes never flash blank.
                let _ = self.cancel_frame();
                // A failed redraw parks the canvas like a failed frame, but the
                // resize bookkeeping below (`last_css_size`, `Resized`)
                // still completes so a later restore measures a consistent canvas.
                if let Err(error) = self.draw() {
                    self.fail_frame(error);
                }
            } else {
                self.schedule()?;
            }
        }
        if css_changed {
            self.last_css_size.set(css_size);
        }
        if pixel_changed || css_changed {
            self.emit_status(RendererStatus::Resized);
        }
        Ok(())
    }

    fn replay(&self, canvas: &HtmlCanvasElement, next: &JsValue) -> Result<(), JsValue> {
        let saved = self.saved_scene_source.borrow();
        let packets = self.packets.borrow();
        let scene = if let Some((input, meshes, revision)) = saved.as_ref() {
            Some(
                scene_packet(input, Some(meshes), *revision, &[])
                    .map_err(|error| JsValue::from_str(&error))?,
            )
        } else {
            packets[0].clone()
        };
        if let Some(scene) = scene
            && call(next, PACKETS[0], &[scene])?.as_bool() != Some(true)
        {
            return Err("Renderer rejected its restored scene".into());
        }
        for (name, packet) in PACKETS[1..].iter().zip(&packets[1..]) {
            if let Some(packet) = packet {
                call(next, name, std::slice::from_ref(packet))?;
            }
        }
        call(
            next,
            "resize",
            &[canvas.width().into(), canvas.height().into()],
        )?;
        if let Some(pose) = self
            .case_scope
            .borrow()
            .as_ref()
            .and_then(|_| self.camera_command())
        {
            call(next, "view", &[pose.into()])?;
        } else {
            call(next, "fit", &[])?;
        }
        Ok(())
    }

    fn restore(&self) -> Result<(), JsValue> {
        if self.disposed.get() || !self.lost.get() {
            return Ok(());
        }
        let canvas = &self.element;
        let next = Reflect::construct(&self.constructor, &Array::of1(canvas))?;
        if let Err(error) = self.replay(canvas, &next) {
            let _ = release_renderer(&next);
            return Err(error);
        }
        self.report(release_renderer(&self.renderer.replace(next)));
        self.scene_base_valid.set(true);
        self.lost.set(false);
        self.resize()?;
        if self.lost.get() {
            // The restored renderer failed its first redraw; it stays `frame-failed`.
            return Ok(());
        }
        self.schedule()?;
        self.mark("active")?;
        self.emit_status(RendererStatus::ContextRestored);
        Ok(())
    }
}

fn release_renderer(renderer: &JsValue) -> Result<(), JsValue> {
    call(renderer, "dispose", &[])
        .and(call(renderer, "free", &[]))
        .map(|_| ())
}

fn release_context(canvas: &HtmlCanvasElement) -> Result<(), JsValue> {
    if let Some(context) = canvas.get_context("webgl2")?
        && call(context.as_ref(), "isContextLost", &[])?.as_bool() != Some(true)
    {
        let ext = call(
            context.as_ref(),
            "getExtension",
            &["WEBGL_lose_context".into()],
        )?;
        if !ext.is_null() && !ext.is_undefined() {
            call(&ext, "loseContext", &[])?;
        }
    }
    Ok(())
}

fn call(receiver: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    Reflect::get(receiver, &name.into())?
        .dyn_into::<Function>()?
        .apply(receiver, &args.iter().collect::<Array>())
}

type HighlightColorCache = (String, String, ([f32; 4], [f32; 4]));

thread_local! {
    /// Resolved highlight RGBA keyed on the document element's theme
    /// signature (class + inline style), so `getComputedStyle` runs once
    /// per theme change instead of on every live frame.
    static HIGHLIGHT_COLORS: RefCell<Option<HighlightColorCache>> =
        const { RefCell::new(None) };
}

/// Resolve the live-highlight `--destructive` (red) and `--warning` (amber)
/// theme tokens to RGBA for the current theme, so tint colours always come
/// from `web/tailwind.css` and never from a literal in Rust.
fn highlight_colors() -> Result<([f32; 4], [f32; 4]), String> {
    let window = web_sys::window().ok_or("Live highlight theme is unavailable: no window")?;
    let element = window
        .document()
        .and_then(|document| document.document_element())
        .ok_or("Live highlight theme is unavailable: no document element")?;
    // Compare class and inline style separately so the steady-state hit path
    // allocates nothing (no `format!` signature string on every Move frame).
    let class_name = element.class_name();
    let style_attr = element.get_attribute("style").unwrap_or_default();
    if let Some(colors) = HIGHLIGHT_COLORS.with(|cache| {
        cache.borrow().as_ref().and_then(|(class, style, colors)| {
            (*class == class_name && *style == style_attr).then_some(*colors)
        })
    }) {
        return Ok(colors);
    }
    let style = window
        .get_computed_style(&element)
        .map_err(js_error)?
        .ok_or("Live highlight theme is unavailable: no computed style")?;
    let token = |name: &str| -> Result<[f32; 4], String> {
        let value = style.get_property_value(name).map_err(js_error)?;
        parse_css_color(&value).ok_or_else(|| {
            format!("Live highlight theme token {name} has no usable colour (got {value:?})")
        })
    };
    let colors = (token("--destructive")?, token("--warning")?);
    HIGHLIGHT_COLORS.with(|cache| {
        *cache.borrow_mut() = Some((class_name, style_attr, colors));
    });
    Ok(colors)
}

fn mesh_entry_to_js(
    entry: &SceneMeshEntry,
    geometry_hash: Option<u64>,
    mut model_buffers: Option<&mut HashMap<*const [f32], Float32Array>>,
) -> Result<JsValue, JsValue> {
    let mut typed_array = |source: &Rc<[f32]>| match model_buffers.as_deref_mut() {
        Some(buffers) => buffers
            .entry(Rc::as_ptr(source))
            .or_insert_with(|| Float32Array::from(source.as_ref()))
            .clone(),
        None => Float32Array::from(source.as_ref()),
    };
    let mesh = Object::new();
    if let Some(hash) = geometry_hash {
        // Forwarded to the renderer's `MeshInput.geometryHash` so upload
        // skips re-hashing every float. Sent as BigInt: a full-range u64
        // does not survive JS f64 numbers.
        Reflect::set(
            &mesh,
            &"geometryHash".into(),
            &JsValue::bigint_from_str(&hash.to_string()),
        )?;
    }
    Reflect::set(&mesh, &"positions".into(), &typed_array(&entry.positions))?;
    Reflect::set(&mesh, &"normals".into(), &typed_array(&entry.normals))?;
    if let Some(colors) = &entry.colors {
        Reflect::set(&mesh, &"colors".into(), &typed_array(colors))?;
    }
    let obj = Object::new();
    Reflect::set(&obj, &"id".into(), &JsValue::from_str(&entry.id))?;
    Reflect::set(&obj, &"mesh".into(), &mesh)?;
    if let Some(name) = &entry.name {
        Reflect::set(&obj, &"name".into(), &JsValue::from_str(name))?;
    }
    if let Some(color) = &entry.color {
        Reflect::set(&obj, &"color".into(), &JsValue::from_str(color))?;
    }
    if let Some(explosion_group) = &entry.explosion_group {
        Reflect::set(
            &obj,
            &"explosionGroup".into(),
            &JsValue::from_str(explosion_group),
        )?;
    }
    if let Some(lines) = &entry.lines {
        Reflect::set(&obj, &"lines".into(), &typed_array(lines))?;
    }
    Ok(obj.into())
}

/// Pointer identity of one uploaded live proxy: the render id plus the
/// data pointers of its mesh buffers. Move frames whose proxies are all
/// pointer-identical reuse the GPU upload with zero TypedArray copies.
#[derive(Clone, PartialEq, Eq)]
struct LiveProxyIdentity {
    id: String,
    positions: usize,
    normals: usize,
}

fn proxy_upload_identity(preview: &LivePreviewBuffers) -> Vec<LiveProxyIdentity> {
    preview
        .proxies
        .iter()
        .map(|proxy| LiveProxyIdentity {
            id: proxy.id.clone(),
            positions: Rc::as_ptr(&proxy.mesh.positions) as *const () as usize,
            normals: Rc::as_ptr(&proxy.mesh.normals) as *const () as usize,
        })
        .collect()
}

fn clear_live_proxies(canvas: &Canvas) {
    canvas.live_proxies.borrow_mut().take();
    canvas.live_proxy_ptrs.borrow_mut().clear();
}

fn body_patch_packet(
    input: &Value,
    delta: BodyPatch<'_>,
    revision: u64,
) -> Result<JsValue, String> {
    let upserts = Array::new();
    for (entry, hash) in delta.upserts {
        upserts.push(&mesh_entry_to_js(entry, hash, None).map_err(js_error)?);
    }
    let removals: Array = delta.removals.into_iter().map(JsValue::from_str).collect();
    let packet = Object::new();
    for (key, value) in [
        ("revision", JsValue::from_f64(revision as f64)),
        ("upsertBodies", upserts.into()),
        ("removeIds", removals.into()),
    ] {
        Reflect::set(&packet, &key.into(), &value).map_err(js_error)?;
    }
    Reflect::set(
        &packet,
        &"mechanicalStack".into(),
        &json_to_js(&input["mechanicalStack"])?,
    )
    .map_err(js_error)?;
    for key in ["theme", "view", "selectedLayer"] {
        if let Some(value) = input[key].as_str() {
            Reflect::set(&packet, &key.into(), &value.into()).map_err(js_error)?;
        }
    }
    Ok(packet.into())
}

fn scene_packet(
    input: &Value,
    meshes: Option<&SceneMeshBuffers>,
    revision: u64,
    retained_models: &[bool],
) -> Result<JsValue, String> {
    let js = json_to_js(input)?;
    let packet = if let Some(base) = meshes.and_then(|meshes| meshes.base_scene.as_ref()) {
        let base = base.object()?;
        let input = js
            .dyn_ref::<Object>()
            .ok_or("Renderer scene packet must be an object")?;
        // Merge into a scratch object: the cached base stays pristine so
        // repeat scenes sharing the base allocation skip re-conversion.
        let scratch = Object::assign(&Object::new(), &base);
        let combined = Object::assign(&scratch, input);
        stamp_scene(&combined, revision).map_err(js_error)?
    } else {
        stamp_scene(&js, revision).map_err(js_error)?
    };
    if let Some(meshes) = meshes {
        attach_mesh_buffers(&packet, meshes, retained_models).map_err(js_error)?;
    }
    Ok(packet.into())
}

fn attach_mesh_buffers(
    packet: &Object,
    meshes: &SceneMeshBuffers,
    retained_models: &[bool],
) -> Result<(), JsValue> {
    let bodies = Array::new_with_length(meshes.bodies.len() as u32);
    for (idx, entry) in meshes.bodies.iter().enumerate() {
        let hash = meshes.body_hashes.get(idx).copied().flatten();
        bodies.set(idx as u32, mesh_entry_to_js(entry, hash, None)?);
    }
    Reflect::set(packet, &"bodies".into(), &bodies)?;
    let models = Array::new_with_length(meshes.models.len() as u32);
    // All source allocations stay alive through the borrow of meshes, so an
    // address cannot be recycled while building this packet. JS owns each copy
    // and the renderer reads it synchronously without mutating or transferring it.
    let mut model_buffers = HashMap::new();
    for (idx, entry) in meshes.models.iter().enumerate() {
        let value = if retained_models.get(idx) == Some(&true) {
            let stub = Object::new();
            Reflect::set(&stub, &"id".into(), &entry.id.as_str().into())?;
            Reflect::set(&stub, &"retain".into(), &JsValue::TRUE)?;
            stub.into()
        } else {
            mesh_entry_to_js(entry, None, Some(&mut model_buffers))?
        };
        models.set(idx as u32, value);
    }
    Reflect::set(packet, &"models".into(), &models)?;
    Ok(())
}

impl CaseSceneBase {
    fn object(&self) -> Result<Object, String> {
        if let Some(object) = self.object.get() {
            return Ok(object.clone());
        }
        #[derive(serde::Serialize)]
        struct Board<'a> {
            contours: &'a [Contour],
            holes: &'a [Vec<Vec2>],
            models: &'a [PcbModel],
            revision: u64,
            surfaces: &'a [PcbSurface],
            thickness: f64,
        }
        #[derive(serde::Serialize)]
        struct Reference {
            elevation: f64,
            pose: Pose2,
        }
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Base<'a> {
            board: Board<'a>,
            module_bodies: [(); 0],
            reference: Option<Reference>,
        }
        // Stream the typed board into one string and parse it on the JS side.
        // The cached object is released with the PCB that owns it.
        let json = serde_json::to_string(&Base {
            board: Board {
                contours: self.contours(),
                holes: &self.preview.holes,
                models: &self.preview.models,
                revision: 0,
                surfaces: &self.preview.surfaces,
                thickness: self.preview.thickness,
            },
            module_bodies: [],
            reference: self.reference().map(|reference| Reference {
                elevation: reference.elevation,
                pose: reference.pose,
            }),
        })
        .map_err(|error| error.to_string())?;
        let object = JSON::parse(&json)
            .map_err(js_error)?
            .dyn_into::<Object>()
            .map_err(|_| "Renderer base scene packet must be an object")?;
        Ok(self.object.get_or_init(|| object).clone())
    }
}

/// Convert a JSON packet into plain JS objects (not ES `Map`s) so `Object.assign`
/// in `stamp_scene` and property lookups in the 3D renderer receive every field.
fn json_to_js(value: &serde_json::Value) -> Result<JsValue, String> {
    use serde::Serialize;
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| error.to_string())
}

fn stamp_scene(input: &JsValue, sequence: u64) -> Result<Object, JsValue> {
    let object = input
        .dyn_ref::<Object>()
        .ok_or("Renderer scene packet must be an object")?;
    let copy = Object::assign(&Object::new(), object);
    Reflect::set(&copy, &"revision".into(), &(sequence as f64).into())?;
    let board = Reflect::get(&copy, &"board".into())?;
    if !board.is_null() && !board.is_undefined() {
        let board = Object::assign(&Object::new(), board.unchecked_ref());
        Reflect::set(&board, &"revision".into(), &(sequence as f64).into())?;
        Reflect::set(&copy, &"board".into(), &board)?;
    }
    Ok(copy)
}

thread_local! {
    static RENDERER_MODULE: RefCell<Option<Promise>> = const { RefCell::new(None) };
    static RENDERER_MODULE_READY: RefCell<Option<JsValue>> = const { RefCell::new(None) };
}

/// Loaded renderer module namespace. Viewport code holds it opaquely;
/// only the wasm backend unwraps it for `mount`.
pub struct RendererModule(JsValue);

impl RendererModule {
    fn renderer_constructor(&self) -> Result<Function, String> {
        Reflect::get(&self.0, &"Renderer".into())
            .and_then(JsCast::dyn_into::<Function>)
            .map_err(js_error)
    }

    /// Test seam for the page suite's renderer tests, which mount a mock module.
    pub fn for_tests(module: JsValue) -> Self {
        Self(module)
    }
}

/// Synchronously return the prewarmed renderer module when it has already loaded,
/// avoiding a JS Promise microtask + Dioxus `spawn` round-trip on warm 3D mounts.
pub fn cached_renderer_module() -> Option<RendererModule> {
    RENDERER_MODULE_READY.with(|slot| slot.borrow().clone().map(RendererModule))
}

pub async fn renderer_module() -> Result<RendererModule, String> {
    if let Some(module) = cached_renderer_module() {
        return Ok(module);
    }
    renderer_module_js().await.map(RendererModule)
}

/// Raw module namespace for `JsValue`-native consumers (model decoding);
/// viewport code uses the opaque [`RendererModule`] instead.
pub async fn renderer_module_js() -> Result<JsValue, String> {
    if let Some(ready) = RENDERER_MODULE_READY.with(|slot| slot.borrow().clone()) {
        return Ok(ready);
    }
    let promise = RENDERER_MODULE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(promise) = slot.as_ref() {
            return Ok(promise.clone());
        }
        let url = resource_url("assets/renderer/boardstudio_renderer_wasm.js")?;
        let load = Function::new_with_args(
            "url",
            "return import(url).then(async module => { await module.default(); return module; })",
        );
        let promise = load
            .call1(&JsValue::NULL, &url.into())
            .and_then(JsCast::dyn_into::<Promise>)
            .map_err(js_error)?;
        *slot = Some(promise.clone());
        Ok::<_, String>(promise)
    })?;
    let result = JsFuture::from(promise.clone()).await.map_err(js_error);
    match &result {
        Ok(module) => {
            RENDERER_MODULE_READY.with(|slot| {
                *slot.borrow_mut() = Some(module.clone());
            });
        }
        Err(_) => {
            RENDERER_MODULE.with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot
                    .as_ref()
                    .is_some_and(|cached| Object::is(cached.as_ref(), promise.as_ref()))
                {
                    slot.take();
                }
            });
        }
    }
    result
}

fn resource_url(path: &str) -> Result<String, String> {
    let location = web_sys::window()
        .ok_or("Renderer window unavailable")?
        .location();
    let path_name = location.pathname().map_err(js_error)?;
    let origin = location.origin().map_err(js_error)?;
    let base = if path_name.starts_with("/boardstudio/") || path_name == "/boardstudio" {
        "/boardstudio"
    } else {
        ""
    };
    Ok(format!("{origin}{base}/{path}"))
}
