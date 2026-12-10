//! Shared 2D SVG canvas mount, resize observation, wheel-zoom coalescing,
//! camera bounds/fit/zoom actions, and generic pan/drag gesture host.
use crate::canvas_navigation::{CanvasNavigationState, ZoomTarget};
use crate::layout_camera;
use crate::runtime::Runtime;
use boardstudio_application::{
    AcceptedSnapshot, ReadModel, Scope,
    interactions::{SnapGuide, SnapGuideKind},
};
use boardstudio_model::model::{Position, ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_model::{
    AppStore, Workspace, finding_navigation,
    selection::{active_board_scope_matches, current_layout_owner},
    state::{ActiveSvgSurface, LayoutOwnerIdentity},
    svg_coordinates::{PointerLocation, pointer_location},
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

use crate::dom::{self, SvgElement};

pub type SvgRef = Rc<RefCell<Option<SvgElement>>>;
pub type CanvasBounds = ((f64, f64, f64, f64), f64, (f64, f64, f64, f64));

/// Mutually exclusive stage presentation mode for 2D SVG vs 3D WebGL layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageMode {
    Mode2D,
    Mode3D,
}

impl StageMode {
    #[must_use]
    pub const fn from_assembly_3d(assembly_3d: bool) -> Self {
        if assembly_3d {
            Self::Mode3D
        } else {
            Self::Mode2D
        }
    }

    #[must_use]
    pub const fn is_3d(self) -> bool {
        matches!(self, Self::Mode3D)
    }

    #[must_use]
    pub const fn attrs(self) -> StageLayerAttrs {
        stage_layer_attrs(self)
    }
}

/// Canonical DOM attributes for a mutually exclusive `#stage-2d` or `#stage-3d` layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageLayerAttrs {
    pub id: &'static str,
    pub data_stage_mode: &'static str,
    pub class: &'static str,
}

#[must_use]
pub const fn stage_layer_attrs(mode: StageMode) -> StageLayerAttrs {
    match mode {
        StageMode::Mode2D => StageLayerAttrs {
            id: "stage-2d",
            data_stage_mode: "2d",
            class: "stage-layer stage-layer-2d",
        },
        StageMode::Mode3D => StageLayerAttrs {
            id: "stage-3d",
            data_stage_mode: "3d",
            class: "stage-layer stage-layer-3d",
        },
    }
}

#[derive(Clone)]
pub struct CanvasEventHandlers {
    pub mount: EventHandler<MountedEvent>,
    pub start_pan: EventHandler<PointerEvent>,
    pub move_pointer: EventHandler<PointerEvent>,
    pub end_pointer: EventHandler<PointerEvent>,
    pub cancel_pointer: EventHandler<PointerEvent>,
    pub lost_capture: EventHandler<PointerEvent>,
    pub keyboard: EventHandler<KeyboardEvent>,
    pub key_up: EventHandler<KeyboardEvent>,
    pub wheel: EventHandler<WheelEvent>,
}

pub type BeginPanFn = Rc<dyn Fn(i32, (f64, f64), Scope, u64, Vec2, &SvgRef) -> bool>;
pub type BeginPartDragFn =
    Rc<dyn Fn(i32, (f64, f64), Scope, u64, Vec2, Vec<Position>, &SvgRef) -> bool>;

/// Non-allocating raw event closures returned per render by [`CanvasGestureHost`],
/// invoked through long-lived `use_callback` slots in [`use_workspace_canvas`].
#[derive(Clone)]
pub struct RawCanvasHandlers {
    pub start_pan: Rc<dyn Fn(PointerEvent)>,
    pub move_pointer: Rc<dyn Fn(PointerEvent)>,
    pub end_pointer: Rc<dyn Fn(PointerEvent)>,
    pub cancel_pointer: Rc<dyn Fn(PointerEvent)>,
    pub lost_capture: Rc<dyn Fn(PointerEvent)>,
    pub key_up: Rc<dyn Fn(KeyboardEvent)>,
}

pub type MakeRawCanvasHandlersFn =
    Rc<dyn Fn(SvgRef, Scope, LayoutOwnerIdentity, CanvasBounds) -> RawCanvasHandlers>;

/// What the canvas cursor and the dock Pan button show: the sticky tool, whether a
/// primary-button drag would pan (tool or held Space), and an active pan drag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanUi {
    pub tool: bool,
    pub armed: bool,
    pub dragging: bool,
}

impl PanUi {
    #[must_use]
    pub const fn cursor(self) -> &'static str {
        if self.dragging {
            "grabbing"
        } else if self.armed {
            "grab"
        } else {
            "auto"
        }
    }
}

/// Narrow signal that only the SVG viewport and the dock Pan button read, so
/// holding Space or toggling the tool never re-renders workspace scenes.
#[derive(Clone, Copy)]
pub struct PanUiSignal(pub Signal<PanUi>);

/// Shared pan / part-drag gesture bridge provided by the shell's unified
/// workbench keyboard/pointer controller so PCB, Keymap, and Keycaps drive
/// pan and part-drag without depending on `boardstudio-web-layout`.
#[derive(Clone)]
pub struct CanvasGestureHost {
    /// Whether a primary-button drag on the canvas pans: held Space or the Pan tool.
    pub pan_armed: Rc<dyn Fn() -> bool>,
    pub toggle_pan_tool: Rc<dyn Fn()>,
    pub is_busy: Rc<dyn Fn() -> bool>,
    pub version: Rc<dyn Fn() -> u64>,
    pub has_active_pan_or_drag: Rc<dyn Fn() -> bool>,
    pub cancel_scoped: Rc<dyn Fn(&Scope)>,
    pub begin_pan: BeginPanFn,
    pub begin_part_drag: BeginPartDragFn,
    pub make_raw_handlers: MakeRawCanvasHandlersFn,
}

type GeometryObserverSlot = Rc<RefCell<Option<dom::ResizeObserver>>>;

#[derive(Clone)]
pub struct SvgSurface {
    pub svg: SvgRef,
    pub surface_size: Signal<(f64, f64)>,
}

fn attach_geometry_observer(
    observer: &GeometryObserverSlot,
    surface: &SvgElement,
    mut size: Signal<(f64, f64)>,
) {
    let handle = dom::Element::from(surface.clone());
    *observer.borrow_mut() = dom::observe_size(&handle, move |width, height| {
        let next = (width, height);
        if size.try_peek().is_ok_and(|cur| *cur != next) {
            let _ = size.try_write().map(|mut cur| *cur = next);
        }
    });
}

/// Mount an SVG ref, ResizeObserver, and `ActiveSvgSurface` registration scoped
/// to the mounted 2D workspace canvas. Cleans up observer & shared ref on drop.
pub fn use_svg_surface(
    runtime: Rc<Runtime>,
    focus_on_mount: bool,
) -> (SvgSurface, EventHandler<MountedEvent>) {
    let svg: SvgRef = use_hook(|| Rc::new(RefCell::new(None::<SvgElement>)));
    let fallback_size = use_signal(|| (1.0_f64, 1.0_f64));
    let surface_size =
        try_use_context::<CanvasNavigationState>().map_or(fallback_size, |nav| nav.surface_size());
    let geometry_observer: GeometryObserverSlot = use_hook(|| Rc::new(RefCell::new(None)));
    let shared_svg = try_use_context::<ActiveSvgSurface>().map(|slot| slot.0);

    use_drop({
        let geometry_observer = geometry_observer.clone();
        let svg = svg.clone();
        let shared_svg = shared_svg.clone();
        move || {
            // Dropping the observer guard disconnects it.
            geometry_observer.borrow_mut().take();
            let mine = svg.borrow_mut().take();
            if let (Some(shared), Some(mine)) = (shared_svg, mine) {
                let mut slot = shared.borrow_mut();
                if slot.as_ref().is_some_and(|cur| cur == &mine) {
                    slot.take();
                }
            }
        }
    });

    let mount = use_callback({
        let svg = svg.clone();
        let observer = geometry_observer.clone();
        move |event: MountedEvent| {
            // Defer initial size measurement to `ResizeObserver` below (reads
            // `entry.contentRect` after browser layout with zero forced reflow).
            let mut inner = CanvasNavigationState::mount_handler(
                surface_size,
                runtime.clone(),
                svg.clone(),
                focus_on_mount,
                false,
            );
            inner(event);
            if let Some(surface) = svg.borrow().as_ref() {
                attach_geometry_observer(&observer, surface, surface_size);
                if let Some(shared) = &shared_svg {
                    *shared.borrow_mut() = Some(surface.clone());
                }
            }
        }
    });

    (SvgSurface { svg, surface_size }, mount)
}

pub type WheelCoalescerSlot = Rc<RefCell<layout_camera::WheelZoomCoalescer>>;

pub fn camera_view_rect(
    bounds: (f64, f64, f64, f64),
    camera: &boardstudio_application::CameraState,
) -> (f64, f64, f64, f64) {
    let (min_x, max_x, min_y, max_y) = bounds;
    let width = (max_x - min_x).max(50.0) / camera.zoom;
    let height = (max_y - min_y).max(50.0) / camera.zoom;
    let view_x = (min_x + max_x - width) * 0.5 + camera.center.x;
    let view_y = -(min_y + max_y + height) * 0.5 - camera.center.y;
    (view_x, view_y, width, height)
}

pub fn wheel_handler_with_coalescer(
    pending: WheelCoalescerSlot,
    runtime: Rc<Runtime>,
    svg: SvgRef,
    scope: Scope,
    bounds: CanvasBounds,
) -> impl FnMut(WheelEvent) + Clone + 'static {
    move |event: WheelEvent| {
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        event.prevent_default();
        let delta_y = match event.delta() {
            dioxus::html::geometry::WheelDelta::Pixels(delta) => delta.y,
            dioxus::html::geometry::WheelDelta::Lines(delta) => delta.y,
            dioxus::html::geometry::WheelDelta::Pages(delta) => delta.y,
        };
        let point = event.client_coordinates();
        let camera = runtime.with_model(|model| model.camera);
        let (vx, vy, vw, vh) = camera_view_rect(bounds.2, &camera);
        let rect = svg.borrow().as_ref().and_then(|surface| {
            let element = dom::Element::from(surface.clone());
            dom::client_rect(&element)
        });
        let loc =
            rect.and_then(|r| pointer_location(r, point.x as i32, point.y as i32, vx, vy, vw, vh));
        let Some(l) = loc else {
            return;
        };
        let anc = layout_camera::WheelAnchor {
            world: l.world,
            x_fraction: l.x_fraction,
            y_fraction: l.y_fraction,
        };
        if !pending.borrow_mut().push(delta_y, anc) {
            return;
        }
        let (pend, rt, sc) = (pending.clone(), runtime.clone(), scope.clone());
        dom::request_frame(move || {
            let mut p = pend.borrow_mut();
            let start = rt.with_model(|model| model.camera.zoom);
            let zoom = p.coalesced_zoom(start, bounds.1).filter(|&z| z != start);
            if let (Some(zoom), Some(b)) = (zoom, p.take_batch())
                && rt.scope().as_ref() == Some(&sc)
            {
                let anc = PointerLocation {
                    world: b.anchor.world,
                    x_fraction: b.anchor.x_fraction,
                    y_fraction: b.anchor.y_fraction,
                };
                let center = CanvasNavigationState::zoom_center_at(bounds.2, anc, zoom);
                CanvasNavigationState::apply_zoom_target(&rt, ZoomTarget { center, zoom });
            }
        });
    }
}

#[derive(Clone)]
pub struct CanvasSceneSource {
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    pub board_id: String,
}

impl PartialEq for CanvasSceneSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.document, &other.document)
            && Arc::ptr_eq(&self.scene, &other.scene)
            && self.board_id == other.board_id
    }
}

#[derive(Clone)]
pub struct SceneBounds {
    pub accepted_canvas_source: CanvasSceneSource,
    pub canvas_source: CanvasSceneSource,
    pub displayed_layout_bounds: Option<(f64, f64, f64, f64)>,
    pub workspace_rect_bounds: Option<(f64, f64, f64, f64)>,
    pub bounds: (f64, f64, f64, f64),
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    pub keymap_scale_ratio: f64,
    pub zoom_percent: f64,
    pub width: f64,
    pub height: f64,
    pub view_x: f64,
    pub view_y: f64,
    pub view_box: String,
}

impl SceneBounds {
    pub fn canvas_bounds(&self) -> CanvasBounds {
        (
            (self.view_x, self.view_y, self.width, self.height),
            self.keymap_scale_ratio,
            (self.min_x, self.max_x, self.min_y, self.max_y),
        )
    }
}

#[derive(Clone, Copy)]
pub struct CameraActions {
    pub fit_board: EventHandler<()>,
    pub fit_selection: EventHandler<()>,
    pub zoom_out: EventHandler<()>,
    pub zoom_in: EventHandler<()>,
    pub zoom_reset: EventHandler<()>,
    /// Toggle the Pan tool; `None` for canvases without a pan gesture host.
    pub toggle_pan: Option<EventHandler<()>>,
}

#[derive(Clone)]
enum FitCameraTarget {
    Board(Option<(f64, f64, f64, f64)>),
    Selection(Vec<String>, Option<(f64, f64, f64, f64)>),
}

fn fit_2d_camera_handler(
    owner: LayoutOwnerIdentity,
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    svg: SvgRef,
    canvas_bounds: (f64, f64, f64, f64),
    target: FitCameraTarget,
) -> EventHandler<()> {
    use_callback(move |_| {
        if current_layout_owner(&runtime, workspace) != owner {
            return;
        }
        let current = runtime.model();
        if let FitCameraTarget::Selection(selection_ids, _) = &target
            && current.selected_part_ids != *selection_ids
        {
            return;
        }
        let Some(scope) = owner.scope.as_ref() else {
            return;
        };
        if !active_board_scope_matches(&current, scope) {
            return;
        }
        let target_bounds = match &target {
            FitCameraTarget::Board(board_bounds) => {
                board_bounds.unwrap_or((-35.0, 35.0, -25.0, 25.0))
            }
            FitCameraTarget::Selection(_, selection_bounds) => {
                let Some(bounds) = *selection_bounds else {
                    return;
                };
                bounds
            }
        };
        let svg_ref = svg.borrow();
        let Some(rect) = svg_ref
            .as_ref()
            .and_then(|surface| dom::client_rect(&dom::Element::from(surface.clone())))
        else {
            return;
        };
        if let Some(camera) =
            layout_camera::fit_camera(canvas_bounds, target_bounds, (rect.2, rect.3), 0.0)
        {
            let _ = runtime.set_camera(camera.center, camera.zoom);
        }
    })
}

fn zoom_2d_handler(
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    scope: Scope,
    owner: LayoutOwnerIdentity,
    svg: SvgRef,
    snapshot: &AcceptedSnapshot,
    bounds: &SceneBounds,
) -> impl FnMut(Option<f64>) + Clone + 'static {
    let (token, revision) = (snapshot.token, snapshot.document.revision);
    let (ratio, world_bounds) = (bounds.keymap_scale_ratio, bounds.bounds);
    move |direction: Option<f64>| {
        let current = runtime.model();
        if current_layout_owner(&runtime, workspace) != owner
            || runtime.scope().as_ref() != Some(&scope)
            || current.active_board_id != scope.board_id
            || current.active_instance_id != scope.instance_id
        {
            return;
        }
        let Some(accepted) = current.accepted.as_ref() else {
            return;
        };
        if accepted.token != token
            || accepted.document.revision != revision
            || accepted.document.id != scope.document_id
            || accepted.session_epoch != scope.session_epoch
        {
            return;
        }
        let Some((cx, cy)) = dom::viewport_size() else {
            return;
        };
        let surface_ref = svg.borrow();
        let Some(surface) = surface_ref.as_ref() else {
            return;
        };
        let element = dom::Element::from(surface.clone());
        let Some(rect) = dom::client_rect(&element) else {
            return;
        };
        let (vx, vy, vw, vh) = camera_view_rect(world_bounds, &current.camera);
        let Some(loc) = pointer_location(
            rect,
            (cx * 0.5).round() as i32,
            (cy * 0.5).round() as i32,
            vx,
            vy,
            vw,
            vh,
        ) else {
            return;
        };
        let cur_eff = current.camera.zoom * ratio;
        let next_eff = match direction {
            Some(step) => layout_camera::step_zoom(cur_eff, step),
            None => 1.0,
        };
        if (next_eff - cur_eff).abs() < f64::EPSILON {
            return;
        }
        let next_zoom = next_eff / ratio;
        let center = CanvasNavigationState::zoom_center_at(world_bounds, loc, next_zoom);
        CanvasNavigationState::apply_zoom_target(
            &runtime,
            ZoomTarget {
                center,
                zoom: next_zoom,
            },
        );
    }
}

pub struct WorkspaceCanvasInput<'a> {
    pub store: AppStore,
    pub model: &'a ReadModel,
    pub snapshot: &'a AcceptedSnapshot,
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    pub render_scope: &'a Scope,
    pub layout_owner: &'a LayoutOwnerIdentity,
    pub active_workspace: Workspace,
    pub assembly_3d: Signal<bool>,
    pub gesture_host: Option<&'a CanvasGestureHost>,
    pub workspace_bounds: Option<(f64, f64, f64, f64)>,
    pub selection_bounds: Option<(f64, f64, f64, f64)>,
}

pub struct CanvasDockState {
    footer: crate::canvas_status_footer::StatusFooter,
    assembly_3d: bool,
    selection_available: bool,
    zoom_percent: f64,
    zoom_scale_ratio: f64,
    snap_guide: Option<String>,
    actions: CameraActions,
}

impl CanvasDockState {
    #[must_use]
    pub fn with_snap_guide(mut self, guide: Option<&SnapGuide>) -> Self {
        self.snap_guide = guide.and_then(format_snap_guide_readout);
        self
    }

    pub fn render(
        &self,
        anchor: Option<crate::canvas_status_footer::AnchorStatus>,
        view_mode: Option<bool>,
        on_view_mode: Option<EventHandler<bool>>,
    ) -> Element {
        if self.assembly_3d {
            if anchor.is_some() {
                rsx! {
                    crate::canvas_status_footer::CanvasBottomDock {
                        findings_errors: self.footer.errors,
                        findings_warnings: self.footer.warnings,
                        findings_detail: self.footer.detail.clone(),
                        anchor,
                        view_mode,
                        on_view_mode,
                    }
                }
            } else {
                self.footer
                    .summary(self.zoom_percent, view_mode, on_view_mode)
            }
        } else {
            self.footer
                .dock(crate::canvas_status_footer::CanvasDockState {
                    selection_available: self.selection_available,
                    zoom_percent: self.zoom_percent,
                    zoom_scale_ratio: self.zoom_scale_ratio,
                    snap_guide: self.snap_guide.clone(),
                    anchor,
                    view_mode,
                    on_view_mode,
                    actions: self.actions,
                })
        }
    }
}

pub struct WorkspaceCanvasOutput {
    pub svg: SvgRef,
    pub surface_size: Signal<(f64, f64)>,
    pub mount: EventHandler<MountedEvent>,
    pub scene_bounds: SceneBounds,
    pub handlers: Option<CanvasEventHandlers>,
    pub status: Element,
    pub dock_state: CanvasDockState,
}

/// Shared 2D/3D canvas camera, gesture handlers, and status footer
/// used by Layout, PCB, Keymap, and Keycaps workspaces.
pub fn use_workspace_canvas(input: WorkspaceCanvasInput<'_>) -> WorkspaceCanvasOutput {
    let WorkspaceCanvasInput {
        store,
        model,
        snapshot,
        document,
        scene,
        render_scope,
        layout_owner,
        active_workspace,
        assembly_3d,
        gesture_host,
        workspace_bounds,
        selection_bounds,
    } = input;
    let runtime = store.runtime();
    let visible =
        boardstudio_web_ui_model::tree::board_visible_parts(&document, &model.active_board_id);
    let visible_positions = boardstudio_web_ui_model::tree::visible_positions(&visible);
    let (svg_surface, mount) = use_svg_surface(runtime.clone(), false);

    let accepted_canvas_source = CanvasSceneSource {
        document: document.clone(),
        scene: snapshot.scene.clone(),
        board_id: render_scope.board_id.clone(),
    };
    let canvas_source = CanvasSceneSource {
        scene: scene.clone(),
        ..accepted_canvas_source.clone()
    };
    let accepted_layout_bounds = use_memo(use_reactive((&accepted_canvas_source,), |(source,)| {
        crate::layout_camera::layout_canvas_bounds(
            &source.document,
            &source.scene,
            &source.board_id,
        )
    }))();
    let displayed_layout_bounds = use_memo(use_reactive(
        (
            &canvas_source,
            &accepted_canvas_source,
            &accepted_layout_bounds,
        ),
        |(source, accepted_source, accepted_bounds)| {
            if source == accepted_source {
                accepted_bounds
            } else {
                crate::layout_camera::layout_canvas_bounds(
                    &source.document,
                    &source.scene,
                    &source.board_id,
                )
            }
        },
    ))();
    let workspace_rect_bounds = if active_workspace == Workspace::Layout {
        accepted_layout_bounds
    } else {
        workspace_bounds
    };
    let raw_bounds = workspace_rect_bounds
        .or(visible_positions)
        .unwrap_or((-50.0, 50.0, -50.0, 50.0));
    let bounds = if active_workspace == Workspace::Layout {
        let surface = (svg_surface.surface_size)();
        crate::layout_camera::aspect_bounds(raw_bounds, surface)
    } else {
        let (min_x, max_x, min_y, max_y) = raw_bounds;
        (min_x - 20.0, max_x + 20.0, min_y - 20.0, max_y + 20.0)
    };
    let (min_x, max_x, min_y, max_y) = bounds;
    let keymap_scale_ratio = if active_workspace == Workspace::Keymap && !assembly_3d() {
        let keymap_surface = (svg_surface.surface_size)();
        displayed_layout_bounds
            .map(|reference| {
                let reference = crate::layout_camera::aspect_bounds(reference, keymap_surface);
                let current = crate::layout_camera::aspect_bounds(
                    (
                        min_x,
                        min_x + (max_x - min_x).max(50.0),
                        min_y,
                        min_y + (max_y - min_y).max(50.0),
                    ),
                    keymap_surface,
                );
                ((reference.1 - reference.0) / (current.1 - current.0)).clamp(0.01, 100.0)
            })
            .filter(|ratio| ratio.is_finite())
            .unwrap_or(1.0)
    } else {
        1.0
    };
    let zoom_percent = model.camera.zoom * keymap_scale_ratio * 100.0;
    let width = (max_x - min_x).max(50.0) / model.camera.zoom;
    let height = (max_y - min_y).max(50.0) / model.camera.zoom;
    let view_x = (min_x + max_x - width) * 0.5 + model.camera.center.x;
    let view_y = -(min_y + max_y + height) * 0.5 - model.camera.center.y;
    let scene_bounds = SceneBounds {
        accepted_canvas_source,
        canvas_source,
        displayed_layout_bounds,
        workspace_rect_bounds,
        bounds,
        min_x,
        max_x,
        min_y,
        max_y,
        keymap_scale_ratio,
        zoom_percent,
        width,
        height,
        view_x,
        view_y,
        view_box: format!("{view_x} {view_y} {width} {height}"),
    };

    let footer_camera_bounds = if active_workspace == Workspace::Layout {
        (min_x + 20.0, max_x - 20.0, min_y + 20.0, max_y - 20.0)
    } else {
        workspace_rect_bounds.unwrap_or((-35.0, 35.0, -25.0, 25.0))
    };
    let footer_board_bounds = if active_workspace == Workspace::Keymap {
        workspace_rect_bounds
    } else {
        displayed_layout_bounds.map(|(x0, x1, y0, y1)| (x0 + 12.0, x1 - 12.0, y0 + 12.0, y1 - 12.0))
    };
    let footer_selection_bounds = if active_workspace == Workspace::Keymap {
        selection_bounds
    } else {
        finding_navigation::selected_part_bounds(
            &document,
            &scene,
            &render_scope.board_id,
            &model.selected_part_ids,
        )
    };
    let workspace = store.workspace;
    let zoom_fn = zoom_2d_handler(
        runtime.clone(),
        workspace,
        render_scope.clone(),
        layout_owner.clone(),
        svg_surface.svg.clone(),
        snapshot,
        &scene_bounds,
    );
    let cam_actions = CameraActions {
        fit_board: fit_2d_camera_handler(
            layout_owner.clone(),
            runtime.clone(),
            workspace,
            svg_surface.svg.clone(),
            footer_camera_bounds,
            FitCameraTarget::Board(footer_board_bounds),
        ),
        fit_selection: fit_2d_camera_handler(
            layout_owner.clone(),
            runtime,
            workspace,
            svg_surface.svg.clone(),
            footer_camera_bounds,
            FitCameraTarget::Selection(model.selected_part_ids.clone(), footer_selection_bounds),
        ),
        zoom_out: {
            let mut zoom = zoom_fn.clone();
            use_callback(move |_| zoom(Some(-1.0)))
        },
        zoom_in: {
            let mut zoom = zoom_fn.clone();
            use_callback(move |_| zoom(Some(1.0)))
        },
        zoom_reset: {
            let mut zoom = zoom_fn;
            use_callback(move |_| zoom(None))
        },
        toggle_pan: {
            let host = gesture_host.cloned();
            let toggle = use_callback(move |()| {
                if let Some(host) = &host {
                    (host.toggle_pan_tool)();
                }
            });
            gesture_host.is_some().then_some(toggle)
        },
    };
    let findings = finding_navigation::layout_findings_for_display(
        &snapshot.scene.findings,
        model
            .display_preview
            .as_ref()
            .map(|preview| preview.findings.as_slice()),
    );
    let presented = finding_navigation::presented_findings(&findings, &document);
    let status_footer = crate::canvas_status_footer::StatusFooter::from_findings(&presented);
    let dock_state = CanvasDockState {
        footer: status_footer,
        assembly_3d: assembly_3d(),
        selection_available: footer_selection_bounds.is_some(),
        zoom_percent: if assembly_3d() {
            model.camera.zoom * 100.0
        } else {
            scene_bounds.zoom_percent
        },
        zoom_scale_ratio: scene_bounds.keymap_scale_ratio,
        snap_guide: model
            .snap_guide
            .as_ref()
            .and_then(format_snap_guide_readout),
        actions: cam_actions,
    };
    let status = dock_state.render(None, None, None);
    type HandlerFn<E> = Rc<dyn Fn(E)>;
    fn use_slot_cb<E: 'static>(
        slot: &Rc<RefCell<Option<RawCanvasHandlers>>>,
        get: fn(&RawCanvasHandlers) -> HandlerFn<E>,
    ) -> EventHandler<E> {
        let slot = slot.clone();
        use_callback(move |e| {
            let f = slot.borrow().as_ref().map(get);
            if let Some(f) = f {
                f(e);
            }
        })
    }
    let wheel_pending: WheelCoalescerSlot =
        use_hook(|| Rc::new(RefCell::new(layout_camera::WheelZoomCoalescer::new())));
    let raw_slot: Rc<RefCell<Option<RawCanvasHandlers>>> = use_hook(|| Rc::new(RefCell::new(None)));
    *raw_slot.borrow_mut() = gesture_host.map(|host| {
        (host.make_raw_handlers)(
            svg_surface.svg.clone(),
            render_scope.clone(),
            layout_owner.clone(),
            scene_bounds.canvas_bounds(),
        )
    });
    let start_pan = use_slot_cb(&raw_slot, |h| h.start_pan.clone());
    let move_pointer = use_slot_cb(&raw_slot, |h| h.move_pointer.clone());
    let end_pointer = use_slot_cb(&raw_slot, |h| h.end_pointer.clone());
    let cancel_pointer = use_slot_cb(&raw_slot, |h| h.cancel_pointer.clone());
    let lost_capture = use_slot_cb(&raw_slot, |h| h.lost_capture.clone());
    let keyboard = use_callback(|_| {});
    let key_up = use_slot_cb(&raw_slot, |h| h.key_up.clone());
    let wheel = use_callback(wheel_handler_with_coalescer(
        wheel_pending,
        store.runtime(),
        svg_surface.svg.clone(),
        render_scope.clone(),
        scene_bounds.canvas_bounds(),
    ));
    let handlers = gesture_host.map(|_| CanvasEventHandlers {
        mount,
        start_pan,
        move_pointer,
        end_pointer,
        cancel_pointer,
        lost_capture,
        keyboard,
        key_up,
        wheel,
    });
    WorkspaceCanvasOutput {
        svg: svg_surface.svg,
        surface_size: svg_surface.surface_size,
        mount,
        scene_bounds,
        handlers,
        status,
        dock_state,
    }
}

#[derive(Clone)]
struct ViewportHandlers(CanvasEventHandlers);

impl PartialEq for ViewportHandlers {
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}

#[component]
fn ReactiveSvgViewport(
    class: &'static str,
    aria_label: &'static str,
    world_bounds: (f64, f64, f64, f64),
    handlers: ViewportHandlers,
    on_extra_pointer_down: Option<EventHandler<PointerEvent>>,
    children: Element,
) -> Element {
    let (vx, vy, vw, vh) = boardstudio_web_ui_model::try_use_app_store()
        .map(|store| {
            let camera = store.camera.read();
            camera_view_rect(world_bounds, &camera)
        })
        .unwrap_or_else(|| {
            let (min_x, max_x, min_y, max_y) = world_bounds;
            let width = (max_x - min_x).max(50.0);
            let height = (max_y - min_y).max(50.0);
            let vx = (min_x + max_x - width) * 0.5;
            let vy = -(min_y + max_y + height) * 0.5;
            (vx, vy, width, height)
        });
    let view_box = format!("{vx} {vy} {vw} {vh}");
    let scope_id = dioxus::core::current_scope_id().0;
    let small_id = format!("m1-canvas-grid-small-{scope_id}");
    let large_id = format!("m1-canvas-grid-large-{scope_id}");
    let small_step = 9.525_f64;
    let large_step = small_step * 5.0;
    let h = handlers.0;
    let cursor = try_use_context::<PanUiSignal>().map_or("auto", |pan| pan.0.read().cursor());
    rsx! {
        svg {
            class: "{class}",
            style: "cursor: {cursor}",
            onauxclick: |e: PointerEvent| e.prevent_default(),
            view_box: "{view_box}",
            preserve_aspect_ratio: "xMidYMid meet",
            tabindex: "0",
            role: "group",
            "aria-label": "{aria_label}",
            onmounted: h.mount,
            onpointerdown: move |e: PointerEvent| {
                h.start_pan.call(e.clone());
                if let Some(extra) = on_extra_pointer_down {
                    extra.call(e);
                }
            },
            onpointermove: h.move_pointer,
            onpointerup: h.end_pointer,
            onpointercancel: h.cancel_pointer,
            onlostpointercapture: h.lost_capture,
            onkeydown: h.keyboard,
            onkeyup: h.key_up,
            onwheel: h.wheel,
            defs {
                pattern {
                    id: "{small_id}",
                    width: "{small_step}",
                    height: "{small_step}",
                    pattern_units: "userSpaceOnUse",
                    path {
                        d: "M {small_step} 0 H 0 V {small_step}",
                        fill: "none",
                        stroke: "var(--grid-small)",
                        stroke_width: "0.18",
                    }
                }
                pattern {
                    id: "{large_id}",
                    width: "{large_step}",
                    height: "{large_step}",
                    pattern_units: "userSpaceOnUse",
                    rect { width: "{large_step}", height: "{large_step}", fill: "url(#{small_id})" }
                    path {
                        d: "M {large_step} 0 H 0 V {large_step}",
                        fill: "none",
                        stroke: "var(--grid-large)",
                        stroke_width: "0.24",
                    }
                }
            }
            rect { x: "{vx}", y: "{vy}", width: "{vw}", height: "{vh}", fill: "url(#{large_id})", opacity: "0.55" }
            g { transform: "scale(1,-1)", {children} }
        }
    }
}

/// Shared 2D SVG canvas shell with inverted-Y world group and pan/zoom/keyboard wiring.
/// Isolates camera signal reads to the `<svg viewBox>` so zooming and panning do not
/// re-render workspace chrome, trees, inspectors, or memoized canvas scenes.
pub fn svg_canvas_viewport(
    class: &'static str,
    aria_label: &'static str,
    world_bounds: (f64, f64, f64, f64),
    handlers: Option<CanvasEventHandlers>,
    on_extra_pointer_down: Option<EventHandler<PointerEvent>>,
    children: Element,
) -> Element {
    let Some(h) = handlers else {
        return rsx! {};
    };
    rsx! {
        ReactiveSvgViewport {
            class,
            aria_label,
            world_bounds,
            handlers: ViewportHandlers(h),
            on_extra_pointer_down,
            {children}
        }
    }
}

/// Format a live [`SnapGuide`] for compact single-line status footer display,
/// collapsing redundant same-target multi-axis labels and deduplicating repeats.
#[must_use]
pub fn format_snap_guide_readout(guide: &SnapGuide) -> Option<String> {
    if guide.lines.is_empty() {
        let trimmed = guide.label.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let [first, second] = guide.lines.as_slice()
        && ((first.kind == SnapGuideKind::EnvelopeGap && second.kind == SnapGuideKind::AlignmentY)
            || (second.kind == SnapGuideKind::EnvelopeGap
                && first.kind == SnapGuideKind::AlignmentY)
            || (first.kind == SnapGuideKind::EnvelopeGap
                && second.kind == SnapGuideKind::AlignmentX)
            || (second.kind == SnapGuideKind::EnvelopeGap
                && first.kind == SnapGuideKind::AlignmentX))
    {
        let gap_line = if first.kind == SnapGuideKind::EnvelopeGap {
            first
        } else {
            second
        };
        let label = gap_line.label.trim();
        if !label.is_empty() {
            return Some(format!("{label} · edges aligned"));
        }
    }
    let mut parts: Vec<String> = Vec::new();
    for line in &guide.lines {
        let label = line.label.trim();
        if !label.is_empty() && !parts.iter().any(|existing| existing == label) {
            parts.push(label.to_owned());
        }
    }
    if parts.is_empty() {
        let trimmed = guide.label.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let [first, second] = parts.as_slice()
        && let (Some((p1, s1)), Some((p2, s2))) =
            (first.split_once(" · "), second.split_once(" · "))
        && p1 == p2
    {
        let merged = match (s1, s2) {
            ("align X", "align Y") | ("align Y", "align X") => format!("{p1} · align X + Y"),
            ("center X", "center Y") | ("center Y", "center X") => format!("{p1} · center X + Y"),
            _ => format!("{p1} · {s1} · {s2}"),
        };
        return Some(merged);
    }
    Some(parts.join(" · "))
}

#[cfg(test)]
mod stage_tests {
    use super::{PanUi, StageLayerAttrs, StageMode, format_snap_guide_readout, stage_layer_attrs};
    use boardstudio_application::interactions::{SnapGuide, SnapGuideKind, SnapGuideLine};
    use boardstudio_model::model::Vec2;

    fn guide_line(kind: SnapGuideKind, label: &str) -> SnapGuideLine {
        SnapGuideLine {
            from: Vec2::default(),
            to: Vec2 { x: 10.0, y: 0.0 },
            kind,
            label: label.to_owned(),
        }
    }

    #[test]
    fn snap_guide_readout_collapses_same_target_multi_axis_and_duplicates() {
        let dual_same = SnapGuide {
            at: Vec2::default(),
            from: Vec2::default(),
            to: Vec2::default(),
            label: "SW1 · align X · SW1 · align Y".into(),
            lines: vec![
                guide_line(SnapGuideKind::AlignmentX, "SW1 · align X"),
                guide_line(SnapGuideKind::AlignmentY, "SW1 · align Y"),
            ],
        };
        assert_eq!(
            format_snap_guide_readout(&dual_same).as_deref(),
            Some("SW1 · align X + Y")
        );

        let dual_diff = SnapGuide {
            at: Vec2::default(),
            from: Vec2::default(),
            to: Vec2::default(),
            label: "SW1 · align X · SW2 · center Y".into(),
            lines: vec![
                guide_line(SnapGuideKind::AlignmentX, "SW1 · align X"),
                guide_line(SnapGuideKind::AlignmentY, "SW2 · center Y"),
            ],
        };
        assert_eq!(
            format_snap_guide_readout(&dual_diff).as_deref(),
            Some("SW1 · align X · SW2 · center Y")
        );

        let dup_port = SnapGuide {
            at: Vec2::default(),
            from: Vec2::default(),
            to: Vec2::default(),
            label: "USB-C flush with board edge".into(),
            lines: vec![
                guide_line(SnapGuideKind::PortFlush, "USB-C flush with board edge"),
                guide_line(SnapGuideKind::PortFlush, "USB-C flush with board edge"),
            ],
        };
        assert_eq!(
            format_snap_guide_readout(&dup_port).as_deref(),
            Some("USB-C flush with board edge")
        );

        let fallback = SnapGuide {
            at: Vec2::default(),
            from: Vec2::default(),
            to: Vec2::default(),
            label: "  Board edge  ".into(),
            lines: Vec::new(),
        };
        assert_eq!(
            format_snap_guide_readout(&fallback).as_deref(),
            Some("Board edge")
        );
    }

    #[test]
    fn pan_cursor_follows_armed_then_dragging() {
        let ui = |armed, dragging| {
            PanUi {
                tool: armed,
                armed,
                dragging,
            }
            .cursor()
        };
        assert_eq!(ui(false, false), "auto");
        assert_eq!(ui(true, false), "grab");
        assert_eq!(ui(true, true), "grabbing");
        // A middle-button drag shows grabbing even when nothing is armed.
        assert_eq!(ui(false, true), "grabbing");
    }

    #[test]
    fn stage_mode_and_attrs_are_mutually_exclusive() {
        assert_eq!(StageMode::from_assembly_3d(false), StageMode::Mode2D);
        assert_eq!(StageMode::from_assembly_3d(true), StageMode::Mode3D);
        assert!(!StageMode::Mode2D.is_3d());
        assert!(StageMode::Mode3D.is_3d());

        assert_eq!(
            stage_layer_attrs(StageMode::Mode2D),
            StageLayerAttrs {
                id: "stage-2d",
                data_stage_mode: "2d",
                class: "stage-layer stage-layer-2d",
            }
        );
        assert_eq!(
            stage_layer_attrs(StageMode::Mode3D),
            StageLayerAttrs {
                id: "stage-3d",
                data_stage_mode: "3d",
                class: "stage-layer stage-layer-3d",
            }
        );
        assert_eq!(
            StageMode::Mode2D.attrs(),
            stage_layer_attrs(StageMode::Mode2D)
        );
        assert_eq!(
            StageMode::Mode3D.attrs(),
            stage_layer_attrs(StageMode::Mode3D)
        );
    }
}
