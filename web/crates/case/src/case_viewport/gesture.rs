//! Case handle-drag state machine: gasket/mount drafts, synchronous live
//! interference frames (Wave H), and commit-on-release.
//!
//! Move never starts a CAD job and never clones the document: the draft is
//! evaluated against the Start-time clearance snapshot and posed through the
//! shared live-preview channel. Release submits exactly one patch and lets
//! the exact CAD pipeline hand off; cancel clears every live artifact with
//! zero revision.

use super::placement_draft::PlacementDraftController;
use super::selection::CaseSelection;
use crate::case_gesture_math::{
    MountMoveConstraints, move_battery_with_plane, move_case_mount, move_gasket_support,
    rotate_battery_with_plane, supports_equal_positions,
};
use crate::case_handles::{
    battery_constraints, battery_handles, gasket_handles, mechanical_mounts, mount_constraints,
    mount_handles,
};
use crate::case_live_preview::{
    CaseLiveCapture, LiveCallout, LiveDragKind, LivePending, build_case_live_frame, capture_live,
    evaluate_live, format_blocked_obstacle, guidance_text, is_case_pose_only_compatible,
    worst_callout,
};
use crate::mechanical_settings::{
    self, MechanicalSettingsPatchExt, MechanicalSettingsState as Settings,
    MountCollection as Collection, gasket_anchor,
};
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{HandleGesturePhase, ViewerHandle, ViewerHandleTarget, ViewerIdentity};
use crate::viewport_camera::Drag;
use boardstudio_core_mechanical::mechanical::change::{
    BatteryChange, GasketSupportChange, MountChange,
};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementCandidate, PlacementItem, PlacementObstacle,
};
use boardstudio_core_mechanical::mechanical::{SlopedUnderside, sloped_plane_for_battery};
use boardstudio_model::model::{
    MechanicalBattery, MechanicalGasketAnchor, MechanicalGasketSupport, MechanicalGasketTrack,
    Mount, Vec2, normalize_battery_angle_deg,
};
use boardstudio_web_host::renderer_host::LivePreviewBuffers;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

/// What a battery drag does: translate the cell or yaw it around its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BatteryDragMode {
    Move,
    Rotate { start_angle_offset_deg: f64 },
}

pub(super) enum CaseGestureDraft {
    Placement {
        item_id: String,
        mount_collection: Option<Collection>,
        before: Vec<PlacementCandidate>,
        start_point: Option<Vec2>,
        has_moved: bool,
    },
    Gasket {
        support_id: String,
        before: Vec<MechanicalGasketSupport>,
        pending: Vec<MechanicalGasketSupport>,
        tracks: Vec<MechanicalGasketTrack>,
        start_point: Option<Vec2>,
        has_moved: bool,
    },
    Mount {
        target: Collection,
        mount_id: String,
        before: Vec<Mount>,
        pending: Vec<Mount>,
        constraints: MountMoveConstraints,
    },
    /// The cell and its cable exit move together; no live capture runs.
    Battery {
        mode: BatteryDragMode,
        before: MechanicalBattery,
        pending: MechanicalBattery,
        sloped: Option<SlopedUnderside>,
        constraints: MountMoveConstraints,
    },
}

impl CaseGestureDraft {
    fn move_to(&mut self, point: Vec2) -> Result<(), String> {
        match self {
            Self::Placement { .. } => Err("No active legacy gesture draft.".to_owned()),
            Self::Gasket {
                support_id,
                before,
                pending,
                tracks,
                ..
            } => {
                let next = move_gasket_support(point, support_id, before, tracks)?;
                *pending = next;
                Ok(())
            }
            Self::Mount {
                mount_id,
                before,
                pending,
                constraints,
                ..
            } => {
                let Some(next) = move_case_mount(point, mount_id, before, constraints) else {
                    return Err(
                        "Placement blocked by the case edge, openings, or another mount."
                            .to_owned(),
                    );
                };
                *pending = next;
                Ok(())
            }
            Self::Battery {
                mode,
                before,
                pending,
                sloped,
                constraints,
            } => {
                let next = match mode {
                    BatteryDragMode::Move => {
                        move_battery_with_plane(point, before, sloped.as_ref(), constraints)
                    }
                    BatteryDragMode::Rotate {
                        start_angle_offset_deg,
                    } => rotate_battery_with_plane(
                        point,
                        *start_angle_offset_deg,
                        before,
                        sloped.as_ref(),
                        constraints,
                    ),
                };
                let Some(next) = next else {
                    return Err(match mode {
                        BatteryDragMode::Move => {
                            "Battery placement blocked by the case edge or openings.".to_owned()
                        }
                        BatteryDragMode::Rotate { .. } => {
                            "Battery rotation blocked by the case edge or openings.".to_owned()
                        }
                    });
                };
                *pending = next;
                Ok(())
            }
        }
    }
}

pub(super) type CaseDrag = Drag<CaseGestureDraft, CaseLiveCapture>;

/// Retire the active drag, dropping its live capture (proxies/highlights die
/// with the next cleared live frame; no worker job exists to cancel).
pub(super) fn retire_drag(gesture: &RefCell<CaseDrag>) -> Option<CaseGestureDraft> {
    gesture.borrow_mut().retire().0
}

/// The live-evaluated pending set; `None` for drafts without live preview.
fn pending_of(draft: &CaseGestureDraft) -> Option<LivePending<'_>> {
    match draft {
        CaseGestureDraft::Placement { .. } | CaseGestureDraft::Battery { .. } => None,
        CaseGestureDraft::Gasket { pending, .. } => Some(LivePending::Gasket(pending)),
        CaseGestureDraft::Mount {
            target, pending, ..
        } => Some(LivePending::Mount {
            collection: *target,
            mounts: pending,
        }),
    }
}

/// Current configuration mount sets, the gate's mount fingerprint source.
/// Empty when settings/configuration vanished — the gate then fails closed.
fn config_mounts(
    settings: Option<&Settings>,
) -> (std::borrow::Cow<'_, [Mount]>, std::borrow::Cow<'_, [Mount]>) {
    let Some(configuration) = settings.and_then(Settings::configuration) else {
        return (
            std::borrow::Cow::Borrowed(&[]),
            std::borrow::Cow::Borrowed(&[]),
        );
    };
    (
        mechanical_mounts(configuration, Collection::Suspension).1,
        mechanical_mounts(configuration, Collection::Closure).1,
    )
}

fn start_live_capture(
    scene: &CadScene,
    settings: Option<&Settings>,
    runtime: &Runtime,
    draft: &CaseGestureDraft,
) -> Option<CaseLiveCapture> {
    let snapshot = runtime.live_clearance_snapshot(&scene.scope)?;
    let configuration = settings?.configuration()?;
    let (suspension, closure) = config_mounts(settings);
    let kind = match draft {
        CaseGestureDraft::Gasket {
            support_id,
            pending,
            ..
        } => LiveDragKind::Gasket {
            support_id,
            supports: pending,
        },
        CaseGestureDraft::Mount {
            target,
            mount_id,
            pending,
            ..
        } => {
            let (body, _) = mechanical_mounts(configuration, *target);
            LiveDragKind::Mount {
                collection: *target,
                mount: pending.iter().find(|mount| mount.id == *mount_id)?,
                body_id: body,
            }
        }
        CaseGestureDraft::Placement { .. } | CaseGestureDraft::Battery { .. } => return None,
    };
    capture_live(snapshot, scene, &suspension, &closure, &kind)
}

/// What one Move does to the viewport's live-frame signal.
enum FrameUpdate {
    Set(Rc<LivePreviewBuffers>),
    Clear,
    Keep,
}

pub(super) struct CaseGestureContext<'a> {
    pub(super) scene: &'a CadScene,
    pub(super) identity: &'a ViewerIdentity,
    pub(super) settings: Option<&'a Settings>,
    pub(super) handles: &'a [ViewerHandle],
    pub(super) gesture: &'a RefCell<CaseDrag>,
    pub(super) preview: Signal<Option<Vec<ViewerHandle>>>,
    pub(super) live_frame: Signal<Option<Rc<LivePreviewBuffers>>>,
    pub(super) callout: Signal<Option<LiveCallout>>,
    pub(super) feedback_field: Signal<Option<String>>,
    pub(super) message: Signal<Option<String>>,
    pub(super) selection: CaseSelection,
    pub(super) runtime: &'a Rc<Runtime>,
    pub(super) live_preview: bool,
    pub(super) placement: Option<PlacementDraftController>,
}

impl<'a> CaseGestureContext<'a> {
    /// Whether the scene still exactly matches the armed identity.
    fn identity_current(&self) -> bool {
        self.scene.is_exact()
            && self.scene.scope == self.identity.scope
            && self.scene.token == self.identity.snapshot_token
            && self.scene.prepared.revision == self.scene.snapshot.document.revision
    }

    /// Settings editable against this scene; `None` once superseded.
    fn editable_settings(&self, identity_current: bool) -> Option<&'a Settings> {
        self.settings.filter(|settings| {
            identity_current && settings.is_editable_for(&self.identity.scope, &self.scene.snapshot)
        })
    }

    /// Clear every live artifact (preview handles, live frame, callout).
    fn clear_live_artifacts(&mut self) {
        self.preview.set(None);
        self.live_frame.set(None);
        self.callout.set(None);
    }
}

pub(super) fn handle_case_gesture(
    mut ctx: CaseGestureContext<'_>,
    phase: HandleGesturePhase,
    handle_id: &str,
    point: Option<[f32; 3]>,
) {
    let identity_current = ctx.identity_current();
    let settings = ctx.editable_settings(identity_current);
    match phase {
        HandleGesturePhase::Start if identity_current => {
            handle_start(ctx, settings, handle_id, point)
        }
        HandleGesturePhase::Move if identity_current => handle_move(ctx, settings, point),
        HandleGesturePhase::End => handle_end(ctx, settings, identity_current, point),
        HandleGesturePhase::Cancel => {
            let retired = retire_drag(ctx.gesture);
            if let Some(CaseGestureDraft::Placement { before, .. }) = retired
                && let Some(placement) = ctx.placement
            {
                for candidate in before {
                    let _ = placement.restore_candidate(candidate);
                }
                ctx.preview.set(None);
                ctx.feedback_field.set(None);
                ctx.message
                    .set(Some("Move cancelled; draft position restored.".into()));
            } else {
                ctx.clear_live_artifacts();
                ctx.feedback_field.set(None);
                ctx.message.set(Some("Move cancelled.".into()));
            }
        }
        // Identity mismatch (superseded scene) mid-drag: retire silently with
        // every live artifact cleared and zero revision, like Cancel.
        HandleGesturePhase::Move if ctx.gesture.borrow().draft.is_some() => {
            retire_drag(ctx.gesture);
            ctx.clear_live_artifacts();
            ctx.message.set(None);
        }
        _ => {}
    }
}

/// Start: arm the draft, capture the live snapshot once, publish the
/// first frame, and prompt for the drag.
fn handle_start(
    mut ctx: CaseGestureContext<'_>,
    settings: Option<&Settings>,
    handle_id: &str,
    point: Option<[f32; 3]>,
) {
    let Some(handle) = ctx.handles.iter().find(|handle| handle.id == handle_id) else {
        return;
    };
    let start_point = point.map(world_xy);
    if let Some(placement) = ctx
        .placement
        .filter(|controller| controller.is_active_for(&ctx.scene.scope))
    {
        match &handle.target {
            ViewerHandleTarget::Battery | ViewerHandleTarget::BatteryRotate => {}
            ViewerHandleTarget::Gasket { support_id } => {
                if let Some(before) = placement_drag_snapshot(placement, support_id) {
                    placement.clear_error();
                    placement.select_item(Some(support_id.clone()));
                    ctx.selection.select_layer(
                        ctx.scene.scope.clone(),
                        format!("gasket:{support_id}:lower"),
                    );
                    {
                        let mut gesture = ctx.gesture.borrow_mut();
                        gesture.draft = Some(CaseGestureDraft::Placement {
                            item_id: support_id.clone(),
                            mount_collection: None,
                            before,
                            start_point,
                            has_moved: false,
                        });
                        gesture.preview = None;
                    }
                    ctx.feedback_field.set(None);
                    ctx.message.set(Some(
                        "Drag the gasket support; release to update draft.".to_owned(),
                    ));
                    return;
                }
            }
            ViewerHandleTarget::Mount {
                owner: collection,
                mount_id,
            } => {
                if let Some(before) = placement_drag_snapshot(placement, mount_id) {
                    placement.clear_error();
                    placement.select_item(Some(mount_id.clone()));
                    {
                        let mut gesture = ctx.gesture.borrow_mut();
                        gesture.draft = Some(CaseGestureDraft::Placement {
                            item_id: mount_id.clone(),
                            mount_collection: Some(*collection),
                            before,
                            start_point,
                            has_moved: false,
                        });
                        gesture.preview = None;
                    }
                    ctx.feedback_field.set(None);
                    ctx.message
                        .set(Some("Drag the mount; release to update draft.".to_owned()));
                    return;
                }
            }
            ViewerHandleTarget::MagneticRail { rail_id } => {
                if let Some(before) = placement_drag_snapshot(placement, rail_id) {
                    placement.clear_error();
                    placement.select_item(Some(rail_id.clone()));
                    {
                        let mut gesture = ctx.gesture.borrow_mut();
                        gesture.draft = Some(CaseGestureDraft::Placement {
                            item_id: rail_id.clone(),
                            mount_collection: None,
                            before,
                            start_point,
                            has_moved: false,
                        });
                        gesture.preview = None;
                    }
                    ctx.feedback_field.set(None);
                    ctx.message.set(Some(
                        "Drag the magnetic rail; release to update draft.".to_owned(),
                    ));
                    return;
                }
            }
        }
    }
    let Some(draft) = start_drag(
        ctx.scene,
        settings,
        ctx.selection,
        &handle.target,
        start_point,
    ) else {
        return;
    };
    if let Some(placement) = ctx.placement {
        placement.clear_error();
    }
    // Capture once at Start; every frame carries the proxy set
    // (fingerprint-reused by the renderer) and poses it by id.
    let battery_mode = match &draft {
        CaseGestureDraft::Battery { mode, .. } => Some(*mode),
        _ => None,
    };
    let battery = battery_mode.is_some();
    let (capture, frame, start_callout) = if ctx.live_preview && !battery {
        match start_live_capture(ctx.scene, settings, ctx.runtime, &draft).zip(pending_of(&draft)) {
            Some((mut capture, pending)) => {
                let hits = evaluate_live(&capture, &pending);
                let frame = Rc::new(build_case_live_frame(&capture, &pending, &hits));
                capture.last_frame = Some(frame.clone());
                let start_callout = worst_callout(Some(capture.part_references()), &hits);
                (Some(capture), Some(frame), start_callout)
            }
            None => (None, None, None),
        }
    } else {
        (None, None, None)
    };
    let live_unavailable = ctx.live_preview && !battery && frame.is_none();
    {
        let mut gesture = ctx.gesture.borrow_mut();
        gesture.draft = Some(draft);
        gesture.preview = capture;
    }
    if let Some(frame) = frame {
        ctx.live_frame.set(Some(frame));
    }
    ctx.callout.set(start_callout);
    ctx.feedback_field.set(None);
    ctx.message.set(Some(if live_unavailable {
        "Live fit preview unavailable for this drag.".to_owned()
    } else if let Some(mode) = battery_mode {
        match mode {
            BatteryDragMode::Move => "Drag the battery; release to save its position.".to_owned(),
            BatteryDragMode::Rotate { .. } => {
                "Drag the rotation handle; release to save the battery angle.".to_owned()
            }
        }
    } else if handle_id.starts_with("gasket-handle:") {
        "Drag the gasket support; release to save its position.".to_owned()
    } else {
        "Drag the mount; release to save its case position.".to_owned()
    }));
}

/// Move: advance the draft inside the gesture borrow, then publish the
/// posed handles, guidance, live frame, and callout for this step.
fn handle_move(
    mut ctx: CaseGestureContext<'_>,
    settings: Option<&Settings>,
    point: Option<[f32; 3]>,
) {
    let Some(point) = point.map(world_xy) else {
        return;
    };
    let placement_drag = match &mut ctx.gesture.borrow_mut().draft {
        Some(CaseGestureDraft::Placement {
            item_id,
            mount_collection,
            has_moved,
            ..
        }) => {
            *has_moved = true;
            Some((item_id.clone(), *mount_collection))
        }
        Some(CaseGestureDraft::Gasket { has_moved, .. }) => {
            *has_moved = true;
            None
        }
        _ => None,
    };
    if let Some((item_id, mount_collection)) = placement_drag
        && let Some(placement) = ctx
            .placement
            .filter(|controller| controller.is_active_for(&ctx.scene.scope))
    {
        let move_result = match mount_collection {
            Some(collection) => placement.set_mount_position(&item_id, collection, point),
            None => placement.set_item_position(&item_id, point),
        };
        let guidance = placement_drag_guidance(
            placement,
            &item_id,
            move_result.as_ref().err().map(String::as_str),
        );
        ctx.message.set(Some(guidance));
        return;
    }
    let Some((overlay, guidance, update, move_callout)) = ({
        let mut gesture = ctx.gesture.borrow_mut();
        let Drag {
            draft,
            preview: capture,
        } = &mut *gesture;
        draft.as_mut().map(|draft| {
            let move_error = draft.move_to(point).err();
            let valid = move_error.is_none();
            let (suspension, closure) = config_mounts(settings);
            let was_live = capture.is_some();
            let gate_ok = capture.as_ref().is_some_and(|capture| {
                is_case_pose_only_compatible(capture, ctx.scene, &suspension, &closure)
            });
            if was_live && !gate_ok {
                *capture = None;
            }
            let hits = if gate_ok {
                capture
                    .as_ref()
                    .zip(pending_of(draft))
                    .map(|(capture, pending)| evaluate_live(capture, &pending))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let references = capture.as_ref().map(|capture| capture.part_references());
            // Resolve labels before the frame update mutably borrows the
            // capture for its no-op culling slot.
            let move_callout = if gate_ok {
                worst_callout(references, &hits)
            } else {
                None
            };
            let invalid = (!valid || !hits.is_empty()).then_some(());
            let (overlay, guidance) = match draft {
                CaseGestureDraft::Gasket {
                    support_id,
                    pending,
                    ..
                } => (
                    gasket_handles(ctx.handles, pending, invalid.map(|()| support_id.as_str())),
                    if let Some(err) = move_error {
                        err
                    } else if gate_ok {
                        guidance_text(references, &hits)
                    } else if ctx.live_preview {
                        "Live fit preview unavailable \u{2014} release to place.".to_owned()
                    } else {
                        "Release to place; fit is checked after placement.".to_owned()
                    },
                ),
                CaseGestureDraft::Mount {
                    target,
                    mount_id,
                    pending,
                    ..
                } => (
                    mount_handles(
                        ctx.handles,
                        target,
                        pending,
                        invalid.map(|()| mount_id.as_str()),
                    ),
                    if let Some(err) = move_error {
                        err
                    } else if gate_ok {
                        guidance_text(references, &hits)
                    } else if ctx.live_preview {
                        "Live fit preview unavailable \u{2014} release to save mount position."
                            .to_owned()
                    } else {
                        "Release to save mount position.".to_owned()
                    },
                ),
                CaseGestureDraft::Battery { mode, pending, .. } => (
                    battery_handles(ctx.handles, pending, invalid.is_some()),
                    move_error.unwrap_or_else(|| match mode {
                        BatteryDragMode::Move => {
                            "Release to save the battery position; fit is checked after placement."
                                .to_owned()
                        }
                        BatteryDragMode::Rotate { .. } => {
                            "Release to save the battery angle; fit is checked after placement."
                                .to_owned()
                        }
                    }),
                ),
                CaseGestureDraft::Placement { .. } => (Vec::new(), String::new()),
            };
            let update = if gate_ok {
                match capture.as_mut().zip(pending_of(draft)) {
                    Some((capture, pending)) => {
                        let frame = Rc::new(build_case_live_frame(capture, &pending, &hits));
                        if capture
                            .last_frame
                            .as_ref()
                            .is_some_and(|last| **last == *frame)
                        {
                            FrameUpdate::Keep
                        } else {
                            capture.last_frame = Some(frame.clone());
                            FrameUpdate::Set(frame)
                        }
                    }
                    None => FrameUpdate::Keep,
                }
            } else if was_live {
                FrameUpdate::Clear
            } else {
                FrameUpdate::Keep
            };
            (overlay, guidance, update, move_callout)
        })
    }) else {
        return;
    };
    ctx.preview.set(Some(overlay));
    ctx.message.set(Some(guidance));
    match update {
        FrameUpdate::Set(frame) => ctx.live_frame.set(Some(frame)),
        FrameUpdate::Clear => ctx.live_frame.set(None),
        FrameUpdate::Keep => {}
    }
    ctx.callout.set(move_callout);
}

/// End: retire the drag, clear live artifacts, and submit exactly one
/// patch for the final pose (none when the pose did not move).
fn handle_end(
    mut ctx: CaseGestureContext<'_>,
    settings: Option<&Settings>,
    identity_current: bool,
    point: Option<[f32; 3]>,
) {
    let current = retire_drag(ctx.gesture);
    if let Some(CaseGestureDraft::Placement {
        item_id,
        mount_collection,
        start_point,
        has_moved,
        ..
    }) = current
    {
        ctx.preview.set(None);
        ctx.feedback_field.set(None);
        if !identity_current {
            ctx.message.set(None);
            return;
        }
        if let Some(placement) = ctx
            .placement
            .filter(|controller| controller.is_active_for(&ctx.scene.scope))
        {
            let end_point = point.map(world_xy);
            let did_move = has_moved
                || match (start_point, end_point) {
                    (Some(start), Some(end)) => (end.x - start.x).hypot(end.y - start.y) > 1e-4,
                    (None, Some(_)) => true,
                    (_, None) => false,
                };
            if !did_move {
                let selected_msg = match placement.candidate(&item_id).map(|c| c.item) {
                    Some(PlacementItem::GasketSupport { .. }) => {
                        "Selected gasket support \u{2014} drag to move or edit cut length."
                    }
                    Some(PlacementItem::MagneticRail { .. }) => {
                        "Selected magnetic rail \u{2014} drag to move or edit length."
                    }
                    Some(PlacementItem::Battery { .. }) => {
                        "Selected battery \u{2014} drag to move."
                    }
                    Some(PlacementItem::Mount { .. }) | None => {
                        "Selected mount \u{2014} drag to move."
                    }
                };
                ctx.message.set(Some(selected_msg.to_owned()));
                return;
            }
            let move_result = match end_point {
                Some(pt) => match mount_collection {
                    Some(collection) => placement.set_mount_position(&item_id, collection, pt),
                    None => placement.set_item_position(&item_id, pt),
                },
                None => Ok(()),
            };
            let guidance = match move_result {
                Ok(()) => placement_drag_end_guidance(placement, &item_id),
                Err(err) => err,
            };
            ctx.message.set(Some(guidance));
        } else {
            ctx.message.set(None);
        }
        return;
    }
    ctx.clear_live_artifacts();
    if !identity_current {
        ctx.message.set(None);
        return;
    }
    let Some(mut current) = current else { return };
    let skip_gasket_click_move = matches!(
        &current,
        CaseGestureDraft::Gasket {
            start_point,
            has_moved,
            ..
        } if !has_moved
            && match (start_point, point.map(world_xy)) {
                (Some(start), Some(end)) => (end.x - start.x).hypot(end.y - start.y) <= 1e-4,
                (_, None) => true,
                (None, Some(_)) => false,
            }
    );
    if !skip_gasket_click_move
        && let Some(point) = point
        && let Err(err) = current.move_to(world_xy(point))
    {
        ctx.message.set(Some(err));
        return;
    }
    if let Some(patch) = draft_patch(current) {
        let field_id = patch.field_id();
        if settings.is_some_and(|settings| settings.submit_patch(patch)) {
            ctx.feedback_field.set(Some(field_id));
            ctx.message.set(Some("Saving position\u{2026}".into()));
        } else {
            ctx.message
                .set(Some("Position could not be submitted.".into()));
        }
    } else {
        ctx.message.set(None);
    }
}

/// The single commit patch for a finished draft; `None` when the final
/// pose matches the Start pose (within float tolerance).
fn draft_patch(draft: CaseGestureDraft) -> Option<mechanical_settings::MechanicalSettingsPatch> {
    match draft {
        CaseGestureDraft::Gasket {
            support_id,
            before,
            pending,
            ..
        } => {
            if supports_equal_positions(&before, &pending) {
                None
            } else {
                let anchors = changed_anchors(&before, &pending).collect::<Vec<_>>();
                (!anchors.is_empty()).then_some(
                    mechanical_settings::MechanicalSettingsPatch::GasketSupport(
                        GasketSupportChange::SetPlacement {
                            support_id,
                            anchors,
                        },
                    ),
                )
            }
        }
        CaseGestureDraft::Mount {
            target,
            mount_id,
            before,
            pending,
            ..
        } => pending
            .iter()
            .find(|mount| mount.id == mount_id)
            .zip(before.iter().find(|mount| mount.id == mount_id))
            .filter(|(next, old)| {
                (next.at.x - old.at.x).abs() > 1e-7 || (next.at.y - old.at.y).abs() > 1e-7
            })
            .map(|(mount, _)| {
                mechanical_settings::MechanicalSettingsPatch::Mount(MountChange::SetPosition {
                    collection: target,
                    mount_id,
                    at: mount.at,
                })
            }),
        CaseGestureDraft::Placement { .. } => None,
        CaseGestureDraft::Battery {
            before, pending, ..
        } => ((pending.at.x - before.at.x).abs() > 1e-7
            || (pending.at.y - before.at.y).abs() > 1e-7
            || (pending.angle_deg - before.angle_deg).abs() > 1e-7
            || (pending.cable_exit.x - before.cable_exit.x).abs() > 1e-7
            || (pending.cable_exit.y - before.cable_exit.y).abs() > 1e-7)
            .then_some(mechanical_settings::MechanicalSettingsPatch::Battery(
                BatteryChange::SetPlacement {
                    at: pending.at,
                    cable_exit: pending.cable_exit,
                    angle_deg: Some(pending.angle_deg),
                },
            )),
    }
}

fn start_drag(
    scene: &CadScene,
    settings: Option<&Settings>,
    selection: CaseSelection,
    handle: &ViewerHandleTarget,
    start_point: Option<Vec2>,
) -> Option<CaseGestureDraft> {
    let (body, mount_id, mounts, target) = match handle {
        ViewerHandleTarget::Gasket { support_id } => {
            settings?;
            let assembly = scene.mechanical.as_ref()?;
            let before = &assembly.gasket_supports;
            before.iter().find(|support| support.id == *support_id)?;
            selection.select_layer(scene.scope.clone(), format!("gasket:{support_id}:lower"));
            return Some(CaseGestureDraft::Gasket {
                support_id: support_id.clone(),
                before: before.clone(),
                pending: before.clone(),
                tracks: assembly.gasket_tracks.clone(),
                start_point,
                has_moved: false,
            });
        }
        ViewerHandleTarget::Mount { owner, mount_id } => {
            let (body, mounts) = mechanical_mounts(settings?.configuration()?, *owner);
            (body, mount_id, mounts.to_vec(), *owner)
        }
        ViewerHandleTarget::MagneticRail { .. } => return None,
        ViewerHandleTarget::Battery => {
            let configuration = settings?.configuration()?;
            let battery = configuration.battery.clone()?;
            let sloped = sloped_plane_for_battery(configuration, &battery);
            return Some(CaseGestureDraft::Battery {
                mode: BatteryDragMode::Move,
                pending: battery.clone(),
                before: battery,
                sloped,
                constraints: battery_constraints(scene)?,
            });
        }
        ViewerHandleTarget::BatteryRotate => {
            let configuration = settings?.configuration()?;
            let battery = configuration.battery.clone()?;
            let sloped = sloped_plane_for_battery(configuration, &battery);
            let start_angle_offset_deg = start_point
                .filter(|point| (point.y - battery.at.y).hypot(point.x - battery.at.x) > 1e-6)
                .map_or(0.0, |point| {
                    normalize_battery_angle_deg(
                        (point.y - battery.at.y)
                            .atan2(point.x - battery.at.x)
                            .to_degrees()
                            - battery.angle_deg,
                    )
                });
            return Some(CaseGestureDraft::Battery {
                mode: BatteryDragMode::Rotate {
                    start_angle_offset_deg,
                },
                pending: battery.clone(),
                before: battery,
                sloped,
                constraints: battery_constraints(scene)?,
            });
        }
    };
    mounts.iter().find(|mount| mount.id == *mount_id)?;
    Some(CaseGestureDraft::Mount {
        target,
        mount_id: mount_id.clone(),
        pending: mounts.clone(),
        before: mounts,
        constraints: mount_constraints(scene, body)?,
    })
}

fn world_xy(point: [f32; 3]) -> Vec2 {
    Vec2 {
        x: f64::from(point[0]),
        y: f64::from(point[1]),
    }
}

fn changed_anchors<'a>(
    before: &'a [MechanicalGasketSupport],
    pending: &'a [MechanicalGasketSupport],
) -> impl Iterator<Item = MechanicalGasketAnchor> + 'a {
    pending
        .iter()
        .filter(|support| {
            before
                .iter()
                .find(|old| old.id == support.id)
                .is_none_or(|old| (old.anchor - support.anchor).abs() > 1e-7)
        })
        .map(gasket_anchor)
}

fn placement_drag_snapshot(
    placement: PlacementDraftController,
    item_id: &str,
) -> Option<Vec<PlacementCandidate>> {
    let primary = placement.candidate(item_id)?;
    let mut snapshot = vec![primary.clone()];
    if let PlacementItem::GasketSupport { support } = &primary.item
        && !support.unlinked
        && let Some(pair_id) = support.pair_id.as_deref()
        && let Some(pair_candidate) = placement.candidate(pair_id)
    {
        snapshot.push(pair_candidate);
    }
    Some(snapshot)
}

fn placement_drag_guidance(
    placement: PlacementDraftController,
    item_id: &str,
    move_error: Option<&str>,
) -> String {
    if let Some(err) = move_error {
        return err.to_owned();
    }
    match placement
        .evaluation_for(item_id)
        .and_then(|eval| eval.obstacles.first().cloned())
    {
        None => "Release to update placement draft.".to_owned(),
        Some(obstacle) => format_drag_obstacle(&obstacle, true),
    }
}

fn placement_drag_end_guidance(placement: PlacementDraftController, item_id: &str) -> String {
    match placement
        .evaluation_for(item_id)
        .and_then(|eval| eval.obstacles.first().cloned())
    {
        None => "Draft position updated \u{2014} Apply to save.".to_owned(),
        Some(obstacle) => format_drag_obstacle(&obstacle, false),
    }
}

fn format_drag_obstacle(obstacle: &PlacementObstacle, during_drag: bool) -> String {
    if obstacle.near {
        return if during_drag {
            format!(
                "Too close to {} ({:.1} mm clear) \u{2014} release to update draft.",
                obstacle.label, -obstacle.deficit_mm
            )
        } else {
            format!(
                "Draft updated ({:.1} mm clear of {}) \u{2014} Apply to save.",
                -obstacle.deficit_mm, obstacle.label
            )
        };
    }
    let issue = format_blocked_obstacle(
        obstacle.kind,
        &obstacle.blocker_id,
        Some(&obstacle.label),
        obstacle.deficit_mm,
    );
    if during_drag {
        format!("{issue} \u{2014} release to update draft.")
    } else {
        let mut end_issue = issue;
        if let Some(first) = end_issue.get_mut(0..1) {
            first.make_ascii_lowercase();
        }
        format!("Draft updated ({end_issue}) \u{2014} adjust or Apply.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_core_mechanical::mechanical::MarkerPose;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementObstacleKind;

    fn obstacle(kind: PlacementObstacleKind, blocker_id: &str, label: &str) -> PlacementObstacle {
        PlacementObstacle {
            blocker_id: blocker_id.into(),
            kind,
            label: label.into(),
            deficit_mm: 1.5,
            near: false,
            marker_pose: MarkerPose {
                at: Vec2 { x: 0.0, y: 0.0 },
                z: 0.0,
            },
        }
    }

    fn rotate_test_battery() -> MechanicalBattery {
        MechanicalBattery {
            cable_width: Some(2.0),
            size: boardstudio_model::model::Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at: Vec2 { x: 50.0, y: 50.0 },
            cable_exit: Vec2 { x: 67.0, y: 50.0 },
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
        }
    }

    #[test]
    fn battery_rotation_commits_the_angle_even_when_the_cell_does_not_move() {
        let before = rotate_test_battery();
        let mut draft = CaseGestureDraft::Battery {
            mode: BatteryDragMode::Rotate {
                start_angle_offset_deg: 0.0,
            },
            pending: before.clone(),
            before: before.clone(),
            sloped: None,
            constraints: MountMoveConstraints {
                outer: vec![vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 100.0, y: 0.0 },
                    Vec2 { x: 100.0, y: 100.0 },
                    Vec2 { x: 0.0, y: 100.0 },
                ]],
                holes: Vec::new(),
            },
        };
        draft
            .move_to(Vec2 { x: 50.0, y: 80.0 })
            .expect("a quarter turn fits the free cell");
        let pending = match &draft {
            CaseGestureDraft::Battery { pending, .. } => pending.clone(),
            _ => unreachable!("the draft is a battery gesture"),
        };
        assert_eq!(
            pending.at, before.at,
            "rotation must not translate the cell"
        );
        assert!((pending.angle_deg - 90.0).abs() < 1e-9);
        assert_ne!(pending.cable_exit, before.cable_exit);
        match draft_patch(draft) {
            Some(mechanical_settings::MechanicalSettingsPatch::Battery(
                BatteryChange::SetPlacement {
                    at,
                    cable_exit,
                    angle_deg,
                },
            )) => {
                assert_eq!(at, before.at);
                assert_eq!(cable_exit, pending.cable_exit);
                assert_eq!(angle_deg, Some(pending.angle_deg));
            }
            other => panic!("expected a battery placement patch, got {other:?}"),
        }
    }

    #[test]
    fn format_drag_obstacle_matches_blocker_detail_for_shared_kinds() {
        for (obstacle, detail) in [
            (
                obstacle(
                    PlacementObstacleKind::CaseExterior,
                    "case-exterior",
                    "case exterior",
                ),
                "Outside case exterior by 1.5 mm",
            ),
            (
                obstacle(
                    PlacementObstacleKind::MagneticFit,
                    "rail-length",
                    "minimum magnetic rail length",
                ),
                "Short of minimum rail length by 1.5 mm",
            ),
            (
                obstacle(
                    PlacementObstacleKind::MagneticFit,
                    "rail-run",
                    "straight perimeter run",
                ),
                "Extends past straight perimeter run",
            ),
            (
                obstacle(
                    PlacementObstacleKind::MagneticFit,
                    "rail-discs",
                    "circular disc pocket fit",
                ),
                "Too short for magnetic disc spacing",
            ),
            (
                obstacle(
                    PlacementObstacleKind::MagneticFit,
                    "pocket-floor",
                    "blind pocket floor",
                ),
                "Breaks through pocket floor by 1.5 mm",
            ),
            (
                obstacle(
                    PlacementObstacleKind::MagneticFit,
                    "pocket-roof",
                    "blind pocket roof",
                ),
                "Breaks through pocket roof by 1.5 mm",
            ),
            (
                obstacle(
                    PlacementObstacleKind::CaseWall,
                    "closure-site",
                    "closure site",
                ),
                "Off closure site by 1.5 mm",
            ),
        ] {
            assert_eq!(
                format_drag_obstacle(&obstacle, true),
                format!("{detail} \u{2014} release to update draft."),
                "{:?}/{}",
                obstacle.kind,
                obstacle.blocker_id
            );
            let mut lower = detail.to_owned();
            if let Some(first) = lower.get_mut(0..1) {
                first.make_ascii_lowercase();
            }
            assert_eq!(
                format_drag_obstacle(&obstacle, false),
                format!("Draft updated ({lower}) \u{2014} adjust or Apply."),
                "{:?}/{}",
                obstacle.kind,
                obstacle.blocker_id
            );
            // No stand-in numeric for rail-run / rail-discs.
            if matches!(obstacle.blocker_id.as_str(), "rail-run" | "rail-discs") {
                assert!(!format_drag_obstacle(&obstacle, true).contains("1.5"));
            }
        }
    }
}
