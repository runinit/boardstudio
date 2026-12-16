//! Pure, non-Dioxus hardware placement draft session state and operations.

use crate::battery_height_map_overlay::BatteryHeightMapKey;
use crate::case_gesture_math::{
    move_gasket_support, move_magnetic_rail, rail_length_bounds, resize_gasket_support,
    resize_magnetic_rail,
};
use crate::mechanical_settings::MountCollection as Collection;
use crate::placement_types::{
    BatteryPlacementCandidatePreview, BatteryPlacementSummary, BatteryProposalState,
    PlacementStaleReason, battery_local_exit, format_local_exit_label, same_local_exit,
};
use crate::runtime::Runtime;
use crate::shared_viewer::TransientViewSnapshot;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::battery_fit::HEIGHT_TOLERANCE_MM;
use boardstudio_core_mechanical::mechanical::battery_search::{
    BatteryReferencePose, BatterySearchOptions,
};
use boardstudio_core_mechanical::mechanical::gasket::{
    current_straight_rail_run, straight_rail_runs,
};
use boardstudio_core_mechanical::mechanical::live_interference::battery_section::BatteryVerticalSection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, MirrorPartner, PlacementDiff, PlacementDraft, PlacementEvaluation,
    PlacementEvaluator, PlacementItem, PlacementObstacleKind, partner_unavailable_label,
};
use boardstudio_core_mechanical::mechanical::{
    MechanicalInputs,
    change::MechanicalTarget,
    edit::{MechanicalEditDisposition, preview_edits},
    resolve,
};
use boardstudio_model::model::{
    BoardContours, CaseClosureSpec, ClosureMount, Contour, EditOperation, EnclosureArchitecture,
    ExteriorProfileSpec, MagneticRailAnchor, MechanicalAssembly, MechanicalBattery,
    MechanicalConfiguration, MechanicalGasketSupport, MechanicalGasketTrack, ModularAttachments,
    PartDefinition, PlateMethod, ProjectDoc, ResolvedMagneticRail, SceneDelta, Vec2,
    normalize_battery_angle_deg,
};
use boardstudio_web_runtime::captured_case::{
    captured_case_inputs_cached, effective_inputs_cached, live_clearance_snapshot_cached,
    resolved_mechanical_cached,
};
use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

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
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConstructionFingerprint {
    board_id: String,
    method: PlateMethod,
    architecture: EnclosureArchitecture,
    magnetic_rails: Option<Vec<MagneticRailAnchor>>,
    pinned_closure_mount_ids: Option<Vec<String>>,
    attachments: ModularAttachments,
    exterior_profile: ExteriorProfileSpec,
    // `[plate, plate_foam, pcb, bottom_foam, bottom, plate_to_pcb, wall, clearance]`
    dimensions: [f64; 8],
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
            dimensions: [
                config.plate_thickness,
                config.plate_foam_thickness,
                config.pcb_thickness,
                config.bottom_foam_thickness,
                config.bottom_thickness,
                config.plate_to_pcb,
                config.wall_thickness,
                config.clearance,
            ],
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

/// Resolved, scope-projected inputs shared between initial session entry and regeneration.
pub(super) struct ResolvedSessionInputs {
    pub assembly: Rc<MechanicalAssembly>,
    pub captured: Rc<(ProjectDoc, Arc<SceneDelta>)>,
    pub effective_inputs: Rc<MechanicalInputs>,
    pub evaluator: PlacementEvaluator,
    pub companion_identity: Option<HalfSceneIdentity>,
}

impl ResolvedSessionInputs {
    pub(super) fn load(
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        with_companion: bool,
    ) -> Result<Self, String> {
        let (assembly, _) =
            resolved_mechanical_cached(accepted, scope).map_err(|err| err.to_string())?;
        let captured =
            captured_case_inputs_cached(accepted, scope).map_err(|err| err.to_string())?;
        let effective_inputs =
            effective_inputs_cached(accepted, scope).map_err(|err| err.to_string())?;
        let snapshot =
            live_clearance_snapshot_cached(accepted, scope).map_err(|err| err.to_string())?;
        // Resolve the partner identity whenever a mirror pair exists so instant drags still run
        // partner battery validation, while gating companion scene rendering on `with_companion`.
        let partner_identity = HalfSceneIdentity::from_mirror_pair(&accepted.document, scope);
        let companion_identity = with_companion.then_some(partner_identity.clone()).flatten();
        let mirror = scope
            .instance_id
            .as_deref()
            .and_then(|id| MirrorPartner::for_instance(&accepted.document, id));
        let mirror_snapshot_result = mirror.as_ref().map(|mirror| {
            let partner = partner_identity.as_ref().ok_or_else(|| {
                format!("could not resolve partner half `{}`", mirror.instance_id)
            })?;
            let partner_scope = Scope {
                board_id: partner.board_id.clone(),
                instance_id: Some(partner.half_id.clone()),
                ..scope.clone()
            };
            live_clearance_snapshot_cached(accepted, &partner_scope)
                .map(|snap| (*snap).clone())
                .map_err(|err| err.to_string())
        });
        let mut evaluator = PlacementEvaluator::from_snapshot(
            (*snapshot).clone(),
            &captured.0,
            &effective_inputs.configuration,
        )
        .with_mirror(mirror);
        if let Some(result) = mirror_snapshot_result {
            evaluator = evaluator.with_mirror_snapshot_result(result);
        }
        Ok(Self {
            assembly,
            captured,
            effective_inputs,
            evaluator,
            companion_identity,
        })
    }
}

/// Active scoped placement editing state.
#[derive(Clone, Debug)]
pub(crate) struct PlacementDraftSession {
    pub mode: DraftCommitMode,
    /// Items an instant drag evaluates: the dragged one and its linked gasket
    /// pair. A deferred session evaluates the whole draft.
    pub(super) focus_ids: Vec<String>,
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
    pub mirror_transform: Option<[f64; 16]>,
    pub companion_identity: Option<HalfSceneIdentity>,
    pub selected_id: Option<String>,
    pub stale: Option<PlacementStaleReason>,
    pub view_snapshot: Option<TransientViewSnapshot>,
    pub entry_edit_group: usize,
    pub layer_slice_enabled: bool,
    pub battery_proposal: BatteryProposalState,
    pub battery_section_open: bool,
    pub battery_section: Option<BatteryVerticalSection>,
}

fn current_gasket_supports(draft: &PlacementDraft) -> Vec<MechanicalGasketSupport> {
    draft
        .candidates
        .iter()
        .filter_map(|candidate| match &candidate.item {
            PlacementItem::GasketSupport { support } => Some(support.clone()),
            _ => None,
        })
        .collect()
}

fn place_updated_gasket_supports(
    draft: &mut PlacementDraft,
    item_id: &str,
    op: impl FnOnce(&[MechanicalGasketSupport]) -> Result<Vec<MechanicalGasketSupport>, String>,
    changed: impl Fn(&MechanicalGasketSupport, &MechanicalGasketSupport) -> bool,
) -> Result<(), String> {
    let current = current_gasket_supports(draft);
    for next in op(&current)? {
        let old = current.iter().find(|old| old.id == next.id);
        if next.id == item_id || old.is_none_or(|old| changed(old, &next)) {
            draft.place(PlacementItem::GasketSupport { support: next });
        }
    }
    Ok(())
}

impl PlacementDraftSession {
    fn from_inputs(
        mode: DraftCommitMode,
        focus_ids: Vec<String>,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        inputs: ResolvedSessionInputs,
        draft_override: Option<PlacementDraft>,
    ) -> Self {
        let (target, owner_id) = crate::mechanical_target_for_scope(scope);
        let config = inputs.effective_inputs.configuration.clone();
        let base_draft = PlacementDraft::from_accepted(&config, &inputs.assembly);
        let draft = match draft_override {
            Some(mut draft) => {
                draft.sync_closure_metadata_from(&base_draft);
                draft
            }
            None => base_draft.clone(),
        };
        let mut session = Self {
            mode,
            focus_ids,
            scope: scope.clone(),
            base_token: accepted.token,
            base_revision: accepted.document.revision,
            base_construction: ConstructionFingerprint::from_configuration(&config),
            target,
            owner_id,
            half_label: half_label_for_scope(&accepted.document, scope),
            base_draft,
            draft,
            evaluations: Vec::new(),
            evaluator: inputs.evaluator,
            tracks: inputs.assembly.gasket_tracks.clone(),
            config,
            part_references: inputs
                .captured
                .0
                .parts
                .iter()
                .filter(|part| !part.reference.trim().is_empty())
                .map(|part| (part.id.clone(), part.reference.clone()))
                .collect(),
            mirror_transform: inputs.companion_identity.as_ref().map(|id| id.transform),
            companion_identity: inputs.companion_identity,
            selected_id: None,
            stale: None,
            view_snapshot: None,
            entry_edit_group: 0,
            layer_slice_enabled: true,
            battery_proposal: BatteryProposalState::Idle,
            battery_section_open: false,
            battery_section: None,
        };
        session.re_evaluate();
        session
    }

    pub(super) fn refresh_from(
        &mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        inputs: ResolvedSessionInputs,
        draft_override: Option<PlacementDraft>,
    ) {
        let selected_id = self.selected_id.take();
        let focus_ids = std::mem::take(&mut self.focus_ids);
        let mut next = Self::from_inputs(
            self.mode,
            focus_ids,
            accepted,
            scope,
            inputs,
            draft_override,
        );
        next.entry_edit_group = self.entry_edit_group;
        next.layer_slice_enabled = self.layer_slice_enabled;
        next.battery_section_open = self.battery_section_open;
        next.view_snapshot = self.view_snapshot.take();
        next.selected_id = selected_id.filter(|id| next.draft.get(id).is_some());
        *self = next;
    }

    pub(super) fn active_layer_z_mm(&self) -> Option<f32> {
        let focus = self.selected_id.as_ref().or_else(|| self.focus_ids.first());
        crate::case_live_preview::session_layer_slice_z_mm(self, focus.map(String::as_str))
    }

    pub(crate) fn default_item_id_for_group(&self, edit_group: usize) -> Option<String> {
        self.draft
            .candidates
            .iter()
            .find(|candidate| {
                matches!(
                    (edit_group, &candidate.item),
                    (0, PlacementItem::GasketSupport { .. })
                        | (
                            1,
                            PlacementItem::Mount { .. } | PlacementItem::MagneticRail { .. }
                        )
                        | (2, PlacementItem::Battery { .. })
                )
            })
            .map(|candidate| candidate.item.id().to_owned())
    }

    pub(super) fn rotate_battery_by(&mut self, delta_deg: f64) -> Result<(), String> {
        let Some(battery) = self.draft.battery() else {
            return Err("The battery is no longer part of this case.".to_owned());
        };
        if !self
            .draft
            .set_battery_pose(battery.at, battery.angle_deg + delta_deg)
        {
            return Err("Battery rotation must be finite.".to_owned());
        }
        self.re_evaluate();
        Ok(())
    }

    pub(super) fn add_focus(&mut self, id: String) {
        self.focus_ids.push(id);
        self.re_evaluate();
    }

    pub(crate) fn re_evaluate(&mut self) {
        self.battery_proposal = BatteryProposalState::Idle;
        self.evaluations = match self.mode {
            DraftCommitMode::SessionDeferred => self.evaluator.evaluate_draft(&self.draft),
            DraftCommitMode::InstantOnRelease => self
                .focus_ids
                .iter()
                .filter_map(|id| self.draft.get(id))
                .map(|candidate| self.evaluator.evaluate_item(&self.draft, &candidate.item))
                .collect(),
        };
        self.battery_section = (self.mode == DraftCommitMode::SessionDeferred)
            .then(|| {
                self.evaluation_for(BATTERY_ITEM_ID)
                    .and_then(|eval| self.evaluator.project_battery_section(&self.draft, eval))
            })
            .flatten();
    }

    pub(crate) fn battery_height_map_key(&self) -> Option<BatteryHeightMapKey> {
        let battery = self.draft.battery()?;
        let mut rev = self.base_revision.rotate_left(17) ^ self.base_token.0;
        if let Some(instance) = self.scope.instance_id.as_deref() {
            for &b in instance.as_bytes() {
                rev = rev.rotate_left(5) ^ u64::from(b);
            }
        }
        Some(BatteryHeightMapKey::from_inputs(
            rev,
            &self.config,
            self.evaluator.accepted_enclosure_height_mm(),
            &self.draft,
            battery,
        ))
    }

    pub(crate) fn battery_summary(&self) -> Option<BatteryPlacementSummary> {
        BatteryPlacementSummary::project(
            &self.draft,
            &self.evaluations,
            self.evaluator.accepted_enclosure_height_mm(),
            &self.part_references,
            &self.config.architecture,
            self.stale.as_ref(),
        )
    }

    pub(crate) fn is_battery_blocked(&self) -> bool {
        self.battery_summary()
            .is_some_and(|summary| summary.blocked)
    }

    /// Evaluate candidate poses on the current half & draft peers without
    /// modifying the draft, publishing a preview/reason in `battery_proposal`.
    pub(super) fn find_thinner_battery_placement(&mut self) -> Result<(), String> {
        if let Some(stale) = &self.stale {
            return Err(stale.message.clone());
        }
        let Some(current_battery) = self.draft.battery().cloned() else {
            return Err("The battery is no longer part of this case.".to_owned());
        };
        let from_blocked = self.is_battery_blocked();
        let current_height_mm = if from_blocked {
            None
        } else {
            self.evaluation_for(BATTERY_ITEM_ID)
                .and_then(|eval| eval.battery_fit.as_ref())
                .map(|fit| fit.enclosure_height_mm)
                .filter(|height| height.is_finite())
        };
        let accepted_height_mm = self
            .evaluator
            .accepted_enclosure_height_mm()
            .filter(|h| h.is_finite());

        let options = BatterySearchOptions {
            size: current_battery.size,
            cable_width: current_battery.cable_width,
            reference_pose: Some(BatteryReferencePose {
                at: current_battery.at,
                angle_deg: current_battery.angle_deg,
                cable_exit: current_battery.cable_exit,
            }),
            allowed_angles_deg: None,
            locked_local_exit: None,
            recess_in_wedge: current_battery.recess_in_wedge,
            follow_underside: current_battery.follow_underside,
            recess_in_floor: current_battery.recess_in_floor,
            search_margin_mm: self.config.clearance.max(0.5),
            preset: current_battery.preset.clone(),
            allow_dimension_swap: false,
        };
        let outcome = self
            .evaluator
            .find_best_battery_placement(&self.draft, &options, None);
        let evaluated_count = outcome.stats.exact_solves;

        let Some(winner) = outcome.best else {
            let reason = if from_blocked {
                format!(
                    "Evaluated {evaluated_count} placements; no feasible placement clears all obstacles and enclosure constraints."
                )
            } else {
                format!(
                    "Evaluated {evaluated_count} placements; no alternative improved cleanly over the current placement."
                )
            };
            self.battery_proposal = BatteryProposalState::NoFeasibleFit { reason };
            return Ok(());
        };

        if let Some(current_h) = current_height_mm
            && winner.fit.enclosure_height_mm >= current_h - HEIGHT_TOLERANCE_MM
        {
            self.battery_proposal = BatteryProposalState::NoImprovement {
                reason: format!(
                    "Current pose is already as thin as the best evaluated fit ({current_h:.1} mm across {evaluated_count} candidates)."
                ),
            };
            return Ok(());
        }

        let from_angle_deg = normalize_battery_angle_deg(current_battery.angle_deg);
        let to_angle_deg = normalize_battery_angle_deg(winner.battery.angle_deg);
        let angle_changed = normalize_battery_angle_deg(to_angle_deg - from_angle_deg).abs() > 1e-3;
        let current_local_exit = battery_local_exit(&current_battery);
        let next_local_exit = battery_local_exit(&winner.battery);
        let from_exit_label = format_local_exit_label(current_local_exit);
        let to_exit_label = format_local_exit_label(next_local_exit);
        let exit_changed = !same_local_exit(current_local_exit, next_local_exit);
        let height_saving_mm =
            current_height_mm.map(|h| (h - winner.fit.enclosure_height_mm).max(0.0));
        let enclosure_height_mm = winner.fit.enclosure_height_mm;

        self.battery_proposal = BatteryProposalState::Candidate(BatteryPlacementCandidatePreview {
            battery: winner.battery,
            fit: winner.fit,
            enclosure_height_mm,
            accepted_height_mm,
            current_height_mm,
            height_saving_mm,
            from_blocked,
            from_angle_deg,
            to_angle_deg,
            angle_changed,
            from_exit_label,
            to_exit_label,
            exit_changed,
            min_clearance_mm: winner.min_clearance_mm,
            displacement_mm: winner.displacement_mm,
            evaluated_count,
        });
        Ok(())
    }

    /// Stage the currently proposed battery candidate into the placement draft
    /// (preserving all peer edits; Apply remains the only commit).
    pub(super) fn accept_battery_proposal(&mut self) -> Result<(), String> {
        let proposal = std::mem::take(&mut self.battery_proposal);
        match proposal {
            BatteryProposalState::Candidate(preview) => self.set_battery(preview.battery),
            _ => Err("No candidate battery placement is ready to accept.".to_owned()),
        }
    }

    pub(super) fn dismiss_battery_proposal(&mut self) {
        self.battery_proposal = BatteryProposalState::Idle;
    }

    pub(super) fn set_battery_section_open(&mut self, open: bool) {
        if self.stale.is_some() {
            self.battery_section_open = false;
            return;
        }
        self.battery_section_open = open;
    }

    pub(crate) fn has_companion_half(&self) -> bool {
        self.companion_identity.is_some()
    }

    pub(crate) fn evaluation_for(&self, id: &str) -> Option<&PlacementEvaluation> {
        self.evaluations.iter().find(|eval| eval.item_id == id)
    }

    fn get_rail(&self, item_id: &str) -> Result<ResolvedMagneticRail, String> {
        match self.draft.get(item_id).map(|c| &c.item) {
            Some(PlacementItem::MagneticRail { rail }) => Ok(rail.clone()),
            _ => Err("The selected magnetic rail is no longer available.".to_owned()),
        }
    }

    /// Stage a battery pose in the draft (pinning it) and re-evaluate.
    pub(super) fn set_battery(&mut self, battery: MechanicalBattery) -> Result<(), String> {
        if self.draft.battery().is_none() {
            return Err("The battery is no longer part of this case.".to_owned());
        }
        self.draft.place(PlacementItem::Battery { battery });
        self.re_evaluate();
        Ok(())
    }

    /// Resize one gasket support to a discrete cut length (min 20 mm, 10 mm step),
    /// mirroring its linked pair when linked, and pin it in the draft.
    pub(super) fn set_gasket_support_length(
        &mut self,
        item_id: &str,
        length_mm: f64,
    ) -> Result<(), String> {
        place_updated_gasket_supports(
            &mut self.draft,
            item_id,
            |current| resize_gasket_support(length_mm, item_id, current),
            |old, next| (old.length - next.length).abs() > 1e-9,
        )?;
        self.re_evaluate();
        Ok(())
    }

    /// Unlink a gasket support from its mirrored pair inside the active draft.
    pub(super) fn unlink_gasket_support(&mut self, item_id: &str) -> Result<(), String> {
        let Some(PlacementItem::GasketSupport { support }) =
            self.draft.get(item_id).map(|c| &c.item)
        else {
            return Err("The selected gasket support is no longer available.".to_owned());
        };
        if support.unlinked {
            return Err("The selected gasket support is already unlinked.".to_owned());
        }
        let (id, pair_id) = (support.id.clone(), support.pair_id.clone());
        for mut s in current_gasket_supports(&self.draft) {
            if !s.unlinked
                && (s.id == id
                    || pair_id.as_deref() == Some(s.id.as_str())
                    || s.pair_id.as_deref() == Some(id.as_str()))
            {
                s.unlinked = true;
                self.draft
                    .place(PlacementItem::GasketSupport { support: s });
            }
        }
        self.re_evaluate();
        Ok(())
    }

    /// Adjust one magnetic rail's length (clamped to its straight run) and pin it.
    pub(super) fn set_rail_length(&mut self, item_id: &str, length_mm: f64) -> Result<(), String> {
        if !length_mm.is_finite() || length_mm <= 0.0 {
            return Err("Rail length must be a positive finite number.".to_owned());
        }
        let rail = self.get_rail(item_id)?;
        let (min_len, min_wall) = magnetic_rail_limits(&self.config);
        let next = resize_magnetic_rail(&rail, length_mm, &self.tracks, min_len, min_wall)
            .ok_or_else(|| "No straight perimeter run matches this magnetic rail.".to_owned())?;
        self.draft.place(PlacementItem::MagneticRail { rail: next });
        self.re_evaluate();
        Ok(())
    }

    /// Expand one magnetic rail to fill the clear span along its straight run.
    pub(super) fn fill_rail_run(&mut self, item_id: &str) -> Result<(), String> {
        let rail = self.get_rail(item_id)?;
        let next = self
            .evaluator
            .fill_rail_run(&self.draft, &rail)
            .ok_or_else(|| explain_fill_rail_run_failure(self, &rail))?;
        self.draft.place(PlacementItem::MagneticRail { rail: next });
        self.re_evaluate();
        Ok(())
    }

    /// Remove a magnetic rail from the draft (recording a suppressed anchor so Apply keeps it removed).
    pub(super) fn remove_rail(&mut self, item_id: &str) -> Result<(), String> {
        let _ = self.get_rail(item_id)?;
        if !self.draft.remove(item_id) {
            return Err("Could not remove the selected magnetic rail.".to_owned());
        }
        if self.selected_id.as_deref() == Some(item_id) {
            self.selected_id = None;
        }
        self.re_evaluate();
        Ok(())
    }

    /// Valid `(min_mm, max_mm, current_mm)` rail length bounds on its straight run.
    pub(super) fn rail_length_bounds(&self, item_id: &str) -> Option<(f64, f64, f64)> {
        let rail = self.get_rail(item_id).ok()?;
        let (min_len, min_wall) = magnetic_rail_limits(&self.config);
        rail_length_bounds(&rail, &self.tracks, min_len, min_wall)
    }

    /// Move a specific mount (disambiguated by collection + id) in the draft and re-evaluate.
    pub(super) fn set_mount_position(
        &mut self,
        id: &str,
        collection: Collection,
        point: Vec2,
    ) -> Result<(), String> {
        if !point.is_finite() {
            return Err("Mount position must be finite.".to_owned());
        }
        let idx = self
            .draft
            .candidates
            .iter()
            .position(|c| {
                matches!(
                    &c.item,
                    PlacementItem::Mount { mount, collection: col }
                        if mount.id == id && *col == collection
                )
            })
            .ok_or_else(|| "The selected mount is no longer available.".to_owned())?;
        let point = resolve_mount_target_point(self, id, collection, point)?;
        if let Some(slot) = self.draft.candidates.get_mut(idx)
            && let PlacementItem::Mount { mount, .. } = &mut slot.item
        {
            mount.at = point;
            slot.pinned = true;
        }
        self.re_evaluate();
        Ok(())
    }

    /// Move an item in the draft (pinning it) and re-evaluate synchronously.
    /// Gasket supports project onto their resolved `gasket_tracks` and mirror linked pairs.
    pub(super) fn set_item_position(&mut self, id: &str, point: Vec2) -> Result<(), String> {
        if !point.is_finite() {
            return Err("Position must be finite.".to_owned());
        }
        let existing = self
            .draft
            .get(id)
            .map(|c| c.item.clone())
            .ok_or_else(|| "The selected hardware item is no longer available.".to_owned())?;
        match existing {
            PlacementItem::Mount { mount, collection } => {
                return self.set_mount_position(&mount.id, collection, point);
            }
            PlacementItem::GasketSupport { .. } => {
                place_updated_gasket_supports(
                    &mut self.draft,
                    id,
                    |current| move_gasket_support(point, id, current, &self.tracks),
                    |old, next| (old.anchor - next.anchor).abs() > 1e-7,
                )?;
            }
            PlacementItem::MagneticRail { rail } => {
                let (_, min_wall) = magnetic_rail_limits(&self.config);
                let next = move_magnetic_rail(point, &rail, &self.tracks, min_wall)
                    .ok_or_else(|| "No valid straight perimeter run here.".to_owned())?;
                self.draft.place(PlacementItem::MagneticRail { rail: next });
            }
            PlacementItem::Battery { battery } => {
                self.draft.set_battery_pose(point, battery.angle_deg);
            }
        }
        self.re_evaluate();
        Ok(())
    }

    /// Nudge the currently selected placement item by `(dx_mm, dy_mm)` and re-evaluate.
    /// Magnetic rails nudge along their perimeter track tangent.
    pub(super) fn nudge_selected(&mut self, dx_mm: f64, dy_mm: f64) -> Result<(), String> {
        let id = self
            .selected_id
            .clone()
            .ok_or_else(|| "Select a hardware item before nudging.".to_owned())?;
        let item = &self
            .draft
            .get(&id)
            .ok_or_else(|| "The selected hardware item is no longer available.".to_owned())?
            .item;
        let delta = match item {
            PlacementItem::MagneticRail { rail } => {
                let proj = dx_mm * rail.tangent.x + dy_mm * rail.tangent.y;
                if proj.abs() <= 1e-9 {
                    return Err("Nudge magnetic rails along their perimeter edge.".to_owned());
                }
                let step = dx_mm.hypot(dy_mm) * proj.signum();
                Vec2 {
                    x: rail.tangent.x * step,
                    y: rail.tangent.y * step,
                }
            }
            _ => Vec2 { x: dx_mm, y: dy_mm },
        };
        let cur = item.at();
        let target = Vec2 {
            x: cur.x + delta.x,
            y: cur.y + delta.y,
        };
        self.set_item_position(&id, target)
    }

    /// Regenerate all unpinned items around pinned ones, resolving fresh suggestions
    /// from Core against `accepted` and clearing stale flags if base updated.
    pub(super) fn regenerate_unpinned(
        &mut self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<(), String> {
        let loaded = ResolvedSessionInputs::load(
            accepted,
            scope,
            self.mode == DraftCommitMode::SessionDeferred,
        )?;
        let board_contours = board_contours_for_scope(&loaded.captured.1.board_contours, scope);
        let (suggestions, generated_closures) = build_regeneration_suggestions(
            &loaded.captured.0,
            board_contours,
            &loaded.effective_inputs.configuration,
            &loaded.assembly,
            self.draft.removed_rails(),
        );
        let mut regenerated = self
            .draft
            .regenerate_unpinned(&loaded.evaluator, suggestions);
        regenerated.adopt_generated_closures(
            &loaded.effective_inputs.configuration.architecture,
            generated_closures,
        );
        self.refresh_from(accepted, scope, loaded, Some(regenerated));
        Ok(())
    }

    /// Freeze the checked edits, not the whole session and its geometry.
    pub(super) fn prepare_commit(
        &mut self,
        accepted: Option<&AcceptedSnapshot>,
        mounting_hole: Option<&PartDefinition>,
    ) -> Result<Option<EditResolver>, String> {
        let diff = self.diff();
        // A drag back to its start can leave a pin but must not write it.
        if self.mode == DraftCommitMode::InstantOnRelease && !diff.summary.has_changes() {
            return Ok(None);
        }
        let accepted =
            accepted.ok_or_else(|| "No accepted project snapshot is open.".to_owned())?;
        if let Some(reason) = evaluate_freshness(self, accepted, &self.scope) {
            self.stale = Some(reason.clone());
            return Err(reason.message);
        }
        if let Some(reason) = self.commit_block_reason_for(&diff, None) {
            return Err(reason);
        }
        let candidate_floor_z = self.evaluator.candidate_floor_z(&self.draft);
        let edits = diff.commit_edits(&self.target, mounting_hole, candidate_floor_z)?;
        if edits.is_empty() {
            return Ok(None);
        }
        let (base_revision, owner_id) = (self.base_revision, self.owner_id.clone());
        let resolver =
            EditResolver::new("hardware-placement", move |current: &AcceptedSnapshot| {
                if current.document.revision != base_revision {
                    return Resolution::Retire(
                        "The keyboard changed before Apply completed; review placement and retry."
                            .into(),
                    );
                }
                match preview_edits(
                    &current.document,
                    &current.scene.board_contours,
                    base_revision,
                    &edits,
                )
                .as_ref()
                .map(|p| p.disposition)
                {
                    Ok(MechanicalEditDisposition::Unchanged) => Resolution::Unchanged,
                    Ok(MechanicalEditDisposition::Retire) => {
                        Resolution::Retire("The mechanical target is no longer available.".into())
                    }
                    _ => Resolution::submit(
                        vec![owner_id.clone()],
                        EditOperation::ApplyMechanicalEdits {
                            edits: edits.clone(),
                        },
                    ),
                }
            });
        Ok(Some(resolver))
    }

    pub(crate) fn diff(&self) -> PlacementDiff<'_> {
        self.draft.changes_since(&self.base_draft)
    }

    pub(crate) fn commit_block_reason(&self) -> Option<String> {
        let diff = self.diff();
        self.commit_block_reason_for(&diff, None)
    }

    /// The toolbar already projects fit for display. Submissions always check
    /// the current session and need fit only for an affected battery.
    pub(crate) fn commit_block_reason_for(
        &self,
        diff: &PlacementDiff<'_>,
        projected: Option<&BatteryPlacementSummary>,
    ) -> Option<String> {
        if let Some(stale) = &self.stale {
            return Some(stale.message.clone());
        }
        if diff.summary.affects(BATTERY_ITEM_ID) {
            let fresh;
            let summary = match projected {
                Some(summary) => Some(summary),
                None => {
                    fresh = self.battery_summary();
                    fresh.as_ref()
                }
            };
            if summary.is_none_or(|s| s.blocked || s.incomplete) {
                return Some(summary.map_or_else(
                    || "Battery fit evaluation is incomplete.".to_owned(),
                    |s| s.status_label.clone(),
                ));
            }
        }
        // Untouched obstructions in the saved design never hold up unrelated edits.
        for eval in &self.evaluations {
            if diff.summary.affects(&eval.item_id)
                && let Some(obstacle) = eval.obstacles.iter().find(|o| !o.near)
            {
                return Some(crate::case_live_preview::format_obstacle_summary(obstacle));
            }
        }
        if let (Some(mirror), Some(err)) = (
            self.evaluator.mirror(),
            self.evaluator.partner_validation_error(),
        ) && diff.affects_partner(mirror)
        {
            return Some(partner_unavailable_label(err));
        }
        None
    }
}

/// Capture the accepted case inputs for `scope` into a fresh draft.
pub(super) fn open_session(
    mode: DraftCommitMode,
    focus_ids: Vec<String>,
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    edit_group: usize,
    view_snapshot: Option<TransientViewSnapshot>,
) -> Result<PlacementDraftSession, String> {
    let inputs =
        ResolvedSessionInputs::load(accepted, scope, mode == DraftCommitMode::SessionDeferred)?;
    let mut session =
        PlacementDraftSession::from_inputs(mode, focus_ids, accepted, scope, inputs, None);
    session.entry_edit_group = edit_group;
    if mode == DraftCommitMode::SessionDeferred {
        session.selected_id = session.default_item_id_for_group(edit_group);
    }
    session.view_snapshot = view_snapshot;
    Ok(session)
}

/// Dispatch only after the session signal has been released.
pub(super) fn commit_prepared_placement(
    runtime: &Rc<Runtime>,
    resolver: Option<EditResolver>,
) -> Result<PlacementApplyOutcome, String> {
    let Some(resolver) = resolver else {
        return Ok(PlacementApplyOutcome::Unchanged);
    };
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
    if collection == Collection::Closure
        && matches!(
            session.config.architecture,
            EnclosureArchitecture::Gasket { .. }
        )
    {
        session
            .evaluator
            .snap_closure_site(id, point)
            .ok_or_else(|| "No eligible closure site is available for this region.".to_owned())
    } else {
        Ok(point)
    }
}

fn explain_fill_rail_run_failure(
    session: &PlacementDraftSession,
    rail: &ResolvedMagneticRail,
) -> String {
    let runs = straight_rail_runs(&rail.region_id, &session.tracks);
    let Some((run, _)) = current_straight_rail_run(rail, &runs) else {
        return "No straight perimeter run matches this magnetic rail.".to_owned();
    };
    let (min_len, min_wall) = magnetic_rail_limits(&session.config);
    let (min_wall, min_segment) = (min_wall.max(0.0), min_len.max(rail.channel_width).max(0.1));
    if run.span + 1e-9 < min_segment + 2.0 * min_wall {
        return format!(
            "Straight run ({:.1} mm) is too short for the {min_segment:.1} mm minimum rail plus {min_wall:.1} mm corner walls.",
            run.span
        );
    }
    let reason = session
        .evaluation_for(&rail.id)
        .and_then(|eval| {
            eval.obstacles.iter().find(|o| {
                !o.near
                    && !matches!(
                        o.kind,
                        PlacementObstacleKind::MagneticFit | PlacementObstacleKind::CaseExterior
                    )
            })
        })
        .map_or("ports, gaskets, or keepouts", |o| o.label.as_str());
    format!("No clear {min_segment:.1} mm span along this straight run — blocked by {reason}.")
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

pub(super) fn evaluate_freshness(
    session: &PlacementDraftSession,
    accepted: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<PlacementStaleReason> {
    let (message, construction_changed) = if accepted.session_epoch != session.scope.session_epoch
        || accepted.document.id != session.scope.document_id
        || scope.board_id != session.scope.board_id
        || scope.instance_id != session.scope.instance_id
    {
        (
            "The active board or workspace scope changed externally; regenerate or cancel placement."
                .to_owned(),
            true,
        )
    } else if effective_inputs_cached(accepted, scope).is_ok_and(|inputs| {
        ConstructionFingerprint::from_configuration(&inputs.configuration)
            != session.base_construction
    }) {
        (
            "Case construction or mounting style changed externally; regenerate unpinned locations or cancel."
                .to_owned(),
            true,
        )
    } else if accepted.document.revision != session.base_revision
        || accepted.token != session.base_token
    {
        let dir = if accepted.document.revision < session.base_revision {
            " (via Undo)"
        } else {
            ""
        };
        (
            format!(
                "The document changed externally{dir}; regenerate or cancel placement before applying."
            ),
            false,
        )
    } else {
        return None;
    };
    Some(PlacementStaleReason {
        message,
        base_revision: session.base_revision,
        current_revision: accepted.document.revision,
        construction_changed,
    })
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
pub(super) fn build_regeneration_suggestions(
    effective_doc: &ProjectDoc,
    board_contours: &[Contour],
    current_config: &MechanicalConfiguration,
    current_assembly: &MechanicalAssembly,
    suppressed_rails: &[MagneticRailAnchor],
) -> (Vec<PlacementItem>, Vec<ClosureMount>) {
    let mut synthetic_doc = effective_doc.clone();
    synthetic_doc.mechanical_auto = true;
    synthetic_doc.mechanical = Some(MechanicalConfiguration {
        mounts: Vec::new(),
        closure_mounts: None,
        gasket_supports: Vec::new(),
        magnetic_rails: (!suppressed_rails.is_empty()).then(|| suppressed_rails.to_vec()),
        pinned_closure_mount_ids: None,
        ..current_config.clone()
    });
    let fresh = resolve(&synthetic_doc, board_contours);
    let suspension = if !fresh.suggested_suspension_mounts.is_empty() {
        fresh.suggested_suspension_mounts
    } else if !current_config.architecture.is_gasket() {
        current_config.mounts.clone()
    } else {
        Vec::new()
    };
    let is_rail_closure = matches!(
        current_config.architecture,
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::MagneticRails { .. },
            ..
        }
    );
    let closures = if is_rail_closure {
        Vec::new()
    } else if !fresh.suggested_mounts.is_empty() || !fresh.generation_blocked {
        fresh.suggested_mounts
    } else {
        current_config
            .effective_closure_mounts()
            .unwrap_or_else(|| current_assembly.suggested_mounts.clone())
    };
    let supports = if !fresh.gasket_supports.is_empty() {
        fresh.gasket_supports
    } else {
        current_assembly.gasket_supports.clone()
    };
    let rails = if !fresh.magnetic_rails.is_empty()
        || (!fresh.generation_blocked && (is_rail_closure || !suppressed_rails.is_empty()))
    {
        fresh.magnetic_rails
    } else {
        current_assembly.magnetic_rails.clone()
    };
    let mut suggestions: Vec<PlacementItem> = suspension
        .into_iter()
        .map(|mount| PlacementItem::Mount {
            mount,
            collection: Collection::Suspension,
        })
        .collect();
    for closure in &closures {
        suggestions.push(PlacementItem::Mount {
            mount: closure.mount.clone(),
            collection: Collection::Closure,
        });
    }
    for support in supports {
        suggestions.push(PlacementItem::GasketSupport { support });
    }
    for rail in rails {
        suggestions.push(PlacementItem::MagneticRail { rail });
    }
    (suggestions, closures)
}
