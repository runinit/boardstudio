use super::controls::{ViewerChrome, viewport_command_action};
use super::interaction::{
    PointerOwner, ViewportInteraction, cancel_handle_capture, cancel_superseded_pointer,
};
use super::*;
use boardstudio_web_host::renderer_host::{
    CanvasAttributes, RendererModule, RendererStatus, cached_renderer_module, renderer_module,
};

#[derive(Props, Clone, PartialEq)]
pub(super) struct ViewportCanvas {
    pub projection: Rc<RendererSceneProjection>,
    pub overlay: ViewerOverlayConfig,
    pub selected_ids: Vec<String>,
    pub canvas_context: ViewerCanvasContext,
    pub theme: String,
    pub owner: Rc<ViewerOwner>,
    pub current_source: SourceGuard,
    pub on_signal: EventHandler<ScopedViewerSignal>,
    pub on_display_change: EventHandler<ScopedDisplayChange>,
    pub handle_projection: Option<CaseHandleProjection>,
    pub edit_mode: Option<Signal<Option<usize>>>,
    pub handle_preview: Option<Vec<ViewportHandle>>,
    pub focus_request: Option<ViewerFocusRequest>,
    pub external_transient: Option<Signal<TransientView>>,
    pub hide_inline_toolbar: bool,
    pub connect_stage_bridge: bool,
    pub enable_hover: bool,
    pub bridge: Option<Viewport3dControlBridge>,
    pub stage_overlay: Option<Element>,
    pub morph_tween: Option<crate::viewport_3d::camera::CameraMorphTween>,
    pub on_morph_settled: Option<EventHandler<u64>>,
    pub on_first_frame: Option<EventHandler<u64>>,
    #[props(default)]
    pub live_preview: Option<Rc<LivePreviewBuffers>>,
}

// The canvas can disappear when a source lease is revoked. Give its WebGL
// attachment a matching Dioxus lifetime, including when the viewport shows an error.
#[component]
pub(super) fn MountedCanvas(props: ViewportCanvas) -> Element {
    use_hook({
        let owner = props.owner.clone();
        move || owner.active.set(true)
    });

    let local_edit_mode = use_signal(|| None::<usize>);
    let edit_mode = props.edit_mode.unwrap_or(local_edit_mode);
    let mut status = use_signal(|| "Starting 3D preview…".to_owned());
    let local_transient = use_signal(TransientView::default);
    let transient = props.external_transient.unwrap_or(local_transient);
    let context_bridge = try_use_context::<Viewport3dControlBridge>();
    let bridge = props.bridge.clone().or_else(|| {
        props
            .connect_stage_bridge
            .then_some(context_bridge)
            .flatten()
    });
    let mounted = use_signal(|| false);
    let host = use_hook(|| Rc::new(RefCell::new(None::<Rc<RendererPageHost>>)));
    let canvas = use_hook(|| Rc::new(RefCell::new(None::<crate::dom::Element>)));
    let pointer = use_hook(|| Rc::new(RefCell::new(None::<PointerOwner>)));
    let local_drag_tool = use_signal(crate::viewport_3d::camera::CameraDragTool::default);
    let stage_drag_tool = try_use_context::<crate::viewport_3d::camera::StageCameraDragTool>()
        .filter(|_| props.connect_stage_bridge);
    let drag_tool = stage_drag_tool.map_or(local_drag_tool, |stage| stage.tool);
    let space_held = use_hook(|| Rc::new(Cell::new(false)));
    let _space_listeners =
        use_hook(|| Rc::new(RendererPageHost::space_pan_listeners(space_held.clone())));
    let applied = use_hook(|| Rc::new(RefCell::new(None::<ViewerIdentity>)));
    let last_hovered = use_hook(|| Rc::new(RefCell::new(None::<String>)));
    let submitted = use_hook(|| Rc::new(Cell::new(0)));
    let morph_token = use_hook(|| Rc::new(Cell::new(0_u64)));
    let last_morph_id = use_hook(|| Rc::new(Cell::new(None::<u64>)));

    use_bridge_registration(bridge.as_ref(), &host, &morph_token, status);

    let interaction = Rc::new(ViewportInteraction {
        host: host.clone(),
        canvas,
        pointer,
        drag_tool,
        space_held,
        owner: props.owner.clone(),
        identity: props.projection.identity.clone(),
        source: props.current_source.clone(),
        applied,
        handles: props
            .handle_preview
            .as_deref()
            .unwrap_or(&props.overlay.handles)
            .iter()
            // Without an edit group the exact Case handles perform a direct
            // drag on release. An explicit group narrows the editable targets.
            .filter(|handle| edit_mode().is_none_or(|group| group == handle.edit_group))
            .cloned()
            .collect(),
        handle_projection: props.handle_projection.clone(),
        on_signal: props.on_signal,
        status,
        bridge: bridge.clone(),
        enable_hover: props.enable_hover,
        last_hovered,
        morph_token: morph_token.clone(),
    });
    let morph = MorphCallbacks {
        on_settled: props.on_morph_settled,
        on_first_frame: props.on_first_frame,
    };
    let mount_host = use_renderer_mount(
        &interaction,
        MountInputs {
            projection: props.projection.clone(),
            source: interaction.source.clone(),
            context: props.canvas_context,
            // Snapshot of the incoming display state for the warm-reuse check:
            // identical tuples to the scene/display effect below keep one owner.
            display: (
                props.overlay.display.clone(),
                props.overlay.selected_layer.clone(),
                props.selected_ids.clone(),
                props.theme.clone(),
                transient(),
            ),
            morph_tween: props.morph_tween,
            morph,
        },
        mounted,
        submitted.clone(),
    );
    use_renderer_updates(&props, transient(), mounted(), &interaction, submitted);
    use_effect(use_reactive((&props.canvas_context, &mounted()), {
        let interaction = interaction.clone();
        move |(context, mounted)| {
            if !mounted {
                return;
            }
            if let Some(host) = interaction.host.borrow().as_ref()
                && let Err(error) = host.set_canvas_attributes(canvas_attributes(context))
            {
                interaction.fail(error);
            }
        }
    }));
    use_morph_controller(
        props.morph_tween,
        mounted(),
        &interaction,
        &last_morph_id,
        morph,
    );

    let on_pointer_cancel = use_callback(
        interaction.bind_pointer(|view, event| view.finish(event, HandleGesturePhase::Cancel)),
    );
    let select_layer = use_callback({
        let interaction = interaction.clone();
        move |id| {
            if (interaction.source.0)() {
                interaction.emit(ViewerSignalKind::LayerSelected(id));
            }
        }
    });
    let on_display_change = props.on_display_change;
    let change_display = use_callback({
        let interaction = interaction.clone();
        move |display| {
            if (interaction.source.0)() {
                interaction
                    .owner
                    .emit(on_display_change, &interaction.identity, (), display);
            }
        }
    });
    let camera = use_callback({
        let bridge = bridge.clone();
        move |command: Viewport3dCommand| {
            if let Err(error) = run_camera_command(&host, command, &morph_token, bridge.as_ref()) {
                status.set(error);
            }
        }
    });
    rsx! {
        ViewerChrome {
            overlay: props.overlay,
            context: props.canvas_context,
            transient,
            edit_mode,
            status,
            camera,
            drag_tool,
            drag_tool_in_dock: stage_drag_tool.is_some_and(|stage| (stage.in_dock)()),
            select_layer,
            change_display,
            hide_inline_toolbar: props.hide_inline_toolbar,
            stage_overlay: props.stage_overlay,
                div {
                    class: "viewport-3d-canvas-slot",
                    onmounted: mount_host,
                    onpointerdown: interaction.bind_pointer(ViewportInteraction::down),
                    onpointermove: interaction.bind_pointer(ViewportInteraction::pointer_move),
                    onpointerup: interaction.bind_pointer(|view, event| view.finish(event, HandleGesturePhase::End)),
                    onpointercancel: on_pointer_cancel,
                    onpointerleave: interaction.bind_pointer(ViewportInteraction::pointer_leave),
                    onlostpointercapture: on_pointer_cancel,
                    onkeydown: interaction.bind_key(ViewportInteraction::key),
                    onwheel: interaction.bind_wheel(ViewportInteraction::wheel),
                    oncontextmenu: {
                        let interaction = interaction.clone();
                        move |event| interaction.context_menu(&event)
                    },
                }
        }
    }
}

type HostSlot = Rc<RefCell<Option<Rc<RendererPageHost>>>>;

/// Runs one camera command on the attached host. A successful command yields
/// any running morph and bumps the bridge camera revision.
fn run_camera_command(
    host: &RefCell<Option<Rc<RendererPageHost>>>,
    command: Viewport3dCommand,
    morph_token: &Cell<u64>,
    bridge: Option<&Viewport3dControlBridge>,
) -> Result<(), String> {
    if let Some(host) = host.borrow().as_ref() {
        match command {
            Viewport3dCommand::SetPose(pose) => host.restore_camera_pose(pose)?,
            Viewport3dCommand::SetInteractive(interactive) => {
                // Quality toggle, not a camera move: leave the morph and
                // camera revisions untouched.
                host.set_interactive(interactive)?;
                return Ok(());
            }
            other => viewport_command_action(other)(host)?,
        }
        morph_token.set(morph_token.get().wrapping_add(1));
        if let Some(bridge) = bridge {
            bridge.bump_camera_revision();
        }
    }
    Ok(())
}

/// Registers this canvas's queries on `bridge` once, at first render, and
/// unregisters exactly that token when the canvas drops. Embedded viewers pass
/// `None` (no explicit bridge, `connect_stage_bridge: false`) and never register.
fn use_bridge_registration(
    bridge: Option<&Viewport3dControlBridge>,
    host: &HostSlot,
    morph_token: &Rc<Cell<u64>>,
    status: Signal<String>,
) {
    let bridge_token = use_hook(|| {
        bridge.map(|bridge| {
            bridge.register_viewport(viewport_queries(bridge, host, morph_token, status))
        })
    });
    use_drop({
        let bridge = bridge.cloned();
        move || {
            if let (Some(bridge), Some(token)) = (bridge, bridge_token) {
                bridge.unregister(token);
            }
        }
    });
}

/// The host-backed camera queries a stage bridge forwards to this canvas.
fn viewport_queries(
    bridge: &Viewport3dControlBridge,
    host: &HostSlot,
    morph_token: &Rc<Cell<u64>>,
    status: Signal<String>,
) -> Viewport3dQueries {
    let dispatch = {
        let host = host.clone();
        let bridge = bridge.clone();
        let morph_token = morph_token.clone();
        Rc::new(move |command: Viewport3dCommand| {
            let mut status = status;
            if let Err(error) = run_camera_command(&host, command, &morph_token, Some(&bridge)) {
                let _ = status.try_write().map(|mut cur| *cur = error);
            }
        })
    };
    let project_points = {
        let host = host.clone();
        Rc::new(move |points: &[[f32; 3]]| {
            host.borrow()
                .as_ref()
                .and_then(|host| host.project_points(points).ok())
                .unwrap_or_else(|| {
                    vec![
                        ProjectedPoint {
                            x: 0.0,
                            y: 0.0,
                            visible: false,
                        };
                        points.len()
                    ]
                })
        })
    };
    let canvas_css_size = {
        let host = host.clone();
        Rc::new(move || {
            host.borrow()
                .as_ref()
                .map_or((0.0, 0.0), |host| host.canvas_css_size())
        })
    };
    let pick_at_client = {
        let host = host.clone();
        Rc::new(move |client_x: f64, client_y: f64| {
            host.borrow()
                .as_ref()
                .and_then(|host| host.pick_at_client(client_x, client_y).ok().flatten())
        })
    };
    let point_on_plane_at_client = {
        let host = host.clone();
        Rc::new(move |client_x: f64, client_y: f64, z: f32| {
            host.borrow().as_ref().and_then(|host| {
                host.point_on_plane_at_client(client_x, client_y, z)
                    .ok()
                    .flatten()
            })
        })
    };
    let camera_pose = {
        let host = host.clone();
        Rc::new(move || {
            host.borrow()
                .as_ref()
                .and_then(|host| host.snapshot_camera_pose())
        })
    };
    Viewport3dQueries {
        dispatch,
        project_points,
        canvas_css_size,
        pick_at_client,
        point_on_plane_at_client,
        camera_pose,
    }
}

fn canvas_attributes(context: ViewerCanvasContext) -> CanvasAttributes<'static> {
    CanvasAttributes {
        accessible_name: context.accessible_name(),
        case_viewer: context == ViewerCanvasContext::Case,
    }
}

/// Layout morph phase callbacks. A morph the canvas cannot finish (superseded,
/// renderer failure, lost context) still reports settled so the stage never
/// stays parked in `Entering3D`/`Exiting3D`.
#[derive(Clone, Copy)]
struct MorphCallbacks {
    on_settled: Option<EventHandler<u64>>,
    on_first_frame: Option<EventHandler<u64>>,
}

impl MorphCallbacks {
    fn first_frame(self, id: u64) {
        if let Some(on_first) = self.on_first_frame {
            on_first.call(id);
        }
    }

    fn settled(self, id: u64) {
        if let Some(on_settled) = self.on_settled {
            on_settled.call(id);
        }
    }

    fn release(self, id: u64) {
        self.first_frame(id);
        self.settled(id);
    }
}

/// `(display, selected layer, selected ids, theme, transient)` as forwarded to
/// `display_state`.
type DisplayInputs = (CaseDisplay, String, Vec<String>, String, TransientView);

/// The latest render inputs, refreshed every render, that a pending mount and
/// the renderer status reporter read when they run.
#[derive(Clone)]
struct MountInputs {
    projection: Rc<RendererSceneProjection>,
    source: SourceGuard,
    context: ViewerCanvasContext,
    display: DisplayInputs,
    morph_tween: Option<crate::viewport_3d::camera::CameraMorphTween>,
    morph: MorphCallbacks,
}

fn use_renderer_mount(
    interaction: &Rc<ViewportInteraction>,
    inputs: MountInputs,
    mounted: Signal<bool>,
    submitted: Rc<Cell<u64>>,
) -> impl Fn(MountedEvent) + 'static {
    let runtime = use_context::<Rc<Runtime>>();
    let live = use_hook(|| Rc::new(RefCell::new(inputs.clone())));
    *live.borrow_mut() = inputs;

    use_drop({
        let interaction = interaction.clone();
        move || {
            interaction.owner.active.set(false);
            interaction.owner.identity.borrow_mut().take();
            interaction.cancel_capture();
            if let Some(host) = interaction.host.borrow_mut().take() {
                let _ = host.park();
            }
        }
    });
    let interaction = interaction.clone();
    move |event: MountedEvent| {
        let Some(element) = crate::dom::mounted_element(&event.data()) else {
            interaction.fail("3D canvas could not be attached.".into());
            return;
        };
        *interaction.canvas.borrow_mut() = Some(element.clone());
        let (has_morph, has_warm_canvas, pending_at_mount) = {
            let inputs = live.borrow();
            let projection = &inputs.projection;
            (
                inputs.morph_tween.is_some(),
                // A mount whose exact scene is already parked reattaches instantly when
                // the renderer module is cached: skip the cold-mount first-paint
                // debounce. Read from the mount-time projection snapshot; the acquire
                // path in `finish_mount` re-matches authoritatively.
                projection
                    .payload
                    .warm_scene_key
                    .as_deref()
                    .is_some_and(boardstudio_web_host::renderer_host::has_parked_scene)
                    || projection
                        .case_scene()
                        .is_some_and(boardstudio_web_host::renderer_host::has_parked_case_scene),
                projection
                    .payload
                    .meshes
                    .base_scene
                    .as_ref()
                    .is_some_and(|base| base.board_meshes_pending()),
            )
        };
        let mount = PendingMount {
            interaction: interaction.clone(),
            live: live.clone(),
            runtime: runtime.clone(),
            element,
            mounted,
            submitted: submitted.clone(),
        };
        if !pending_at_mount
            && (has_morph || has_warm_canvas)
            && let Some(module) = cached_renderer_module()
        {
            mount.finish_mount(Ok(module));
        } else {
            spawn(mount.load(!has_morph && !has_warm_canvas));
        }
    }
}

/// One canvas attachment waiting on the renderer module (and pending board
/// meshes) before it acquires a pooled host.
struct PendingMount {
    interaction: Rc<ViewportInteraction>,
    live: Rc<RefCell<MountInputs>>,
    runtime: Rc<Runtime>,
    element: crate::dom::Element,
    mounted: Signal<bool>,
    submitted: Rc<Cell<u64>>,
}

impl PendingMount {
    async fn load(self, debounce: bool) {
        let owner = self.interaction.owner.clone();
        if debounce {
            boardstudio_web_runtime::platform::yield_for_paint().await;
            #[cfg(target_arch = "wasm32")]
            if !boardstudio_web_host::renderer_host::has_parked_scratch_canvas() {
                boardstudio_web_runtime::platform::sleep(25).await;
            }
            if !owner.active.get() {
                return;
            }
        }
        let loaded = match cached_renderer_module() {
            Some(module) => Ok(module),
            None => renderer_module().await,
        };
        // Module loading and the worker mesh build can run together. Recheck
        // the latest projection after each wait, in case the source changed.
        if loaded.is_ok() {
            while owner.active.get() {
                let base = self
                    .live
                    .borrow()
                    .projection
                    .payload
                    .meshes
                    .base_scene
                    .clone();
                let Some(base) = base.filter(|base| base.board_meshes_pending()) else {
                    break;
                };
                base.wait_for_board_meshes().await;
            }
        }
        self.finish_mount(loaded);
    }

    fn finish_mount(self, loaded: Result<RendererModule, String>) {
        let Self {
            interaction,
            live,
            runtime,
            element,
            mut mounted,
            submitted,
        } = self;
        if !interaction.owner.active.get() {
            return;
        }
        let inputs = live.borrow().clone();
        let projection = &inputs.projection;
        if runtime.scope().as_ref() != Some(&projection.identity.scope) {
            return;
        }
        let mut status = interaction.status;
        let identity = projection.identity.clone();
        let report = renderer_status_reporter(&interaction, &live, mounted);
        let initial_pose_cmd = inputs.morph_tween.map(|tween| {
            crate::viewport_3d::camera::encode_renderer_pose_command(tween.from.unwrap_or(tween.to))
        });
        let (display, layer, selected_ids, theme, transient) = &inputs.display;
        let initial_display_state =
            display_state(display, layer, selected_ids, theme, *transient).ok();
        match loaded.and_then(|module| {
            let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:canvas_init");
            RendererPageHost::acquire_pooled_with_meshes(
                &module,
                element,
                canvas_attributes(inputs.context),
                boardstudio_web_host::renderer_host::PooledSceneRequest {
                    input: projection.payload.input.clone(),
                    meshes: Some(&projection.payload.meshes),
                    sequence: identity.renderer_sequence,
                    scene_key: projection.payload.warm_scene_key.clone(),
                    case_scene: projection.case_scene(),
                    initial_pose: initial_pose_cmd.as_deref(),
                    initial_display_state,
                },
                report,
            )
        }) {
            Ok(host) => {
                let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:canvas_post_init");
                // A warm scene reuse changes nothing the bridge
                // subscribers can see (camera, scene and display state are
                // preserved), so it reports ready without a revision bump;
                // the scene/display effect below bumps exactly once when it
                // actually uploads something new.
                let warm_reuse = host.reused_initial_scene();
                if host.scene_key() == projection.payload.warm_scene_key {
                    *interaction.applied.borrow_mut() = Some(identity.clone());
                }
                *interaction.host.borrow_mut() = Some(Rc::new(host));
                submitted.set(identity.renderer_sequence);
                mounted.set(true);
                status.set("3D preview ready.".into());
                if !warm_reuse && let Some(bridge) = &interaction.bridge {
                    bridge.bump_camera_revision();
                }
            }
            Err(error) => {
                let (tween, morph) = {
                    let live = live.borrow();
                    (live.morph_tween, live.morph)
                };
                if let Some(tween) = tween {
                    morph.release(tween.id);
                }
                status.set(format!("3D preview unavailable: {error}"));
                interaction.owner.emit(
                    interaction.on_signal,
                    &identity,
                    ViewerSignalKind::Failed(error),
                    (),
                );
            }
        }
    }
}

/// Renderer status callback for one pooled host attachment. Holds the owner
/// weakly so a parked host never keeps a dropped viewer alive.
fn renderer_status_reporter(
    interaction: &ViewportInteraction,
    live: &Rc<RefCell<MountInputs>>,
    mounted: Signal<bool>,
) -> Rc<dyn Fn(RendererStatus)> {
    let owner = Rc::downgrade(&interaction.owner);
    let pointer = interaction.pointer.clone();
    let canvas = interaction.canvas.clone();
    let bridge = interaction.bridge.clone();
    let morph_token = interaction.morph_token.clone();
    let status = interaction.status;
    let on_signal = interaction.on_signal;
    let live = live.clone();
    Rc::new(move |event| {
        let mut mounted = mounted;
        let mut status = status;
        let Some(owner) = owner.upgrade().filter(|owner| owner.active.get()) else {
            return;
        };
        let (projection, source, tween, morph) = {
            let live = live.borrow();
            (
                live.projection.clone(),
                live.source.clone(),
                live.morph_tween,
                live.morph,
            )
        };
        match event {
            RendererStatus::ContextRestored => {
                mounted.set(true);
                status.set("3D preview ready.".into());
                if let Some(bridge) = &bridge {
                    bridge.bump_camera_revision();
                }
            }
            RendererStatus::ContextLost => {
                mounted.set(false);
                status.set("WebGL context lost. Waiting for 3D recovery…".into());
                if let Some(tween) = tween {
                    morph_token.set(morph_token.get().wrapping_add(1));
                    morph.release(tween.id);
                }
                if let Some((identity, id)) = cancel_handle_capture(&pointer, &canvas) {
                    owner.emit(
                        on_signal,
                        &identity,
                        ViewerSignalKind::HandleGesture {
                            phase: HandleGesturePhase::Cancel,
                            handle_id: id,
                            point: None,
                        },
                        (),
                    );
                }
            }
            RendererStatus::Resized => {
                if (source.0)()
                    && let Some(bridge) = &bridge
                {
                    bridge.bump_camera_revision();
                }
            }
            RendererStatus::Error(error) if (source.0)() => {
                status.set(error.clone());
                owner.emit(
                    on_signal,
                    &projection.identity,
                    ViewerSignalKind::Failed(error),
                    (),
                );
            }
            RendererStatus::Error(_) => {}
        }
    })
}

/// What this canvas last forwarded to its renderer host.
#[derive(Default)]
struct AppliedRendererState {
    // Re-sending an identical display state must not bump `camera_revision`:
    // Layout's projected rail subscribes to it, so an unconditional bump re-renders
    // the stage and re-runs this effect in a loop while a selection is active.
    display: RefCell<Option<serde_json::Value>>,
    // Rust-level fingerprints of the last forwarded display/handles inputs.
    // `display_state`/`handles_value` build fresh `serde_json::Value` trees on
    // every call, so gate them on `PartialEq` first and skip the allocation
    // (and the host round-trip) when nothing changed.
    display_inputs: RefCell<Option<DisplayInputs>>,
    // A parked canvas starts its new lease with resetView. The mounted effect
    // replays the active pose even when the warm payload skipped setScene.
    live_preview: RefCell<Option<Rc<LivePreviewBuffers>>>,
    handles: RefCell<Option<serde_json::Value>>,
    handles_inputs: RefCell<Option<Vec<ViewportHandle>>>,
}

impl AppliedRendererState {
    /// Uploads `projection`'s scene once per renderer sequence.
    fn submit_scene(
        &self,
        host: &RendererPageHost,
        projection: &RendererSceneProjection,
        interaction: &ViewportInteraction,
        submitted: &Cell<u64>,
    ) -> Result<(), String> {
        let identity = &projection.identity;
        if submitted.get() >= identity.renderer_sequence {
            return Ok(());
        }
        submitted.set(identity.renderer_sequence);
        let key = &projection.payload.warm_scene_key;
        if key.is_some() && host.scene_key() == *key {
            // The renderer already holds this exact warm payload.
            *interaction.applied.borrow_mut() = Some(identity.clone());
        } else if host.submit_scene_with_meshes_keyed(
            projection.payload.input.clone(),
            Some(&projection.payload.meshes),
            identity.renderer_sequence,
            projection.payload.warm_scene_key.clone(),
            projection.case_scene(),
        )? {
            *interaction.applied.borrow_mut() = Some(identity.clone());
            // Full scenes and body patches both clear the live preview.
            self.live_preview.borrow_mut().take();
            self.handles.borrow_mut().take();
            // Live drag frames keep the camera, so they must not
            // re-render every camera subscriber per pointer move.
            if !projection.payload.transient
                && let Some(bridge) = &interaction.bridge
            {
                bridge.bump_camera_revision();
            }
        } else {
            interaction.applied.borrow_mut().take();
        }
        Ok(())
    }

    fn apply_display(
        &self,
        host: &RendererPageHost,
        inputs: DisplayInputs,
        bridge: Option<&Viewport3dControlBridge>,
    ) -> Result<(), String> {
        if self.display_inputs.borrow().as_ref() == Some(&inputs) {
            return Ok(());
        }
        let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:renderer_display");
        let (display, layer, selected_ids, theme, transient) = &inputs;
        let state = display_state(display, layer, selected_ids, theme, *transient)?;
        let previous = self.display.borrow().clone();
        if previous.as_ref() != Some(&state) {
            if host.display_matches(&state) {
                // Warm reuse preserved the exact renderer state:
                // seed the tracking without a `setState` upload
                // (and without a camera revision bump) so the
                // first effect run after mount is a no-op.
                *self.display.borrow_mut() = Some(state.clone());
            } else {
                host.set_display_state(state.clone())?;
                *self.display.borrow_mut() = Some(state.clone());
                // A selection highlight changes no geometry or camera pose.
                if !only_selection_changed(previous.as_ref(), &state)
                    && let Some(bridge) = bridge
                {
                    bridge.bump_camera_revision();
                }
            }
        }
        *self.display_inputs.borrow_mut() = Some(inputs);
        Ok(())
    }

    fn apply_handles(
        &self,
        host: &RendererPageHost,
        handles: Vec<ViewportHandle>,
    ) -> Result<(), String> {
        if self.handles_inputs.borrow().as_ref() == Some(&handles) {
            return Ok(());
        }
        let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:renderer_handles");
        let handles_value = handles_value(&handles)?;
        if self.handles.borrow().as_ref() != Some(&handles_value) {
            host.set_handles(handles_value.clone())?;
            *self.handles.borrow_mut() = Some(handles_value);
        }
        *self.handles_inputs.borrow_mut() = Some(handles);
        Ok(())
    }

    fn same_live_preview(&self, live_preview: Option<&Rc<LivePreviewBuffers>>) -> bool {
        match (&*self.live_preview.borrow(), live_preview) {
            (Some(previous), Some(current)) => Rc::ptr_eq(previous, current) || previous == current,
            (None, None) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RendererUpdatePlan {
    submit_scene: bool,
    apply_display: bool,
    apply_handles: bool,
}

fn renderer_update_plan(
    mounted: bool,
    owner_current: bool,
    source_current: bool,
    board_meshes_pending: bool,
) -> RendererUpdatePlan {
    if !mounted || !owner_current {
        return RendererUpdatePlan {
            submit_scene: false,
            apply_display: false,
            apply_handles: false,
        };
    }
    let scene_ready = source_current && !board_meshes_pending;
    RendererUpdatePlan {
        submit_scene: scene_ready,
        apply_display: true,
        apply_handles: scene_ready,
    }
}

fn use_renderer_updates(
    props: &ViewportCanvas,
    transient: TransientView,
    mounted: bool,
    interaction: &Rc<ViewportInteraction>,
    submitted: Rc<Cell<u64>>,
) {
    let board_projection = use_memo(use_reactive((&props.projection,), |(projection,)| {
        projection
    }));
    let board_ready = use_resource(move || {
        let base = board_projection().payload.meshes.base_scene.clone();
        async move {
            if let Some(base) = base.filter(|base| base.board_meshes_pending()) {
                base.wait_for_board_meshes().await;
            }
        }
    });
    let applied = use_hook(|| Rc::new(AppliedRendererState::default()));
    // Keep paired inputs together within the eight-dependency `use_reactive` limit.
    let selection = (
        props.overlay.selected_layer.clone(),
        props.selected_ids.clone(),
    );
    // Live drag frames ride in their own effect below: 60 Hz Move frames only
    // touch the live preview slot, so the scene/display/handles effect here
    // never re-runs per pointer move.
    use_effect(use_reactive(
        (
            &props.projection,
            &interaction.handle_projection,
            &props.overlay.display,
            &selection,
            &props.theme,
            &transient,
            &interaction.handles,
            &mounted,
        ),
        {
            let interaction = interaction.clone();
            let submitted = submitted.clone();
            let applied = applied.clone();
            move |(
                projection,
                handle_projection,
                display,
                (layer, selected_ids),
                theme,
                transient,
                handles,
                mounted,
            )| {
                let current = (interaction.source.0)();
                cancel_superseded_pointer(
                    &interaction.pointer,
                    &interaction.canvas,
                    interaction.host.borrow().as_ref(),
                    &interaction.owner,
                    handle_projection.as_ref(),
                    current,
                );
                let _ready = board_ready.read();
                let plan = renderer_update_plan(
                    mounted,
                    interaction.current(),
                    current,
                    projection
                        .payload
                        .meshes
                        .base_scene
                        .as_ref()
                        .is_some_and(|base| base.board_meshes_pending()),
                );
                if !(plan.submit_scene || plan.apply_display || plan.apply_handles) {
                    return;
                }
                let Some(host) = interaction.host.borrow().clone() else {
                    return;
                };
                let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:renderer_updates");
                // Live preview frames are forwarded by the dedicated effect
                // below; scene acceptance clears the tracked slot so a stale
                // drag frame can never replay onto a scene. Display controls
                // (Assembled/Exploded/Section, explode amount, render mode,
                // theme) target the already-mounted scene and keep responding
                // even when a superseded source or pending board-mesh build
                // defers the next scene upload.
                let mut result = if plan.submit_scene {
                    applied.submit_scene(&host, &projection, &interaction, &submitted)
                } else {
                    Ok(())
                };
                if plan.apply_display {
                    result = result.and_then(|()| {
                        applied.apply_display(
                            &host,
                            (display, layer, selected_ids, theme, transient),
                            interaction.bridge.as_ref(),
                        )
                    });
                }
                if plan.apply_handles {
                    result = result.and_then(|()| {
                        let handles = if interaction.can_select() {
                            handles
                        } else {
                            Vec::new()
                        };
                        applied.apply_handles(&host, handles)
                    });
                }
                if let Err(error) = result {
                    interaction.fail(error);
                }
            }
        },
    ));
    // Dedicated 60 Hz live-drag effect, isolated from the scene / display /
    // handles effect above: Move frames only compare one `Rc` slot and forward
    // the buffers, so they never rebuild display/handles `Value` trees.
    use_effect(use_reactive(
        (&props.projection, &props.live_preview, &mounted),
        {
            let interaction = interaction.clone();
            move |(projection, live_preview, mounted)| {
                if !mounted
                    || !interaction.current()
                    || applied.same_live_preview(live_preview.as_ref())
                {
                    return;
                }
                let Some(host) = interaction.host.borrow().clone() else {
                    return;
                };
                // Only scenes accepted for this projection identity may show a
                // live frame; a superseded mount leaves the slot untouched.
                if submitted.get() < projection.identity.renderer_sequence
                    || (live_preview.is_some() && !interaction.can_select())
                {
                    return;
                }
                if let Err(error) = host.set_live_preview(live_preview.as_deref()).map(|()| {
                    *applied.live_preview.borrow_mut() = live_preview.clone();
                }) {
                    interaction.fail(error);
                }
            }
        },
    ));
    use_effect(use_reactive(
        (&props.projection, &props.focus_request, &mounted),
        {
            let interaction = interaction.clone();
            move |(projection, request, mounted)| {
                if !mounted || !interaction.current() || !interaction.can_select() {
                    return;
                }
                if let Some(host) = interaction.host.borrow().clone() {
                    focus_request(&host, &interaction, &projection.identity, request);
                }
            }
        },
    ));
}

/// Frames the current request's targets (or clears focus when the request
/// belongs to another identity).
fn focus_request(
    host: &RendererPageHost,
    interaction: &ViewportInteraction,
    identity: &ViewerIdentity,
    request: Option<ViewerFocusRequest>,
) {
    let mut status = interaction.status;
    let request = request.filter(|request| {
        request.scope == identity.scope
            && request.snapshot_token == identity.snapshot_token
            && request.revision == identity.revision
            && !request.target_ids.is_empty()
    });
    let ids = request
        .as_ref()
        .map_or(&[][..], |request| request.target_ids.as_slice());
    match host.focus_objects(ids) {
        Ok(false) => status.set("Finding geometry is not available in this 3D scene.".into()),
        Ok(true) => {
            if !ids.is_empty()
                && let Some(bridge) = &interaction.bridge
            {
                bridge.bump_camera_revision();
            }
        }
        Err(error) => interaction.fail(error),
    }
}

fn use_morph_controller(
    morph_tween: Option<crate::viewport_3d::camera::CameraMorphTween>,
    mounted: bool,
    interaction: &Rc<ViewportInteraction>,
    last_morph_id: &Rc<Cell<Option<u64>>>,
    morph: MorphCallbacks,
) {
    use crate::viewport_3d::camera::{
        MORPH_FOV_END_DEGREES, MorphCameraPose, encode_renderer_pose_command,
        iso_morph_target_from_top_down,
    };

    let interaction = interaction.clone();
    let last_morph_id = last_morph_id.clone();
    use_effect(use_reactive(
        (&morph_tween, &mounted),
        move |(tween, mounted)| {
            let Some(tween) = tween else {
                return;
            };
            if !mounted || !interaction.current() || last_morph_id.get() == Some(tween.id) {
                return;
            }
            let Some(host) = interaction.host.borrow().clone() else {
                return;
            };
            last_morph_id.set(Some(tween.id));
            let token = interaction.morph_token.get().wrapping_add(1);
            interaction.morph_token.set(token);

            // Without an explicit start pose (exit, or re-entry mid-exit), start from
            // the renderer's real camera so orbit/zoom/Fit/presets never drift.
            let from = tween
                .from
                .or_else(|| host.camera_pose().map(MorphCameraPose::from_renderer_pose))
                .unwrap_or_else(|| iso_morph_target_from_top_down(tween.to, MORPH_FOV_END_DEGREES));
            let _ = host.view(&encode_renderer_pose_command(from));
            if tween.duration_ms <= 0.0 || crate::dom::prefers_reduced_motion() {
                let _ = host.view(&encode_renderer_pose_command(tween.to));
                if let Some(bridge) = &interaction.bridge {
                    bridge.bump_camera_revision();
                }
                morph.release(tween.id);
                return;
            }
            schedule_morph_step(
                interaction.clone(),
                tween,
                (from, None),
                token,
                (morph, true),
            );
        },
    ));
}

fn schedule_morph_step(
    interaction: Rc<ViewportInteraction>,
    tween: crate::viewport_3d::camera::CameraMorphTween,
    (from, start_ms): (crate::viewport_3d::camera::MorphCameraPose, Option<f64>),
    token: u64,
    (morph, first_frame_pending): (MorphCallbacks, bool),
) {
    use crate::viewport_3d::camera::{encode_renderer_pose_command, interpolate_camera_pose};

    crate::dom::request_frame(move || {
        if !interaction.owner.active.get() {
            return;
        }
        let release = || {
            if first_frame_pending {
                morph.first_frame(tween.id);
            }
            morph.settled(tween.id);
        };
        // A user camera command or a newer morph superseded this one.
        if interaction.morph_token.get() != token {
            return release();
        }
        // Anchor the tween clock on the first rendered rAF (`t = 0.0`) so entry
        // crossfades while 2D and 3D are pixel-aligned top-down instead of jumping
        // partway down the curve after mount/paint latency.
        let now = crate::dom::now_ms();
        let origin_ms = start_ms.unwrap_or(now);
        let elapsed = if first_frame_pending {
            0.0
        } else {
            (now - origin_ms).max(0.0)
        };
        let t = (elapsed / tween.duration_ms).clamp(0.0, 1.0) as f32;
        let pose = interpolate_camera_pose(from, tween.to, t);
        // Read the live host slot each frame: the view may have parked its host
        // (and another view re-acquired the pooled canvas) since the last frame.
        let Some(host) = interaction.host.borrow().clone() else {
            return release();
        };
        if host.view(&encode_renderer_pose_command(pose)).is_err() {
            return release();
        }
        if first_frame_pending {
            morph.first_frame(tween.id);
        }
        if t < 1.0 {
            schedule_morph_step(
                interaction,
                tween,
                (from, Some(origin_ms)),
                token,
                (morph, false),
            );
        } else {
            if let Some(bridge) = &interaction.bridge {
                bridge.bump_camera_revision();
            }
            morph.settled(tween.id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{RendererUpdatePlan, renderer_update_plan};

    #[test]
    fn display_updates_stay_enabled_when_source_or_board_meshes_defer_scene_upload() {
        assert_eq!(
            renderer_update_plan(false, true, true, false),
            RendererUpdatePlan {
                submit_scene: false,
                apply_display: false,
                apply_handles: false,
            }
        );
        assert_eq!(
            renderer_update_plan(true, false, true, false),
            RendererUpdatePlan {
                submit_scene: false,
                apply_display: false,
                apply_handles: false,
            }
        );
        assert_eq!(
            renderer_update_plan(true, true, true, false),
            RendererUpdatePlan {
                submit_scene: true,
                apply_display: true,
                apply_handles: true,
            }
        );
        // Superseded source or pending board meshes defer scene/handle uploads
        // without blocking display controls (Assembled/Exploded, explode amount).
        assert_eq!(
            renderer_update_plan(true, true, false, false),
            RendererUpdatePlan {
                submit_scene: false,
                apply_display: true,
                apply_handles: false,
            }
        );
        assert_eq!(
            renderer_update_plan(true, true, true, true),
            RendererUpdatePlan {
                submit_scene: false,
                apply_display: true,
                apply_handles: false,
            }
        );
    }
}
