use super::controls::{ViewerChrome, viewport_command_action};
use super::interaction::{
    PointerOwner, ViewportInteraction, cancel_handle_capture, cancel_superseded_pointer,
};
use super::*;
use boardstudio_web_host::renderer_host::{RendererStatus, renderer_module};

#[derive(Props, Clone, PartialEq)]
pub(super) struct ViewportCanvas {
    pub projection: Rc<RendererSceneProjection>,
    pub overlay: ViewerOverlayConfig,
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
    let applied = use_hook(|| Rc::new(RefCell::new(None::<ViewerIdentity>)));
    let last_hovered = use_hook(|| Rc::new(RefCell::new(None::<String>)));
    let submitted = use_hook(|| Rc::new(Cell::new(0)));
    let morph_token = use_hook(|| Rc::new(Cell::new(0_u64)));
    let live_pose = use_hook(|| {
        Rc::new(Cell::new(
            None::<crate::viewport_3d::camera::MorphCameraPose>,
        ))
    });
    let last_morph_id = use_hook(|| Rc::new(Cell::new(None::<u64>)));

    let bridge_token = use_hook(|| {
        bridge.as_ref().map(|bridge| {
            let dispatch = {
                let host = host.clone();
                let bridge = bridge.clone();
                let morph_token = morph_token.clone();
                let live_pose = live_pose.clone();
                Rc::new(move |command: Viewport3dCommand| {
                    let mut status = status;
                    let action = viewport_command_action(command);
                    if let Some(host) = host.borrow().as_ref() {
                        match action(host) {
                            Ok(()) => {
                                morph_token.set(morph_token.get().wrapping_add(1));
                                update_pose_for_command(command, &live_pose);
                                bridge.bump_camera_revision();
                            }
                            Err(error) => {
                                let _ = status.try_write().map(|mut cur| *cur = error);
                            }
                        }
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
            bridge.register_viewport(Viewport3dQueries {
                dispatch,
                project_points,
                canvas_css_size,
                pick_at_client,
                point_on_plane_at_client,
            })
        })
    });
    use_drop({
        let bridge = bridge.clone();
        move || {
            if let (Some(bridge), Some(token)) = (bridge, bridge_token) {
                bridge.unregister(token);
            }
        }
    });

    let interaction = Rc::new(ViewportInteraction {
        host: host.clone(),
        canvas,
        pointer,
        owner: props.owner.clone(),
        identity: props.projection.identity.clone(),
        source: props.current_source.clone(),
        applied,
        handles: props
            .handle_preview
            .as_deref()
            .unwrap_or(&props.overlay.handles)
            .iter()
            .filter(|handle| edit_mode() == Some(handle.edit_group))
            .cloned()
            .collect(),
        handle_projection: props.handle_projection.clone(),
        on_signal: props.on_signal,
        status,
        bridge: bridge.clone(),
        enable_hover: props.enable_hover,
        last_hovered,
        morph_token: morph_token.clone(),
        live_pose: live_pose.clone(),
    });
    let initial_pose = props
        .morph_tween
        .and_then(|tween| tween.from.or(Some(tween.to)));
    let mount_host = use_renderer_mount(
        &interaction,
        &props.projection,
        mounted,
        submitted.clone(),
        initial_pose,
    );
    use_renderer_updates(&props, transient(), mounted(), &interaction, submitted);
    use_morph_controller(
        props.morph_tween,
        mounted(),
        &interaction,
        &last_morph_id,
        props.on_morph_settled,
        props.on_first_frame,
    );

    let on_pointer_cancel = EventHandler::new(
        interaction.bind_pointer(|view, event| view.finish(event, HandleGesturePhase::Cancel)),
    );
    let select_layer = EventHandler::new({
        let interaction = interaction.clone();
        move |id| {
            if (interaction.source.0)() {
                interaction.emit(ViewerSignalKind::LayerSelected(id));
            }
        }
    });
    let on_display_change = props.on_display_change;
    let change_display = EventHandler::new({
        let interaction = interaction.clone();
        move |display| {
            if (interaction.source.0)() {
                interaction
                    .owner
                    .emit(on_display_change, &interaction.identity, (), display);
            }
        }
    });
    let camera = EventHandler::new({
        let bridge = bridge.clone();
        let morph_token = morph_token.clone();
        let live_pose = live_pose.clone();
        move |command: Viewport3dCommand| {
            let action = viewport_command_action(command);
            if let Some(host) = host.borrow().as_ref() {
                match action(host) {
                    Ok(()) => {
                        morph_token.set(morph_token.get().wrapping_add(1));
                        update_pose_for_command(command, &live_pose);
                        if let Some(bridge) = &bridge {
                            bridge.bump_camera_revision();
                        }
                    }
                    Err(error) => status.set(error),
                }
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
            select_layer,
            change_display,
            hide_inline_toolbar: props.hide_inline_toolbar,
            stage_overlay: props.stage_overlay,
                canvas {
                    style: "width:100%;height:100%;display:block",
                    tabindex: "0", role: "img",
                    "aria-label": "{props.canvas_context.accessible_name()}",
                    "data-case-viewer-canvas": (props.canvas_context == ViewerCanvasContext::Case).then_some("true"),
                    onmounted: mount_host,
                    onpointerdown: interaction.bind_pointer(ViewportInteraction::down),
                    onpointermove: interaction.bind_pointer(ViewportInteraction::pointer_move),
                    onpointerup: interaction.bind_pointer(|view, event| view.finish(event, HandleGesturePhase::End)),
                    onpointercancel: on_pointer_cancel,
                    onpointerleave: interaction.bind_pointer(ViewportInteraction::pointer_leave),
                    onlostpointercapture: on_pointer_cancel,
                    onkeydown: interaction.bind_key(ViewportInteraction::key),
                    onwheel: interaction.bind_wheel(ViewportInteraction::wheel),
                }
        }
    }
}

fn use_renderer_mount(
    interaction: &Rc<ViewportInteraction>,
    projection: &Rc<RendererSceneProjection>,
    mut mounted: Signal<bool>,
    submitted: Rc<Cell<u64>>,
    initial_pose: Option<crate::viewport_3d::camera::MorphCameraPose>,
) -> impl Fn(MountedEvent) + 'static {
    let runtime = use_context::<Rc<Runtime>>();
    let mut status = interaction.status;
    let on_signal = interaction.on_signal;
    let latest = || (projection.clone(), interaction.source.clone(), initial_pose);
    let live = use_hook(|| Rc::new(RefCell::new(latest())));
    *live.borrow_mut() = latest();

    use_drop({
        let interaction = interaction.clone();
        move || {
            interaction.owner.active.set(false);
            interaction.owner.identity.borrow_mut().take();
            interaction.cancel_capture();
            if let Some(host) = interaction.host.borrow_mut().take() {
                let _ = host.dispose();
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
        let interaction = interaction.clone();
        let live = live.clone();
        let submitted = submitted.clone();
        let runtime = runtime.clone();
        spawn(async move {
            let loaded = renderer_module().await;
            if !interaction.owner.active.get() {
                return;
            }
            let (projection, _, initial_pose) = live.borrow().clone();
            if runtime.scope().as_ref() != Some(&projection.identity.scope) {
                return;
            }
            let identity = projection.identity.clone();
            let report = {
                let owner = Rc::downgrade(&interaction.owner);
                let pointer = interaction.pointer.clone();
                let canvas = interaction.canvas.clone();
                let bridge = interaction.bridge.clone();
                let live = live.clone();
                Rc::new(move |event| {
                    let mut mounted = mounted;
                    let mut status = status;
                    let Some(owner) = owner.upgrade().filter(|owner| owner.active.get()) else {
                        return;
                    };
                    let (projection, source, _) = live.borrow().clone();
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
            };
            match loaded.and_then(|module| {
                RendererPageHost::mount_with_meshes(
                    &module,
                    element,
                    projection.input.clone(),
                    Some(&projection.meshes),
                    identity.renderer_sequence,
                    report,
                )
            }) {
                Ok(host) => {
                    if let Some(pose) = initial_pose {
                        let _ = host.view(
                            &crate::viewport_3d::camera::encode_renderer_pose_command(pose),
                        );
                        interaction.live_pose.set(Some(pose));
                    }
                    *interaction.host.borrow_mut() = Some(Rc::new(host));
                    submitted.set(identity.renderer_sequence);
                    *interaction.applied.borrow_mut() = Some(identity);
                    mounted.set(true);
                    status.set("3D preview ready.".into());
                    if let Some(bridge) = &interaction.bridge {
                        bridge.bump_camera_revision();
                    }
                }
                Err(error) => {
                    status.set(format!("3D preview unavailable: {error}"));
                    interaction.owner.emit(
                        on_signal,
                        &identity,
                        ViewerSignalKind::Failed(error),
                        (),
                    );
                }
            }
        });
    }
}

fn use_renderer_updates(
    props: &ViewportCanvas,
    transient: TransientView,
    mounted: bool,
    interaction: &Rc<ViewportInteraction>,
    submitted: Rc<Cell<u64>>,
) {
    let mut status = interaction.status;
    use_effect(use_reactive(
        (
            &props.projection,
            &interaction.handle_projection,
            &props.overlay.display,
            &props.overlay.selected_layer,
            &props.theme,
            &transient,
            &interaction.handles,
            &mounted,
        ),
        {
            let interaction = interaction.clone();
            move |(
                projection,
                handle_projection,
                display,
                layer,
                theme,
                transient,
                handles,
                mounted,
            )| {
                let current = (interaction.source.0)();
                cancel_superseded_pointer(
                    &interaction.pointer,
                    &interaction.canvas,
                    &interaction.owner,
                    handle_projection.as_ref(),
                    current,
                );
                if !mounted || !current || !interaction.current() {
                    return;
                }
                let Some(host) = interaction.host.borrow().clone() else {
                    return;
                };
                let identity = &projection.identity;
                let result = (|| {
                    if submitted.get() < identity.renderer_sequence {
                        submitted.set(identity.renderer_sequence);
                        if host.submit_scene_with_meshes(
                            projection.input.clone(),
                            Some(&projection.meshes),
                            identity.renderer_sequence,
                        )? {
                            *interaction.applied.borrow_mut() = Some(identity.clone());
                            if let Some(bridge) = &interaction.bridge {
                                bridge.bump_camera_revision();
                            }
                        }
                    }
                    host.set_display_state(display_state(&display, &layer, &theme, transient)?)?;
                    if let Some(bridge) = &interaction.bridge {
                        bridge.bump_camera_revision();
                    }
                    host.set_handles(handles_value(&handles)?)
                })();
                if let Err(error) = result {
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
                let Some(host) = interaction.host.borrow().clone() else {
                    return;
                };
                let identity = &projection.identity;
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
                    Ok(false) => {
                        status.set("Finding geometry is not available in this 3D scene.".into())
                    }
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
        },
    ));
}

fn update_pose_for_command(
    command: Viewport3dCommand,
    live_pose: &Cell<Option<crate::viewport_3d::camera::MorphCameraPose>>,
) {
    match command {
        Viewport3dCommand::Fit => live_pose.set(None),
        Viewport3dCommand::ZoomIn => {
            if let Some(mut pose) = live_pose.get() {
                pose.distance = (pose.distance * 0.85).max(0.1);
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::ZoomOut => {
            if let Some(mut pose) = live_pose.get() {
                pose.distance = (pose.distance * 1.15).max(0.1);
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::OrbitLeft => {
            if let Some(mut pose) = live_pose.get() {
                pose.yaw += 0.3;
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::OrbitRight => {
            if let Some(mut pose) = live_pose.get() {
                pose.yaw -= 0.3;
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::View(CameraViewPreset::Top) => {
            if let Some(mut pose) = live_pose.get() {
                pose.yaw = -std::f32::consts::FRAC_PI_2;
                pose.pitch = 1.56;
                pose.fov_y_degrees = crate::viewport_3d::camera::MORPH_FOV_END_DEGREES;
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::View(CameraViewPreset::Bottom) => {
            if let Some(mut pose) = live_pose.get() {
                pose.yaw = std::f32::consts::FRAC_PI_2;
                pose.pitch = -1.56;
                pose.fov_y_degrees = crate::viewport_3d::camera::MORPH_FOV_END_DEGREES;
                live_pose.set(Some(pose));
            }
        }
        Viewport3dCommand::View(CameraViewPreset::Isometric) => {
            if let Some(mut pose) = live_pose.get() {
                pose.yaw = 0.78;
                pose.pitch = 0.55;
                pose.fov_y_degrees = crate::viewport_3d::camera::MORPH_FOV_END_DEGREES;
                live_pose.set(Some(pose));
            }
        }
    }
}

fn use_morph_controller(
    morph_tween: Option<crate::viewport_3d::camera::CameraMorphTween>,
    mounted: bool,
    interaction: &Rc<ViewportInteraction>,
    last_morph_id: &Rc<Cell<Option<u64>>>,
    on_morph_settled: Option<EventHandler<u64>>,
    on_first_frame: Option<EventHandler<u64>>,
) {
    use crate::viewport_3d::camera::{
        MORPH_FOV_END_DEGREES, encode_renderer_pose_command, iso_morph_target_from_top_down,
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

            let from = tween
                .from
                .or_else(|| interaction.live_pose.get())
                .unwrap_or_else(|| iso_morph_target_from_top_down(tween.to, MORPH_FOV_END_DEGREES));
            let _ = host.view(&encode_renderer_pose_command(from));
            interaction.live_pose.set(Some(from));
            if tween.duration_ms <= 0.0 || crate::dom::prefers_reduced_motion() {
                let _ = host.view(&encode_renderer_pose_command(tween.to));
                interaction.live_pose.set(Some(tween.to));
                if let Some(on_first) = on_first_frame {
                    on_first.call(tween.id);
                }
                if let Some(bridge) = &interaction.bridge {
                    bridge.bump_camera_revision();
                }
                if let Some(on_settled) = on_morph_settled {
                    on_settled.call(tween.id);
                }
                return;
            }
            let start_ms = crate::dom::now_ms();
            schedule_morph_step(
                interaction.clone(),
                host,
                tween,
                from,
                start_ms,
                token,
                on_morph_settled,
                on_first_frame,
            );
        },
    ));
}

#[allow(clippy::too_many_arguments)]
fn schedule_morph_step(
    interaction: Rc<ViewportInteraction>,
    host: Rc<RendererPageHost>,
    tween: crate::viewport_3d::camera::CameraMorphTween,
    from: crate::viewport_3d::camera::MorphCameraPose,
    start_ms: f64,
    token: u64,
    on_morph_settled: Option<EventHandler<u64>>,
    mut on_first_frame: Option<EventHandler<u64>>,
) {
    use crate::viewport_3d::camera::{encode_renderer_pose_command, interpolate_camera_pose};

    crate::dom::request_frame(move || {
        if !interaction.owner.active.get() || interaction.morph_token.get() != token {
            return;
        }
        let elapsed = (crate::dom::now_ms() - start_ms).max(0.0);
        let t = (elapsed / tween.duration_ms).clamp(0.0, 1.0) as f32;
        let pose = interpolate_camera_pose(from, tween.to, t);
        if host.view(&encode_renderer_pose_command(pose)).is_err() {
            return;
        }
        interaction.live_pose.set(Some(pose));
        if let Some(on_first) = on_first_frame.take() {
            on_first.call(tween.id);
        }
        if t < 1.0 {
            schedule_morph_step(
                interaction,
                host,
                tween,
                from,
                start_ms,
                token,
                on_morph_settled,
                None,
            );
        } else {
            if let Some(bridge) = &interaction.bridge {
                bridge.bump_camera_revision();
            }
            if let Some(on_settled) = on_morph_settled {
                on_settled.call(tween.id);
            }
        }
    });
}
