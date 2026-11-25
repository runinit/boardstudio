//! Shared 2D SVG canvas mount, resize observation, wheel-zoom coalescing,
//! camera bounds/fit/zoom actions, and generic pan/drag gesture host.
use crate::canvas_navigation::{CanvasNavigationState, ZoomTarget};
use crate::layout_camera;
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SnapshotToken};
use boardstudio_model::model::{Position, ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_model::{
    AppStore, Workspace, finding_navigation,
    selection::{active_board_scope_matches, current_layout_owner},
    state::{ActiveSvgSurface, LayoutOwnerIdentity},
    svg_coordinates::{PointerLocation, pointer_location},
};
use dioxus::prelude::*;
use dioxus_web::WebEventExt;
use std::{cell::RefCell, rc::Rc, sync::Arc};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::SvgElement;

pub type SvgRef = Rc<RefCell<Option<SvgElement>>>;
pub type CanvasBounds = ((f64, f64, f64, f64), f64, (f64, f64, f64, f64));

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
pub type MakeCanvasHandlersFn = Rc<
    dyn Fn(
        SvgRef,
        Scope,
        LayoutOwnerIdentity,
        CanvasBounds,
        EventHandler<MountedEvent>,
    ) -> CanvasEventHandlers,
>;

/// Shared pan / part-drag gesture bridge provided by the shell's unified
/// workbench keyboard/pointer controller so PCB, Keymap, and Keycaps drive
/// pan and part-drag without depending on `boardstudio-web-layout`.
#[derive(Clone)]
pub struct CanvasGestureHost {
    pub space_down: Rc<dyn Fn() -> bool>,
    pub is_busy: Rc<dyn Fn() -> bool>,
    pub version: Rc<dyn Fn() -> u64>,
    pub has_active_pan_or_drag: Rc<dyn Fn() -> bool>,
    pub cancel_scoped: Rc<dyn Fn(&Scope)>,
    pub begin_pan: BeginPanFn,
    pub begin_part_drag: BeginPartDragFn,
    pub make_handlers: MakeCanvasHandlersFn,
}

type GeometryObserverSlot = Rc<
    RefCell<
        Option<(
            web_sys::ResizeObserver,
            Closure<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>,
        )>,
    >,
>;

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
    if let Some((previous, _)) = observer.borrow_mut().take() {
        previous.disconnect();
    }
    let measured = surface.clone();
    let callback =
        Closure::<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>::new(move |_, _| {
            let rect = measured.get_bounding_client_rect();
            let next = (rect.width(), rect.height());
            if size.try_peek().is_ok_and(|cur| *cur != next) {
                let _ = size.try_write().map(|mut cur| *cur = next);
            }
        });
    if let Ok(next) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) {
        next.observe(surface);
        *observer.borrow_mut() = Some((next, callback));
    }
}

/// Mount an SVG ref, ResizeObserver, and `ActiveSvgSurface` registration scoped
/// to the mounted 2D workspace canvas. Cleans up observer & shared ref on drop.
pub fn use_svg_surface(
    runtime: Rc<Runtime>,
    focus_on_mount: bool,
) -> (SvgSurface, EventHandler<MountedEvent>) {
    let svg: SvgRef = use_hook(|| Rc::new(RefCell::new(None::<SvgElement>)));
    let surface_size = use_signal(|| (1.0_f64, 1.0_f64));
    let geometry_observer: GeometryObserverSlot = use_hook(|| Rc::new(RefCell::new(None)));
    let shared_svg = try_use_context::<ActiveSvgSurface>().map(|slot| slot.0);

    use_drop({
        let geometry_observer = geometry_observer.clone();
        let svg = svg.clone();
        let shared_svg = shared_svg.clone();
        move || {
            if let Some((observer, _)) = geometry_observer.borrow_mut().take() {
                observer.disconnect();
            }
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
        let shared_svg = shared_svg;
        move |event: MountedEvent| {
            let mut inner = CanvasNavigationState::mount_handler(
                surface_size,
                runtime.clone(),
                svg.clone(),
                focus_on_mount,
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

pub fn wheel_handler(
    runtime: Rc<Runtime>,
    svg: SvgRef,
    scope: Scope,
    bounds: CanvasBounds,
) -> impl FnMut(WheelEvent) + Clone + 'static {
    let pending = Rc::new(RefCell::new(layout_camera::WheelZoomCoalescer::new()));
    move |event: WheelEvent| {
        if runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let Some(w) = event.data().try_as_web_event() else {
            return;
        };
        w.prevent_default();
        let (vx, vy, vw, vh) = bounds.0;
        let rect = svg.borrow().as_ref().map(|e| e.get_bounding_client_rect());
        let loc =
            rect.and_then(|r| pointer_location(&r, w.client_x(), w.client_y(), vx, vy, vw, vh));
        let (Some(l), Some(win)) = (loc, web_sys::window()) else {
            return;
        };
        let anc = layout_camera::WheelAnchor {
            world: l.world,
            x_fraction: l.x_fraction,
            y_fraction: l.y_fraction,
        };
        if !pending.borrow_mut().push(w.delta_y(), anc) {
            return;
        }
        let (pend, rt, sc) = (pending.clone(), runtime.clone(), scope.clone());
        let cb = Closure::once_into_js(move || {
            let mut p = pend.borrow_mut();
            let start = rt.model().camera.zoom;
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
        let _ = win.request_animation_frame(cb.unchecked_ref());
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

pub struct SceneBoundsInput<'a> {
    pub enabled: bool,
    pub model: &'a ReadModel,
    pub snapshot: &'a AcceptedSnapshot,
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    pub render_scope: Scope,
    pub active_workspace: Workspace,
    pub workspace_bounds: Option<(f64, f64, f64, f64)>,
    pub visible_positions: Option<(f64, f64, f64, f64)>,
    pub layout_assembly_3d: Signal<bool>,
    pub svg: SvgRef,
    pub zoom_surface_size: Signal<(f64, f64)>,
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

pub fn use_scene_bounds(input: SceneBoundsInput<'_>) -> SceneBounds {
    let SceneBoundsInput {
        enabled,
        model,
        snapshot,
        document,
        scene,
        render_scope,
        active_workspace,
        workspace_bounds,
        visible_positions,
        layout_assembly_3d,
        svg,
        zoom_surface_size,
    } = input;
    let accepted_canvas_source = CanvasSceneSource {
        document: document.clone(),
        scene: snapshot.scene.clone(),
        board_id: render_scope.board_id.clone(),
    };
    let canvas_source = CanvasSceneSource {
        scene: scene.clone(),
        ..accepted_canvas_source.clone()
    };
    let accepted_layout_bounds = use_memo(use_reactive(
        (&accepted_canvas_source, &enabled),
        |(source, enabled)| {
            enabled
                .then(|| {
                    finding_navigation::layout_canvas_bounds(
                        &source.document,
                        &source.scene,
                        &source.board_id,
                    )
                })
                .flatten()
        },
    ))();
    let displayed_layout_bounds = use_memo(use_reactive(
        (
            &canvas_source,
            &accepted_canvas_source,
            &accepted_layout_bounds,
            &enabled,
        ),
        |(source, accepted_source, accepted_bounds, enabled)| {
            if !enabled {
                return None;
            }
            if source == accepted_source {
                accepted_bounds
            } else {
                finding_navigation::layout_canvas_bounds(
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
    let bounds = workspace_rect_bounds.or(visible_positions);
    let bounds = bounds.unwrap_or((-50.0, 50.0, -50.0, 50.0));
    let bounds = if active_workspace == Workspace::Layout {
        let surface = svg
            .borrow()
            .as_ref()
            .map(|surface| {
                let rect = surface.get_bounding_client_rect();
                (rect.width(), rect.height())
            })
            .unwrap_or((1.0, 1.0));
        finding_navigation::aspect_bounds(bounds, surface)
    } else {
        let (min_x, max_x, min_y, max_y) = bounds;
        (min_x - 20.0, max_x + 20.0, min_y - 20.0, max_y + 20.0)
    };
    let (min_x, max_x, min_y, max_y) = bounds;
    let keymap_surface = zoom_surface_size();
    let keymap_scale_ratio = if active_workspace == Workspace::Keymap && !layout_assembly_3d() {
        displayed_layout_bounds
            .map(|reference| {
                let reference = finding_navigation::aspect_bounds(reference, keymap_surface);
                let current = finding_navigation::aspect_bounds(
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
    let view_box = format!("{view_x} {view_y} {width} {height}");
    SceneBounds {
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
        view_box,
    }
}

pub struct FooterBoundsInput<'a> {
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    pub workspace_rect_bounds: Option<(f64, f64, f64, f64)>,
    pub displayed_layout_bounds: Option<(f64, f64, f64, f64)>,
    pub active_workspace: Workspace,
    pub selection_bounds: Option<(f64, f64, f64, f64)>,
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    pub board_id: String,
    pub model: &'a ReadModel,
}

pub struct FooterBounds {
    pub footer_camera_bounds: (f64, f64, f64, f64),
    pub footer_board_bounds: Option<(f64, f64, f64, f64)>,
    pub footer_selection_bounds: Option<(f64, f64, f64, f64)>,
    pub footer_selection_available: bool,
}

pub fn footer_bounds(input: FooterBoundsInput<'_>) -> FooterBounds {
    let FooterBoundsInput {
        min_x,
        max_x,
        min_y,
        max_y,
        workspace_rect_bounds,
        displayed_layout_bounds,
        active_workspace,
        selection_bounds,
        document,
        scene,
        board_id,
        model,
    } = input;
    let footer_selected_ids = model.selected_part_ids.clone();
    let footer_camera_bounds = if active_workspace == Workspace::Layout {
        (min_x + 20.0, max_x - 20.0, min_y + 20.0, max_y - 20.0)
    } else {
        workspace_rect_bounds.unwrap_or((-35.0, 35.0, -25.0, 25.0))
    };
    let footer_board_bounds = if active_workspace == Workspace::Keymap {
        workspace_rect_bounds
    } else {
        displayed_layout_bounds.map(|(min_x, max_x, min_y, max_y)| {
            (min_x + 12.0, max_x - 12.0, min_y + 12.0, max_y - 12.0)
        })
    };
    let footer_selection_bounds = if active_workspace == Workspace::Keymap {
        selection_bounds
    } else {
        finding_navigation::selected_part_bounds(&document, &scene, &board_id, &footer_selected_ids)
    };
    let footer_selection_available = footer_selection_bounds.is_some();
    FooterBounds {
        footer_camera_bounds,
        footer_board_bounds,
        footer_selection_bounds,
        footer_selection_available,
    }
}

#[derive(Clone)]
pub enum FitCameraTarget {
    Board {
        board_bounds: Option<(f64, f64, f64, f64)>,
    },
    Selection {
        selection_ids: Vec<String>,
        selection_bounds: Option<(f64, f64, f64, f64)>,
    },
}

#[derive(Clone)]
pub struct FitCameraInput {
    pub layout_owner: LayoutOwnerIdentity,
    pub runtime: Rc<Runtime>,
    pub workspace: Signal<Workspace>,
    pub svg: SvgRef,
    pub canvas_bounds: (f64, f64, f64, f64),
    pub target: FitCameraTarget,
    pub toolbar_height: fn() -> f64,
}

pub fn default_toolbar_height() -> f64 {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector("[role='group'][aria-label='Keymap commands']")
                .ok()
                .flatten()
        })
        .map(|toolbar| toolbar.get_bounding_client_rect().height())
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(42.0)
}

pub fn fit_2d_camera_handler(input: FitCameraInput) -> EventHandler<()> {
    let FitCameraInput {
        layout_owner: owner,
        runtime: camera_runtime,
        workspace,
        svg,
        canvas_bounds,
        target,
        toolbar_height,
    } = input;
    use_callback(move |_| {
        if current_layout_owner(&camera_runtime, workspace) != owner {
            return;
        }
        let current = camera_runtime.model();
        if let FitCameraTarget::Selection { selection_ids, .. } = &target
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
            FitCameraTarget::Board { board_bounds } => {
                board_bounds.unwrap_or((-35.0, 35.0, -25.0, 25.0))
            }
            FitCameraTarget::Selection {
                selection_bounds, ..
            } => {
                let Some(bounds) = *selection_bounds else {
                    return;
                };
                bounds
            }
        };
        let svg_ref = svg.borrow();
        let Some(surface) = svg_ref.as_ref() else {
            return;
        };
        let rect = surface.get_bounding_client_rect();
        let Some(camera) = layout_camera::fit_camera(
            canvas_bounds,
            target_bounds,
            (rect.width(), rect.height()),
            toolbar_height(),
        ) else {
            return;
        };
        let _ = camera_runtime.set_camera(camera.center, camera.zoom);
    })
}

pub struct Zoom2dInput {
    pub zoom_runtime: Rc<Runtime>,
    pub zoom_workspace: Signal<Workspace>,
    pub zoom_scope: Scope,
    pub zoom_owner: LayoutOwnerIdentity,
    pub zoom_svg: SvgRef,
    pub zoom_token: SnapshotToken,
    pub zoom_revision: u64,
    pub zoom_ratio: f64,
    pub zoom_bounds: (f64, f64, f64, f64),
    pub zoom_view: (f64, f64, f64, f64),
}

pub fn zoom_2d_handler(input: Zoom2dInput) -> impl FnMut(f64) + Clone + 'static {
    let Zoom2dInput {
        zoom_runtime,
        zoom_workspace,
        zoom_scope,
        zoom_owner,
        zoom_svg,
        zoom_token,
        zoom_revision,
        zoom_ratio,
        zoom_bounds,
        zoom_view,
    } = input;
    move |direction: f64| {
        let current = zoom_runtime.model();
        if current_layout_owner(&zoom_runtime, zoom_workspace) != zoom_owner
            || zoom_runtime.scope().as_ref() != Some(&zoom_scope)
            || current.active_board_id != zoom_scope.board_id
            || current.active_instance_id != zoom_scope.instance_id
        {
            return;
        }
        let Some(accepted) = current.accepted.as_ref() else {
            return;
        };
        if accepted.token != zoom_token
            || accepted.document.revision != zoom_revision
            || accepted.document.id != zoom_scope.document_id
            || accepted.session_epoch != zoom_scope.session_epoch
        {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        let (Ok(client_x), Ok(client_y)) = (window.inner_width(), window.inner_height()) else {
            return;
        };
        let (Some(client_x), Some(client_y)) = (client_x.as_f64(), client_y.as_f64()) else {
            return;
        };
        let surface_ref = zoom_svg.borrow();
        let Some(surface) = surface_ref.as_ref() else {
            return;
        };
        let rect = surface.get_bounding_client_rect();
        let (view_x, view_y, width, height) = zoom_view;
        let Some(location) = pointer_location(
            &rect,
            (client_x * 0.5).round() as i32,
            (client_y * 0.5).round() as i32,
            view_x,
            view_y,
            width,
            height,
        ) else {
            return;
        };
        let current_effective = current.camera.zoom * zoom_ratio;
        let next_effective = layout_camera::step_zoom(current_effective, direction);
        if (next_effective - current_effective).abs() < f64::EPSILON {
            return;
        }
        let next_zoom = next_effective / zoom_ratio;
        let center = CanvasNavigationState::zoom_center_at(zoom_bounds, location, next_zoom);
        CanvasNavigationState::apply_zoom_target(
            &zoom_runtime,
            ZoomTarget {
                center,
                zoom: next_zoom,
            },
        );
    }
}

#[derive(Clone, Copy)]
pub struct CameraActions {
    pub fit_board: EventHandler<()>,
    pub fit_selection: EventHandler<()>,
    pub zoom_out: EventHandler<()>,
    pub zoom_in: EventHandler<()>,
}

pub struct CameraActionsInput<'a> {
    pub store: AppStore,
    pub layout_owner: &'a LayoutOwnerIdentity,
    pub render_scope: &'a Scope,
    pub snapshot: &'a AcceptedSnapshot,
    pub svg: &'a SvgRef,
    pub footer: &'a FooterBounds,
    pub bounds: &'a SceneBounds,
    pub selection_ids: &'a [String],
    pub toolbar_height: fn() -> f64,
}

pub fn camera_actions(input: CameraActionsInput<'_>) -> CameraActions {
    let CameraActionsInput {
        store,
        layout_owner,
        render_scope,
        snapshot,
        svg,
        footer,
        bounds,
        selection_ids,
        toolbar_height,
    } = input;
    let runtime = store.runtime();
    let workspace = store.workspace;
    let FooterBounds {
        footer_board_bounds,
        footer_camera_bounds,
        footer_selection_bounds,
        ..
    } = *footer;
    let on_fit_board = fit_2d_camera_handler(FitCameraInput {
        layout_owner: layout_owner.clone(),
        runtime: runtime.clone(),
        workspace,
        svg: svg.clone(),
        canvas_bounds: footer_camera_bounds,
        target: FitCameraTarget::Board {
            board_bounds: footer_board_bounds,
        },
        toolbar_height,
    });
    let on_fit_selection = fit_2d_camera_handler(FitCameraInput {
        layout_owner: layout_owner.clone(),
        runtime: runtime.clone(),
        workspace,
        svg: svg.clone(),
        canvas_bounds: footer_camera_bounds,
        target: FitCameraTarget::Selection {
            selection_ids: selection_ids.to_vec(),
            selection_bounds: footer_selection_bounds,
        },
        toolbar_height,
    });
    let zoom_fn = zoom_2d_handler(Zoom2dInput {
        zoom_runtime: runtime.clone(),
        zoom_workspace: workspace,
        zoom_scope: render_scope.clone(),
        zoom_owner: layout_owner.clone(),
        zoom_svg: svg.clone(),
        zoom_token: snapshot.token,
        zoom_revision: snapshot.document.revision,
        zoom_ratio: bounds.keymap_scale_ratio,
        zoom_bounds: bounds.bounds,
        zoom_view: (bounds.view_x, bounds.view_y, bounds.width, bounds.height),
    });
    let on_zoom_out = {
        let mut zoom = zoom_fn.clone();
        use_callback(move |_| zoom(-1.0))
    };
    let on_zoom_in = {
        let mut zoom = zoom_fn;
        use_callback(move |_| zoom(1.0))
    };
    CameraActions {
        fit_board: on_fit_board,
        fit_selection: on_fit_selection,
        zoom_out: on_zoom_out,
        zoom_in: on_zoom_in,
    }
}

pub fn camera_commands(camera: CameraActions) -> impl Iterator<Item = crate::ui::command::Command> {
    [
        ("Fit board", camera.fit_board),
        ("Zoom out", camera.zoom_out),
        ("Zoom in", camera.zoom_in),
    ]
    .into_iter()
    .map(|(label, on_select)| crate::ui::command::Command {
        group: "View",
        label: label.into(),
        reason: None,
        hint: None,
        on_select,
    })
}
