//! Case handle-drag state machine. Every handle edits a `PlacementDraft`
//! through [`PlacementDraftController`]:
//! - in placement mode the drag stages into the open session and waits for Apply;
//! - otherwise it opens an ephemeral draft that commits one batch on release
//!   and is discarded, with zero revisions, on cancel.
//!
//! Move never starts a CAD job and never clones the document.

use super::placement_draft::PlacementDraftController;
use super::selection::CaseSelection;
use crate::case_gesture_math::{
    MountMoveConstraints, move_battery_with_plane, move_case_mount, rotate_battery_with_plane,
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
    /// The cell and its cable exit move together, within the bottom case.
    Battery {
        mode: BatteryDragMode,
        before: MechanicalBattery,
        sloped: Option<SlopedUnderside>,
        constraints: MountMoveConstraints,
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
                let next = move_battery(*mode, point, before, sloped.as_ref(), constraints)?;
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
}

fn move_battery(
    mode: BatteryDragMode,
    point: Vec2,
    before: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    constraints: &MountMoveConstraints,
) -> Result<MechanicalBattery, String> {
    match mode {
        BatteryDragMode::Move => move_battery_with_plane(point, before, sloped, constraints)
            .ok_or_else(|| "Battery placement blocked by the case edge or openings.".to_owned()),
        BatteryDragMode::Rotate {
            start_angle_offset_deg,
        } => rotate_battery_with_plane(point, start_angle_offset_deg, before, sloped, constraints)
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
    pub(super) selection: CaseSelection,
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
                    constraints: battery_constraints(ctx.scene)?,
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
            Ok(()) if !ctx.live_preview => {
                "Release to place; fit is checked after placement.".to_owned()
            }
            Ok(()) => {
                let block_reason = ctx
                    .placement
                    .with_target(|s| s.commit_block_reason())
                    .flatten();
                first_obstacle(ctx.placement, drag).map_or_else(
                    || match block_reason {
                        Some(reason) => format!("{reason} \u{2014} waiting to validate."),
                        None => "Release to save position.".to_owned(),
                    },
                    |obstacle| {
                        let release = if obstacle.near {
                            "release to save position."
                        } else {
                            "move to a clear position."
                        };
                        drag_obstacle_prompt(&obstacle, release)
                    },
                )
            }
        }
    } else {
        match moved {
            Err(err) => err,
            Ok(()) => first_obstacle(ctx.placement, drag).map_or_else(
                || "Release to update placement draft.".to_owned(),
                |obstacle| format_drag_obstacle(&obstacle, true),
            ),
        }
    };
    drop(gesture);
    ctx.message.set(Some(message));
}

/// End: apply the release pose. An instant drag then commits its draft as one
/// batch; a placement session keeps the edit until Apply.
fn handle_end(mut ctx: CaseGestureContext<'_>, identity_current: bool, point: Option<Vec2>) {
    // Not `retire_drag`: an instant draft is still needed for the commit.
    let drag = ctx.gesture.borrow_mut().take();
    ctx.preview.set(None);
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
        Ok(()) if !drag.instant => Some(first_obstacle(placement, &drag).map_or_else(
            || "Draft position updated \u{2014} Apply to save.".to_owned(),
            |obstacle| format_drag_obstacle(&obstacle, false),
        )),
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

/// The dragged item's first obstacle, else its linked pair's.
fn first_obstacle(
    placement: PlacementDraftController,
    drag: &CaseGestureDraft,
) -> Option<PlacementObstacle> {
    drag.before.iter().find_map(|candidate| {
        placement
            .evaluation_for(candidate.item.id())
            .and_then(|eval| eval.obstacles.first().cloned())
    })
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
            preset: None,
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
            &constraints,
        )
        .expect("a quarter turn fits the free cell");
        assert_eq!(next.at, before.at, "rotation must not translate the cell");
        assert!((next.angle_deg - 90.0).abs() < 1e-9);
        assert_ne!(next.cable_exit, before.cable_exit);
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
        let red_instant = drag_obstacle_prompt(&red_obs, "move to a clear position.");
        assert!(!red_instant.contains("save"), "{red_instant}");
        assert!(
            red_instant.contains("move to a clear position"),
            "{red_instant}"
        );

        let amber_obs = PlacementObstacle {
            near: true,
            deficit_mm: -0.2,
            ..red_obs.clone()
        };
        let amber_instant = drag_obstacle_prompt(&amber_obs, "release to save position.");
        assert!(amber_instant.contains("release to save"), "{amber_instant}");

        let red_deferred = format_drag_obstacle(&red_obs, false);
        assert!(
            red_deferred.contains("adjust before applying"),
            "{red_deferred}"
        );
        assert!(!red_deferred.contains("Apply"), "{red_deferred}");
    }
}
