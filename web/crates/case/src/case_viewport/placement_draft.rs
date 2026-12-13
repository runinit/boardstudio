//! Scoped hardware-placement draft controller (Wave UI-4b / Lane D1b).
//!
//! Owns the Dioxus reactive signals and thin mutation adapters around
//! [`PlacementDraftSession`] in [`super::placement_session`]:
//! - Session-only pins (never persisted into `ProjectDoc`).
//! - Accepted revision & construction-fingerprint invalidation (marks stale on
//!   external Undo or construction change and refuses silent Apply).
//! - Live 2D drag, `0.1 mm` / `1.0 mm` keyboard nudging, numeric coordinate
//!   editing, pin/unpin, and `PlacementDraft::regenerate_unpinned`.
//! - Single-commit / single-Undo Apply via `EditOperation::ApplyMechanicalEdits`.
//! - [`DraftCommitMode::InstantOnRelease`]: one handle drag outside placement
//!   mode edits a second, ephemeral draft and commits it on pointer release.
//! - `TransientViewSnapshot` camera + transient visibility capture & restore.

#[allow(unused_imports)]
pub(crate) use super::placement_session::{
    ConstructionFingerprint, DraftCommitMode, PLACEMENT_COARSE_NUDGE_MM, PLACEMENT_FINE_NUDGE_MM,
    PlacementApplyOutcome, PlacementDraftSession,
};
use super::placement_session::{commit_session, evaluate_freshness, open_session};
use crate::case_gesture_math::validate_gasket_support_length;
use crate::mechanical_settings::MountCollection as Collection;
use crate::placement_types::{PlacementDiffSummary, PlacementStaleReason};
use crate::runtime::Runtime;
use crate::shared_viewer::{TransientView, TransientViewSnapshot, Viewport3dControlBridge};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementCandidate, PlacementEvaluation, PlacementItem,
};
use boardstudio_model::model::{MechanicalBattery, PartDefinition, Vec2};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Default, PartialEq)]
struct PlacementErrors {
    general: Option<String>,
    item: Option<(String, String)>,
}

/// Single-owner Dioxus controller for Case hardware placement drafts.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PlacementDraftController {
    session: Signal<Option<PlacementDraftSession>>,
    /// The handle drag in flight outside placement mode. Kept apart from
    /// `session` so placement-mode readers never see it.
    instant: Signal<Option<PlacementDraftSession>>,
    errors: Signal<PlacementErrors>,
    mounting_hole: Signal<Option<Rc<PartDefinition>>>,
}

pub(crate) fn use_placement_draft_controller() -> PlacementDraftController {
    let session = use_signal(|| None::<PlacementDraftSession>);
    let instant = use_signal(|| None::<PlacementDraftSession>);
    let errors = use_signal(PlacementErrors::default);
    let mounting_hole = use_signal(|| None::<Rc<PartDefinition>>);
    PlacementDraftController {
        session,
        instant,
        errors,
        mounting_hole,
    }
}

impl PlacementDraftController {
    #[must_use]
    pub(crate) fn is_active(&self) -> bool {
        self.session.read().is_some()
    }

    #[must_use]
    pub(crate) fn is_active_for(&self, scope: &Scope) -> bool {
        self.session
            .read()
            .as_ref()
            .is_some_and(|session| session.scope == *scope)
    }

    #[cfg(test)]
    pub(crate) fn is_stale(&self) -> bool {
        self.with_session(|session| session.stale.is_some())
            .unwrap_or(false)
    }

    #[cfg(test)]
    pub(crate) fn candidates(&self) -> Vec<PlacementCandidate> {
        self.with_session(|session| session.draft.candidates.clone())
            .unwrap_or_default()
    }

    #[must_use]
    pub(crate) fn error(&self) -> Option<String> {
        self.errors.read().general.clone()
    }

    fn item_error(&self, item_id: &str) -> Option<String> {
        self.errors
            .read()
            .item
            .as_ref()
            .filter(|(id, _)| id == item_id)
            .map(|(_, message)| message.clone())
    }

    #[must_use]
    pub(crate) fn gasket_length_error(&self, item_id: &str) -> Option<String> {
        self.item_error(item_id)
    }

    #[must_use]
    pub(crate) fn rail_length_error(&self, item_id: &str) -> Option<String> {
        self.item_error(item_id)
    }

    pub(crate) fn set_error(mut self, message: impl Into<String>) {
        self.errors.write().general = Some(message.into());
    }

    pub(crate) fn clear_error(mut self) {
        self.errors.set(PlacementErrors::default());
    }

    fn store_error(mut self, message: String, item_id: Option<&str>) -> String {
        self.errors.set(PlacementErrors {
            general: Some(message.clone()),
            item: item_id.map(|id| (id.to_owned(), message.clone())),
        });
        message
    }

    fn finish_mutation(
        self,
        result: Result<(), String>,
        item_id: Option<&str>,
    ) -> Result<(), String> {
        match result {
            Ok(()) => {
                self.clear_error();
                Ok(())
            }
            Err(msg) => Err(self.store_error(msg, item_id)),
        }
    }

    fn mutate_slot(
        self,
        mut slot: Signal<Option<PlacementDraftSession>>,
        item_id: Option<&str>,
        f: impl FnOnce(&mut PlacementDraftSession) -> Result<(), String>,
    ) -> Result<(), String> {
        let result = {
            let mut guard = slot.write();
            match guard.as_mut() {
                Some(session) => f(session),
                None => Err("No active hardware placement session.".to_owned()),
            }
        };
        self.finish_mutation(result, item_id)
    }

    fn mutate_session(
        self,
        item_id: Option<&str>,
        f: impl FnOnce(&mut PlacementDraftSession) -> Result<(), String>,
    ) -> Result<(), String> {
        self.mutate_slot(self.session, item_id, f)
    }

    fn mutate_target(
        self,
        item_id: Option<&str>,
        f: impl FnOnce(&mut PlacementDraftSession) -> Result<(), String>,
    ) -> Result<(), String> {
        self.mutate_slot(self.target(), item_id, f)
    }

    pub(crate) fn set_mounting_hole(mut self, hole: Option<Rc<PartDefinition>>) {
        self.mounting_hole.set(hole);
    }

    #[cfg(test)]
    pub(crate) fn selected_id(&self) -> Option<String> {
        self.session
            .read()
            .as_ref()
            .and_then(|session| session.selected_id.clone())
    }

    pub(crate) fn select_item(mut self, id: Option<String>) {
        let changed = {
            let mut guard = self.session.write();
            let Some(session) = guard.as_mut() else {
                return;
            };
            let next = id.filter(|target| session.draft.get(target).is_some());
            let changed = session.selected_id != next;
            session.selected_id = next;
            changed
        };
        if changed {
            self.clear_error();
        }
    }

    /// The draft that pointer edits land in: the instant drag while one is in
    /// flight, else the placement session.
    fn target(&self) -> Signal<Option<PlacementDraftSession>> {
        if self.instant.peek().is_some() {
            self.instant
        } else {
            self.session
        }
    }

    #[must_use]
    pub(crate) fn candidate(&self, id: &str) -> Option<PlacementCandidate> {
        self.target()
            .read()
            .as_ref()
            .and_then(|session| session.draft.get(id).cloned())
    }

    #[must_use]
    pub(crate) fn evaluation_for(&self, id: &str) -> Option<PlacementEvaluation> {
        self.target()
            .read()
            .as_ref()
            .and_then(|session| session.evaluation_for(id).cloned())
    }

    pub(crate) fn with_session<R>(&self, f: impl FnOnce(&PlacementDraftSession) -> R) -> Option<R> {
        let guard = self.session.read();
        guard.as_ref().map(f)
    }

    /// The handle drag in flight outside placement mode, if any.
    pub(crate) fn with_instant<R>(&self, f: impl FnOnce(&PlacementDraftSession) -> R) -> Option<R> {
        let guard = self.instant.read();
        guard.as_ref().map(f)
    }

    /// The draft pointer edits land in (see [`Self::target`]).
    pub(crate) fn with_target<R>(&self, f: impl FnOnce(&PlacementDraftSession) -> R) -> Option<R> {
        self.target().read().as_ref().map(f)
    }

    /// Open the ephemeral draft behind one handle drag of `item_id`. Refused
    /// while a placement session is open or when the accepted design has no
    /// such item.
    pub(crate) fn begin_instant(
        mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        item_id: &str,
    ) -> Result<(), String> {
        if self.session.peek().is_some() {
            return Err("A placement session is already open.".to_owned());
        }
        let mut session = open_session(
            DraftCommitMode::InstantOnRelease,
            vec![item_id.to_owned()],
            accepted,
            scope,
            0,
            None,
        )?;
        let Some(candidate) = session.draft.get(item_id) else {
            return Err("The selected hardware item is no longer available.".to_owned());
        };
        if let PlacementItem::GasketSupport { support } = &candidate.item
            && !support.unlinked
            && let Some(pair_id) = support.pair_id.clone()
        {
            session.add_focus(pair_id);
        }
        self.clear_error();
        self.instant.set(Some(session));
        Ok(())
    }

    /// Drop the instant drag without touching the document.
    pub(crate) fn discard_instant(mut self) {
        if self.instant.peek().is_some() {
            self.instant.set(None);
        }
    }

    /// Commit the instant drag as one `ApplyMechanicalEdits` batch and close
    /// it. A drag that ends where it started commits nothing.
    pub(crate) fn commit_instant(
        mut self,
        runtime: &Rc<Runtime>,
    ) -> Result<PlacementApplyOutcome, String> {
        let Some(session) = self.instant.write().take() else {
            return Ok(PlacementApplyOutcome::Unchanged);
        };
        // Pins alone are no edit: a drag that returns to its start commits nothing.
        if !PlacementDiffSummary::between(&session.base_draft, &session.draft).has_changes() {
            return Ok(PlacementApplyOutcome::Unchanged);
        }
        let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
            return Err("No accepted project snapshot is open.".to_owned());
        };
        if let Some(reason) = evaluate_freshness(&session, &accepted, &session.scope) {
            return Err(reason.message);
        }
        commit_session(runtime, &session, self.mounting_hole.peek().as_deref())
    }

    /// Stage a battery pose in the draft (pinning it) and re-evaluate.
    pub(crate) fn set_battery(self, battery: MechanicalBattery) -> Result<(), String> {
        self.mutate_target(None, |session| session.set_battery(battery))
    }

    /// Enter placement mode from the runtime's current accepted snapshot, capturing
    /// transient visibility + camera pose first and enabling translucent two-half preview.
    pub(crate) fn enter(
        self,
        runtime: &Runtime,
        scope: &Scope,
        edit_group: usize,
        mut transient: Option<Signal<TransientView>>,
        bridge: Option<&Viewport3dControlBridge>,
        captured_snapshot: Option<TransientViewSnapshot>,
    ) -> Result<(), String> {
        self.clear_error();
        let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
            return Err(self.store_error("No accepted project snapshot is open.".to_owned(), None));
        };
        let view_snapshot = captured_snapshot.or_else(|| {
            transient.as_ref().map(|sig| {
                let current = *sig.read();
                match bridge {
                    Some(bridge) => current.capture_session(bridge),
                    None => TransientViewSnapshot {
                        transient: current,
                        camera_pose: None,
                    },
                }
            })
        });
        let result = self.enter_from_snapshot(&accepted, scope, edit_group, view_snapshot);
        if result.is_ok()
            && let Some(sig) = transient.as_mut()
        {
            let show_both_halves = self
                .session
                .read()
                .as_ref()
                .is_some_and(PlacementDraftSession::has_companion_half);
            let next = sig.read().with_translucent_placement(show_both_halves);
            sig.set(next);
        }
        result
    }

    /// Pure/test-friendly entry from a known `AcceptedSnapshot`.
    pub(crate) fn enter_from_snapshot(
        mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        edit_group: usize,
        view_snapshot: Option<TransientViewSnapshot>,
    ) -> Result<(), String> {
        let session = match open_session(
            DraftCommitMode::SessionDeferred,
            Vec::new(),
            accepted,
            scope,
            edit_group,
            view_snapshot,
        ) {
            Ok(session) => session,
            Err(err) => return Err(self.store_error(err, None)),
        };
        self.discard_instant();
        self.session.set(Some(session));
        self.clear_error();
        Ok(())
    }

    /// Exit placement mode without committing, restoring camera + transient visibility.
    pub(crate) fn cancel(
        mut self,
        mut transient: Option<Signal<TransientView>>,
        bridge: Option<&Viewport3dControlBridge>,
        mut edit_mode: Option<Signal<Option<usize>>>,
    ) {
        let snapshot = self
            .session
            .write()
            .take()
            .and_then(|session| session.view_snapshot);
        restore_view_and_mode(snapshot, transient.as_mut(), bridge, edit_mode.as_mut());
        self.clear_error();
    }

    /// Clear an out-of-scope or un-restored session without restoring view on the wrong scope.
    pub(crate) fn clear_silent(mut self) {
        self.session.set(None);
        self.instant.set(None);
        self.clear_error();
    }

    /// Check the active session against `accepted` and `scope`. Marks stale on
    /// external revision change (including Undo) or construction change.
    pub(crate) fn check_freshness(
        mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Option<PlacementStaleReason> {
        let mut guard = self.session.write();
        let session = guard.as_mut()?;
        let reason = evaluate_freshness(session, accepted, scope);
        session.stale = reason.clone();
        reason
    }

    /// Resize one gasket support to a discrete cut length (min 20 mm, 10 mm step),
    /// mirroring its linked pair when linked, and pin it in the draft.
    pub(crate) fn set_gasket_support_length(
        self,
        item_id: &str,
        length_mm: f64,
    ) -> Result<(), String> {
        let valid_len = match validate_gasket_support_length(length_mm) {
            Ok(len) => len,
            Err(msg) => return self.finish_mutation(Err(msg), Some(item_id)),
        };
        self.mutate_session(Some(item_id), |session| {
            session.set_gasket_support_length(item_id, valid_len)
        })
    }

    /// Unlink a gasket support from its mirrored pair inside the active draft.
    pub(crate) fn unlink_gasket_support(self, item_id: &str) -> Result<(), String> {
        self.mutate_session(None, |session| session.unlink_gasket_support(item_id))
    }

    /// Adjust one magnetic rail's length (clamped to its straight run) and pin it.
    pub(crate) fn set_rail_length(self, item_id: &str, length_mm: f64) -> Result<(), String> {
        if !length_mm.is_finite() || length_mm <= 0.0 {
            return self.finish_mutation(
                Err("Rail length must be a positive finite number.".to_owned()),
                Some(item_id),
            );
        }
        self.mutate_session(Some(item_id), |session| {
            session.set_rail_length(item_id, length_mm)
        })
    }

    /// Expand one magnetic rail to fill the clear span along its straight run.
    pub(crate) fn fill_rail_run(self, item_id: &str) -> Result<(), String> {
        self.mutate_session(Some(item_id), |session| session.fill_rail_run(item_id))
    }

    /// Remove a magnetic rail from the draft (recording a suppressed anchor so Apply keeps it removed).
    pub(crate) fn remove_rail(self, item_id: &str) -> Result<(), String> {
        self.mutate_session(None, |session| session.remove_rail(item_id))
    }

    /// Valid `(min_mm, max_mm, current_mm)` rail length bounds on its straight run.
    pub(crate) fn rail_length_bounds(&self, item_id: &str) -> Option<(f64, f64, f64)> {
        self.with_session(|session| session.rail_length_bounds(item_id))
            .flatten()
    }

    pub(crate) fn toggle_pin(mut self, id: &str) -> bool {
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            return false;
        };
        let Some(currently_pinned) = session.draft.get(id).map(|candidate| candidate.pinned) else {
            return false;
        };
        session.draft.set_pinned(id, !currently_pinned)
    }

    /// Move a specific mount (disambiguated by collection + id) in the draft and re-evaluate.
    pub(crate) fn set_mount_position(
        self,
        id: &str,
        collection: Collection,
        point: Vec2,
    ) -> Result<(), String> {
        if !point.is_finite() {
            return self.finish_mutation(Err("Mount position must be finite.".to_owned()), None);
        }
        self.mutate_target(None, |session| {
            session.set_mount_position(id, collection, point)
        })
    }

    /// Move an item in the draft (pinning it) and re-evaluate synchronously.
    /// Gasket supports project onto their resolved `gasket_tracks` and mirror linked pairs.
    pub(crate) fn set_item_position(self, id: &str, point: Vec2) -> Result<(), String> {
        if !point.is_finite() {
            return self.finish_mutation(Err("Position must be finite.".to_owned()), None);
        }
        self.mutate_target(None, |session| session.set_item_position(id, point))
    }

    /// Restore a pre-drag candidate (item pose + pin bit) without closing the session.
    pub(crate) fn restore_candidate(mut self, candidate: PlacementCandidate) -> bool {
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            return false;
        };
        let Some(slot) = session
            .draft
            .candidates
            .iter_mut()
            .find(|existing| existing.item.id() == candidate.item.id())
        else {
            return false;
        };
        *slot = candidate;
        session.re_evaluate();
        true
    }

    /// Nudge the currently selected placement item by `(dx_mm, dy_mm)` and re-evaluate.
    /// Magnetic rails nudge along their perimeter track tangent.
    pub(crate) fn nudge_selected(self, dx_mm: f64, dy_mm: f64) -> Result<(), String> {
        self.mutate_session(None, |session| session.nudge_selected(dx_mm, dy_mm))
    }

    /// Handle keyboard nudging (`0.1 mm` Arrow, `1.0 mm` Shift+Arrow) and `Escape`.
    pub(crate) fn handle_keydown(
        self,
        key: &str,
        shift: bool,
        transient: Option<Signal<TransientView>>,
        bridge: Option<&Viewport3dControlBridge>,
        edit_mode: Option<Signal<Option<usize>>>,
    ) -> bool {
        if !self.is_active() {
            return false;
        }
        let step = if shift {
            PLACEMENT_COARSE_NUDGE_MM
        } else {
            PLACEMENT_FINE_NUDGE_MM
        };
        match key {
            "Escape" => {
                self.cancel(transient, bridge, edit_mode);
                true
            }
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" => {
                let _ = match key {
                    "ArrowLeft" => self.nudge_selected(-step, 0.0),
                    "ArrowRight" => self.nudge_selected(step, 0.0),
                    "ArrowUp" => self.nudge_selected(0.0, step),
                    _ => self.nudge_selected(0.0, -step),
                };
                true
            }
            _ => false,
        }
    }

    /// Regenerate all unpinned items around pinned ones, resolving fresh suggestions
    /// from Core against `accepted` and clearing stale flags if base updated.
    pub(crate) fn regenerate_unpinned(
        self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        self.mutate_session(None, |session| session.regenerate_unpinned(accepted, scope))
    }

    /// Lower the entire draft diff into one atomic `EditOperation::ApplyMechanicalEdits`
    /// commit (single revision / single Undo) and restore camera + transient visibility.
    pub(crate) fn apply(
        mut self,
        runtime: &Rc<Runtime>,
        mut transient: Option<Signal<TransientView>>,
        bridge: Option<&Viewport3dControlBridge>,
        mut edit_mode: Option<Signal<Option<usize>>>,
    ) -> Result<PlacementApplyOutcome, String> {
        self.clear_error();
        let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
            return Err(self.store_error("No accepted project snapshot is open.".to_owned(), None));
        };
        let session_result: Result<PlacementDraftSession, String> = {
            let mut guard = self.session.write();
            match guard.as_mut() {
                None => Err("No active hardware placement session.".to_owned()),
                Some(session) => {
                    let live_scope = session.scope.clone();
                    if let Some(reason) = evaluate_freshness(session, &accepted, &live_scope) {
                        session.stale = Some(reason.clone());
                        Err(reason.message)
                    } else {
                        Ok(session.clone())
                    }
                }
            }
        };
        let session = match session_result {
            Ok(session) => session,
            Err(err) => return Err(self.store_error(err, None)),
        };
        let hole = self.mounting_hole.read().clone();
        match commit_session(runtime, &session, hole.as_deref()) {
            Ok(outcome) => {
                self.session.set(None);
                restore_view_and_mode(
                    session.view_snapshot,
                    transient.as_mut(),
                    bridge,
                    edit_mode.as_mut(),
                );
                Ok(outcome)
            }
            Err(err) => Err(self.store_error(err, None)),
        }
    }
}

fn restore_view_and_mode(
    view_snapshot: Option<TransientViewSnapshot>,
    transient: Option<&mut Signal<TransientView>>,
    bridge: Option<&Viewport3dControlBridge>,
    edit_mode: Option<&mut Signal<Option<usize>>>,
) {
    if let Some(transient_sig) = transient {
        let mut next = *transient_sig.read();
        if let Some(snapshot) = view_snapshot {
            match bridge {
                Some(bridge) => {
                    let _ = snapshot.restore_with(&mut next, bridge);
                }
                None => next.apply_snapshot(snapshot.transient),
            }
        } else {
            next.translucent_assembly = false;
            next.show_companion_half = false;
            next.force_show_hardware = false;
        }
        transient_sig.set(next);
    }
    if let Some(edit_sig) = edit_mode
        && matches!(*edit_sig.read(), Some(0 | 1))
    {
        edit_sig.set(None);
    }
}

#[cfg(test)]
#[path = "placement_draft_tests.rs"]
mod tests;
