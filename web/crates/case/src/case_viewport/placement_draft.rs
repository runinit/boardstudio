//! Scoped hardware-placement draft controller (Wave UI-4b / Lane D1b).
//!
//! Owns one transient editing session for Case screw mounts and gasket supports:
//! - Session-only pins (never persisted into `ProjectDoc`).
//! - Accepted revision & construction-fingerprint invalidation (marks stale on
//!   external Undo or construction change and refuses silent Apply).
//! - Live 2D drag, `0.1 mm` / `1.0 mm` keyboard nudging, numeric coordinate
//!   editing, pin/unpin, and `PlacementDraft::regenerate_unpinned`.
//! - Single-commit / single-Undo Apply via `EditOperation::ApplyMechanicalEdits`.
//! - [`DraftCommitMode::InstantOnRelease`]: one handle drag outside placement
//!   mode edits a second, ephemeral draft and commits it on pointer release.
//! - `TransientViewSnapshot` camera + transient visibility capture & restore.

use crate::case_gesture_math::{
    move_gasket_support, move_magnetic_rail, rail_length_bounds, resize_gasket_support,
    resize_magnetic_rail, supports_equal_positions, validate_gasket_support_length,
};
use crate::mechanical_settings::MountCollection as Collection;
use crate::placement_types::{PlacementDiffSummary, PlacementStaleReason};
use crate::runtime::Runtime;
use crate::shared_viewer::{TransientView, TransientViewSnapshot, Viewport3dControlBridge};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::change::MechanicalTarget;
use boardstudio_core_mechanical::mechanical::edit::{MechanicalEditDisposition, preview_edits};
use boardstudio_core_mechanical::mechanical::gasket::{
    current_straight_rail_run, straight_rail_runs,
};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    MirrorPartner, PlacementCandidate, PlacementDraft, PlacementEvaluation, PlacementEvaluator,
    PlacementItem, PlacementObstacleKind,
};
use boardstudio_core_mechanical::mechanical::resolve;
use boardstudio_model::model::{
    BoardContours, CaseClosureSpec, ClosureMount, Contour, EditOperation, EnclosureArchitecture,
    ExteriorProfileSpec, MagneticRailAnchor, MechanicalAssembly, MechanicalBattery,
    MechanicalConfiguration, MechanicalGasketSupport, MechanicalGasketTrack, ModularAttachments,
    PartDefinition, PlateMethod, ProjectDoc, Vec2,
};
use boardstudio_web_runtime::captured_case::{
    captured_case_inputs_cached, effective_inputs_cached, live_clearance_snapshot_cached,
    resolved_mechanical_cached,
};
use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;
use dioxus::prelude::*;
use serde::Serialize;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Coarse nudge step (`Shift + Arrow`) in millimetres.
pub(crate) const PLACEMENT_COARSE_NUDGE_MM: f64 = 1.0;
/// Fine nudge step (`Arrow`) in millimetres.
pub(crate) const PLACEMENT_FINE_NUDGE_MM: f64 = 0.1;

/// Structural fingerprint of the active scope's case construction so external
/// construction changes invalidate the active draft. The stored
/// [`EnclosureArchitecture`] is the single authority (ADR-0043): tray profile,
/// rim height, rigid flags, gasket specs and closure live inside it, so they
/// are fingerprinted through it rather than as separate fields. (Wave 2D slims
/// this struct further.)
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ConstructionFingerprint {
    board_id: String,
    method: PlateMethod,
    architecture: EnclosureArchitecture,
    magnetic_rails: Option<Vec<MagneticRailAnchor>>,
    pinned_closure_mount_ids: Option<Vec<String>>,
    attachments: ModularAttachments,
    exterior_profile: ExteriorProfileSpec,
    plate_thickness: f64,
    plate_foam_thickness: f64,
    pcb_thickness: f64,
    bottom_foam_thickness: f64,
    bottom_thickness: f64,
    plate_to_pcb: f64,
    wall_thickness: f64,
    clearance: f64,
}

impl ConstructionFingerprint {
    pub(crate) fn from_configuration(config: &MechanicalConfiguration) -> Self {
        Self {
            board_id: config.board_id.clone(),
            method: config.method.clone(),
            architecture: config.architecture.clone(),
            magnetic_rails: config.magnetic_rails.clone(),
            pinned_closure_mount_ids: config.pinned_closure_mount_ids.clone(),
            attachments: config.attachments.clone(),
            exterior_profile: config.exterior_profile.clone(),
            plate_thickness: config.plate_thickness,
            plate_foam_thickness: config.plate_foam_thickness,
            pcb_thickness: config.pcb_thickness,
            bottom_foam_thickness: config.bottom_foam_thickness,
            bottom_thickness: config.bottom_thickness,
            plate_to_pcb: config.plate_to_pcb,
            wall_thickness: config.wall_thickness,
            clearance: config.clearance,
        }
    }
}

/// Outcome of committing an active placement session.
#[derive(Clone, Debug)]
pub(crate) enum PlacementApplyOutcome {
    Applied,
    Unchanged,
}

/// When a draft's edits reach the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftCommitMode {
    /// Explicit placement mode: edits wait for Apply.
    SessionDeferred,
    /// One handle drag: edits commit when the pointer is released.
    InstantOnRelease,
}

/// Active scoped placement editing state.
#[derive(Clone, Debug)]
pub(crate) struct PlacementDraftSession {
    pub mode: DraftCommitMode,
    /// Items an instant drag evaluates: the dragged one and its linked gasket
    /// pair. A deferred session evaluates the whole draft.
    focus_ids: Vec<String>,
    pub scope: Scope,
    pub base_token: SnapshotToken,
    pub base_revision: u64,
    pub base_construction: ConstructionFingerprint,
    pub target: MechanicalTarget,
    pub owner_id: String,
    pub half_label: String,
    pub base_draft: PlacementDraft,
    pub draft: PlacementDraft,
    pub evaluations: Vec<PlacementEvaluation>,
    pub evaluator: PlacementEvaluator,
    pub tracks: Vec<MechanicalGasketTrack>,
    pub config: MechanicalConfiguration,
    pub part_references: BTreeMap<String, String>,
    pub mirror: Option<MirrorPartner>,
    pub mirror_transform: Option<[f64; 16]>,
    pub companion_identity: Option<HalfSceneIdentity>,
    pub selected_id: Option<String>,
    pub stale: Option<PlacementStaleReason>,
    pub view_snapshot: Option<TransientViewSnapshot>,
    pub entry_edit_group: usize,
}

fn companion_live_snapshot(
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    companion: Option<&HalfSceneIdentity>,
) -> Option<boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot> {
    let companion = companion?;
    let companion_scope = Scope {
        board_id: companion.board_id.clone(),
        instance_id: Some(companion.half_id.clone()),
        ..scope.clone()
    };
    live_clearance_snapshot_cached(accepted, &companion_scope)
        .ok()
        .map(|snap| (*snap).clone())
}

impl PlacementDraftSession {
    #[allow(clippy::too_many_arguments)]
    fn build(
        mode: DraftCommitMode,
        focus_ids: Vec<String>,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        assembly: &MechanicalAssembly,
        config: &MechanicalConfiguration,
        effective_doc: &ProjectDoc,
        snapshot: boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot,
        entry_edit_group: usize,
        view_snapshot: Option<TransientViewSnapshot>,
    ) -> Self {
        // An instant drag shows only the edited half.
        let deferred = mode == DraftCommitMode::SessionDeferred;
        let companion_identity = deferred
            .then(|| HalfSceneIdentity::from_mirror_pair(&accepted.document, scope))
            .flatten();
        let mirror = scope
            .instance_id
            .as_deref()
            .filter(|_| deferred)
            .and_then(|id| MirrorPartner::for_instance(&accepted.document, id));
        let mirror_transform = companion_identity.as_ref().map(|id| id.transform);
        let (target, owner_id) = target_for_scope(scope);
        let half_label = half_label_for_scope(&accepted.document, scope);
        let mirror_snapshot = companion_live_snapshot(accepted, scope, companion_identity.as_ref());
        let evaluator = PlacementEvaluator::from_snapshot(snapshot, effective_doc, config)
            .with_mirror(mirror.clone())
            .with_mirror_snapshot(mirror_snapshot);
        let base_draft = PlacementDraft::from_accepted(config, assembly);
        let draft = base_draft.clone();
        let part_references = effective_doc
            .parts
            .iter()
            .filter(|part| !part.reference.trim().is_empty())
            .map(|part| (part.id.clone(), part.reference.clone()))
            .collect();
        let mut session = Self {
            mode,
            focus_ids,
            scope: scope.clone(),
            base_token: accepted.token,
            base_revision: accepted.document.revision,
            base_construction: ConstructionFingerprint::from_configuration(config),
            target,
            owner_id,
            half_label,
            base_draft,
            draft,
            evaluations: Vec::new(),
            evaluator,
            tracks: assembly.gasket_tracks.clone(),
            config: config.clone(),
            part_references,
            mirror,
            mirror_transform,
            companion_identity,
            selected_id: None,
            stale: None,
            view_snapshot,
            entry_edit_group,
        };
        session.re_evaluate();
        session
    }

    pub(crate) fn re_evaluate(&mut self) {
        self.evaluations = match self.mode {
            DraftCommitMode::SessionDeferred => self.evaluator.evaluate_draft(&self.draft),
            DraftCommitMode::InstantOnRelease => self
                .focus_ids
                .iter()
                .filter_map(|id| self.draft.get(id))
                .map(|candidate| self.evaluator.evaluate_item(&self.draft, &candidate.item))
                .collect(),
        };
    }

    pub(crate) fn has_companion_half(&self) -> bool {
        self.companion_identity.is_some()
    }

    pub(crate) fn evaluation_for(&self, id: &str) -> Option<&PlacementEvaluation> {
        self.evaluations.iter().find(|eval| eval.item_id == id)
    }
}

/// Single-owner Dioxus controller for Case hardware placement drafts.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PlacementDraftController {
    session: Signal<Option<PlacementDraftSession>>,
    /// The handle drag in flight outside placement mode. Kept apart from
    /// `session` so placement-mode readers never see it.
    instant: Signal<Option<PlacementDraftSession>>,
    last_error: Signal<Option<String>>,
    length_error: Signal<Option<(String, String)>>,
    rail_length_error: Signal<Option<(String, String)>>,
    mounting_hole: Signal<Option<Rc<PartDefinition>>>,
}

pub(crate) fn use_placement_draft_controller() -> PlacementDraftController {
    let session = use_signal(|| None::<PlacementDraftSession>);
    let instant = use_signal(|| None::<PlacementDraftSession>);
    let last_error = use_signal(|| None::<String>);
    let length_error = use_signal(|| None::<(String, String)>);
    let rail_length_error = use_signal(|| None::<(String, String)>);
    let mounting_hole = use_signal(|| None::<Rc<PartDefinition>>);
    PlacementDraftController {
        session,
        instant,
        last_error,
        length_error,
        rail_length_error,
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
        self.last_error.read().clone()
    }

    #[must_use]
    pub(crate) fn gasket_length_error(&self, item_id: &str) -> Option<String> {
        self.length_error
            .read()
            .as_ref()
            .filter(|(id, _)| id == item_id)
            .map(|(_, message)| message.clone())
    }

    #[must_use]
    pub(crate) fn rail_length_error(&self, item_id: &str) -> Option<String> {
        self.rail_length_error
            .read()
            .as_ref()
            .filter(|(id, _)| id == item_id)
            .map(|(_, message)| message.clone())
    }

    pub(crate) fn set_error(mut self, message: impl Into<String>) {
        self.last_error.set(Some(message.into()));
    }

    pub(crate) fn clear_error(mut self) {
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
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
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            return;
        };
        let next = id.filter(|target| session.draft.get(target).is_some());
        if session.selected_id != next {
            self.length_error.set(None);
            self.rail_length_error.set(None);
            self.last_error.set(None);
        }
        session.selected_id = next;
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
            session.focus_ids.push(pair_id);
            session.re_evaluate();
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
    pub(crate) fn set_battery(mut self, battery: MechanicalBattery) -> Result<(), String> {
        let mut slot = self.target();
        let mut guard = slot.write();
        let Some(session) = guard.as_mut() else {
            return Err("No active hardware placement session.".to_owned());
        };
        if session.draft.battery().is_none() {
            return Err("The battery is no longer part of this case.".to_owned());
        }
        session.draft.place(PlacementItem::Battery { battery });
        session.re_evaluate();
        drop(guard);
        self.last_error.set(None);
        Ok(())
    }

    /// Enter placement mode from the runtime's current accepted snapshot, capturing
    /// transient visibility + camera pose first and enabling translucent two-half preview.
    pub(crate) fn enter(
        mut self,
        runtime: &Runtime,
        scope: &Scope,
        edit_group: usize,
        mut transient: Option<Signal<TransientView>>,
        bridge: Option<&Viewport3dControlBridge>,
        captured_snapshot: Option<TransientViewSnapshot>,
    ) -> Result<(), String> {
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
            let msg = "No accepted project snapshot is open.".to_owned();
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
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
        let session = open_session(
            DraftCommitMode::SessionDeferred,
            Vec::new(),
            accepted,
            scope,
            edit_group,
            view_snapshot,
        )
        .map_err(|err| format_and_store_error(&mut self.last_error, err))?;
        self.discard_instant();
        self.session.set(Some(session));
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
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
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
    }

    /// Clear an out-of-scope or un-restored session without restoring view on the wrong scope.
    pub(crate) fn clear_silent(mut self) {
        self.session.set(None);
        self.instant.set(None);
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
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
        mut self,
        item_id: &str,
        length_mm: f64,
    ) -> Result<(), String> {
        let valid_len = match validate_gasket_support_length(length_mm) {
            Ok(len) => len,
            Err(msg) => {
                self.length_error
                    .set(Some((item_id.to_owned(), msg.clone())));
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            }
        };
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            self.length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        if !session
            .draft
            .get(item_id)
            .is_some_and(|c| matches!(c.item, PlacementItem::GasketSupport { .. }))
        {
            let msg = "The selected gasket support is no longer available.".to_owned();
            self.length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let current_supports: Vec<MechanicalGasketSupport> = session
            .draft
            .candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::GasketSupport { support } => Some(support.clone()),
                PlacementItem::Mount { .. }
                | PlacementItem::MagneticRail { .. }
                | PlacementItem::Battery { .. } => None,
            })
            .collect();
        let next_supports = match resize_gasket_support(valid_len, item_id, &current_supports) {
            Ok(supports) => supports,
            Err(msg) => {
                self.length_error
                    .set(Some((item_id.to_owned(), msg.clone())));
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            }
        };
        for next in next_supports {
            let changed = current_supports
                .iter()
                .find(|old| old.id == next.id)
                .is_none_or(|old| (old.length - next.length).abs() > 1e-9);
            if changed || next.id == item_id {
                session
                    .draft
                    .place(PlacementItem::GasketSupport { support: next });
            }
        }
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Unlink a gasket support from its mirrored pair inside the active draft.
    pub(crate) fn unlink_gasket_support(mut self, item_id: &str) -> Result<(), String> {
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let Some(PlacementItem::GasketSupport { support }) =
            session.draft.get(item_id).map(|c| c.item.clone())
        else {
            let msg = "The selected gasket support is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        if support.unlinked {
            let msg = "The selected gasket support is already unlinked.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let mut updated = support.clone();
        updated.unlinked = true;
        session
            .draft
            .place(PlacementItem::GasketSupport { support: updated });
        let siblings: Vec<MechanicalGasketSupport> = session
            .draft
            .candidates
            .iter()
            .filter_map(|c| match &c.item {
                PlacementItem::GasketSupport { support: sibling }
                    if sibling.id != support.id
                        && !sibling.unlinked
                        && (support.pair_id.as_deref() == Some(sibling.id.as_str())
                            || sibling.pair_id.as_deref() == Some(support.id.as_str())) =>
                {
                    let mut next = sibling.clone();
                    next.unlinked = true;
                    Some(next)
                }
                _ => None,
            })
            .collect();
        for sibling in siblings {
            session
                .draft
                .place(PlacementItem::GasketSupport { support: sibling });
        }
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Adjust one magnetic rail's length (clamped to its straight run) and pin it.
    pub(crate) fn set_rail_length(mut self, item_id: &str, length_mm: f64) -> Result<(), String> {
        if !length_mm.is_finite() || length_mm <= 0.0 {
            let msg = "Rail length must be a positive finite number.".to_owned();
            self.rail_length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.rail_length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let Some(PlacementItem::MagneticRail { rail }) =
            session.draft.get(item_id).map(|c| c.item.clone())
        else {
            let msg = "The selected magnetic rail is no longer available.".to_owned();
            drop(guard);
            self.rail_length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let (min_len, min_wall) = magnetic_rail_limits(&session.config);
        let Some(next) = resize_magnetic_rail(&rail, length_mm, &session.tracks, min_len, min_wall)
        else {
            let msg = "No straight perimeter run matches this magnetic rail.".to_owned();
            drop(guard);
            self.rail_length_error
                .set(Some((item_id.to_owned(), msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        session
            .draft
            .place(PlacementItem::MagneticRail { rail: next });
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Expand one magnetic rail to fill the clear span along its straight run.
    pub(crate) fn fill_rail_run(mut self, item_id: &str) -> Result<(), String> {
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let Some(PlacementItem::MagneticRail { rail }) =
            session.draft.get(item_id).map(|c| c.item.clone())
        else {
            let msg = "The selected magnetic rail is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let Some(next) = session.evaluator.fill_rail_run(&session.draft, &rail) else {
            let msg = explain_fill_rail_run_failure(session, &rail);
            let id = rail.id.clone();
            drop(guard);
            self.rail_length_error.set(Some((id, msg.clone())));
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        session
            .draft
            .place(PlacementItem::MagneticRail { rail: next });
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Remove a magnetic rail from the draft (recording a suppressed anchor so Apply keeps it removed).
    pub(crate) fn remove_rail(mut self, item_id: &str) -> Result<(), String> {
        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        if !session
            .draft
            .get(item_id)
            .is_some_and(|c| matches!(c.item, PlacementItem::MagneticRail { .. }))
        {
            let msg = "The selected magnetic rail is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        if !session.draft.remove(item_id) {
            let msg = "Could not remove the selected magnetic rail.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        if session.selected_id.as_deref() == Some(item_id) {
            session.selected_id = None;
        }
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Valid `(min_mm, max_mm, current_mm)` rail length bounds on its straight run.
    pub(crate) fn rail_length_bounds(&self, item_id: &str) -> Option<(f64, f64, f64)> {
        let guard = self.session.read();
        let session = guard.as_ref()?;
        let PlacementItem::MagneticRail { rail } = &session.draft.get(item_id)?.item else {
            return None;
        };
        let (min_len, min_wall) = magnetic_rail_limits(&session.config);
        rail_length_bounds(rail, &session.tracks, min_len, min_wall)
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
        mut self,
        id: &str,
        collection: Collection,
        point: Vec2,
    ) -> Result<(), String> {
        if !point.is_finite() {
            let msg = "Mount position must be finite.".to_owned();
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let mut slot = self.target();
        let mut guard = slot.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        if !session.draft.candidates.iter().any(|candidate| {
            matches!(
                &candidate.item,
                PlacementItem::Mount {
                    mount,
                    collection: c,
                } if mount.id == id && *c == collection
            )
        }) {
            let msg = "The selected mount is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let point = match resolve_mount_target_point(session, id, collection, point) {
            Ok(resolved) => resolved,
            Err(msg) => {
                drop(guard);
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            }
        };
        let Some(slot) = session.draft.candidates.iter_mut().find(|candidate| {
            matches!(
                &candidate.item,
                PlacementItem::Mount {
                    mount,
                    collection: c,
                } if mount.id == id && *c == collection
            )
        }) else {
            let msg = "The selected mount is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        if let PlacementItem::Mount { mount, .. } = &mut slot.item {
            mount.at = point;
            slot.pinned = true;
        }
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
    }

    /// Move an item in the draft (pinning it) and re-evaluate synchronously.
    /// Gasket supports project onto their resolved `gasket_tracks` and mirror linked pairs.
    pub(crate) fn set_item_position(mut self, id: &str, point: Vec2) -> Result<(), String> {
        if !point.is_finite() {
            let msg = "Position must be finite.".to_owned();
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        }
        let mut slot = self.target();
        let mut guard = slot.write();
        let Some(session) = guard.as_mut() else {
            let msg = "No active hardware placement session.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let Some(existing) = session.draft.get(id).map(|c| c.item.clone()) else {
            let msg = "The selected hardware item is no longer available.".to_owned();
            drop(guard);
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        match existing {
            PlacementItem::Mount {
                mut mount,
                collection,
            } => {
                let point = match resolve_mount_target_point(session, &mount.id, collection, point)
                {
                    Ok(resolved) => resolved,
                    Err(msg) => {
                        drop(guard);
                        self.last_error.set(Some(msg.clone()));
                        return Err(msg);
                    }
                };
                mount.at = point;
                session
                    .draft
                    .place(PlacementItem::Mount { mount, collection });
            }
            PlacementItem::GasketSupport { .. } => {
                let current_supports: Vec<MechanicalGasketSupport> = session
                    .draft
                    .candidates
                    .iter()
                    .filter_map(|candidate| match &candidate.item {
                        PlacementItem::GasketSupport { support } => Some(support.clone()),
                        PlacementItem::Mount { .. }
                        | PlacementItem::MagneticRail { .. }
                        | PlacementItem::Battery { .. } => None,
                    })
                    .collect();
                let next_supports =
                    match move_gasket_support(point, id, &current_supports, &session.tracks) {
                        Ok(next) => next,
                        Err(msg) => {
                            drop(guard);
                            self.last_error.set(Some(msg.clone()));
                            return Err(msg);
                        }
                    };
                if supports_equal_positions(&current_supports, &next_supports) {
                    // Still pin the explicitly interacted support even if snapped back to the same spot.
                    if let Some(unchanged) = current_supports.into_iter().find(|s| s.id == id) {
                        session
                            .draft
                            .place(PlacementItem::GasketSupport { support: unchanged });
                    }
                    session.re_evaluate();
                    drop(guard);
                    self.length_error.set(None);
                    self.rail_length_error.set(None);
                    self.last_error.set(None);
                    return Ok(());
                }
                for next in next_supports {
                    let changed = current_supports
                        .iter()
                        .find(|old| old.id == next.id)
                        .is_none_or(|old| (old.anchor - next.anchor).abs() > 1e-7);
                    if changed || next.id == id {
                        session
                            .draft
                            .place(PlacementItem::GasketSupport { support: next });
                    }
                }
            }
            PlacementItem::MagneticRail { rail } => {
                let (_, min_wall) = magnetic_rail_limits(&session.config);
                let Some(next) = move_magnetic_rail(point, &rail, &session.tracks, min_wall) else {
                    let msg = "No valid straight perimeter run here.".to_owned();
                    drop(guard);
                    self.last_error.set(Some(msg.clone()));
                    return Err(msg);
                };
                session
                    .draft
                    .place(PlacementItem::MagneticRail { rail: next });
            }
            PlacementItem::Battery { battery } => {
                session.draft.set_battery_pose(point, battery.angle_deg);
            }
        }
        session.re_evaluate();
        drop(guard);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        self.last_error.set(None);
        Ok(())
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
    pub(crate) fn nudge_selected(mut self, dx_mm: f64, dy_mm: f64) -> Result<(), String> {
        let target_result: Result<(String, Vec2), String> = {
            let guard = self.session.read();
            let Some(session) = guard.as_ref() else {
                drop(guard);
                let msg = "No active hardware placement session.".to_owned();
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            };
            let Some(id) = session.selected_id.as_ref() else {
                drop(guard);
                let msg = "Select a hardware item before nudging.".to_owned();
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            };
            let Some(candidate) = session.draft.get(id) else {
                drop(guard);
                let msg = "The selected hardware item is no longer available.".to_owned();
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            };
            match &candidate.item {
                PlacementItem::MagneticRail { rail } => {
                    let proj = dx_mm * rail.tangent.x + dy_mm * rail.tangent.y;
                    if proj.abs() <= 1e-9 {
                        Err("Nudge magnetic rails along their perimeter edge.".to_owned())
                    } else {
                        let step = dx_mm.hypot(dy_mm) * proj.signum();
                        Ok((
                            id.clone(),
                            Vec2 {
                                x: rail.at.x + rail.tangent.x * step,
                                y: rail.at.y + rail.tangent.y * step,
                            },
                        ))
                    }
                }
                _ => {
                    let current = candidate.item.at();
                    Ok((
                        id.clone(),
                        Vec2 {
                            x: current.x + dx_mm,
                            y: current.y + dy_mm,
                        },
                    ))
                }
            }
        };
        match target_result {
            Ok((id, target)) => self.set_item_position(&id, target),
            Err(msg) => {
                self.last_error.set(Some(msg.clone()));
                Err(msg)
            }
        }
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
        mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        let (assembly, _config) = resolved_mechanical_cached(accepted, scope)
            .map_err(|err| format_and_store_error(&mut self.last_error, err.to_string()))?;
        let captured = captured_case_inputs_cached(accepted, scope)
            .map_err(|err| format_and_store_error(&mut self.last_error, err.to_string()))?;
        let inputs = effective_inputs_cached(accepted, scope)
            .map_err(|err| format_and_store_error(&mut self.last_error, err.to_string()))?;
        let snapshot = live_clearance_snapshot_cached(accepted, scope)
            .map_err(|err| format_and_store_error(&mut self.last_error, err.to_string()))?;

        let suppressed_rails: Vec<MagneticRailAnchor> = self
            .session
            .read()
            .as_ref()
            .map(|session| session.draft.removed_rails().to_vec())
            .unwrap_or_default();
        let board_contours = board_contours_for_scope(&captured.1.board_contours, scope);
        let (suggestions, generated_closures) = build_regeneration_suggestions(
            &captured.0,
            board_contours,
            &inputs.configuration,
            &assembly,
            &suppressed_rails,
        );

        let mut guard = self.session.write();
        let Some(session) = guard.as_mut() else {
            return Err("No active hardware placement session.".to_owned());
        };
        let mirror = scope
            .instance_id
            .as_deref()
            .and_then(|id| MirrorPartner::for_instance(&accepted.document, id));
        let companion_identity = HalfSceneIdentity::from_mirror_pair(&accepted.document, scope);
        let mirror_snapshot = companion_live_snapshot(accepted, scope, companion_identity.as_ref());
        let evaluator = PlacementEvaluator::from_snapshot(
            (*snapshot).clone(),
            &captured.0,
            &inputs.configuration,
        )
        .with_mirror(mirror.clone())
        .with_mirror_snapshot(mirror_snapshot);
        let mut regenerated = session.draft.regenerate_unpinned(&evaluator, suggestions);
        regenerated
            .adopt_generated_closures(&inputs.configuration.architecture, generated_closures);

        session.scope = scope.clone();
        session.base_token = accepted.token;
        session.base_revision = accepted.document.revision;
        session.base_construction =
            ConstructionFingerprint::from_configuration(&inputs.configuration);
        let (target, owner_id) = target_for_scope(scope);
        session.target = target;
        session.owner_id = owner_id;
        session.base_draft = PlacementDraft::from_accepted(&inputs.configuration, &assembly);
        session.draft = regenerated;
        session.evaluator = evaluator;
        session.tracks = assembly.gasket_tracks.clone();
        session.config = inputs.configuration.clone();
        session.mirror = mirror;
        session.mirror_transform = companion_identity.as_ref().map(|id| id.transform);
        session.companion_identity = companion_identity;
        session.stale = None;
        if let Some(selected) = session.selected_id.as_ref()
            && session.draft.get(selected).is_none()
        {
            session.selected_id = None;
        }
        session.re_evaluate();
        Ok(())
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
        self.last_error.set(None);
        self.length_error.set(None);
        self.rail_length_error.set(None);
        let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
            let msg = "No accepted project snapshot is open.".to_owned();
            self.last_error.set(Some(msg.clone()));
            return Err(msg);
        };
        let session = {
            let mut guard = self.session.write();
            let Some(session) = guard.as_mut() else {
                let msg = "No active hardware placement session.".to_owned();
                self.last_error.set(Some(msg.clone()));
                return Err(msg);
            };
            let live_scope = session.scope.clone();
            if let Some(reason) = evaluate_freshness(session, &accepted, &live_scope) {
                session.stale = Some(reason.clone());
                self.last_error.set(Some(reason.message.clone()));
                return Err(reason.message);
            }
            session.clone()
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
            Err(err) => {
                self.last_error.set(Some(err.clone()));
                Err(err)
            }
        }
    }
}

/// Capture the accepted case inputs for `scope` into a fresh draft.
fn open_session(
    mode: DraftCommitMode,
    focus_ids: Vec<String>,
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    edit_group: usize,
    view_snapshot: Option<TransientViewSnapshot>,
) -> Result<PlacementDraftSession, String> {
    let (assembly, _config) =
        resolved_mechanical_cached(accepted, scope).map_err(|err| err.to_string())?;
    let captured = captured_case_inputs_cached(accepted, scope).map_err(|err| err.to_string())?;
    let inputs = effective_inputs_cached(accepted, scope).map_err(|err| err.to_string())?;
    let snapshot =
        live_clearance_snapshot_cached(accepted, scope).map_err(|err| err.to_string())?;
    Ok(PlacementDraftSession::build(
        mode,
        focus_ids,
        accepted,
        scope,
        &assembly,
        &inputs.configuration,
        &captured.0,
        (*snapshot).clone(),
        edit_group,
        view_snapshot,
    ))
}

/// Lower one draft's diff into a single atomic commit (one revision, one Undo).
fn commit_session(
    runtime: &Rc<Runtime>,
    session: &PlacementDraftSession,
    mounting_hole: Option<&PartDefinition>,
) -> Result<PlacementApplyOutcome, String> {
    let edits = session
        .draft
        .commit_edits(&session.base_draft, &session.target, mounting_hole)?;
    if edits.is_empty() {
        return Ok(PlacementApplyOutcome::Unchanged);
    }
    let base_revision = session.base_revision;
    let owner_id = session.owner_id.clone();
    let resolver = EditResolver::new("hardware-placement", move |current: &AcceptedSnapshot| {
        if current.document.revision != base_revision {
            return Resolution::Retire(
                "The keyboard changed before Apply completed; review placement and retry.".into(),
            );
        }
        match preview_edits(
            &current.document,
            &current.scene.board_contours,
            base_revision,
            &edits,
        ) {
            Ok(preview) if preview.disposition == MechanicalEditDisposition::Unchanged => {
                Resolution::Unchanged
            }
            Ok(preview) if preview.disposition == MechanicalEditDisposition::Retire => {
                Resolution::Retire("The mechanical target is no longer available.".into())
            }
            Ok(_) | Err(_) => Resolution::submit(
                vec![owner_id.clone()],
                EditOperation::ApplyMechanicalEdits {
                    edits: edits.clone(),
                },
            ),
        }
    });
    runtime
        .commit("Apply hardware placement", resolver)
        .map(|_| PlacementApplyOutcome::Applied)
}

fn resolve_mount_target_point(
    session: &PlacementDraftSession,
    id: &str,
    collection: Collection,
    point: Vec2,
) -> Result<Vec2, String> {
    // Gasket closures (screws and magnet pockets) are only buildable on the
    // eligible closure sites the gasket compiler publishes; snap every drag or
    // nudge onto the nearest one so Apply never trips the resolver.
    let is_gasket_closure = collection == Collection::Closure
        && matches!(
            session.config.architecture,
            EnclosureArchitecture::Gasket { .. }
        );
    if !is_gasket_closure {
        return Ok(point);
    }
    session
        .evaluator
        .snap_closure_site(id, point)
        .ok_or_else(|| "No eligible closure site is available for this region.".to_owned())
}

fn explain_fill_rail_run_failure(
    session: &PlacementDraftSession,
    rail: &boardstudio_model::model::ResolvedMagneticRail,
) -> String {
    let runs = straight_rail_runs(&rail.region_id, &session.tracks);
    let Some((run, _)) = current_straight_rail_run(rail, &runs) else {
        return "No straight perimeter run matches this magnetic rail.".to_owned();
    };
    let (min_len, min_wall) = magnetic_rail_limits(&session.config);
    let min_wall = min_wall.max(0.0);
    let min_segment = min_len.max(rail.channel_width).max(0.1);
    if run.span + 1e-9 < min_segment + 2.0 * min_wall {
        return format!(
            "Straight run ({:.1} mm) is too short for the {min_segment:.1} mm minimum rail plus {min_wall:.1} mm corner walls.",
            run.span
        );
    }
    if let Some(obstacle) = session.evaluation_for(&rail.id).and_then(|eval| {
        eval.obstacles.iter().find(|obstacle| {
            !obstacle.near
                && !matches!(
                    obstacle.kind,
                    PlacementObstacleKind::MagneticFit | PlacementObstacleKind::CaseExterior
                )
        })
    }) {
        return format!(
            "No clear {min_segment:.1} mm span along this straight run — blocked by {}.",
            obstacle.label
        );
    }
    format!(
        "No clear {min_segment:.1} mm span along this straight run — blocked by ports, gaskets, or keepouts."
    )
}

fn magnetic_rail_limits(config: &MechanicalConfiguration) -> (f64, f64) {
    match &config.architecture {
        EnclosureArchitecture::Gasket {
            closure:
                CaseClosureSpec::MagneticRails {
                    min_segment_length_mm,
                    min_wall_mm,
                    ..
                },
            ..
        } => (*min_segment_length_mm, *min_wall_mm),
        _ => (15.0, 1.0),
    }
}

fn format_and_store_error(slot: &mut Signal<Option<String>>, message: String) -> String {
    slot.set(Some(message.clone()));
    message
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

fn target_for_scope(scope: &Scope) -> (MechanicalTarget, String) {
    match &scope.instance_id {
        Some(instance_id) => (
            MechanicalTarget::Instance {
                instance_id: instance_id.clone(),
            },
            instance_id.clone(),
        ),
        None => (
            MechanicalTarget::Board {
                board_id: scope.board_id.clone(),
            },
            scope.board_id.clone(),
        ),
    }
}

fn half_label_for_scope(document: &ProjectDoc, scope: &Scope) -> String {
    let Some(instance_id) = scope.instance_id.as_deref() else {
        return scope.board_id.clone();
    };
    document
        .hardware
        .as_ref()
        .and_then(|hw| hw.instances.iter().find(|inst| inst.id == instance_id))
        .map(|inst| inst.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(instance_id)
        .to_owned()
}

fn evaluate_freshness(
    session: &PlacementDraftSession,
    accepted: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<PlacementStaleReason> {
    if accepted.session_epoch != session.scope.session_epoch
        || accepted.document.id != session.scope.document_id
        || scope.board_id != session.scope.board_id
        || scope.instance_id != session.scope.instance_id
    {
        return Some(PlacementStaleReason {
            message: "The active board or workspace scope changed externally; regenerate or cancel placement."
                .to_owned(),
            base_revision: session.base_revision,
            current_revision: accepted.document.revision,
            construction_changed: true,
        });
    }
    if let Ok(inputs) = effective_inputs_cached(accepted, scope) {
        let current_construction =
            ConstructionFingerprint::from_configuration(&inputs.configuration);
        if current_construction != session.base_construction {
            return Some(PlacementStaleReason {
                message: "Case construction or mounting style changed externally; regenerate unpinned locations or cancel."
                    .to_owned(),
                base_revision: session.base_revision,
                current_revision: accepted.document.revision,
                construction_changed: true,
            });
        }
    }
    if accepted.document.revision != session.base_revision || accepted.token != session.base_token {
        let direction = if accepted.document.revision < session.base_revision {
            " (via Undo)"
        } else {
            ""
        };
        return Some(PlacementStaleReason {
            message: format!(
                "The document changed externally{direction}; regenerate or cancel placement before applying."
            ),
            base_revision: session.base_revision,
            current_revision: accepted.document.revision,
            construction_changed: false,
        });
    }
    None
}

fn board_contours_for_scope<'a>(
    board_contours: &'a [BoardContours],
    scope: &Scope,
) -> &'a [Contour] {
    board_contours
        .iter()
        .find(|entry| entry.board_id == scope.board_id)
        .map_or(&[][..], |entry| entry.contours.as_slice())
}

/// Fresh placement suggestions, plus the typed closure mounts behind the closure items.
fn build_regeneration_suggestions(
    effective_doc: &ProjectDoc,
    board_contours: &[Contour],
    current_config: &MechanicalConfiguration,
    current_assembly: &MechanicalAssembly,
    suppressed_rails: &[MagneticRailAnchor],
) -> (Vec<PlacementItem>, Vec<ClosureMount>) {
    let mut synthetic_doc = effective_doc.clone();
    synthetic_doc.mechanical_auto = true;
    let mut cleared_config = current_config.clone();
    cleared_config.mounts.clear();
    cleared_config.closure_mounts = None;
    cleared_config.gasket_supports.clear();
    cleared_config.magnetic_rails =
        (!suppressed_rails.is_empty()).then(|| suppressed_rails.to_vec());
    cleared_config.pinned_closure_mount_ids = None;
    synthetic_doc.mechanical = Some(cleared_config);
    let fresh = resolve(&synthetic_doc, board_contours);
    let mut suggestions = Vec::new();
    let suspension = if !fresh.suggested_suspension_mounts.is_empty() {
        fresh.suggested_suspension_mounts
    } else if !current_config.architecture.is_gasket() {
        current_config.mounts.clone()
    } else {
        Vec::new()
    };
    for mount in suspension {
        suggestions.push(PlacementItem::Mount {
            mount,
            collection: Collection::Suspension,
        });
    }
    let is_rail_closure = matches!(
        current_config.architecture,
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::MagneticRails { .. },
            ..
        }
    );
    let closures: Vec<ClosureMount> = if is_rail_closure {
        Vec::new()
    } else if !fresh.suggested_mounts.is_empty() || !fresh.generation_blocked {
        fresh.suggested_mounts
    } else {
        current_config
            .effective_closure_mounts()
            .unwrap_or_else(|| current_assembly.suggested_mounts.clone())
    };
    for closure in &closures {
        suggestions.push(PlacementItem::Mount {
            mount: closure.mount.clone(),
            collection: Collection::Closure,
        });
    }
    let supports = if !fresh.gasket_supports.is_empty() {
        fresh.gasket_supports
    } else {
        current_assembly.gasket_supports.clone()
    };
    for support in supports {
        suggestions.push(PlacementItem::GasketSupport { support });
    }
    let rails = if !fresh.magnetic_rails.is_empty()
        || (!fresh.generation_blocked && (is_rail_closure || !suppressed_rails.is_empty()))
    {
        fresh.magnetic_rails
    } else {
        current_assembly.magnetic_rails.clone()
    };
    for rail in rails {
        suggestions.push(PlacementItem::MagneticRail { rail });
    }
    (suggestions, closures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_viewer::{Viewport3dCommand, Viewport3dQueries};
    use boardstudio_model::model::{
        ClosureMount, ClosureMountKind, HardwareConfiguration, MechanicalMirrorPair, Mount,
        MountKind, PhysicalBoardInstance, SharedEnclosureSpec,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};
    use dioxus::core::VirtualDom;
    use std::cell::RefCell;

    fn placement_test_doc() -> ProjectDoc {
        let mut mech = default_mech_config("board");
        mech.mounts = vec![
            Mount {
                id: "m1".into(),
                kind: MountKind::Boss,
                at: Vec2 { x: 20.0, y: 20.0 },
                hole_diameter: 2.2,
                boss_diameter: Some(4.5),
                height: Some(3.0),
            },
            Mount {
                id: "m2".into(),
                kind: MountKind::Boss,
                at: Vec2 { x: 60.0, y: 40.0 },
                hole_diameter: 2.2,
                boss_diameter: Some(4.5),
                height: Some(3.0),
            },
        ];
        mech.closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            Mount {
                id: "closure-1".into(),
                kind: MountKind::Boss,
                at: Vec2 { x: 10.0, y: 50.0 },
                hole_diameter: 2.2,
                boss_diameter: Some(4.0),
                height: Some(3.0),
            },
        )]);
        TestDoc::new("placement-test")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| {
                doc.mechanical = Some(mech);
            })
            .build()
    }

    fn mount_controller_dom() -> (VirtualDom, Rc<RefCell<Option<PlacementDraftController>>>) {
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<PlacementDraftController>>>>();
            let controller = use_placement_draft_controller();
            *slot.borrow_mut() = Some(controller);
            rsx! {}
        }
        let slot: Rc<RefCell<Option<PlacementDraftController>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(slot.clone());
        dom.rebuild_to_vec();
        (dom, slot)
    }

    fn mock_bridge_with_pose(
        initial_pose: [f32; 7],
    ) -> (
        Viewport3dControlBridge,
        Rc<RefCell<Vec<Viewport3dCommand>>>,
        u64,
    ) {
        let commands = Rc::new(RefCell::new(Vec::new()));
        let pose_cell = Rc::new(RefCell::new(Some(initial_pose)));
        let bridge = Viewport3dControlBridge::default();
        let commands_clone = commands.clone();
        let pose_for_dispatch = pose_cell.clone();
        let pose_for_query = pose_cell.clone();
        let reg = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(move |cmd| {
                if let Viewport3dCommand::SetPose(pose) = cmd {
                    *pose_for_dispatch.borrow_mut() = Some(pose);
                }
                commands_clone.borrow_mut().push(cmd);
            }),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(move || *pose_for_query.borrow()),
        });
        (bridge, commands, reg)
    }

    fn battery_test_doc() -> ProjectDoc {
        let mut doc = placement_test_doc();
        doc.mechanical.as_mut().unwrap().battery =
            Some(boardstudio_model::model::MechanicalBattery {
                cable_width: None,
                size: boardstudio_model::model::Vec3 {
                    x: 20.0,
                    y: 12.0,
                    z: 4.0,
                },
                at: Vec2 { x: 40.0, y: 30.0 },
                cable_exit: Vec2 { x: 52.0, y: 30.0 },
                angle_deg: 0.0,
                recess_in_wedge: false,
                follow_underside: false,
                preset: None,
            });
        doc
    }

    #[test]
    fn instant_battery_move_and_yaw_commit_one_placement_edit_or_nothing() {
        use boardstudio_core_mechanical::mechanical::change::{BatteryChange, MechanicalChange};

        let runtime = new_native_runtime();
        runtime.open_project(battery_test_doc()).unwrap();
        let scope = runtime.scope().unwrap();
        let (_dom, slot) = mount_controller_dom();
        let controller = slot.borrow().unwrap();
        let accepted = || runtime.model().accepted.unwrap();
        let start_revision = accepted().document.revision;
        let staged = |controller: PlacementDraftController| {
            controller
                .with_instant(|session| {
                    session
                        .draft
                        .commit_edits(&session.base_draft, &session.target, None)
                        .unwrap()
                })
                .expect("instant drag in flight")
        };
        let battery = |controller: PlacementDraftController| match controller
            .candidate("battery")
            .unwrap()
            .item
        {
            PlacementItem::Battery { battery } => battery,
            other => panic!("expected the battery, got {other:?}"),
        };

        // Cancel discards the draft with zero revisions.
        controller
            .begin_instant(&accepted(), &scope, "battery")
            .unwrap();
        assert!(
            !controller.is_active(),
            "an instant drag is not placement mode"
        );
        let mut moved = battery(controller);
        moved.at.x += 4.0;
        moved.cable_exit.x += 4.0;
        controller.set_battery(moved).unwrap();
        controller.discard_instant();
        assert!(controller.with_instant(|_| ()).is_none());
        assert_eq!(accepted().document.revision, start_revision);

        // Releasing where the drag started commits nothing either.
        controller
            .begin_instant(&accepted(), &scope, "battery")
            .unwrap();
        controller.set_battery(battery(controller)).unwrap();
        assert!(matches!(
            controller.commit_instant(&runtime),
            Ok(PlacementApplyOutcome::Unchanged)
        ));
        assert_eq!(accepted().document.revision, start_revision);

        for (dx, angle_deg) in [(4.0, 0.0), (0.0, 90.0)] {
            let revision = accepted().document.revision;
            controller
                .begin_instant(&accepted(), &scope, "battery")
                .unwrap();
            let mut next = battery(controller);
            next.at.x += dx;
            next.angle_deg = angle_deg;
            next.cable_exit = Vec2 {
                x: next.at.x + 12.0 * angle_deg.to_radians().cos(),
                y: next.at.y + 12.0 * angle_deg.to_radians().sin(),
            };
            controller.set_battery(next.clone()).unwrap();
            let edits = staged(controller);
            assert_eq!(edits.len(), 1, "{edits:?}");
            assert!(matches!(
                &edits[0].change,
                MechanicalChange::Battery(BatteryChange::SetPlacement { at, angle_deg: Some(angle), .. })
                    if *at == next.at && *angle == next.angle_deg
            ));
            assert!(matches!(
                controller.commit_instant(&runtime),
                Ok(PlacementApplyOutcome::Applied)
            ));
            assert!(controller.with_instant(|_| ()).is_none());
            assert_eq!(accepted().document.revision, revision + 1);
            let saved = accepted()
                .document
                .mechanical
                .clone()
                .unwrap()
                .battery
                .unwrap();
            assert_eq!((saved.at, saved.angle_deg), (next.at, next.angle_deg));
        }
    }

    #[test]
    fn session_pins_and_nudges_do_not_mutate_project_doc_and_apply_is_single_undo() {
        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Viewport3dControlBridge,
            Rc<RefCell<Vec<Viewport3dCommand>>>,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(|| TransientView {
                show_hidden: true,
                ..TransientView::default()
            });
            let (bridge, cmds, reg) = mock_bridge_with_pose([10.0, 20.0, 50.0, 0.0, 0.0, 1.0, 1.0]);
            *slot.borrow_mut() = Some((controller, transient, bridge, cmds, reg));
            rsx! {}
        }

        let runtime = new_native_runtime();
        runtime.open_project(placement_test_doc()).unwrap();
        let scope = runtime.scope().unwrap();
        let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, bridge, commands, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        let hole = boardstudio_web_runtime::test_support::block_on(
            crate::parts::load_mounting_hole_definition(),
        )
        .unwrap();
        controller.set_mounting_hole(Some(hole));
        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .expect("enter succeeds");
        assert!(controller.is_active());
        assert!(transient_sig.read().translucent_assembly);
        assert!(transient_sig.read().force_show_hardware);

        // Selecting m1 and nudging right (+0.1 mm) + Shift+Up (+1.0 mm).
        controller.select_item(Some("m1".into()));
        assert!(controller.handle_keydown(
            "ArrowRight",
            false,
            Some(transient_sig),
            Some(&bridge),
            None
        ));
        assert!(controller.handle_keydown(
            "ArrowUp",
            true,
            Some(transient_sig),
            Some(&bridge),
            None
        ));
        // Pin m2 manually without moving it.
        assert!(controller.toggle_pin("m2"));
        assert!(controller.candidate("m2").unwrap().pinned);

        let m1_draft = controller.candidate("m1").unwrap();
        assert!(m1_draft.pinned);
        assert!((m1_draft.item.at().x - 20.1).abs() < 1e-6);
        assert!((m1_draft.item.at().y - 21.0).abs() < 1e-6);

        // ProjectDoc must NOT have committed yet.
        assert_eq!(
            runtime.model().accepted.as_ref().unwrap().document.revision,
            initial_rev
        );

        // Regenerate unpinned keeps pinned m1 & m2 while re-seeding unpinned items.
        let accepted = runtime.model().accepted.clone().unwrap();
        controller
            .regenerate_unpinned(&accepted, &scope)
            .expect("regenerate succeeds");
        let m1_after_regen = controller.candidate("m1").unwrap();
        assert!((m1_after_regen.item.at().x - 20.1).abs() < 1e-6);
        assert!((m1_after_regen.item.at().y - 21.0).abs() < 1e-6);
        assert!(controller.candidate("m2").unwrap().pinned);

        // Apply commits all draft edits in one atomic revision & restores camera/transient.
        let outcome = controller
            .apply(&runtime, Some(transient_sig), Some(&bridge), None)
            .expect("apply succeeds");
        assert!(matches!(outcome, PlacementApplyOutcome::Applied));
        assert!(!controller.is_active());
        let after_apply = runtime.model().accepted.clone().unwrap();
        assert_eq!(after_apply.document.revision, initial_rev + 1);
        assert!(!transient_sig.read().translucent_assembly);
        assert!(transient_sig.read().show_hidden);
        assert!(commands.borrow().iter().any(|cmd| matches!(
            cmd,
            Viewport3dCommand::SetPose(p) if (p[0] - 10.0).abs() < 1e-5
        )));

        // Single Undo reverts the entire placement commit back to pre-placement coordinates.
        let undone = runtime.undo().expect("single undo succeeds");
        let undone_m1 = undone
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .mounts
            .iter()
            .find(|m| m.id == "m1")
            .unwrap();
        assert!((undone_m1.at.x - 20.0).abs() < 1e-6);
        assert!((undone_m1.at.y - 20.0).abs() < 1e-6);
    }

    #[test]
    fn external_undo_or_construction_change_marks_stale_and_blocks_apply() {
        let runtime = new_native_runtime();
        runtime.open_project(placement_test_doc()).unwrap();
        let scope = runtime.scope().unwrap();
        // Make an initial edit so Undo has a prior state to step back to.
        runtime
            .commit_with("shift wall", |accepted| {
                let mut doc = (*accepted.document).clone();
                doc.mechanical.as_mut().unwrap().wall_thickness += 0.5;
                Resolution::submit(
                    vec!["board".into()],
                    EditOperation::ReplaceDocument {
                        document: Box::new(doc),
                    },
                )
            })
            .unwrap();

        let (_dom, slot) = mount_controller_dom();
        let controller = slot.borrow().unwrap();
        let accepted_v2 = runtime.model().accepted.clone().unwrap();
        controller
            .enter_from_snapshot(&accepted_v2, &scope, 1, None)
            .expect("enter succeeds");
        let _ = controller.set_item_position("m1", Vec2 { x: 25.0, y: 25.0 });
        assert!(!controller.is_stale());

        // External Undo reverts revision -> draft must become stale & block Apply.
        let after_undo = runtime.undo().unwrap();
        let stale = controller
            .check_freshness(&after_undo, &scope)
            .expect("stale detected");
        assert!(stale.construction_changed);
        assert!(controller.is_stale());

        let apply_err = controller
            .apply(&runtime, None, None, None)
            .expect_err("stale draft refuses silent Apply");
        assert!(!apply_err.is_empty());
        assert!(
            controller.is_active(),
            "stale apply failure keeps draft open"
        );

        // Regenerate unpinned re-syncs against current accepted and preserves pinned m1.
        controller
            .regenerate_unpinned(&after_undo, &scope)
            .expect("regenerate recovers");
        assert!(!controller.is_stale());
        assert!((controller.candidate("m1").unwrap().item.at().x - 25.0).abs() < 1e-6);
    }

    #[test]
    fn escape_cancels_draft_without_committing_and_restores_transient_snapshot() {
        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Signal<Option<usize>>,
            Viewport3dControlBridge,
            Rc<RefCell<Vec<Viewport3dCommand>>>,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let edit_mode = use_signal(|| None::<usize>);
            let (bridge, cmds, reg) = mock_bridge_with_pose([5.0, 6.0, 30.0, 0.0, 0.0, 1.0, 1.0]);
            *slot.borrow_mut() = Some((controller, transient, edit_mode, bridge, cmds, reg));
            rsx! {}
        }

        let runtime = new_native_runtime();
        runtime.open_project(placement_test_doc()).unwrap();
        let scope = runtime.scope().unwrap();
        let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, mut edit_mode, bridge, commands, _reg) =
            bag_slot.borrow().as_ref().unwrap().clone();

        edit_mode.set(Some(1));
        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .unwrap();
        let _ = controller.set_item_position("m1", Vec2 { x: 30.0, y: 30.0 });
        assert!(transient_sig.read().translucent_assembly);

        assert!(controller.handle_keydown(
            "Escape",
            false,
            Some(transient_sig),
            Some(&bridge),
            Some(edit_mode),
        ));
        assert!(!controller.is_active());
        assert_eq!(*edit_mode.read(), None);
        assert!(!transient_sig.read().translucent_assembly);
        assert!(!transient_sig.read().force_show_hardware);
        assert!(commands.borrow().iter().any(|cmd| matches!(
            cmd,
            Viewport3dCommand::SetPose(p) if (p[0] - 5.0).abs() < 1e-5
        )));
        assert_eq!(
            runtime.model().accepted.as_ref().unwrap().document.revision,
            initial_rev
        );
    }

    #[test]
    fn mirrored_pair_scope_enables_companion_half_and_mirrored_evals() {
        type Bag = (PlacementDraftController, Signal<TransientView>);
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            *slot.borrow_mut() = Some((controller, transient));
            rsx! {}
        }

        let runtime = new_native_runtime();
        let mut doc = placement_test_doc();
        let construction =
            SharedEnclosureSpec::from_configuration(doc.mechanical.as_ref().unwrap());
        let hardware = HardwareConfiguration {
            instances: vec![
                PhysicalBoardInstance {
                    id: "left".into(),
                    name: "Left".into(),
                    board_id: "board".into(),
                    half: "left".into(),
                    role: String::new(),
                    flipped: false,
                    controller_part_id: None,
                    mechanical: doc.mechanical.clone(),
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                },
                PhysicalBoardInstance {
                    id: "right".into(),
                    name: "Right".into(),
                    board_id: "board".into(),
                    half: "right".into(),
                    role: String::new(),
                    flipped: true,
                    controller_part_id: None,
                    mechanical: doc.mechanical.clone(),
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                },
            ],
            pairs: vec![MechanicalMirrorPair {
                id: "pair".into(),
                members: ["left".into(), "right".into()],
                construction,
                mapping: boardstudio_model::model::Pose2 {
                    at: Vec2 { x: 100.0, y: 0.0 },
                    rotation: 0.0,
                },
                construction_source: "left".into(),
                halves: None,
                features: vec![],
            }],
            ..Default::default()
        };
        doc.hardware = Some(hardware);
        runtime.open_project(doc).unwrap();
        let left_scope = Scope {
            instance_id: Some("left".into()),
            ..runtime.scope().unwrap()
        };

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig) = *bag_slot.borrow().as_ref().unwrap();

        controller
            .enter(&runtime, &left_scope, 1, Some(transient_sig), None, None)
            .expect("mirror enter succeeds");
        assert!(transient_sig.read().show_companion_half);
        let m1_eval = controller.evaluation_for("m1").expect("m1 evaluation");
        assert!(m1_eval.mirrored.is_some());
    }

    fn magnetic_rails_test_doc() -> ProjectDoc {
        use boardstudio_model::model::{
            GasketCarrier, GasketCompressionSpec, GasketStyle, PlateMode,
        };

        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        TestDoc::new("magnetic-rails-placement")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 180.0, y: 80.0 })
            .with(|doc| {
                doc.mechanical = Some(mech);
            })
            .build()
    }

    #[test]
    fn rail_drag_nudge_resize_fill_remove_and_single_undo_apply() {
        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let (bridge, _cmds, reg) = mock_bridge_with_pose([1.0, 2.0, 40.0, 0.0, 0.0, 1.0, 1.0]);
            *slot.borrow_mut() = Some((controller, transient, bridge, reg));
            rsx! {}
        }

        let runtime = new_native_runtime();
        runtime.open_project(magnetic_rails_test_doc()).unwrap();
        let scope = runtime.scope().unwrap();
        let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, bridge, _reg) = bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                1,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .expect("enter magnetic rail placement");

        let mut rails: Vec<_> = controller
            .candidates()
            .into_iter()
            .filter_map(|c| match c.item {
                PlacementItem::MagneticRail { rail } => Some(rail),
                _ => None,
            })
            .collect();
        rails.sort_by(|a, b| b.length.total_cmp(&a.length));
        assert!(rails.len() >= 2, "expected multiple resolved rails");
        let active_id = rails[0].id.clone();
        let removed_id = rails[1].id.clone();

        // Bounds & resize down to min_len + 0.5 mm.
        let (min_len, max_len, _curr_len) = controller
            .rail_length_bounds(&active_id)
            .expect("rail length bounds");
        assert!(max_len > min_len + 2.0);
        controller
            .set_rail_length(&active_id, min_len)
            .expect("set rail length");
        let resized = controller.candidate(&active_id).unwrap();
        let PlacementItem::MagneticRail { rail: r_resized } = &resized.item else {
            panic!("expected rail");
        };
        assert!(resized.pinned);
        assert!((r_resized.length - min_len).abs() < 1e-6);

        // Select and nudge along track direction (0.1 mm fine, 1.0 mm coarse).
        controller.select_item(Some(active_id.clone()));
        let before_nudge = controller.candidate(&active_id).unwrap().item.at();
        let (tx, ty) = {
            let PlacementItem::MagneticRail { rail } =
                &controller.candidate(&active_id).unwrap().item
            else {
                panic!("expected rail");
            };
            (rail.tangent.x, rail.tangent.y)
        };
        let (key_along, key_perp) = if tx.abs() >= ty.abs() {
            ("ArrowRight", "ArrowUp")
        } else {
            ("ArrowUp", "ArrowRight")
        };
        assert!(controller.handle_keydown(
            key_perp,
            false,
            Some(transient_sig),
            Some(&bridge),
            None
        ));
        assert!(controller.error().is_some());
        assert_eq!(
            controller.candidate(&active_id).unwrap().item.at(),
            before_nudge
        );
        assert!(controller.handle_keydown(
            key_along,
            false,
            Some(transient_sig),
            Some(&bridge),
            None
        ));
        assert!(controller.handle_keydown(
            key_along,
            true,
            Some(transient_sig),
            Some(&bridge),
            None
        ));
        let after_nudge = controller.candidate(&active_id).unwrap().item.at();
        let moved_dist = (after_nudge.x - before_nudge.x).hypot(after_nudge.y - before_nudge.y);
        assert!(
            (moved_dist - 1.1).abs() < 1e-5,
            "expected 1.1 mm track-aligned nudge, got {moved_dist}"
        );

        // Fill run expands length back to clear span.
        controller.fill_rail_run(&active_id).expect("fill rail run");
        let PlacementItem::MagneticRail { rail: filled } =
            &controller.candidate(&active_id).unwrap().item
        else {
            panic!("expected rail");
        };
        assert!(filled.length > min_len + 1.0);

        // Remove rail suppresses it in draft & persists across single-Undo Apply.
        controller.remove_rail(&removed_id).expect("remove rail");
        assert!(controller.candidate(&removed_id).is_none());

        // Regenerate unpinned keeps pinned active_id & keeps removed_id absent.
        let accepted = runtime.model().accepted.clone().unwrap();
        controller
            .regenerate_unpinned(&accepted, &scope)
            .expect("regenerate succeeds");
        assert!(controller.candidate(&active_id).unwrap().pinned);
        assert!(
            controller.candidate(&removed_id).is_none(),
            "regenerate_unpinned must keep suppressed rail absent"
        );

        // Apply commits in one revision; suppressed rail stays absent; single Undo restores it.
        let outcome = controller
            .apply(&runtime, Some(transient_sig), Some(&bridge), None)
            .expect("apply succeeds");
        assert!(matches!(outcome, PlacementApplyOutcome::Applied));
        let after_apply = runtime.model().accepted.clone().unwrap();
        assert_eq!(after_apply.document.revision, initial_rev + 1);
        let (resolved_after, _) = resolved_mechanical_cached(&after_apply, &scope).unwrap();
        assert!(
            !resolved_after
                .magnetic_rails
                .iter()
                .any(|r| r.id == removed_id),
            "suppressed rail must remain removed after Apply"
        );
        assert_eq!(
            resolved_after
                .magnetic_rails
                .iter()
                .find(|r| r.id == active_id)
                .unwrap()
                .placement,
            Some(boardstudio_model::model::GasketPlacement::User)
        );

        let undone = runtime.undo().expect("single undo succeeds");
        let (resolved_undone, _) = resolved_mechanical_cached(&undone, &scope).unwrap();
        assert!(
            resolved_undone
                .magnetic_rails
                .iter()
                .any(|r| r.id == removed_id),
            "single Undo must restore suppressed rail"
        );
    }

    #[test]
    fn construction_fingerprint_detects_magnetic_closure_and_rail_pin_changes() {
        let mut config = default_mech_config("board");
        config.architecture = EnclosureArchitecture::Gasket {
            style: boardstudio_model::model::GasketStyle::PoronStrip,
            carrier: boardstudio_model::model::GasketCarrier::Plate,
            plate_mode: boardstudio_model::model::PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let base = ConstructionFingerprint::from_configuration(&config);

        let mut pinned_changed = config.clone();
        pinned_changed.pinned_closure_mount_ids = Some(vec!["closure-0".into()]);
        assert_ne!(
            base,
            ConstructionFingerprint::from_configuration(&pinned_changed)
        );

        let mut magnet_dim_changed = config.clone();
        if let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Magnets { diameter_mm, .. },
            ..
        } = &mut magnet_dim_changed.architecture
        {
            *diameter_mm = 4.0;
        }
        assert_ne!(
            base,
            ConstructionFingerprint::from_configuration(&magnet_dim_changed)
        );

        let mut rails_mode = config.clone();
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut rails_mode.architecture {
            *closure = CaseClosureSpec::default_magnetic_rails();
        }
        let fp_rails = ConstructionFingerprint::from_configuration(&rails_mode);
        assert_ne!(base, fp_rails);

        let mut rails_anchor_changed = rails_mode;
        rails_anchor_changed.magnetic_rails = Some(vec![MagneticRailAnchor {
            id: "plate:rail:0".into(),
            region_id: "plate".into(),
            outline_key: "outer".into(),
            anchor: 0.25,
            length: Some(20.0),
            placement: Some(boardstudio_model::model::GasketPlacement::User),
            unlinked: false,
            suppressed: false,
        }]);
        assert_ne!(
            fp_rails,
            ConstructionFingerprint::from_configuration(&rails_anchor_changed)
        );
    }

    #[test]
    fn o_ring_fill_rail_run_ignores_gasket_support_spans() {
        use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};
        type HarnessBag = (PlacementDraftController, Signal<TransientView>);
        type HarnessSlot = Rc<RefCell<Option<HarnessBag>>>;

        fn app() -> Element {
            let slot = use_context::<HarnessSlot>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            *slot.borrow_mut() = Some((controller, transient));
            rsx! {}
        }

        let mut doc = magnetic_rails_test_doc();
        let mech = doc.mechanical.as_mut().unwrap();
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::ORing,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plateless,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };

        let runtime = new_native_runtime();
        runtime.open_project(doc).unwrap();
        let scope = runtime.scope().unwrap();

        let bag_slot: HarnessSlot = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig) = *bag_slot.borrow().as_ref().unwrap();

        controller
            .enter(&runtime, &scope, 1, Some(transient_sig), None, None)
            .expect("enter O-ring magnetic rail placement");

        assert!(
            controller
                .candidates()
                .iter()
                .any(|c| matches!(c.item, PlacementItem::GasketSupport { .. })),
            "O-ring assembly should carry nominal retainer candidates"
        );
        let active_id = controller
            .candidates()
            .into_iter()
            .find_map(|c| match c.item {
                PlacementItem::MagneticRail { rail } => Some(rail.id),
                _ => None,
            })
            .expect("O-ring magnetic rail candidate");
        let (min_len, max_len, _curr_len) = controller
            .rail_length_bounds(&active_id)
            .expect("rail bounds");
        assert!(max_len > min_len + 2.0);
        controller
            .set_rail_length(&active_id, min_len)
            .expect("set rail length");
        controller.fill_rail_run(&active_id).expect("fill rail run");
        let PlacementItem::MagneticRail { rail: filled } =
            &controller.candidate(&active_id).unwrap().item
        else {
            panic!("expected magnetic rail");
        };
        assert!(
            (filled.length - max_len).abs() < 1e-5,
            "expected O-ring fill_rail_run to span full run ({max_len}), got {}",
            filled.length
        );
    }

    #[test]
    fn regeneration_suggestions_fall_back_to_current_suggested_mounts_for_foreign_only_closures() {
        use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};

        let mut config = default_mech_config("board");
        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        // Saved closure_mounts holds only a foreign screw entry (wrong closure kind).
        config.closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::GasketScrew,
            Mount {
                id: "closure:outline-0:0".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                kind: MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(4.5),
                height: Some(3.0),
            },
        )]);
        let doc = TestDoc::new("regen-foreign-fallback")
            .board("board", &[])
            // Empty contours ensure the fresh regeneration resolve is blocked with no suggestions.
            .with(|doc| doc.mechanical = Some(config.clone()))
            .build();
        let fallback_mount = ClosureMount::new(
            ClosureMountKind::Magnet,
            Mount {
                id: "magnet:outline-0:0".into(),
                at: Vec2 { x: 20.0, y: 5.0 },
                kind: MountKind::Hole,
                hole_diameter: 3.1,
                boss_diameter: Some(6.0),
                height: None,
            },
        );
        let mut current_assembly =
            boardstudio_core_mechanical::mechanical::profiles::empty_assembly(doc.revision, &[]);
        current_assembly.suggested_mounts = vec![fallback_mount.clone()];

        let (suggestions, _) =
            build_regeneration_suggestions(&doc, &[], &config, &current_assembly, &[]);
        let closure_ids: Vec<String> = suggestions
            .into_iter()
            .filter_map(|item| match item {
                PlacementItem::Mount {
                    mount,
                    collection: Collection::Closure,
                } => Some(mount.id),
                _ => None,
            })
            .collect();
        assert_eq!(closure_ids, vec![fallback_mount.mount.id]);
    }

    #[test]
    fn gasket_length_edit_preserves_mirror_link_validates_and_commits_single_undo() {
        use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};
        type Bag = (
            PlacementDraftController,
            Signal<TransientView>,
            Viewport3dControlBridge,
            u64,
        );
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            let (bridge, _cmds, reg) = mock_bridge_with_pose([1.0, 2.0, 40.0, 0.0, 0.0, 1.0, 1.0]);
            *slot.borrow_mut() = Some((controller, transient, bridge, reg));
            rsx! {}
        }

        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let doc = TestDoc::new("gasket-length-controller")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();

        let runtime = new_native_runtime();
        runtime.open_project(doc).unwrap();
        let scope = runtime.scope().unwrap();
        let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let (controller, transient_sig, bridge, _reg) = bag_slot.borrow().as_ref().unwrap().clone();

        controller
            .enter(
                &runtime,
                &scope,
                0,
                Some(transient_sig),
                Some(&bridge),
                None,
            )
            .expect("enter Edit gaskets");

        let mut supports: Vec<_> = controller
            .candidates()
            .into_iter()
            .filter_map(|c| match c.item {
                PlacementItem::GasketSupport { support } => Some(support),
                _ => None,
            })
            .collect();
        assert!(!supports.is_empty());

        // Wire a linked pair inside the draft if the rectangular fixture starts unlinked.
        let primary_id = supports[0].id.clone();
        let initial_len = supports[0].length;
        let pair_id = supports
            .iter()
            .find(|s| s.id != primary_id)
            .map(|s| s.id.clone());
        if let Some(pid) = pair_id.as_ref() {
            let axis = 70.0;
            supports[0].pair_id = Some(pid.clone());
            supports[0].mirror_axis = Some(axis);
            if let Some(partner) = supports.iter_mut().find(|s| s.id == *pid) {
                partner.pair_id = Some(primary_id.clone());
                partner.mirror_axis = Some(axis);
            }
            for s in supports.iter().take(2) {
                assert!(controller.restore_candidate(PlacementCandidate {
                    item: PlacementItem::GasketSupport { support: s.clone() },
                    pinned: false,
                }));
            }
        }

        // Invalid lengths are safely rejected without mutating draft or pinning.
        for bad in [f64::NAN, f64::INFINITY, -10.0, 0.0, 10.0, 15.0, 25.0, 1e9] {
            assert!(
                controller
                    .set_gasket_support_length(&primary_id, bad)
                    .is_err(),
                "expected {bad} mm to fail validation"
            );
            assert!(controller.gasket_length_error(&primary_id).is_some());
            assert!(!controller.candidate(&primary_id).unwrap().pinned);
        }

        // Valid edit updates primary + linked partner, updates evaluation geometry, and clears error.
        let next_len = if (initial_len - 20.0).abs() > 1e-6 {
            20.0
        } else {
            30.0
        };
        controller
            .set_gasket_support_length(&primary_id, next_len)
            .expect("valid cut length");
        assert!(controller.gasket_length_error(&primary_id).is_none());
        let updated = controller.candidate(&primary_id).unwrap();
        assert!(updated.pinned);
        let PlacementItem::GasketSupport { support: s1 } = &updated.item else {
            panic!("expected gasket support");
        };
        assert!((s1.length - next_len).abs() < 1e-6);
        let eval_geom = controller
            .evaluation_for(&primary_id)
            .and_then(|e| e.geometry);
        match eval_geom {
            Some(boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementGeometry::GasketSolid(solid)) => {
                assert!((solid.length - next_len).abs() < 1e-6);
            }
            other => panic!("expected GasketSolid geometry, got {other:?}"),
        }
        if let Some(pid) = pair_id.as_ref() {
            let partner_cand = controller.candidate(pid).unwrap();
            let PlacementItem::GasketSupport { support: s2 } = &partner_cand.item else {
                panic!("expected partner gasket support");
            };
            assert!(
                (s2.length - next_len).abs() < 1e-6,
                "linked partner must resize with primary"
            );
        }

        // Unlinking inside the active session isolates subsequent length edits.
        if let Some(pid) = pair_id.as_ref() {
            controller
                .unlink_gasket_support(&primary_id)
                .expect("unlink inside placement session");
            let solo_len = next_len + 10.0;
            controller
                .set_gasket_support_length(&primary_id, solo_len)
                .expect("valid solo cut length");
            let PlacementItem::GasketSupport { support: s1_solo } =
                &controller.candidate(&primary_id).unwrap().item
            else {
                panic!("expected primary support");
            };
            let PlacementItem::GasketSupport { support: s2_after } =
                &controller.candidate(pid).unwrap().item
            else {
                panic!("expected partner support");
            };
            assert!((s1_solo.length - solo_len).abs() < 1e-6);
            assert!((s2_after.length - next_len).abs() < 1e-6);
        }

        // Apply commits in one revision, and single Undo reverts all gasket changes.
        let outcome = controller
            .apply(&runtime, Some(transient_sig), Some(&bridge), None)
            .expect("apply gasket length edits");
        assert!(matches!(outcome, PlacementApplyOutcome::Applied));
        let after_apply = runtime.model().accepted.clone().unwrap();
        assert_eq!(after_apply.document.revision, initial_rev + 1);
        let (resolved_after, _) = resolved_mechanical_cached(&after_apply, &scope).unwrap();
        let saved_primary = resolved_after
            .gasket_supports
            .iter()
            .find(|s| s.id == primary_id)
            .unwrap();
        let expected_after = if pair_id.is_some() {
            next_len + 10.0
        } else {
            next_len
        };
        assert!((saved_primary.length - expected_after).abs() < 1e-6);

        let undone = runtime.undo().expect("single undo succeeds");
        let (resolved_undone, _) = resolved_mechanical_cached(&undone, &scope).unwrap();
        let reverted_primary = resolved_undone
            .gasket_supports
            .iter()
            .find(|s| s.id == primary_id)
            .unwrap();
        assert!((reverted_primary.length - initial_len).abs() < 1e-6);
    }

    #[test]
    fn rail_nudge_mirror_and_unsnapped_magnet_errors_surface_clear_messages() {
        use boardstudio_model::model::{GasketCarrier, GasketStyle, Mount, MountKind, PlateMode};

        // 1. Rail length, perpendicular nudge, and fill_rail_run failure reasons.
        let (_dom, slot) = mount_controller_dom();
        let mut controller = slot.borrow().unwrap();

        let runtime = new_native_runtime();
        let mut short_doc = magnetic_rails_test_doc();
        if let EnclosureArchitecture::Gasket {
            closure:
                CaseClosureSpec::MagneticRails {
                    min_segment_length_mm,
                    ..
                },
            ..
        } = &mut short_doc
            .mechanical
            .as_mut()
            .expect("magnetic rails mechanical")
            .architecture
        {
            // Larger than the 80 mm vertical edge, smaller than the 180 mm horizontal edge.
            *min_segment_length_mm = 90.0;
        }
        runtime.open_project(short_doc).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        controller
            .enter_from_snapshot(&accepted, &scope, 1, None)
            .expect("enter rail session");

        let rails: Vec<_> = controller
            .candidates()
            .into_iter()
            .filter_map(|c| match c.item {
                PlacementItem::MagneticRail { rail } => Some(rail),
                _ => None,
            })
            .collect();
        let horiz = rails
            .iter()
            .find(|r| r.tangent.x.abs() > r.tangent.y.abs())
            .expect("horizontal rail");

        // Invalid rail length sets both rail_length_error and controller.error().
        let len_err = controller
            .set_rail_length(&horiz.id, 0.0)
            .expect_err("zero rail length fails");
        assert_eq!(controller.error().as_deref(), Some(len_err.as_str()));
        assert_eq!(
            controller.rail_length_error(&horiz.id).as_deref(),
            Some(len_err.as_str())
        );

        // Perpendicular rail nudge sets an edge-guidance error but still consumes the key.
        controller.select_item(Some(horiz.id.clone()));
        let before_perp = controller.candidate(&horiz.id).unwrap().item.at();
        assert!(controller.handle_keydown("ArrowUp", false, None, None, None));
        let nudge_err = controller.error().expect("perpendicular nudge error");
        assert!(nudge_err.contains("perimeter edge"), "{nudge_err}");
        assert_eq!(
            controller.candidate(&horiz.id).unwrap().item.at(),
            before_perp
        );

        // Along-edge nudge clears the prior error.
        assert!(controller.handle_keydown("ArrowRight", false, None, None, None));
        assert!(controller.error().is_none());

        // Add a short-run rail on a track segment shorter than min_segment + 2*wall and test fill_rail_run.
        let short_rail_id = horiz.id.clone();
        controller.with_session(|_| ()).unwrap();
        let short_track_id = "short-track";
        {
            let mut guard = controller.session.write();
            let session = guard.as_mut().unwrap();
            session.tracks.push(MechanicalGasketTrack {
                region_id: short_track_id.into(),
                start: Vec2 { x: 0.0, y: 0.0 },
                end: Vec2 { x: 40.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 1.0,
            });
            let mut short_rail = horiz.clone();
            short_rail.id = "short-rail".into();
            short_rail.region_id = short_track_id.into();
            short_rail.at = Vec2 { x: 20.0, y: 0.0 };
            short_rail.channel_center = Vec2 { x: 20.0, y: 2.6 };
            short_rail.length = 20.0;
            session
                .draft
                .place(PlacementItem::MagneticRail { rail: short_rail });
        }
        let short_err = controller
            .fill_rail_run("short-rail")
            .expect_err("short run fill_rail_run fails");
        assert!(short_err.contains("too short"), "{short_err}");
        assert_eq!(controller.error().as_deref(), Some(short_err.as_str()));
        assert_eq!(
            controller.rail_length_error("short-rail").as_deref(),
            Some(short_err.as_str())
        );

        // Blocked run fill_rail_run explains keepout/port/gasket obstruction.
        {
            let mut guard = controller.session.write();
            let session = guard.as_mut().unwrap();
            let mut blocker_rail = horiz.clone();
            blocker_rail.id = "blocker-rail".into();
            blocker_rail.length = 178.0;
            session
                .draft
                .place(PlacementItem::MagneticRail { rail: blocker_rail });
            session.re_evaluate();
        }
        // Insert an amber near obstacle and a self-fit MagneticFit obstacle ahead of the real blockers;
        // neither may be blamed as the run obstruction.
        {
            let mut guard = controller.session.write();
            let session = guard.as_mut().unwrap();
            if let Some(eval) = session
                .evaluations
                .iter_mut()
                .find(|eval| eval.item_id == short_rail_id)
            {
                eval.obstacles.insert(
                    0,
                    boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementObstacle {
                        blocker_id: "rail-length".into(),
                        kind: boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementObstacleKind::MagneticFit,
                        label: "SELF-FIT-LABEL-SHOULD-NOT-APPEAR".into(),
                        deficit_mm: 2.0,
                        near: false,
                        marker_pose: boardstudio_core_mechanical::mechanical::MarkerPose {
                            at: Vec2 { x: 0.0, y: 0.0 },
                            z: 0.0,
                        },
                    },
                );
                eval.obstacles.insert(
                    0,
                    boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementObstacle {
                        blocker_id: "near-only".into(),
                        kind: boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementObstacleKind::Switch,
                        label: "NEAR-LABEL-SHOULD-NOT-APPEAR".into(),
                        deficit_mm: -0.2,
                        near: true,
                        marker_pose: boardstudio_core_mechanical::mechanical::MarkerPose {
                            at: Vec2 { x: 0.0, y: 0.0 },
                            z: 0.0,
                        },
                    },
                );
            }
        }
        let blocked_err = controller
            .fill_rail_run(&short_rail_id)
            .expect_err("fully obstructed run fill_rail_run fails");
        assert!(blocked_err.contains("blocked by"), "{blocked_err}");
        assert!(
            !blocked_err.contains("NEAR-LABEL-SHOULD-NOT-APPEAR")
                && !blocked_err.contains("SELF-FIT-LABEL-SHOULD-NOT-APPEAR"),
            "{blocked_err}"
        );
        assert!(
            !blocked_err.contains("(ports, gaskets, or keepouts)"),
            "{blocked_err}"
        );
        assert_eq!(controller.error().as_deref(), Some(blocked_err.as_str()));
        assert_eq!(
            controller.rail_length_error(&short_rail_id).as_deref(),
            Some(blocked_err.as_str())
        );

        // 2. Discrete magnet snapping failure never places at an unsnapped coordinate.
        let mut mag_mech = default_mech_config("board");
        mag_mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        // The mount pins a region id that does not exist, so no closure site
        // can accept it.
        let mut missing_region = ClosureMount::new(
            ClosureMountKind::Magnet,
            Mount {
                id: "magnet:missing-region:0".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                kind: MountKind::Hole,
                hole_diameter: 3.2,
                boss_diameter: None,
                height: None,
            },
        );
        missing_region.region_id = Some("missing-region".into());
        mag_mech.closure_mounts = Some(vec![missing_region]);
        let mag_doc = TestDoc::new("magnet-unsnapped-error")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mag_mech))
            .build();
        let mag_rt = new_native_runtime();
        mag_rt.open_project(mag_doc).unwrap();
        let mag_scope = mag_rt.scope().unwrap();
        let mag_accepted = mag_rt.model().accepted.unwrap();
        controller
            .enter_from_snapshot(&mag_accepted, &mag_scope, 1, None)
            .expect("enter discrete magnet session");

        let mount_err = controller
            .set_mount_position(
                "magnet:missing-region:0",
                Collection::Closure,
                Vec2 { x: 55.0, y: 45.0 },
            )
            .expect_err("missing magnet region must reject unsnapped placement");
        assert!(mount_err.contains("eligible closure site"), "{mount_err}");
        assert_eq!(controller.error().as_deref(), Some(mount_err.as_str()));
        assert_eq!(
            controller
                .candidate("magnet:missing-region:0")
                .unwrap()
                .item
                .at(),
            Vec2 { x: 10.0, y: 10.0 }
        );

        let item_err = controller
            .set_item_position("magnet:missing-region:0", Vec2 { x: 55.0, y: 45.0 })
            .expect_err("set_item_position also rejects unsnapped magnet");
        assert_eq!(item_err, mount_err);

        // 3. Linked gasket mirror mismatch surfaces unlink message via set_item_position.
        {
            let mut guard = controller.session.write();
            let session = guard.as_mut().unwrap();
            session.tracks = vec![
                MechanicalGasketTrack {
                    region_id: "g-left".into(),
                    start: Vec2 { x: 0.0, y: 0.0 },
                    end: Vec2 { x: 40.0, y: 0.0 },
                    start_anchor: 0.0,
                    end_anchor: 1.0,
                },
                MechanicalGasketTrack {
                    region_id: "g-right".into(),
                    start: Vec2 { x: 60.0, y: 0.0 },
                    end: Vec2 { x: 80.0, y: 0.0 },
                    start_anchor: 0.0,
                    end_anchor: 1.0,
                },
            ];
            let left_support = MechanicalGasketSupport {
                id: "g-left:0".into(),
                region_id: "g-left".into(),
                outline_key: "outer".into(),
                at: Vec2 { x: 25.0, y: 0.0 },
                tangent: Vec2 { x: 1.0, y: 0.0 },
                normal: Vec2 { x: 0.0, y: 1.0 },
                anchor: 0.5,
                length: 20.0,
                width: 3.0,
                z: 0.0,
                thickness: 1.5,
                placement: None,
                fit_error: None,
                pair_id: Some("g-right:0".into()),
                mirror_axis: Some(50.0),
                unlinked: false,
            };
            let right_support = MechanicalGasketSupport {
                id: "g-right:0".into(),
                region_id: "g-right".into(),
                at: Vec2 { x: 75.0, y: 0.0 },
                pair_id: Some("g-left:0".into()),
                ..left_support.clone()
            };
            session.draft.place(PlacementItem::GasketSupport {
                support: left_support,
            });
            session.draft.place(PlacementItem::GasketSupport {
                support: right_support,
            });
        }
        let mirror_err = controller
            .set_item_position("g-left:0", Vec2 { x: 10.0, y: 0.0 })
            .expect_err("mirror track mismatch fails");
        assert!(mirror_err.contains("Mirrored partner"), "{mirror_err}");
        assert!(mirror_err.contains("unlink"), "{mirror_err}");
        assert_eq!(controller.error().as_deref(), Some(mirror_err.as_str()));
    }
}
