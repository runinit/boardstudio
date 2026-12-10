use crate::canvas_interaction::{
    ActivePan, ActivePartDrag, CanvasEvent, CanvasMode, GestureSeed, LayoutInteraction,
    PointerSample, begin_body_drag, client_point, focus_svg, release_capture, submit_gesture_step,
};
use crate::matrix_transform_operation::MatrixTransformFields as Fields;
use crate::objects::{
    self, LayoutWorkspaceState, MatrixPlacementMove, MatrixPlacementSession,
    MatrixTransformController, MirroredPairMove, MirroredPairSession, ScopedTreeContext,
    TreeContext, context_for_cell, context_for_part, gesture_snap_inputs,
};
use crate::part_placement::plan::{
    PlacementSnapResult, board_contours_for_board, snap_placement_with_contours,
};
use crate::part_placement::{
    ActivePartPlacement, PartPlacementSession, PlacementSnapOptions, placement_gap,
    pointer_release_commits,
};
use crate::runtime::Runtime;
use crate::workspace::canvas::{MatrixPointerDown, PartPointerDown};
use crate::workspace::input::LayoutInput;
use crate::workspace::pending_picks::{apply_pending_anchor_pick, apply_pending_splay_origin_pick};
use crate::workspace::selection_handlers::layout_owner_is_current as owner_ok;
use CanvasMode as Mode;
use boardstudio_application::{
    ReadModel, Scope, SelectionMode, interactions::SnapGuide, resolved_document,
};
use boardstudio_model::model::{Position, Vec2};
use boardstudio_web_layout_core::interaction::InteractionEffect;
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::{
        self, MatrixCellSelection, SelectionAdapter, cancel_drag_if_owned, cancel_scoped_drag,
        eligible_live_ids, owns_session_gesture, resolve_context,
        submit_canvas_selection as submit_sel, submit_matrix_cell_selection as submit_cell,
    },
    split_focus::context_half,
    state::{LayoutOwnerIdentity, TreeCellAnchor},
    svg_coordinates::{coordinates, coordinates_with_scale},
    tree::{OwnedTreeCellAnchor, tree_cell_anchor_for_owner, update_tree_cell_anchor},
};
use boardstudio_web_ui_shared::{
    canvas_navigation::CanvasNavigationState,
    canvas_surface::{
        CanvasBounds, CanvasEventHandlers, CanvasGestureHost, RawCanvasHandlers, SvgRef,
        WheelCoalescerSlot, camera_view_rect, wheel_handler_with_coalescer,
    },
    layout_camera::WheelZoomCoalescer,
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub(crate) type AnchorRef = Rc<RefCell<Option<OwnedTreeCellAnchor>>>;

#[derive(Clone)]
pub(crate) struct CanvasSurface {
    pub runtime: Rc<Runtime>,
    pub svg: SvgRef,
    pub adapter: SelectionAdapter,
    pub interaction: LayoutInteraction,
    pub scope: Scope,
    pub owner: LayoutOwnerIdentity,
    pub workspace: Signal<Workspace>,
    pub bounds: CanvasBounds,
    pub tree_cell_anchor: AnchorRef,
    pub layout_state: LayoutWorkspaceState,
    pub transform_inspector: Option<MatrixTransformController>,
    pub layout_target: Option<Signal<Option<String>>>,
    pub range_ids: Rc<Vec<String>>,
    pub placement_snap_guide: Signal<Option<SnapGuide>>,
}

#[derive(Clone)]
pub(crate) struct PlacementSessions {
    pub part: PartPlacementSession,
    pub matrix: MatrixPlacementSession,
    pub mirrored_pair: MirroredPairSession,
}

#[derive(Clone)]
pub(crate) struct CanvasAdapter {
    pub surface: CanvasSurface,
    pub navigation: CanvasNavigationState,
    pub placement: Option<PlacementSessions>,
    pub interaction_version: Option<Signal<u64>>,
}

pub(crate) struct LayoutPointer {
    pub matrix_pointer_down: EventHandler<MatrixPointerDown>,
    pub part_pointer_down: EventHandler<PartPointerDown>,
    pub outline_pointer_down: EventHandler<PointerEvent>,
}

enum LiveGesture {
    Pan(ActivePan),
    Parts(ActivePartDrag),
}

enum CanvasHit {
    Matrix(MatrixPointerDown),
    Part(PartPointerDown),
}

pub(crate) fn use_canvas_surface(
    ctx: CanvasAdapter,
    mount: EventHandler<MountedEvent>,
    keyboard: impl FnMut(KeyboardEvent) + Clone + 'static,
    key_up: impl FnMut(KeyboardEvent) + Clone + 'static,
) -> CanvasEventHandlers {
    let (s, ver) = (&ctx.surface, ctx.interaction_version);
    let wheel_pending: WheelCoalescerSlot =
        use_hook(|| Rc::new(RefCell::new(WheelZoomCoalescer::new())));
    let wh = wheel_handler_with_coalescer(
        wheel_pending,
        s.runtime.clone(),
        s.svg.clone(),
        s.scope.clone(),
        s.bounds,
    );
    let inp = use_context::<LayoutInput>();
    let cancel_pointer = use_cancel_callback(inp, ver, false);
    let lost_capture = use_cancel_callback(inp, ver, true);
    let c1 = Rc::new(ctx);
    let (c2, c3) = (c1.clone(), c1.clone());
    CanvasEventHandlers {
        mount,
        start_pan: use_callback(move |e| c1.handle_start_pan(e)),
        move_pointer: use_callback(move |e| c2.handle_move(e)),
        end_pointer: use_callback(move |e| c3.handle_end(e)),
        cancel_pointer,
        lost_capture,
        keyboard: use_callback(keyboard),
        key_up: use_callback(key_up),
        wheel: use_callback(wh),
    }
}

fn use_cancel_callback(
    inp: LayoutInput,
    ver: Option<Signal<u64>>,
    lost: bool,
) -> EventHandler<PointerEvent> {
    use_callback(move |e: PointerEvent| {
        let id = e.pointer_id();
        let ev = if lost {
            CanvasEvent::LostPointerCapture(id)
        } else {
            CanvasEvent::PointerCancel(id)
        };
        if inp
            .dispatch(ev)
            .iter()
            .any(|x| matches!(x, InteractionEffect::Cancel(_)))
            && let Some(mut v) = ver
        {
            v += 1;
        }
    })
}

pub(crate) struct CanvasGestureHostInput {
    pub store: AppStore,
    pub adapter: SelectionAdapter,
    pub interaction: LayoutInteraction,
    pub input: LayoutInput,
    pub navigation: CanvasNavigationState,
    pub tree_cell_anchor: AnchorRef,
    pub layout_state: LayoutWorkspaceState,
    pub layout_target: Option<Signal<Option<String>>>,
}

pub(crate) fn make_canvas_gesture_host(host: CanvasGestureHostInput) -> CanvasGestureHost {
    let CanvasGestureHostInput {
        store,
        adapter,
        interaction,
        input,
        navigation,
        tree_cell_anchor,
        layout_state,
        layout_target,
    } = host;
    let runtime = store.runtime();
    CanvasGestureHost {
        pan_armed: Rc::new(move || interaction.pan_armed()),
        toggle_pan_tool: Rc::new(move || {
            input.dispatch(CanvasEvent::TogglePanTool);
        }),
        is_busy: Rc::new(move || interaction.current().is_some()),
        version: Rc::new(move || interaction.version()),
        has_active_pan_or_drag: Rc::new(move || {
            interaction.pan().is_some() || interaction.part_drag().is_some()
        }),
        cancel_scoped: Rc::new(move |scope| interaction.cancel_scoped(scope)),
        begin_pan: Rc::new({
            let runtime = runtime.clone();
            move |pointer_id, client, scope, generation, start_camera, svg| {
                let seed = GestureSeed::Pan {
                    scope,
                    generation,
                    start_camera,
                    direct: false,
                };
                capture_canvas_drag(interaction, pointer_id, client, false, seed, &runtime, svg)
            }
        }),
        begin_part_drag: Rc::new({
            let runtime = runtime.clone();
            move |pointer_id, client, scope, generation, origin_mm, positions, svg| {
                let seed = GestureSeed::PartDrag {
                    scope,
                    generation,
                    origin_mm,
                    positions,
                };
                capture_canvas_drag(interaction, pointer_id, client, false, seed, &runtime, svg)
            }
        }),
        make_raw_handlers: Rc::new({
            move |svg, scope, owner, bounds| {
                let cancel = |lost: bool| -> Rc<dyn Fn(PointerEvent)> {
                    let (rt, svg_ref, sc) = (runtime.clone(), svg.clone(), scope.clone());
                    Rc::new(move |e: PointerEvent| {
                        if interaction.pointer() == Some(e.pointer_id()) {
                            let ev = if lost {
                                CanvasEvent::LostPointerCapture(e.pointer_id())
                            } else {
                                CanvasEvent::PointerCancel(e.pointer_id())
                            };
                            input.dispatch(ev);
                            if let Some(d) = interaction.take_canceled_drag() {
                                cancel_scoped_drag(&rt, &svg_ref, Some(&sc), &d);
                            }
                        }
                    })
                };
                let cancel_pointer = cancel(false);
                let lost_capture = cancel(true);
                let adapter_ctx = Rc::new(CanvasAdapter {
                    surface: CanvasSurface {
                        runtime: runtime.clone(),
                        svg,
                        adapter: adapter.clone(),
                        interaction,
                        scope,
                        owner,
                        workspace: store.workspace,
                        bounds,
                        tree_cell_anchor: tree_cell_anchor.clone(),
                        layout_state,
                        transform_inspector: None,
                        layout_target,
                        range_ids: Rc::default(),
                        placement_snap_guide: store.placement_snap_guide,
                    },
                    navigation: navigation.clone(),
                    placement: None,
                    interaction_version: None,
                });
                let (c1, c2, c3) = (adapter_ctx.clone(), adapter_ctx.clone(), adapter_ctx);
                RawCanvasHandlers {
                    start_pan: Rc::new(move |e| c1.handle_start_pan(e)),
                    move_pointer: Rc::new(move |e| c2.handle_move(e)),
                    end_pointer: Rc::new(move |e| c3.handle_end(e)),
                    cancel_pointer,
                    lost_capture,
                    key_up: Rc::new(move |e| input.keyup(e)),
                }
            }
        }),
    }
}

pub(crate) struct CanvasPointerInput {
    pub scope: Scope,
    pub owner: LayoutOwnerIdentity,
    pub visible_ids: Vec<String>,
    pub svg: SvgRef,
    pub bounds: CanvasBounds,
    pub tree_cell_anchor: AnchorRef,
    pub transform_inspector: MatrixTransformController,
    pub layout_target: Option<Signal<Option<String>>>,
}

pub(crate) fn build_canvas_pointer(input: CanvasPointerInput) -> LayoutPointer {
    let CanvasPointerInput {
        scope,
        owner,
        visible_ids,
        svg,
        bounds,
        tree_cell_anchor,
        transform_inspector,
        layout_target,
    } = input;
    let store = boardstudio_web_ui_model::use_app_store();
    let s = Rc::new(CanvasSurface {
        runtime: store.runtime(),
        svg,
        adapter: use_context(),
        interaction: use_context(),
        scope,
        owner,
        workspace: store.workspace,
        bounds,
        tree_cell_anchor,
        layout_state: use_context(),
        transform_inspector: Some(transform_inspector),
        layout_target,
        range_ids: Rc::new(visible_ids),
        placement_snap_guide: store.placement_snap_guide,
    });
    let m = s.clone();
    let o = s.clone();
    LayoutPointer {
        matrix_pointer_down: use_callback(move |r| m.on_down(CanvasHit::Matrix(r))),
        part_pointer_down: use_callback(move |r| s.on_down(CanvasHit::Part(r))),
        outline_pointer_down: use_callback(move |ev| o.on_outline_down(ev)),
    }
}

impl CanvasSurface {
    fn live_view_rect(&self) -> (f64, f64, f64, f64) {
        let camera = self.runtime.with_model(|model| model.camera);
        camera_view_rect(self.bounds.2, &camera)
    }

    fn world_pt(&self, p: &PointerSample) -> Option<Vec2> {
        let (x, y, w, h) = self.live_view_rect();
        let borrowed = self.svg.borrow();
        let element = borrowed
            .as_ref()
            .map(|surface| boardstudio_web_ui_shared::dom::Element::from(surface.clone()));
        coordinates(element.as_ref(), p.client_x(), p.client_y(), x, y, w, h)
    }

    fn world_scaled(&self, p: &PointerSample) -> Option<(Vec2, f64)> {
        let (x, y, w, h) = self.live_view_rect();
        let borrowed = self.svg.borrow();
        let element = borrowed
            .as_ref()
            .map(|surface| boardstudio_web_ui_shared::dom::Element::from(surface.clone()));
        coordinates_with_scale(element.as_ref(), p.client_x(), p.client_y(), x, y, w, h)
    }

    fn scope_ok(&self) -> bool {
        self.runtime.scope().as_ref() == Some(&self.scope)
    }

    fn preempt(&self, event: &PointerEvent, up: bool) -> bool {
        let sample = PointerSample::from_event(event);
        self.interaction.sync_control(sample.ctrl_key());
        self.interaction.route_pointer(event, up)
            || self
                .interaction
                .pointer()
                .is_some_and(|p| p != sample.pointer_id())
    }

    fn pan(&self, p: &PointerSample, direct: bool) -> bool {
        let start_camera = self.runtime.with_model(|m| m.camera.center);
        let (scope, generation) = (self.scope.clone(), self.scope.scope_epoch);
        let seed = GestureSeed::Pan {
            scope,
            generation,
            start_camera,
            direct,
        };
        capture_canvas_drag(
            self.interaction,
            p.pointer_id(),
            client_point(p),
            p.ctrl_key(),
            seed,
            &self.runtime,
            &self.svg,
        )
    }

    fn try_splay_pick(&self, event: &PointerEvent, focus: bool) -> bool {
        let Some(ins) = self.transform_inspector.as_ref() else {
            return false;
        };
        let ptr = PointerSample::from_event(event);
        let mut pend = self.layout_state.pending_splay_origin_pick();
        let (Some(_), Some(pt)) = (pend.peek().as_ref(), self.world_pt(&ptr)) else {
            return false;
        };
        if focus {
            prevent_and_focus(event, &self.svg);
        }
        self.interaction.end(Mode::PickingSplayOrigin);
        let own = (&*self.runtime, self.workspace, &self.adapter, &self.owner);
        apply_pending_splay_origin_pick(own, &mut pend, ins, (pt, ptr.ctrl_key()))
    }

    fn try_anchor_pick(&self, event: &PointerEvent, hit: &CanvasHit) -> bool {
        let Some(ins) = self.transform_inspector.as_ref() else {
            return false;
        };
        let cell = match hit {
            CanvasHit::Matrix(r) => (r.matrix_id.clone(), r.row, r.column),
            CanvasHit::Part(r) => {
                match self.runtime.with_model(|m| context_for_part(m, &r.part_id)) {
                    Some(TreeContext::Key {
                        matrix_id,
                        row,
                        column,
                    }) => (matrix_id, row, column),
                    _ => return true,
                }
            }
        };
        let mut pend = self.layout_state.pending_anchor_pick();
        if pend.peek().is_none() {
            return false;
        }
        prevent_and_focus(event, &self.svg);
        if ins.projection().is_some_and(
            |p| matches!(&p.fields, Fields::Matrix { anchor: Some(a), .. } if a.aggregate.is_some()),
        ) {
            if !ins.pick_aggregate_part(cell.0, cell.1, cell.2) {
                self.runtime
                    .report("Matrix selection changed. Pick the anchor parts again.");
            }
            return true;
        }
        self.interaction.end(Mode::PickingMatrixAnchor);
        let own = (&*self.runtime, self.workspace, &self.adapter, &self.owner);
        apply_pending_anchor_pick(own, &mut pend, ins, cell)
    }

    fn live_gesture(&self, ptr: i32) -> Option<LiveGesture> {
        let live = matches!(
            self.owner.workspace,
            Workspace::Layout | Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps
        ) && selection::workspace_owner_is_current(
            &self.runtime,
            self.workspace,
            &self.owner,
            self.owner.workspace,
        ) && self.scope_ok();
        let ok = |id: i32, s: &Scope, g: u64| {
            id == ptr && s == &self.scope && g == self.scope.scope_epoch
        };
        if let Some(p) = self
            .interaction
            .pan()
            .filter(|p| ok(p.pointer_id, &p.scope, p.generation))
        {
            if live {
                return Some(LiveGesture::Pan(p));
            }
        } else {
            let d = self
                .interaction
                .part_drag()
                .filter(|d| ok(d.pointer_id, &d.scope, d.generation))?;
            let owned = owns_session_gesture(
                &self.runtime,
                i64::from(d.pointer_id),
                &d.scope,
                d.gesture_generation,
            );
            if live && (!d.active || owned) {
                return Some(LiveGesture::Parts(d));
            }
        }
        self.interaction.cancel(ptr);
        None
    }

    fn sync_layout_target(&self) {
        if let Some(selected) = self.adapter.selected_context.peek().as_ref()
            && selected.scope == self.scope
        {
            objects::publish_layout_target(
                &self.runtime,
                self.layout_target,
                &self.scope,
                &selected.context,
            );
        }
    }

    fn select_hit(
        &self,
        cur: &ReadModel,
        ptr: &PointerSample,
        hit: &CanvasHit,
        hit_context: &TreeContext,
    ) -> Option<SelectionMode> {
        let (rt, ad, sc) = (&self.runtime, &self.adapter, &self.scope);
        if !owner_ok(rt, self.workspace, &self.owner) || !self.scope_ok() {
            return None;
        }
        if let Some(a) = &cur.accepted
            && let Some(h) = context_half(&resolved_document(&a.document), hit_context)
        {
            let mut sf = self.layout_state.split_focus();
            if h != sf() {
                sf.set(h);
            }
        }
        update_tree_cell_anchor(&self.tree_cell_anchor, &self.owner, cur, Some(hit_context));
        let ret = tree_cell_anchor_for_owner(&self.tree_cell_anchor, &self.owner);
        let proj = objects::context_for_selection_kind(
            cur,
            hit_context,
            (self.layout_state.selection_kind())(),
            ret.as_ref(),
        );
        let mode = match (ptr.shift_key(), ptr.ctrl_key() || ptr.meta_key()) {
            (true, _) => SelectionMode::Range,
            (false, true) => SelectionMode::Toggle,
            (false, false) => SelectionMode::Replace,
        };
        let context = proj
            .as_ref()
            .map(|p| p.context.clone())
            .unwrap_or_else(|| hit_context.clone());
        let cell = match (hit, hit_context) {
            (CanvasHit::Matrix(r), _) => {
                r.part_id.as_ref().map(|p| (r.matrix_id.clone(), p.clone()))
            }
            (
                CanvasHit::Part(r),
                TreeContext::Key {
                    matrix_id: m,
                    row,
                    column,
                },
            ) if r.part_id == format!("matrix/{m}/r{row}c{column}") => {
                Some((m.clone(), r.part_id.clone()))
            }
            _ => None,
        };
        if let Some((matrix_id, target_part_id)) = cell {
            submit_cell(
                rt,
                ad,
                sc,
                MatrixCellSelection {
                    matrix_id,
                    target_part_id,
                    hit_context,
                    context,
                    mode,
                },
            );
            self.sync_layout_target();
            return Some(mode);
        }
        let mut eff = mode;
        if let CanvasHit::Part(r) = hit
            && mode == SelectionMode::Replace
            && cur.selected_part_ids.contains(&r.part_id)
        {
            let ids = proj.map_or_else(
                || resolve_context(cur, hit_context).unwrap_or_default(),
                |x| x.part_ids,
            );
            if ids == cur.selected_part_ids {
                if (ad.anchor_scope)().as_ref() == Some(sc)
                    && cur.selection_anchor_id.as_ref() == Some(&r.part_id)
                    && eligible_live_ids(cur).contains(&r.part_id)
                {
                    let mut s = ad.selected_context;
                    s.set(Some(ScopedTreeContext {
                        scope: sc.clone(),
                        context,
                    }));
                    self.sync_layout_target();
                    return Some(mode);
                }
                eff = SelectionMode::Add;
            }
        }
        let rng = if eff == SelectionMode::Range {
            self.range_ids.to_vec()
        } else {
            Vec::new()
        };
        submit_sel(rt, ad, sc, context, eff, rng);
        self.sync_layout_target();
        Some(mode)
    }

    fn on_outline_down(&self, ev: PointerEvent) {
        let ptr = PointerSample::from_event(&ev);
        if ptr.button() != 0 {
            return;
        }
        self.interaction.sync_control(ptr.ctrl_key());
        if self.interaction.current().is_some()
            || self.interaction.pan_armed()
            || !owner_ok(&self.runtime, self.workspace, &self.owner)
            || !self.scope_ok()
            || !self.runtime.with_model(|m| m.gesture.is_none())
            || self.try_splay_pick(&ev, true)
        {
            return;
        }
        prevent_and_focus(&ev, &self.svg);
        let board_id = self.scope.board_id.clone();
        if let Some(selected) = self.adapter.selected_context.peek().as_ref()
            && selected.scope == self.scope
            && matches!(
                &selected.context,
                TreeContext::Outline { board_id: cur }
                | TreeContext::OutlineVersion { board_id: cur, .. }
                    if *cur == board_id
            )
        {
            return;
        }
        submit_sel(
            &self.runtime,
            &self.adapter,
            &self.scope,
            TreeContext::Outline { board_id },
            SelectionMode::Replace,
            Vec::new(),
        );
        self.sync_layout_target();
    }

    fn on_down(&self, hit: CanvasHit) {
        let (ev, is_part) = match &hit {
            CanvasHit::Matrix(r) => (&r.event, false),
            CanvasHit::Part(r) => (&r.event, true),
        };
        let ptr = PointerSample::from_event(ev);
        if ptr.button() != 0 {
            return;
        }
        self.interaction.sync_control(ptr.ctrl_key());
        let ready = !is_part || (self.scope_ok() && self.runtime.model().gesture.is_none());
        let mode = self.interaction.current();
        if mode == Some(Mode::PickingMatrixAnchor) && self.try_anchor_pick(ev, &hit) {
            return;
        }
        if mode == Some(Mode::PickingSplayOrigin) {
            if ready {
                let _ = self.try_splay_pick(ev, true);
            }
            return;
        }
        if mode.is_none() && self.interaction.pan_armed() {
            if is_part && ready {
                prevent_and_focus(ev, &self.svg);
                self.pan(&ptr, false);
            }
            return;
        }
        if !matches!(mode, Some(Mode::PickingMatrixAnchor) | None)
            || !ready
            || self.try_splay_pick(ev, true)
        {
            return;
        }
        prevent_and_focus(ev, &self.svg);
        let cur = self.runtime.model();
        let (origin, hit_ctx) = match &hit {
            CanvasHit::Matrix(r) => (None, context_for_cell(&cur, &r.matrix_id, r.row, r.column)),
            CanvasHit::Part(r) => match self.world_pt(&ptr) {
                Some(o) => (Some(o), context_for_part(&cur, &r.part_id)),
                None => {
                    release_capture(&self.svg, ptr.pointer_id());
                    return;
                }
            },
        };
        if let Some(sm) = hit_ctx.and_then(|hc| self.select_hit(&cur, &ptr, &hit, &hc))
            && let (CanvasHit::Part(r), Some(origin_mm)) = (&hit, origin)
            && sm == SelectionMode::Replace
        {
            let cur = self.runtime.model();
            if cur.selected_part_ids.contains(&r.part_id) {
                capture_selected_part_drag(
                    self.interaction,
                    &ptr,
                    &self.scope,
                    origin_mm,
                    &self.runtime,
                    &self.svg,
                );
            }
        }
    }
}

impl CanvasAdapter {
    fn snap_part(&self, active: &ActivePartPlacement, pt: Vec2, free: bool) -> PlacementSnapResult {
        let s = &self.surface;
        let model = s.runtime.model();
        let Some(accepted) = model.accepted.as_ref() else {
            return PlacementSnapResult {
                at: pt,
                guide: None,
            };
        };
        let cfg = s.layout_state.snap_settings().read().clone();
        let pitch = matrix_snap_parameters(&model, &active.owner.scope, &s.adapter, None).0;
        let opts = PlacementSnapOptions {
            snap_fraction: cfg.snap_fraction,
            geometry_snap: cfg.geometry_snap,
            gap: placement_gap(&cfg),
            free,
            pitch,
        };
        let board_contours =
            board_contours_for_board(&accepted.document, &accepted.scene, &active.owner.board_id);
        snap_placement_with_contours(
            &active.snap_document,
            &active.owner.board_id,
            &active.pending,
            pt,
            opts,
            board_contours,
        )
    }

    fn place_ok(&self, scope: &Scope) -> bool {
        let s = &self.surface;
        (s.workspace)() == Workspace::Layout && s.runtime.scope().as_ref() == Some(scope)
    }

    fn place_pointer(&self, mode: Mode, ptr: &PointerSample, commit: bool) {
        let Some(pl) = self.placement.as_ref() else {
            return;
        };
        let s = &self.surface;
        match mode {
            Mode::PlacingMatrix => {
                if let Some(a) = &pl.matrix.placement {
                    let (owner, m) = (a.owner.clone(), &pl.matrix);
                    if !self.place_ok(&owner.scope) {
                        m.on_cancel.call(owner);
                    } else if let Some(center) = s.world_pt(ptr) {
                        (if commit { m.on_commit } else { m.on_move })
                            .call(MatrixPlacementMove { owner, center });
                    }
                }
            }
            Mode::PlacingMirroredPair => {
                if let Some(a) = &pl.mirrored_pair.placement {
                    let (owner, m) = (a.owner.clone(), &pl.mirrored_pair);
                    if !self.place_ok(&owner.scope) {
                        m.on_cancel.call(owner);
                    } else if let Some(center) = s.world_pt(ptr) {
                        (if commit { m.on_commit } else { m.on_move })
                            .call(MirroredPairMove { owner, center });
                    }
                }
            }
            Mode::PlacingPart => {
                if let (Some(a), Some(pt)) = (&pl.part.projection, s.world_pt(ptr)) {
                    let m = &pl.part;
                    let snapped = self.snap_part(a, pt, ptr.alt_key());
                    let next_guide = (!commit).then_some(snapped.guide).flatten();
                    if *s.placement_snap_guide.peek() != next_guide {
                        let mut sig = s.placement_snap_guide;
                        sig.set(next_guide);
                    }
                    (if commit { m.on_commit } else { m.on_move }).call(snapped.at);
                }
            }
            _ => {}
        }
    }

    fn handle_move(&self, event: PointerEvent) {
        let s = &self.surface;
        if s.preempt(&event, false) {
            return;
        }
        let ptr = PointerSample::from_event(&event);
        if let Some(m) = s.interaction.current().filter(|m| m.is_placing()) {
            self.place_pointer(m, &ptr, false);
            return;
        }
        if let Some(LiveGesture::Pan(pan)) = s.live_gesture(ptr.pointer_id()) {
            // The canvas follows the pointer while the pan drags.
            let (_, _, w, h) = s.live_view_rect();
            self.navigation.step_pan(
                &s.runtime,
                &s.svg,
                pan.start_camera,
                pan.origin_px,
                client_point(&ptr),
                (w, h),
            );
            return;
        }
        if let (Some(LiveGesture::Parts(cur)), Some((pt, sc))) =
            (s.live_gesture(ptr.pointer_id()), s.world_scaled(&ptr))
            && (cur.active || self.begin_part_drag(&cur, &ptr, sc))
        {
            let sample = (pt, sc, ptr.alt_key());
            s.interaction.note_part_drag_sample(Some(sample));
            step_parts(&s.runtime, &cur, sample, false);
        }
    }

    fn begin_part_drag(&self, cur: &ActivePartDrag, ptr: &PointerSample, sc: f64) -> bool {
        let s = &self.surface;
        let ev = CanvasEvent::PointerMove {
            id: ptr.pointer_id(),
            client: client_point(ptr),
            operation: None,
        };
        if !s
            .interaction
            .handle(ev)
            .contains(&InteractionEffect::StartPartDrag)
        {
            return false;
        }
        let model = s.runtime.model();
        if model.gesture.is_some() {
            s.interaction.cancel(ptr.pointer_id());
            return false;
        }
        let ret = tree_cell_anchor_for_owner(&s.tree_cell_anchor, &s.owner);
        let (pitch, gap) = matrix_snap_parameters(&model, &cur.scope, &s.adapter, ret.as_ref());
        let snap = gesture_snap_inputs(&s.layout_state.snap_settings().read().clone(), pitch, gap);
        let (rt, inter, id) = (&s.runtime, s.interaction, cur.pointer_id);
        let Some(g) = begin_body_drag(
            rt,
            inter,
            id,
            None,
            &cur.positions,
            snap,
            (sc, ptr.alt_key()),
        ) else {
            return false;
        };
        if rt.scope().as_ref() == Some(&cur.scope) {
            inter.set_part_drag_gesture_generation(Some(g));
            return true;
        }
        inter.cancel(ptr.pointer_id());
        false
    }

    fn handle_end(&self, event: PointerEvent) {
        let s = &self.surface;
        if s.preempt(&event, true) {
            return;
        }
        let ptr = PointerSample::from_event(&event);
        let id = ptr.pointer_id();
        if let Some(m) = s.interaction.current().filter(|m| m.is_placing()) {
            if s.interaction.pointer() != Some(id) {
                return;
            }
            s.interaction.pointer_up(id);
            event.prevent_default();
            event.stop_propagation();
            if (m == Mode::PlacingMatrix && ptr.button() == 0)
                || (m == Mode::PlacingPart && pointer_release_commits(ptr.button()))
            {
                self.place_pointer(m, &ptr, true);
            }
            return;
        }
        let Some(g) = s.live_gesture(id) else {
            return;
        };
        s.interaction.pointer_up(id);
        if let Some(mut ver) = self.interaction_version {
            ver += 1;
        }
        match g {
            LiveGesture::Pan(p) => {
                let (_, _, w, h) = s.live_view_rect();
                self.navigation.finish_pan(
                    &s.runtime,
                    &s.svg,
                    boardstudio_web_ui_shared::canvas_navigation::PanStep {
                        start_camera: p.start_camera,
                        origin_px: p.origin_px,
                        client_px: client_point(&ptr),
                        view_box: (w, h),
                    },
                    id,
                );
            }
            LiveGesture::Parts(cur) => {
                if cur.active {
                    let smp = s
                        .world_scaled(&ptr)
                        .map(|(p, sc)| (p, sc, ptr.alt_key()))
                        .or(cur.last_sample);
                    if let Some(smp) = smp {
                        step_parts(&s.runtime, &cur, smp, true);
                    } else {
                        cancel_drag_if_owned(
                            &s.runtime,
                            i64::from(id),
                            &cur.scope,
                            cur.gesture_generation,
                        );
                    }
                }
                release_capture(&s.svg, id);
            }
        }
    }

    fn handle_start_pan(&self, event: PointerEvent) {
        // No native pointerdown listener prevents default, so the synthetic
        // flag covers every prevention this handler can observe.
        let ptr = PointerSample::from_event(&event);
        // Primary pans with Space or the Pan tool; the middle button always pans.
        let middle = ptr.button() == 1;
        if !event.default_action_enabled() || !(ptr.button() == 0 || middle) {
            return;
        }
        let s = &self.surface;
        s.interaction.sync_control(ptr.ctrl_key());
        let no_g = s.runtime.with_model(|m| m.gesture.is_none());
        let idle = s.interaction.current().is_none()
            && s.scope_ok()
            && no_g
            && (middle || s.interaction.pan_armed());
        let ws = (s.workspace)();
        if ws != Workspace::Layout {
            if matches!(ws, Workspace::Pcb | Workspace::Keymap | Workspace::Keycaps)
                && idle
                && s.pan(&ptr, middle)
            {
                event.prevent_default();
            }
            return;
        }
        let id = ptr.pointer_id();
        if s.interaction.pointer().is_some_and(|o| o != id) {
            return;
        }
        if middle {
            if owner_ok(&s.runtime, s.workspace, &s.owner) && idle && s.pan(&ptr, true) {
                event.prevent_default();
            }
            return;
        }
        match s.interaction.current() {
            Some(Mode::PickingSplayOrigin) => {
                s.try_splay_pick(&event, false);
            }
            Some(m) => {
                s.interaction
                    .pointer_down(id, client_point(&ptr), ptr.ctrl_key());
                if m == Mode::PlacingMirroredPair {
                    self.place_pointer(m, &ptr, true);
                }
            }
            None if owner_ok(&s.runtime, s.workspace, &s.owner) && idle => {
                let _ = s.pan(&ptr, false);
            }
            None => return,
        }
        event.prevent_default();
    }
}

pub(crate) fn matrix_snap_parameters(
    model: &ReadModel,
    scope: &Scope,
    adapter: &SelectionAdapter,
    retained_cell: Option<&TreeCellAnchor>,
) -> (Option<Vec2>, Option<f64>) {
    let Some(snap) = model.accepted.as_ref() else {
        return (None, None);
    };
    let ctx = adapter
        .selected_context
        .read()
        .clone()
        .filter(|s| s.scope == *scope && selection::context_is_current(model, scope, &s.context))
        .map(|s| s.context)
        .or_else(|| {
            model
                .selected_part_ids
                .first()
                .and_then(|id| context_for_part(model, id))
        });
    let Some(ctx) = ctx else {
        return (None, None);
    };
    let matrix_id = if let Some(id) = objects::matrix_id_for_context(&ctx) {
        id
    } else if matches!(
        &ctx,
        TreeContext::Component {
            part_id: Some(_),
            matrix_id: None,
            ..
        }
    ) {
        let Some(cell) = retained_cell.filter(|c| {
            objects::context_for_selection_kind(
                model,
                &ctx,
                boardstudio_web_layout_core::layout_selection_kind::LayoutSelectionKind::Key,
                Some(c),
            )
            .is_some()
        }) else {
            return (None, None);
        };
        cell.matrix_id.as_str()
    } else {
        return (None, None);
    };
    snap.document
        .matrices
        .iter()
        .find(|m| m.id == *matrix_id)
        .map_or((None, None), |m| (Some(m.pitch), m.edge_gap.map(|g| g.x)))
}

pub(crate) fn capture_selected_part_drag(
    interaction: LayoutInteraction,
    ptr: &PointerSample,
    scope: &Scope,
    origin_mm: Vec2,
    runtime: &Rc<Runtime>,
    svg: &SvgRef,
) {
    let cur = runtime.model();
    let Some(snap) = cur.accepted else { return };
    let positions: Vec<_> = snap
        .document
        .parts
        .iter()
        .filter(|p| cur.selected_part_ids.contains(&p.id))
        .map(|p| Position {
            id: p.id.clone(),
            at: p.pose.at,
        })
        .collect();
    if !positions.is_empty() {
        capture_canvas_drag(
            interaction,
            ptr.pointer_id(),
            client_point(ptr),
            ptr.ctrl_key(),
            GestureSeed::PartDrag {
                scope: scope.clone(),
                generation: scope.scope_epoch,
                origin_mm,
                positions,
            },
            runtime,
            svg,
        );
    }
}

pub(crate) fn capture_canvas_drag(
    interaction: LayoutInteraction,
    id: i32,
    client: (f64, f64),
    control: bool,
    seed: GestureSeed,
    runtime: &Rc<Runtime>,
    svg: &SvgRef,
) -> bool {
    let sc = match &seed {
        GestureSeed::Pan { scope, .. } | GestureSeed::PartDrag { scope, .. } => Some(scope.clone()),
        _ => None,
    };
    let Some(el) = svg.borrow().clone() else {
        return false;
    };
    if !interaction.capture_drag(id, client, control, seed, &el, None) {
        return false;
    }
    let (rt, svg) = (runtime.clone(), svg.clone());
    interaction.on_cancel(move || {
        if let Some(d) = interaction.take_canceled_drag() {
            cancel_scoped_drag(&rt, &svg, sc.as_ref(), &d);
        }
    });
    true
}

fn step_parts(rt: &Rc<Runtime>, cur: &ActivePartDrag, (pt, sc, alt): (Vec2, f64, bool), end: bool) {
    let (dx, dy) = (pt.x - cur.origin_mm.x, pt.y - cur.origin_mm.y);
    let pos = cur
        .positions
        .iter()
        .map(|p| Position {
            id: p.id.clone(),
            at: Vec2 {
                x: p.at.x + dx,
                y: p.at.y + dy,
            },
        })
        .collect();
    submit_gesture_step(rt, cur.pointer_id, pos, sc, alt, end);
}

fn prevent_and_focus(event: &PointerEvent, svg: &SvgRef) {
    event.prevent_default();
    event.stop_propagation();
    if let Some(s) = svg.borrow().as_ref() {
        focus_svg(s);
    }
}
