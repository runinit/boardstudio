//! Case handle-drag state machine: gasket/mount drafts, synchronous live
//! interference frames (Wave H), and commit-on-release.
//!
//! Move never starts a CAD job and never clones the document: the draft is
//! evaluated against the Start-time clearance snapshot and posed through the
//! shared live-preview channel. Release submits exactly one patch and lets
//! the exact CAD pipeline hand off; cancel clears every live artifact with
//! zero revision.

use super::selection::CaseSelection;
use crate::case_gesture_math::{
    MountMoveConstraints, move_battery, move_case_mount, move_gasket_support,
    supports_equal_positions,
};
use crate::case_handles::{
    battery_constraints, battery_handles, gasket_handles, mechanical_mounts, mount_constraints,
    mount_handles,
};
use crate::case_live_preview::{
    CaseLiveCapture, LiveCallout, LiveDragKind, LivePending, build_case_live_frame, capture_live,
    evaluate_live, guidance_text, is_case_pose_only_compatible, worst_callout,
};
use crate::mechanical_settings::{
    self, MechanicalMountCollection as Collection, MechanicalSettingsPatchExt,
    MechanicalSettingsState as Settings, gasket_anchor,
};
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{HandleGesturePhase, ViewerHandle, ViewerHandleTarget, ViewerIdentity};
use crate::viewport_camera::Drag;
use boardstudio_model::model::{
    MechanicalBattery, MechanicalGasketAnchor, MechanicalGasketSupport, MechanicalGasketTrack,
    Mount, Vec2,
};
use boardstudio_web_host::renderer_host::LivePreviewBuffers;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub(super) enum CaseGestureDraft {
    Gasket {
        support_id: String,
        before: Vec<MechanicalGasketSupport>,
        pending: Vec<MechanicalGasketSupport>,
        tracks: Vec<MechanicalGasketTrack>,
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
        before: MechanicalBattery,
        pending: MechanicalBattery,
        constraints: MountMoveConstraints,
    },
}

impl CaseGestureDraft {
    fn move_to(&mut self, point: Vec2) -> bool {
        match self {
            Self::Gasket {
                support_id,
                before,
                pending,
                tracks,
            } => {
                if let Some(next) = move_gasket_support(point, support_id, before, tracks) {
                    *pending = next;
                    return true;
                }
            }
            Self::Mount {
                mount_id,
                before,
                pending,
                constraints,
                ..
            } => {
                if let Some(next) = move_case_mount(point, mount_id, before, constraints) {
                    *pending = next;
                    return true;
                }
            }
            Self::Battery {
                before,
                pending,
                constraints,
            } => {
                if let Some(next) = move_battery(point, before, constraints) {
                    *pending = next;
                    return true;
                }
            }
        }
        false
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
        CaseGestureDraft::Gasket { pending, .. } => Some(LivePending::Gasket(pending)),
        CaseGestureDraft::Mount {
            target, pending, ..
        } => Some(LivePending::Mount {
            collection: *target,
            mounts: pending,
        }),
        CaseGestureDraft::Battery { .. } => None,
    }
}

/// Current configuration mount sets, the gate's mount fingerprint source.
/// Empty when settings/configuration vanished — the gate then fails closed.
fn config_mounts(settings: Option<&Settings>) -> (&[Mount], &[Mount]) {
    let Some(configuration) = settings.and_then(Settings::configuration) else {
        return (&[], &[]);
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
        CaseGestureDraft::Battery { .. } => return None,
    };
    capture_live(snapshot, scene, suspension, closure, &kind)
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
}

pub(super) fn handle_case_gesture(
    ctx: CaseGestureContext<'_>,
    phase: HandleGesturePhase,
    handle_id: &str,
    point: Option<[f32; 3]>,
) {
    let CaseGestureContext {
        scene,
        identity,
        settings,
        handles,
        gesture,
        mut preview,
        mut live_frame,
        mut callout,
        mut feedback_field,
        mut message,
        selection,
        runtime,
        live_preview,
    } = ctx;
    let identity_current = scene.is_exact()
        && scene.scope == identity.scope
        && scene.token == identity.snapshot_token
        && scene.prepared.revision == scene.snapshot.document.revision;
    let settings = settings.filter(|settings| {
        identity_current && settings.is_editable_for(&identity.scope, &scene.snapshot)
    });
    match phase {
        HandleGesturePhase::Start if identity_current => {
            let Some(handle) = handles.iter().find(|handle| handle.id == handle_id) else {
                return;
            };
            let Some(draft) = start_drag(scene, settings, selection, &handle.target) else {
                return;
            };
            // Capture once at Start; every frame carries the proxy set
            // (fingerprint-reused by the renderer) and poses it by id.
            let battery = matches!(draft, CaseGestureDraft::Battery { .. });
            let (capture, frame, start_callout) = if live_preview && !battery {
                match start_live_capture(scene, settings, runtime, &draft).zip(pending_of(&draft)) {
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
            let live_unavailable = live_preview && !battery && frame.is_none();
            {
                let mut gesture = gesture.borrow_mut();
                gesture.draft = Some(draft);
                gesture.preview = capture;
            }
            if let Some(frame) = frame {
                live_frame.set(Some(frame));
            }
            callout.set(start_callout);
            feedback_field.set(None);
            message.set(Some(if live_unavailable {
                "Live fit preview unavailable for this drag.".to_owned()
            } else if battery {
                "Drag the battery; release to save its position.".to_owned()
            } else if handle_id.starts_with("gasket-handle:") {
                "Drag the gasket support; release to save its position.".to_owned()
            } else {
                "Drag the mount; release to save its case position.".to_owned()
            }));
        }
        HandleGesturePhase::Move if identity_current => {
            let Some(point) = point.map(world_xy) else {
                return;
            };
            let (handle_overlay, guidance, update, move_callout) = {
                let mut gesture = gesture.borrow_mut();
                let Drag {
                    draft,
                    preview: capture,
                } = &mut *gesture;
                let Some(draft) = draft.as_mut() else {
                    return;
                };
                let valid = draft.move_to(point);
                let (suspension, closure) = config_mounts(settings);
                let was_live = capture.is_some();
                let gate_ok = capture.as_ref().is_some_and(|capture| {
                    is_case_pose_only_compatible(capture, scene, suspension, closure)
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
                        gasket_handles(handles, pending, invalid.map(|()| support_id.as_str())),
                        if !valid {
                            "No valid gasket perimeter position here.".to_owned()
                        } else if gate_ok {
                            guidance_text(references, &hits)
                        } else if live_preview {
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
                            handles,
                            target,
                            pending,
                            invalid.map(|()| mount_id.as_str()),
                        ),
                        if !valid {
                            "Placement blocked by the case edge, openings, or another mount."
                                .to_owned()
                        } else if gate_ok {
                            guidance_text(references, &hits)
                        } else if live_preview {
                            "Live fit preview unavailable \u{2014} release to save mount position."
                                .to_owned()
                        } else {
                            "Release to save mount position.".to_owned()
                        },
                    ),
                    CaseGestureDraft::Battery { pending, .. } => (
                        battery_handles(handles, pending, invalid.is_some()),
                        if valid {
                            "Release to save the battery position; fit is checked after placement."
                                .to_owned()
                        } else {
                            "Battery placement blocked by the case edge or openings.".to_owned()
                        },
                    ),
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
            };
            preview.set(Some(handle_overlay));
            message.set(Some(guidance));
            match update {
                FrameUpdate::Set(frame) => live_frame.set(Some(frame)),
                FrameUpdate::Clear => live_frame.set(None),
                FrameUpdate::Keep => {}
            }
            callout.set(move_callout);
        }
        HandleGesturePhase::End => {
            let current = retire_drag(gesture);
            preview.set(None);
            live_frame.set(None);
            callout.set(None);
            if !identity_current {
                message.set(None);
                return;
            }
            let Some(mut current) = current else { return };
            if point.is_some_and(|point| !current.move_to(world_xy(point))) {
                message.set(Some("Blocked move was not saved.".into()));
                return;
            }
            let patch = match current {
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
                            mechanical_settings::MechanicalSettingsPatch::SetGasketSupportPlacement {
                                support_id,
                                anchors,
                            },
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
                        mechanical_settings::MechanicalSettingsPatch::SetMountPosition {
                            collection: target,
                            mount_id,
                            at: mount.at,
                        }
                    }),
                CaseGestureDraft::Battery {
                    before, pending, ..
                } => ((pending.at.x - before.at.x).abs() > 1e-7
                    || (pending.at.y - before.at.y).abs() > 1e-7)
                    .then_some(
                        mechanical_settings::MechanicalSettingsPatch::SetBatteryPlacement {
                            at: pending.at,
                            cable_exit: pending.cable_exit,
                        },
                    ),
            };
            if let Some(patch) = patch {
                let field_id = patch.field_id();
                if settings.is_some_and(|settings| settings.submit_patch(patch)) {
                    feedback_field.set(Some(field_id));
                    message.set(Some("Saving position\u{2026}".into()));
                } else {
                    message.set(Some("Position could not be submitted.".into()));
                }
            } else {
                message.set(None);
            }
        }
        HandleGesturePhase::Cancel => {
            retire_drag(gesture);
            preview.set(None);
            live_frame.set(None);
            callout.set(None);
            feedback_field.set(None);
            message.set(Some("Move cancelled.".into()));
        }
        // Identity mismatch (superseded scene) mid-drag: retire silently with
        // every live artifact cleared and zero revision, like Cancel.
        HandleGesturePhase::Move if gesture.borrow().draft.is_some() => {
            retire_drag(gesture);
            preview.set(None);
            live_frame.set(None);
            callout.set(None);
            message.set(None);
        }
        _ => {}
    }
}

fn start_drag(
    scene: &CadScene,
    settings: Option<&Settings>,
    selection: CaseSelection,
    handle: &ViewerHandleTarget,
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
            });
        }
        ViewerHandleTarget::Mount { owner, mount_id } => {
            let (body, mounts) = mechanical_mounts(settings?.configuration()?, *owner);
            (body, mount_id, mounts.to_vec(), *owner)
        }
        ViewerHandleTarget::Battery => {
            let battery = settings?.configuration()?.battery.clone()?;
            return Some(CaseGestureDraft::Battery {
                pending: battery.clone(),
                before: battery,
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
