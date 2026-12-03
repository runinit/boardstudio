use super::super::layout_toolbar::GestureSnapInputs;
use super::feedback::{feedback_event, raise_toast};
use super::tokens::{matrix_placement, resolve_nudge, tool_seed};
use super::types::{
    ANCHOR_ERR, LayoutTransformTool as T, RailPlacement, RailShelfState, RailTarget, StagePlane,
    SurfaceRef, context_column,
};
use crate::canvas_interaction::{
    ActiveRailDrag, CanvasEvent, CanvasMode, GestureSeed, InteractionEffect, LayoutInteraction,
    PointerSample, RailBodyDrag, RailDragKind, RailDragSeed, begin_body_drag, client_point,
    submit_gesture_step,
};
use crate::matrix_relations;
use crate::matrix_transform_operation::ArrowKey;
use crate::outline_snapping::Origin;
use crate::runtime::Runtime;
use boardstudio_application::{EditResolver, Resolution};
use boardstudio_model::model::{EditOperation, MatrixSplayAffect, Position, Vec2};
use boardstudio_web_layout_core::rail_drag::{drag_session_is_ready, nudge_session_is_ready};
use boardstudio_web_layout_core::rail_gesture::{RailInput, RailNudge};
use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::state::{FieldPreview, FieldPreviewSource, FieldPreviewState};
use boardstudio_web_ui_model::transform_feedback::{
    FeedbackDelta, FeedbackEvent, FeedbackState, advance_feedback,
};
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;
use std::rc::Rc;

pub(super) fn focus_rail_front() {
    spawn(async move {
        platform::sleep(0).await;
        if let Some(el) = dom::query("#handleRail .rail-front") {
            dom::focus(&el);
        }
    });
}

#[derive(Clone)]
pub(super) struct RailView {
    pub(super) runtime: Rc<Runtime>,
    pub(super) surface: SurfaceRef,
    pub(super) interaction: LayoutInteraction,
    pub(super) target: RailTarget,
    pub(super) feedback: Signal<FeedbackState>,
    pub(super) toast_gen: Signal<u64>,
    pub(super) view: (f64, f64, f64, f64),
    pub(super) snap: GestureSnapInputs,
    pub(super) origins: Rc<Vec<Origin>>,
    pub(super) preview: Option<FieldPreview>,
    pub(super) preview_source: Option<FieldPreviewSource>,
    pub(super) affect: MatrixSplayAffect,
    pub(super) stage_plane: Option<StagePlane>,
    pub(super) front_tool: Signal<Option<T>>,
    pub(super) shelf: Signal<RailShelfState>,
    pub(super) pending_promote: Rc<std::cell::Cell<Option<T>>>,
    pub(super) frozen_placement: Rc<std::cell::Cell<Option<RailPlacement>>>,
}

impl RailView {
    fn world_pt(&self, ptr: &PointerSample) -> Option<(Vec2, f64)> {
        if let Some(plane) = self.stage_plane {
            return plane.call(client_point(ptr));
        }
        let (x, y, w, h) = self.view;
        let borrowed = self.surface.borrow();
        let element = borrowed
            .as_ref()
            .map(|surface| boardstudio_web_ui_shared::dom::Element::from(surface.clone()));
        crate::presentation::coordinates_with_scale(
            element.as_ref(),
            ptr.client_x(),
            ptr.client_y(),
            x,
            y,
            w,
            h,
        )
    }

    fn end_drag(&self, capture: &dom::Element, id: i32) {
        // Drag leaves CanvasInteraction state before release_capture dispatches lostpointercapture.
        if dom::has_pointer_capture(capture, id) {
            dom::release_pointer(capture, id);
        }
        self.frozen_placement.set(None);
    }

    /// Client movement on the perspective canvas is measured by two plane intersections.
    fn projected_delta(&self, start: (f64, f64), point: Vec2) -> Option<Vec2> {
        let (origin, _) = self.stage_plane?.call(start)?;
        Some(Vec2 {
            x: point.x - origin.x,
            y: point.y - origin.y,
        })
    }

    fn rail_input(
        &self,
        start: (f64, f64),
        ptr: &PointerSample,
        point: Vec2,
        scale: f64,
    ) -> Option<RailInput<'_>> {
        let (world_delta, tolerance) = if self.stage_plane.is_some() {
            (self.projected_delta(start, point)?, 8.0 / scale)
        } else {
            // The SVG rail already accounts for the individual axes of its client rect.
            let borrowed = self.surface.borrow();
            let surface = borrowed.as_ref()?;
            let (_, _, rw, rh) = dom::client_rect(&dom::Element::from(surface.clone()))?;
            if rw <= 0.0 || rh <= 0.0 {
                return None;
            }
            let (_, _, w, h) = self.view;
            let dx = (f64::from(ptr.client_x()) - start.0) * w / rw;
            let dy = -(f64::from(ptr.client_y()) - start.1) * h / rh;
            (Vec2 { x: dx, y: dy }, w / rw * 8.0)
        };
        Some(RailInput {
            point,
            world_delta,
            alt: ptr.alt_key(),
            pitch: self.snap.pitch,
            snap_fraction: self.snap.snap_fraction,
            geometry_snap: self.snap.geometry_snap,
            origins: &self.origins,
            tolerance,
        })
    }

    fn preview_edit(&self, tx: &str, target: &str, operation: EditOperation) {
        let _ = self
            .runtime
            .preview_edit(tx.to_owned(), vec![target.to_owned()], operation);
    }

    pub(super) fn choose_token(&self, tool: T, name: &str, val: &str) {
        if let (Some(t), Some(s), RailTarget::Matrix { context, .. }) =
            (self.preview, self.preview_source.as_ref(), &self.target)
            && let Some(field) = tool.preview_field(context)
            && let Some(f) = matrix_relations::field_preview(
                &s.document,
                &s.scene.matrix_scenes,
                context,
                field,
                self.affect.clone(),
            )
        {
            t.show(FieldPreviewState {
                parts: f.parts,
                hint: f.hint,
            });
        }
        feedback_event(
            self.feedback,
            FeedbackEvent::Choose {
                name: name.to_owned(),
                value: val.to_owned(),
            },
        );
    }

    pub(super) fn blur_token(&self) {
        if let Some(t) = self.preview {
            t.clear();
        }
        feedback_event(self.feedback, FeedbackEvent::Dismiss);
    }
}

fn drag_feedback(v: &RailView, lbl: &str, value: String, delta: FeedbackDelta, finish: bool) {
    if finish {
        raise_toast(v.feedback, v.toast_gen, format!("{lbl} {value}"), delta);
        return;
    }
    feedback_event(
        v.feedback,
        FeedbackEvent::Drag {
            name: lbl.to_owned(),
            value,
            delta,
        },
    );
}

fn clear_rail_preview(rt: &Rc<Runtime>, a: &ActiveRailDrag) {
    rt.clear_preview(a.token, a.revision, &a.board_id, &a.transaction_id);
}

fn cancel_active_rail_drag(view: &RailView, capture: &dom::Element, active: &ActiveRailDrag) {
    match &active.kind {
        RailDragKind::Body(b) if b.last_sample.is_some() => {
            view.runtime.gesture_cancel(i64::from(active.pointer_id));
        }
        _ if active.last_preview.is_some() => clear_rail_preview(&view.runtime, active),
        _ => {}
    }
    // The drag must leave CanvasInteraction state before release_capture runs because
    // release_pointer_capture dispatches lostpointercapture (CanvasInteraction transitions
    // out of Dragging*Rail before on_cancel invokes this callback).
    view.end_drag(capture, active.pointer_id);
    let mut fb = view.feedback;
    if let Ok(mut st) = fb.try_write() {
        *st = advance_feedback(&st, FeedbackEvent::Dismiss);
    }
}

pub(super) fn abandon_rail_drag(
    interaction: LayoutInteraction,
    expected: CanvasMode,
    frozen: Rc<std::cell::Cell<Option<RailPlacement>>>,
) {
    frozen.set(None);
    if interaction.current() == Some(expected)
        && let Some(active) = interaction.rail_drag()
    {
        interaction.cancel(active.pointer_id);
    }
}

pub(super) fn start_rail_drag(
    view: &RailView,
    event: &PointerEvent,
    tool: T,
    freeze: Option<RailPlacement>,
) {
    let ptr = PointerSample::from_event(event);
    if ptr.button() != 0 || view.interaction.current().is_some() {
        return;
    }
    let handle = dom::event_target(event)
        .and_then(|target| dom::closest(&target, "[data-transform-handle]"));
    let capture = if view.stage_plane.is_some() {
        handle
            .as_ref()
            .and_then(|target| dom::closest(target, "#handleRail"))
    } else {
        view.surface.borrow().clone().map(dom::Element::from)
    };
    let Some(capture) = capture else {
        return;
    };
    let model = view.runtime.model();
    // Sync Ctrl before reading quick-offset: handles stop propagation, so the latched state may be stale.
    view.interaction.sync_control(ptr.ctrl_key());
    let quick = ptr.ctrl_key() || view.interaction.peek_control_down();
    if let (Some(snap), Some(scope)) = (model.accepted.as_ref(), view.runtime.scope())
        && drag_session_is_ready(&model, Some(snap.document.revision))
        && let Some((pt, _)) = view.world_pt(&ptr)
        && let Some((kind, is_mtx)) = tool_seed(&view.target, tool, &view.affect, snap, pt, quick)
    {
        let transaction_id = format!("layout-transform-{}", view.runtime.operation().0);
        let (tool_label, token, revision, board_id) = (
            tool.label(),
            snap.token,
            snap.document.revision,
            scope.board_id,
        );
        let raw = RailDragSeed {
            transaction_id,
            tool_label,
            kind,
            token,
            revision,
            board_id,
        };
        let seed = if is_mtx {
            GestureSeed::MatrixRail(raw)
        } else {
            GestureSeed::PartRail(raw)
        };
        let id = ptr.pointer_id();
        let mode = seed.mode();
        if view.interaction.handle(CanvasEvent::PointerDown {
            id,
            client: client_point(&ptr),
            control: ptr.ctrl_key(),
            seed: Some(seed),
        }) != [InteractionEffect::CapturePointer(id)]
        {
            return;
        }
        if dom::try_capture_pointer(&capture, id).is_err() {
            view.interaction.end(mode);
            return;
        }
        event.prevent_default();
        event.stop_propagation();
        dom::focus_prevent_scroll(handle.as_ref().unwrap_or(&capture));
        let (cv, pv) = (view.clone(), view.clone());
        let cancel_capture = capture.clone();
        view.interaction.on_cancel(move || {
            if let Some(c) = cv.interaction.take_canceled_rail_drag() {
                cancel_active_rail_drag(&cv, &cancel_capture, &c);
            }
        });
        view.interaction
            .on_pointer(move |p, rel| handle_rail_pointer(&pv, &capture, p, rel));
        view.frozen_placement.set(freeze);
    }
}

fn handle_rail_pointer(
    view: &RailView,
    capture: &dom::Element,
    event: &PointerEvent,
    released: bool,
) {
    let ptr = PointerSample::from_event(event);
    let id = ptr.pointer_id();
    let Some(active) = view.interaction.rail_drag().filter(|a| a.pointer_id == id) else {
        return;
    };
    event.prevent_default();
    event.stop_propagation();
    if let RailDragKind::Body(body) = &active.kind {
        body_rail_moved(view, &ptr, &active, body, released);
        if released {
            view.interaction.pointer_up(id);
            view.end_drag(capture, id);
        }
        return;
    }
    let RailDragKind::Gesture(gesture) = &active.kind else {
        return;
    };
    let smp = view.world_pt(&ptr).and_then(|(pt, scale)| {
        Some((
            pt,
            gesture.sample(&view.rail_input(active.start_client, &ptr, pt, scale)?)?,
        ))
    });
    let (target, tx, lbl) = (
        gesture.target_id(),
        &active.transaction_id,
        active.tool_label,
    );
    if !released {
        if let Some((_, p)) = smp {
            view.interaction
                .note_rail_preview(Some((p.value.clone(), p.delta.clone())));
            for eff in view.interaction.handle(CanvasEvent::PointerMove {
                id,
                client: client_point(&ptr),
                operation: Some(p.operation),
            }) {
                if let InteractionEffect::Preview(op) = eff {
                    view.preview_edit(tx, target, op);
                }
            }
            drag_feedback(view, lbl, p.value, p.delta, false);
        }
        return;
    }
    let eff = smp
        .as_ref()
        .map(|(_, p)| (p.value.clone(), p.delta.clone()))
        .or_else(|| active.last_preview.clone());
    let commit = view
        .interaction
        .handle(CanvasEvent::PointerUp {
            id,
            operation: smp.map(|(_, p)| p.operation),
        })
        .into_iter()
        .find(|e| matches!(e, InteractionEffect::Commit { .. }));
    if let (
        Some(InteractionEffect::Commit {
            operation: op,
            needs_preview,
        }),
        Some((v, dl)),
    ) = (commit, &eff)
        && !dl.is_zero()
    {
        if needs_preview {
            view.preview_edit(tx, target, op.clone());
        }
        commit_rail_edit(&view.runtime, target, tx, Some(active.revision), op);
        drag_feedback(view, lbl, v.clone(), dl.clone(), true);
        view.pending_promote.set(None);
    } else {
        clear_rail_preview(&view.runtime, &active);
        if let Some(tool) = view.pending_promote.take() {
            let mut front = view.front_tool;
            let mut shelf = view.shelf;
            front.set(Some(tool));
            shelf.set(RailShelfState::Closed);
            focus_rail_front();
        }
        if let Some((v, _)) = eff {
            feedback_event(
                view.feedback,
                FeedbackEvent::Choose {
                    name: lbl.to_owned(),
                    value: v,
                },
            );
        }
    }
    view.end_drag(capture, id);
}

/// A detached part's Move drives the session body-drag gesture past the shipped threshold.
fn body_rail_moved(
    view: &RailView,
    ptr: &PointerSample,
    active: &ActiveRailDrag,
    body: &RailBodyDrag,
    finishing: bool,
) {
    let client = client_point(ptr);
    if client == active.start_client && body.last_sample.is_none() {
        return;
    }
    let world = view.world_pt(ptr);
    let sample = world.and_then(|(point, sc)| {
        let delta = if view.stage_plane.is_some() {
            view.projected_delta(active.start_client, point)?
        } else {
            Vec2 {
                x: (client.0 - active.start_client.0) / sc,
                y: (active.start_client.1 - client.1) / sc,
            }
        };
        Some((
            Vec2 {
                x: body.start_at.x + delta.x,
                y: body.start_at.y + delta.y,
            },
            sc,
            ptr.alt_key(),
        ))
    });
    if let Some((at, sc, alt)) = sample.or(body.last_sample.filter(|_| finishing)) {
        let (rt, inter, id) = (&view.runtime, view.interaction, active.pointer_id);
        let mut pos = [Position {
            id: body.part_id.clone(),
            at: body.start_at,
        }];
        let tx = Some(active.transaction_id.as_str());
        if body.last_sample.is_none()
            && begin_body_drag(rt, inter, id, tx, &pos, view.snap, (sc, alt)).is_none()
        {
            return;
        }
        inter.note_rail_body_sample(Some((at, sc, alt)));
        pos[0].at = at;
        submit_gesture_step(rt, id, pos.to_vec(), sc, alt, finishing);
        let (delta, val) = (
            FeedbackDelta::Mm2(at.x - body.start_at.x, at.y - body.start_at.y),
            format!("X {:.2}, Y {:.2} mm", at.x, at.y),
        );
        if finishing {
            drag_feedback(view, active.tool_label, val, delta, true);
        } else if world.is_some() {
            drag_feedback(view, active.tool_label, val, delta, false);
        }
    }
}

fn commit_rail_edit(
    rt: &Rc<Runtime>,
    target_id: &str,
    tx: &str,
    expected_rev: Option<u64>,
    op: EditOperation,
) {
    let (id, tx) = (target_id.to_owned(), tx.to_owned());
    let res = EditResolver::new("layout-transform-drag", move |acc| {
        if expected_rev.is_some_and(|r| acc.document.revision != r) {
            return Resolution::Retire("The layout changed before this drag landed.".into());
        }
        Resolution::submit_with_transaction_id(vec![id.clone()], tx.clone(), op.clone())
    });
    if let Err(err) = rt.commit("layout-transform-drag", res) {
        rt.report(err);
    }
}

pub(super) fn handle_token_keydown(rv: &RailView, tool: T, event: &KeyboardEvent) {
    let arrow = match event.key() {
        Key::ArrowLeft => ArrowKey::Left,
        Key::ArrowRight => ArrowKey::Right,
        Key::ArrowUp => ArrowKey::Up,
        Key::ArrowDown => ArrowKey::Down,
        _ => return,
    };
    let RailTarget::Matrix {
        matrix,
        projection,
        context,
    } = &rv.target
    else {
        return;
    };
    if rv.interaction.current().is_some() || !nudge_session_is_ready(&rv.runtime.model()) {
        return;
    }
    let nudge = if let Some((p, _, true, _)) = matrix_placement(tool, context, false) {
        if tool == T::Stagger && rv.interaction.control_down() {
            return;
        }
        RailNudge::Placement(p)
    } else {
        let col = context_column(context).unwrap_or(0);
        match tool {
            T::Splay => RailNudge::SplayAngle {
                column: col,
                affect: rv.affect.clone(),
            },
            T::Move => RailNudge::MatrixMove { anchor: None },
            T::Rotate => RailNudge::MatrixRotate,
            _ => return,
        }
    };
    let Some(accepted) = rv.runtime.model().accepted else {
        return;
    };
    // Preflight decides whether the key belongs to this token; the resolver below recomputes from
    // the current accepted snapshot, refusing anchored matrices whose anchor key is not laid out.
    let Ok(pre) = resolve_nudge(&accepted, matrix, &nudge) else {
        rv.runtime.report(ANCHOR_ERR);
        return;
    };
    let big = event.modifiers().shift();
    if pre.operation(matrix, projection, arrow, big).is_none() {
        return;
    }
    event.prevent_default();
    event.stop_propagation();
    let matrix_id = matrix.id.clone();
    let unlaid = Rc::new(std::cell::Cell::new(false));
    let flag = unlaid.clone();
    let res = EditResolver::new("layout-transform-drag", move |acc| {
        let Some(m) = acc.document.matrices.iter().find(|m| m.id == matrix_id) else {
            return Resolution::Retire("The matrix is no longer present.".into());
        };
        let Some(sc) = acc
            .scene
            .matrix_scenes
            .iter()
            .find(|s| s.matrix_id == matrix_id)
        else {
            return Resolution::Retire("The matrix scene is not available.".into());
        };
        let Ok(n) = resolve_nudge(acc, m, &nudge) else {
            flag.set(true);
            return Resolution::Retire(ANCHOR_ERR.into());
        };
        let Some(op) = n.operation(m, sc, arrow, big) else {
            return Resolution::Retire("The nudge no longer applies.".into());
        };
        Resolution::submit_with_transaction_id(vec![matrix_id.clone()], String::new(), op)
    });
    if let Err(err) = rv.runtime.commit("layout-transform-drag", res) {
        rv.runtime.report(if unlaid.get() {
            ANCHOR_ERR.to_owned()
        } else {
            err
        });
    }
}
