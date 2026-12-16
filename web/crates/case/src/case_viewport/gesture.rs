//! Case handle-drag state machine. Every handle edits a `PlacementDraft`
//! through [`PlacementDraftController`]:
//! - in placement mode the drag stages into the open session and waits for Apply;
//! - otherwise it opens an ephemeral draft that commits one batch on release
//!   and is discarded, with zero revisions, on cancel.
//!
//! Move never starts a CAD job and never clones the document.

use super::placement_draft::PlacementDraftController;
use crate::case_gesture_math::{
    MountMoveConstraints, move_battery_with_plane, move_case_mount, rotate_battery_pose,
    rotate_battery_with_plane, translate_battery_pose,
};
use crate::case_handles::{battery_constraints, mechanical_mounts, mount_constraints};
use crate::case_live_preview::format_obstacle_summary;
use crate::mechanical_settings::{
    MechanicalSettingsState as Settings, MountCollection as Collection,
};
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{
    HandleGesturePhase, TransientView, ViewerHandle, ViewerHandleTarget, ViewerIdentity,
    Viewport3dControlBridge,
};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, PlacementCandidate, PlacementItem, PlacementObstacle,
};
use boardstudio_core_mechanical::mechanical::{SlopedUnderside, sloped_plane_for_battery};
use boardstudio_model::model::{MechanicalBattery, Mount, Vec2, normalize_battery_angle_deg};
use boardstudio_web_ui_model::finding_navigation::CaseTargetSelection;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};

/// What a battery drag does: translate the cell or yaw it around its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BatteryDragMode {
    Move,
    Rotate { start_angle_offset_deg: f64 },
}

/// How pointer positions move the dragged item.
enum DragMotion {
    /// Gasket supports and magnetic rails project onto their perimeter runs.
    Run,
    /// `limits` holds the start mounts and the case outline an instant drag
    /// must stay inside; a placement session allows red positions instead.
    Mount {
        collection: Collection,
        limits: Option<(Vec<Mount>, MountMoveConstraints)>,
    },
    /// The cell and its cable exit move together. `constraints` holds the case
    /// bounds an instant drag must stay inside; a placement session allows red positions instead.
    Battery {
        mode: BatteryDragMode,
        before: MechanicalBattery,
        sloped: Option<SlopedUnderside>,
        constraints: Option<MountMoveConstraints>,
    },
}

pub(super) struct CaseGestureDraft {
    item_id: String,
    motion: DragMotion,
    /// Start candidates (the item and its linked pair), restored when a
    /// placement-session drag is cancelled.
    before: Vec<PlacementCandidate>,
    start_point: Option<Vec2>,
    has_moved: bool,
    /// Ephemeral draft committed on release, outside placement mode.
    instant: bool,
}

impl CaseGestureDraft {
    fn apply(&self, placement: PlacementDraftController, point: Vec2) -> Result<(), String> {
        match &self.motion {
            DragMotion::Run => placement.set_item_position(&self.item_id, point),
            DragMotion::Mount { collection, limits } => {
                let point = match limits {
                    None => point,
                    Some((mounts, constraints)) => {
                        move_case_mount(point, &self.item_id, mounts, constraints)
                            .and_then(|next| {
                                next.into_iter().find(|mount| mount.id == self.item_id)
                            })
                            .map(|mount| mount.at)
                            .ok_or_else(|| {
                                "Placement blocked by the case edge, openings, or another mount."
                                    .to_owned()
                            })?
                    }
                };
                placement.set_mount_position(&self.item_id, *collection, point)
            }
            DragMotion::Battery {
                mode,
                before,
                sloped,
                constraints,
            } => {
                let next =
                    move_battery(*mode, point, before, sloped.as_ref(), constraints.as_ref())?;
                placement.set_battery(next)
            }
        }
    }

    /// Whether `point` is far enough from the Start pointer to count as a drag.
    fn moved_to(&self, point: Option<Vec2>) -> bool {
        self.has_moved
            || match (self.start_point, point) {
                (Some(start), Some(end)) => (end.x - start.x).hypot(end.y - start.y) > 1e-4,
                (None, Some(_)) => true,
                (_, None) => false,
            }
    }

    fn moves(&self, item_id: &str) -> bool {
        self.before
            .iter()
            .any(|candidate| candidate.item.id() == item_id)
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn set_before(&mut self, items: Vec<PlacementCandidate>) {
        self.before = items;
    }
}

fn move_battery(
    mode: BatteryDragMode,
    point: Vec2,
    before: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    constraints: Option<&MountMoveConstraints>,
) -> Result<MechanicalBattery, String> {
    match mode {
        BatteryDragMode::Move => match constraints {
            Some(constraints) => move_battery_with_plane(point, before, sloped, constraints),
            None => translate_battery_pose(point, before),
        }
        .ok_or_else(|| "Battery placement blocked by the case edge or openings.".to_owned()),
        BatteryDragMode::Rotate {
            start_angle_offset_deg,
        } => match constraints {
            Some(constraints) => rotate_battery_with_plane(
                point,
                start_angle_offset_deg,
                before,
                sloped,
                constraints,
            ),
            None => rotate_battery_pose(point, start_angle_offset_deg, before),
        }
        .ok_or_else(|| "Battery rotation blocked by the case edge or openings.".to_owned()),
    }
}

pub(super) type CaseDrag = Option<CaseGestureDraft>;

/// Retire the active drag, discarding its ephemeral draft if it has one.
pub(super) fn retire_drag(
    gesture: &RefCell<CaseDrag>,
    placement: PlacementDraftController,
    transient: Option<Signal<TransientView>>,
    bridge: Option<&Viewport3dControlBridge>,
) -> Option<CaseGestureDraft> {
    let drag = gesture.borrow_mut().take();
    if drag.as_ref().is_some_and(|drag| drag.instant) {
        placement.discard_instant(transient, bridge);
    }
    placement.set_height_map_drag_paused(false);
    drag
}

pub(super) struct CaseGestureContext<'a> {
    pub(super) scene: &'a CadScene,
    pub(super) identity: &'a ViewerIdentity,
    pub(super) settings: Option<&'a Settings>,
    pub(super) handles: &'a [ViewerHandle],
    pub(super) gesture: &'a RefCell<CaseDrag>,
    pub(super) preview: Signal<Option<Vec<ViewerHandle>>>,
    pub(super) message: Signal<Option<String>>,
    pub(super) selection: CaseTargetSelection,
    pub(super) runtime: &'a Rc<Runtime>,
    pub(super) live_preview: bool,
    pub(super) placement: PlacementDraftController,
    pub(super) transient: Option<Signal<TransientView>>,
    pub(super) bridge: Option<&'a Viewport3dControlBridge>,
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
    fn editable_settings(&self) -> Option<&'a Settings> {
        self.settings
            .filter(|settings| settings.is_editable_for(&self.identity.scope, &self.scene.snapshot))
    }
}

pub(super) fn handle_case_gesture(
    mut ctx: CaseGestureContext<'_>,
    phase: HandleGesturePhase,
    handle_id: &str,
    point: Option<[f32; 3]>,
) {
    let identity_current = ctx.identity_current();
    let point = point.map(world_xy);
    match phase {
        HandleGesturePhase::Start if identity_current => handle_start(ctx, handle_id, point),
        HandleGesturePhase::Move if identity_current => handle_move(ctx, point),
        HandleGesturePhase::End => handle_end(ctx, identity_current, point),
        HandleGesturePhase::Cancel => {
            let retired = retire_drag(ctx.gesture, ctx.placement, ctx.transient, ctx.bridge);
            ctx.preview.set(None);
            let message = match retired {
                Some(drag) if !drag.instant => {
                    for candidate in drag.before {
                        let _ = ctx.placement.restore_candidate(candidate);
                    }
                    "Move cancelled; draft position restored."
                }
                _ => "Move cancelled.",
            };
            ctx.message.set(Some(message.to_owned()));
        }
        // Identity mismatch (superseded scene) mid-drag: retire silently with
        // zero revision, like Cancel.
        HandleGesturePhase::Move if ctx.gesture.borrow().is_some() => {
            retire_drag(ctx.gesture, ctx.placement, ctx.transient, ctx.bridge);
            ctx.preview.set(None);
            ctx.message.set(None);
        }
        _ => {}
    }
}

fn handle_item_id(target: &ViewerHandleTarget) -> &str {
    match target {
        ViewerHandleTarget::Gasket { support_id } => support_id,
        ViewerHandleTarget::Mount { mount_id, .. } => mount_id,
        ViewerHandleTarget::MagneticRail { rail_id } => rail_id,
        ViewerHandleTarget::Battery | ViewerHandleTarget::BatteryRotate => BATTERY_ITEM_ID,
    }
}

/// Start: pick the draft the drag edits, arm it, and prompt.
fn handle_start(mut ctx: CaseGestureContext<'_>, handle_id: &str, start_point: Option<Vec2>) {
    let Some(handle) = ctx.handles.iter().find(|handle| handle.id == handle_id) else {
        return;
    };
    retire_drag(ctx.gesture, ctx.placement, ctx.transient, ctx.bridge);
    let placement = ctx.placement;
    let item_id = handle_item_id(&handle.target);
    let instant = !placement.is_active_for(&ctx.scene.scope);
    if instant {
        if ctx.editable_settings().is_none() {
            return;
        }
        if placement
            .begin_instant(
                &ctx.scene.snapshot,
                &ctx.scene.scope,
                item_id,
                ctx.transient,
                ctx.bridge,
            )
            .is_err()
        {
            ctx.message.set(Some(
                "Live fit preview unavailable for this drag.".to_owned(),
            ));
            return;
        }
    }
    let Some((drag, prompt)) = start_drag(&ctx, &handle.target, item_id, start_point, instant)
    else {
        placement.discard_instant(ctx.transient, ctx.bridge);
        return;
    };
    placement.clear_error();
    placement.select_item(Some(item_id.to_owned()));
    if matches!(handle.target, ViewerHandleTarget::Gasket { .. }) {
        ctx.selection.select_layer(
            ctx.scene.scope.clone(),
            crate::mechanical_settings::gasket_lower_layer(item_id),
        );
    }
    *ctx.gesture.borrow_mut() = Some(drag);
    placement.set_height_map_drag_paused(true);
    ctx.preview.set(None);
    ctx.message.set(Some(prompt.to_owned()));
}

fn start_drag(
    ctx: &CaseGestureContext<'_>,
    target: &ViewerHandleTarget,
    item_id: &str,
    start_point: Option<Vec2>,
    instant: bool,
) -> Option<(CaseGestureDraft, &'static str)> {
    let placement = ctx.placement;
    let before = placement_drag_snapshot(placement, item_id)?;
    let (motion, instant_prompt, session_prompt) = match target {
        ViewerHandleTarget::Gasket { .. } => (
            DragMotion::Run,
            "Drag the gasket support; release to save its position.",
            "Drag the gasket support; release to update draft.",
        ),
        ViewerHandleTarget::MagneticRail { .. } => (
            DragMotion::Run,
            "Drag the magnetic rail; release to save its position.",
            "Drag the magnetic rail; release to update draft.",
        ),
        ViewerHandleTarget::Mount { owner, .. } => {
            let limits = if instant {
                let (body, _) =
                    mechanical_mounts(ctx.editable_settings()?.configuration()?, *owner);
                let mounts = placement.with_target(|session| {
                    session
                        .draft
                        .candidates
                        .iter()
                        .filter_map(|candidate| match &candidate.item {
                            PlacementItem::Mount { mount, collection } if collection == owner => {
                                Some(mount.clone())
                            }
                            _ => None,
                        })
                        .collect()
                })?;
                Some((mounts, mount_constraints(ctx.scene, body)?))
            } else {
                None
            };
            (
                DragMotion::Mount {
                    collection: *owner,
                    limits,
                },
                "Drag the mount; release to save its case position.",
                "Drag the mount; release to update draft.",
            )
        }
        ViewerHandleTarget::Battery | ViewerHandleTarget::BatteryRotate => {
            let PlacementItem::Battery { battery } = &before.first()?.item else {
                return None;
            };
            let battery = battery.clone();
            let sloped = placement
                .with_target(|session| sloped_plane_for_battery(&session.config, &battery))?;
            let (mode, instant_prompt, session_prompt) =
                if matches!(target, ViewerHandleTarget::Battery) {
                    (
                        BatteryDragMode::Move,
                        "Drag the battery; release to save its position.",
                        "Drag the battery; release to update draft.",
                    )
                } else {
                    let start_angle_offset_deg = start_point
                        .filter(|point| {
                            (point.y - battery.at.y).hypot(point.x - battery.at.x) > 1e-6
                        })
                        .map_or(0.0, |point| {
                            normalize_battery_angle_deg(
                                (point.y - battery.at.y)
                                    .atan2(point.x - battery.at.x)
                                    .to_degrees()
                                    - battery.angle_deg,
                            )
                        });
                    (
                        BatteryDragMode::Rotate {
                            start_angle_offset_deg,
                        },
                        "Drag the rotation handle; release to save the battery angle.",
                        "Drag the rotation handle; release to update draft.",
                    )
                };
            (
                DragMotion::Battery {
                    mode,
                    before: battery,
                    sloped,
                    constraints: if instant {
                        Some(battery_constraints(ctx.scene)?)
                    } else {
                        None
                    },
                },
                instant_prompt,
                session_prompt,
            )
        }
    };
    let drag = CaseGestureDraft {
        item_id: item_id.to_owned(),
        motion,
        before,
        start_point,
        has_moved: false,
        instant,
    };
    Some((
        drag,
        if instant {
            instant_prompt
        } else {
            session_prompt
        },
    ))
}

/// Accepted handles with the dragged item (and its linked pair) reposed from
/// the ephemeral draft. A placement session projects all its handles itself.
fn instant_handles(
    ctx: &CaseGestureContext<'_>,
    drag: &CaseGestureDraft,
    blocked: bool,
) -> Vec<ViewerHandle> {
    let projected = ctx
        .placement
        .with_instant(|session| {
            crate::case_handles::project_placement_handles(
                ctx.scene,
                &session.draft,
                &session.evaluations,
                &session.config,
            )
        })
        .unwrap_or_default();
    ctx.handles
        .iter()
        .map(|original| {
            if !drag.moves(handle_item_id(&original.target)) {
                return original.clone();
            }
            let mut next = projected
                .iter()
                .find(|handle| handle.id == original.id)
                .unwrap_or(original)
                .clone();
            next.invalid |= blocked;
            next
        })
        .collect()
}

/// Move: advance the draft, then publish handles and guidance. Proxies and the
/// callout are derived from the draft at render time.
fn handle_move(mut ctx: CaseGestureContext<'_>, point: Option<Vec2>) {
    let Some(point) = point else {
        return;
    };
    let started_ms = boardstudio_web_runtime::perf::now();
    let mut gesture = ctx.gesture.borrow_mut();
    let Some(drag) = gesture.as_mut() else {
        return;
    };
    drag.has_moved = true;
    let moved = drag.apply(ctx.placement, point);
    let message = if drag.instant {
        ctx.preview
            .set(Some(instant_handles(&ctx, drag, moved.is_err())));
        match moved {
            Err(err) => err,
            Ok(()) => {
                let block_reason = ctx
                    .placement
                    .with_target(|s| s.commit_block_reason())
                    .flatten();
                let obstacle = worst_drag_obstacle(ctx.placement, drag);
                instant_move_message(block_reason.as_deref(), obstacle.as_ref(), ctx.live_preview)
            }
        }
    } else {
        match moved {
            Err(err) => err,
            Ok(()) => worst_drag_obstacle(ctx.placement, drag).map_or_else(
                || "Release to update placement draft.".to_owned(),
                |obstacle| format_drag_obstacle(&obstacle, true),
            ),
        }
    };
    drop(gesture);
    ctx.message.set(Some(message));
    let elapsed_ms = (boardstudio_web_runtime::perf::now() - started_ms).max(0.0);
    ctx.placement.record_drag_frame_ms(elapsed_ms);
    ctx.placement.schedule_drag_frame_probe(started_ms);
}

/// End: apply the release pose. An instant drag then commits its draft as one
/// batch; a placement session keeps the edit until Apply.
fn handle_end(mut ctx: CaseGestureContext<'_>, identity_current: bool, point: Option<Vec2>) {
    // Not `retire_drag`: an instant draft is still needed for the commit.
    let drag = ctx.gesture.borrow_mut().take();
    ctx.preview.set(None);
    finish_handle_end(&mut ctx, drag, identity_current, point);
    ctx.placement.set_height_map_drag_paused(false);
}

fn finish_handle_end(
    ctx: &mut CaseGestureContext<'_>,
    drag: Option<CaseGestureDraft>,
    identity_current: bool,
    point: Option<Vec2>,
) {
    let Some(drag) = drag else {
        return;
    };
    let placement = ctx.placement;
    if !identity_current {
        placement.discard_instant(ctx.transient, ctx.bridge);
        ctx.message.set(None);
        return;
    }
    if !drag.instant && !placement.is_active_for(&ctx.scene.scope) {
        ctx.message.set(None);
        return;
    }
    if !drag.moved_to(point) {
        if drag.instant {
            placement.discard_instant(ctx.transient, ctx.bridge);
            ctx.message.set(None);
        } else {
            let selected = match drag.before.first().map(|candidate| &candidate.item) {
                Some(PlacementItem::GasketSupport { .. }) => {
                    "Selected gasket support \u{2014} drag to move or edit cut length."
                }
                Some(PlacementItem::MagneticRail { .. }) => {
                    "Selected magnetic rail \u{2014} drag to move or edit length."
                }
                Some(PlacementItem::Battery { .. }) => "Selected battery \u{2014} drag to move.",
                Some(PlacementItem::Mount { .. }) | None => "Selected mount \u{2014} drag to move.",
            };
            ctx.message.set(Some(selected.to_owned()));
        }
        return;
    }
    let moved = point.map_or(Ok(()), |point| drag.apply(placement, point));
    let message = match moved {
        Err(err) => {
            if drag.instant {
                placement.discard_instant(ctx.transient, ctx.bridge);
            }
            Some(err)
        }
        Ok(()) if !drag.instant => {
            let block_reason = placement.with_target(|s| s.commit_block_reason()).flatten();
            let obstacle = worst_drag_obstacle(placement, &drag);
            Some(deferred_end_message(
                block_reason.as_deref(),
                obstacle.as_ref(),
            ))
        }
        Ok(()) if ctx.editable_settings().is_none() => {
            placement.discard_instant(ctx.transient, ctx.bridge);
            Some("Position could not be submitted.".to_owned())
        }
        Ok(()) => placement
            .commit_instant(ctx.runtime, ctx.transient, ctx.bridge)
            .err(),
    };
    ctx.message.set(message);
}

fn world_xy(point: [f32; 3]) -> Vec2 {
    Vec2 {
        x: f64::from(point[0]),
        y: f64::from(point[1]),
    }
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

/// The highest-priority obstacle across the dragged item and its linked pair:
/// blocking (`!near`) beats warning (`near`), breaking ties by larger `deficit_mm`.
fn worst_drag_obstacle(
    placement: PlacementDraftController,
    drag: &CaseGestureDraft,
) -> Option<PlacementObstacle> {
    let mut best: Option<PlacementObstacle> = None;
    for candidate in &drag.before {
        let Some(eval) = placement.evaluation_for(candidate.item.id()) else {
            continue;
        };
        for obstacle in &eval.obstacles {
            let replaces = best.as_ref().is_none_or(|current| {
                let current_blocking = !current.near;
                let next_blocking = !obstacle.near;
                (!current_blocking && next_blocking)
                    || (next_blocking == current_blocking
                        && obstacle.deficit_mm > current.deficit_mm)
            });
            if replaces {
                best = Some(obstacle.clone());
            }
        }
    }
    best
}

fn instant_move_message(
    block_reason: Option<&str>,
    obstacle: Option<&PlacementObstacle>,
    live_preview: bool,
) -> String {
    if let Some(reason) = block_reason {
        if let Some(obstacle) = obstacle.filter(|o| !o.near) {
            return drag_obstacle_prompt(obstacle, "move to a clear position.");
        }
        return format!("{reason} \u{2014} adjust before releasing.");
    }
    if !live_preview {
        return "Release to place; fit is checked after placement.".to_owned();
    }
    match obstacle {
        Some(obstacle) => drag_obstacle_prompt(obstacle, "release to save position."),
        None => "Release to save position.".to_owned(),
    }
}

fn deferred_end_message(
    block_reason: Option<&str>,
    obstacle: Option<&PlacementObstacle>,
) -> String {
    if let Some(reason) = block_reason {
        if let Some(obstacle) = obstacle.filter(|o| !o.near) {
            return format_drag_obstacle(obstacle, false);
        }
        let mut issue = reason.to_owned();
        if let Some(first) = issue.get_mut(0..1) {
            first.make_ascii_lowercase();
        }
        return format!("Draft updated ({issue}) \u{2014} adjust before applying.");
    }
    match obstacle {
        Some(obstacle) => format_drag_obstacle(obstacle, false),
        None => "Draft position updated \u{2014} Apply to save.".to_owned(),
    }
}

/// Guidance for an obstructed pose while the pointer is still down.
fn drag_obstacle_prompt(obstacle: &PlacementObstacle, release: &str) -> String {
    if obstacle.near {
        return format!(
            "Too close to {} ({:.1} mm clear) \u{2014} {release}",
            obstacle.label, -obstacle.deficit_mm
        );
    }
    let issue = format_obstacle_summary(obstacle);
    format!("{issue} \u{2014} {release}")
}

fn format_drag_obstacle(obstacle: &PlacementObstacle, during_drag: bool) -> String {
    if during_drag {
        return drag_obstacle_prompt(obstacle, "release to update draft.");
    }
    if obstacle.near {
        return format!(
            "Draft updated ({:.1} mm clear of {}) \u{2014} Apply to save.",
            -obstacle.deficit_mm, obstacle.label
        );
    }
    let mut issue = format_obstacle_summary(obstacle);
    if let Some(first) = issue.get_mut(0..1) {
        first.make_ascii_lowercase();
    }
    format!("Draft updated ({issue}) \u{2014} adjust before applying.")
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
            qualitative: false,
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
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        }
    }

    #[test]
    fn battery_rotation_turns_the_cell_without_translating_it() {
        let before = rotate_test_battery();
        let constraints = MountMoveConstraints {
            outer: vec![vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 100.0 },
                Vec2 { x: 0.0, y: 100.0 },
            ]],
            holes: Vec::new(),
        };
        let next = move_battery(
            BatteryDragMode::Rotate {
                start_angle_offset_deg: 0.0,
            },
            Vec2 { x: 50.0, y: 80.0 },
            &before,
            None,
            Some(&constraints),
        )
        .expect("a quarter turn fits the free cell");
        assert_eq!(next.at, before.at, "rotation must not translate the cell");
        assert!((next.angle_deg - 90.0).abs() < 1e-9);
        assert_ne!(next.cable_exit, before.cable_exit);

        // Placement-session drags omit contour clipping so out-of-bounds moves and
        // rotations evaluate live red blockers instead of freezing on the start pose.
        let oob = Vec2 { x: 96.0, y: 95.0 };
        assert!(
            move_battery(
                BatteryDragMode::Move,
                oob,
                &before,
                None,
                Some(&constraints)
            )
            .is_err()
        );
        let moved = move_battery(BatteryDragMode::Move, oob, &before, None, None)
            .expect("placement session allows moving past contour for live red evaluation");
        assert_eq!(moved.at, oob);
        let tight = MountMoveConstraints {
            outer: vec![vec![
                Vec2 { x: 32.0, y: 38.0 },
                Vec2 { x: 70.0, y: 38.0 },
                Vec2 { x: 70.0, y: 62.0 },
                Vec2 { x: 32.0, y: 62.0 },
            ]],
            holes: Vec::new(),
        };
        assert!(
            move_battery(
                BatteryDragMode::Rotate {
                    start_angle_offset_deg: 0.0,
                },
                Vec2 { x: 50.0, y: 80.0 },
                &before,
                None,
                Some(&tight),
            )
            .is_err()
        );
        let rotated = move_battery(
            BatteryDragMode::Rotate {
                start_angle_offset_deg: 0.0,
            },
            Vec2 { x: 50.0, y: 80.0 },
            &before,
            None,
            None,
        )
        .expect("placement session allows rotating past contour for live red evaluation");
        assert!((rotated.angle_deg - 90.0).abs() < 1e-9);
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
                format!("Draft updated ({lower}) \u{2014} adjust before applying."),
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

    #[test]
    fn drag_guidance_prompts_derive_from_commit_eligibility() {
        let red_obs = obstacle(
            PlacementObstacleKind::CaseExterior,
            "case-exterior",
            "case exterior",
        );
        let amber_obs = PlacementObstacle {
            near: true,
            deficit_mm: -0.2,
            ..red_obs.clone()
        };

        // Blocking instant move never offers save even when live preview is off.
        let red_instant = instant_move_message(Some("Outside case exterior"), Some(&red_obs), true);
        assert!(!red_instant.contains("save"), "{red_instant}");
        assert!(
            red_instant.contains("move to a clear position"),
            "{red_instant}"
        );

        let blocked_off =
            instant_move_message(Some("Outside case exterior"), Some(&red_obs), false);
        assert!(!blocked_off.contains("Release to place"), "{blocked_off}");
        assert!(
            blocked_off.contains("move to a clear position"),
            "{blocked_off}"
        );

        // Amber primary masked by blocking eligibility reason must withhold save.
        let amber_blocked =
            instant_move_message(Some("Partner half · battery"), Some(&amber_obs), true);
        assert!(!amber_blocked.contains("save"), "{amber_blocked}");
        assert!(
            amber_blocked.contains("adjust before releasing"),
            "{amber_blocked}"
        );

        // Incomplete/stale block with no item obstacle must withhold save.
        let incomplete_instant = instant_move_message(Some("Checking fit"), None, true);
        assert!(!incomplete_instant.contains("save"), "{incomplete_instant}");
        assert!(
            incomplete_instant.contains("adjust before releasing"),
            "{incomplete_instant}"
        );

        // Amber-only when eligible permits release to save; clear live-preview-off permits place.
        let amber_eligible = instant_move_message(None, Some(&amber_obs), true);
        assert!(
            amber_eligible.contains("release to save"),
            "{amber_eligible}"
        );
        let clear_off = instant_move_message(None, None, false);
        assert!(clear_off.contains("Release to place"), "{clear_off}");
        assert_eq!(
            instant_move_message(None, None, true),
            "Release to save position."
        );

        // Deferred end guidance mirrors eligibility across blocked/amber/incomplete/clear.
        let red_deferred = deferred_end_message(Some("Outside case exterior"), Some(&red_obs));
        assert!(
            red_deferred.contains("adjust before applying"),
            "{red_deferred}"
        );
        assert!(!red_deferred.contains("Apply to save"), "{red_deferred}");

        let amber_deferred_blocked =
            deferred_end_message(Some("Battery fit is incomplete"), Some(&amber_obs));
        assert!(
            !amber_deferred_blocked.contains("Apply to save"),
            "{amber_deferred_blocked}"
        );
        assert!(
            amber_deferred_blocked.contains("adjust before applying"),
            "{amber_deferred_blocked}"
        );

        let clear_deferred = deferred_end_message(None, None);
        assert!(clear_deferred.contains("Apply to save"), "{clear_deferred}");
    }
}
