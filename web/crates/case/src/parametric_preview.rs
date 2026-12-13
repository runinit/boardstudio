//! Latest-wins controller for continuous parametric slider previews.
//!
//! [`CaseParametricPreviewController`] drives
//! [`Runtime::request_parametric_preview`](boardstudio_web_runtime::Runtime::request_parametric_preview)
//! from [`ParametricSliderField`](boardstudio_web_ui_shared::inspector_fields::ParametricSliderField)
//! ticks: one request in flight at a time, the newest patch queued while it
//! runs, pacing purely by worker round-trip (zero fixed timers). Each answered
//! frame is overlaid onto the settled scene's meshes by body id as a
//! `FastPreview` [`CadScene`](crate::runtime::CadScene) — never touching
//! `WARM_POOL` / `WARM_BASE_SCENE` (fast-preview scenes stay unkeyed) and never
//! entering STEP/STL export input — and retained across pointer-up until the
//! single commit's settled scene lands.
use crate::case_generation_lifecycle::CaseSceneFidelity;
use crate::runtime::{CadScene, Runtime};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_web_runtime::{MechanicalPreviewPatch, ParametricPreviewFrame};
use boardstudio_web_ui_model::ScopedOwner;
use dioxus::prelude::*;
use std::rc::Rc;

/// Single-in-flight latest-wins request loop: at most one worker request is
/// armed; a newer patch while one runs replaces the queued patch (latest
/// wins). [`PreviewLoop::finish`] matches the armed sequence so stale,
/// cancelled, or superseded responses never touch the viewport.
#[derive(Clone, Debug, Default, PartialEq)]
struct PreviewLoop {
    next_seq: u64,
    in_flight: Option<u64>,
    queued: Option<MechanicalPreviewPatch>,
}

/// Outcome of [`PreviewLoop::finish`]: stale responses are dropped, an idle
/// loop waits for the next tick, and a drained patch must be sent right away
/// (pacing still comes from the round-trip that just completed).
#[derive(Clone, Debug, PartialEq)]
enum FinishOutcome {
    Stale,
    Idle,
    Drain(MechanicalPreviewPatch),
}

impl PreviewLoop {
    /// Arm `patch` for send (`Some`), or queue it behind the armed request
    /// (`None`, replacing any older queued patch).
    fn begin(&mut self, patch: MechanicalPreviewPatch) -> Option<(u64, MechanicalPreviewPatch)> {
        if self.in_flight.is_some() {
            self.queued = Some(patch);
            return None;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.in_flight = Some(seq);
        Some((seq, patch))
    }

    /// Disarm `seq`: stale sequences report [`FinishOutcome::Stale`]; the
    /// matching sequence disarms and yields any queued patch for immediate
    /// re-send.
    fn finish(&mut self, seq: u64) -> FinishOutcome {
        if self.in_flight != Some(seq) {
            return FinishOutcome::Stale;
        }
        self.in_flight = None;
        self.queued
            .take()
            .map_or(FinishOutcome::Idle, FinishOutcome::Drain)
    }

    /// Disarm the loop and drop any queued patch: scope moves, Escape, failed
    /// commits, and unmount all funnel here so late worker responses are
    /// ignored by sequence mismatch.
    fn cancel(&mut self) {
        self.in_flight = None;
        self.queued = None;
    }
}

/// A preview frame retained for display: the overlay scene plus the accepted
/// revision it was evaluated against.
#[derive(Clone)]
pub(crate) struct RetainedPreview {
    pub scene: Rc<CadScene>,
    pub base_revision: u64,
}

/// Overlay a preview frame onto the settled scene's meshes by body id: frame
/// buffers replace settled buffers for matching ids while settled-only
/// bodies are kept verbatim (the Tier 1 frame always carries the full set).
/// Body roles, explosion groups, layer labels, and the prepared IR stay
/// shared with the settled scene, so only float buffers are new; fidelity is
/// `FastPreview` so the warm-scene key stays `None` and the pool is never
/// polluted.
pub(crate) fn overlay_preview_scene(
    settled: &CadScene,
    frame: &ParametricPreviewFrame,
) -> Rc<CadScene> {
    let mut bodies = Vec::with_capacity(settled.result.bodies.len().max(frame.bodies.len()));
    for body in &settled.result.bodies {
        let mut next = body.clone();
        if let Some(preview) = frame.bodies.iter().find(|preview| preview.id == body.id) {
            next.positions = preview.positions.clone();
            next.normals = preview.normals.clone();
            next.edge_starts = preview.edge_starts.clone();
            next.edge_ends = preview.edge_ends.clone();
        }
        bodies.push(next);
    }
    // The Tier 1 frame always carries the full body set, so frame-only ids
    // cannot occur; settled-only ids are kept verbatim above.
    let mut result = settled.result.clone();
    result.bodies = bodies;
    let mechanical = settled.mechanical.as_ref().map(|assembly| {
        let mut next = (**assembly).clone();
        next.battery = frame.battery.clone();
        next.battery_pose = frame.battery_pose;
        next.stack.clone_from(&frame.stack);
        Rc::new(next)
    });
    Rc::new(CadScene {
        scope: settled.scope.clone(),
        token: settled.token,
        snapshot: settled.snapshot.clone(),
        result,
        prepared: settled.prepared.clone(),
        physical_fingerprint: settled.physical_fingerprint,
        mechanical,
        fidelity: CaseSceneFidelity::FastPreview,
        contours: settled.contours.clone(),
    })
}

/// Dioxus controller owning the scrub lifecycle: exactly one armed guard
/// ([`PreviewLoop::in_flight`]) across the worker await, cancelled on scope
/// moves, failed commits, Escape, and unmount. The retained overlay survives
/// pointer-up until the commit's settled scene lands. All state lives in
/// signals so the struct stays `Copy` like its placement-draft sibling.
#[derive(Clone, Copy)]
pub(crate) struct CaseParametricPreviewController {
    runtime: Signal<Option<Rc<Runtime>>>,
    loop_state: Signal<PreviewLoop>,
    preview: Signal<Option<RetainedPreview>>,
    scrub_active: Signal<bool>,
}

/// Allocate the controller in a component body; publish it with
/// `use_context_provider` so the inspector fields and the viewport stage share
/// one scrub. Reads [`Runtime`] from context when present; without one every
/// preview is a silent no-op while commits still flow through the normal path.
pub(crate) fn use_parametric_preview_controller() -> CaseParametricPreviewController {
    let runtime = try_use_context::<Rc<Runtime>>();
    CaseParametricPreviewController {
        runtime: use_signal(|| runtime),
        loop_state: use_signal(PreviewLoop::default),
        preview: use_signal(|| None::<RetainedPreview>),
        scrub_active: use_signal(|| false),
    }
}

impl CaseParametricPreviewController {
    fn live_state(&self) -> Option<(Rc<Runtime>, Scope, AcceptedSnapshot)> {
        let runtime = self.runtime.peek().clone()?;
        let scope = runtime.scope()?;
        let accepted = runtime.with_model(|model| model.accepted.clone())?;
        Some((runtime, scope, accepted))
    }

    /// The accepted revision, for commit wrappers that must tell a landed
    /// commit (retains the frame) from a rejected one (reverts immediately).
    pub(crate) fn current_revision(self) -> Option<u64> {
        self.live_state()
            .map(|(_, _, accepted)| accepted.document.revision)
    }

    /// The overlay the stage displays (`None` while settled), reactive.
    pub(crate) fn preview_scene(self) -> Option<RetainedPreview> {
        self.preview.read().clone()
    }

    /// Whether a scrub owns the canvas (armed from the first preview tick
    /// until commit, cancel, or settle).
    pub(crate) fn scrub_active(self) -> bool {
        *self.scrub_active.read()
    }

    /// Preview `patch` against the live accepted snapshot: latest-wins, one
    /// in flight, paced by worker round-trips.
    pub(crate) fn preview(mut self, patch: MechanicalPreviewPatch) {
        let Some((runtime, scope, accepted)) = self.live_state() else {
            return;
        };
        // Scope moves need no guard here: the stage sync cancels the loop,
        // and `apply_frame` only adopts frames for the live scope+revision.
        let armed = self
            .loop_state
            .with_mut(|loop_state| loop_state.begin(patch));
        let Some((seq, patch)) = armed else { return };
        self.scrub_active.set(true);
        spawn(async move {
            let result = runtime
                .request_parametric_preview(accepted, scope, patch)
                .await;
            self.finish(seq, result);
        });
    }

    fn finish(mut self, seq: u64, result: Result<ParametricPreviewFrame, String>) {
        let drained = match self.loop_state.with_mut(|l| l.finish(seq)) {
            FinishOutcome::Stale => return,
            FinishOutcome::Idle => None,
            FinishOutcome::Drain(patch) => Some(patch),
        };
        // Late, superseded, and failed requests stay silent: the loop pace
        // and the last good overlay already encode the newest tick.
        if let Ok(frame) = result {
            self.apply_frame(frame);
        }
        if let Some(patch) = drained {
            self.preview(patch);
        }
    }

    /// Adopt an answered frame when it is still current: blocked frames keep
    /// the last good overlay, and frames for a moved-on revision are dropped.
    fn apply_frame(mut self, frame: ParametricPreviewFrame) {
        if frame.blocked {
            return;
        }
        let Some((runtime, _, accepted)) = self.live_state() else {
            return;
        };
        if accepted.document.revision != frame.base_revision {
            return;
        }
        let settled = runtime.cad_scene().filter(|scene| {
            let owner = ScopedOwner::new(
                scene.scope.clone(),
                scene.token,
                scene.snapshot.document.revision,
            );
            scene.scope.same_location(&frame.scope)
                && owner.is_current(runtime.scope().as_ref(), Some(&accepted), None)
        });
        let Some(settled) = settled else { return };
        let overlay = overlay_preview_scene(&settled, &frame);
        let retained = RetainedPreview {
            scene: overlay,
            base_revision: frame.base_revision,
        };
        self.preview.set(Some(retained));
    }

    /// Record a release commit: an advanced revision retains the last frame
    /// (re-keyed to the new accepted snapshot below by the stage sync); a
    /// revision that did not move means Core rejected the edit, so the
    /// uncommitted preview reverts immediately.
    pub(crate) fn committed(mut self, before_revision: u64) {
        let landed = self
            .current_revision()
            .is_some_and(|rev| rev != before_revision);
        if landed {
            self.scrub_active.set(false);
            self.rekey();
        } else {
            self.cancel();
        }
    }

    /// Escape / failed-commit / settle revert: disarm the loop and drop the
    /// overlay so the settled scene shows again.
    pub(crate) fn cancel(mut self) {
        self.loop_state.with_mut(|loop_state| loop_state.cancel());
        self.preview.set(None);
        self.scrub_active.set(false);
    }

    /// Re-key a retained overlay onto the current accepted snapshot after the
    /// single release commit bumps the revision: meshes stay preview-fresh
    /// while the snapshot/token move to the new truth, keeping the overlay
    /// current until the exact scene lands. A scope move drops it instead.
    pub(crate) fn rekey(mut self) {
        let Some((_, live_scope, accepted)) = self.live_state() else {
            return;
        };
        let Some(retained) = self.preview.peek().clone() else {
            return;
        };
        if accepted.document.revision == retained.base_revision {
            return;
        }
        if !retained.scene.scope.same_location(&live_scope) {
            self.preview.set(None);
            return;
        }
        let scene = Rc::new(CadScene {
            snapshot: accepted.clone(),
            token: accepted.token,
            ..(*retained.scene).clone()
        });
        self.preview.set(Some(RetainedPreview {
            scene,
            base_revision: accepted.document.revision,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{
        CaseAssemblyIR, MechanicalAssembly, MechanicalBattery, MechanicalStackLayer, Pose3,
        PreparedCaseAssemblyIR, ProjectDoc,
    };
    use boardstudio_web_host::cad_jobs::CadBodyMesh;
    use boardstudio_web_runtime::test_support::empty_scene;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn test_scope() -> Scope {
        Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "main".into(),
            instance_id: None,
        }
    }

    fn test_snapshot(token: u64, revision: u64) -> AcceptedSnapshot {
        let mut document = ProjectDoc::empty("doc", "Doc");
        document.revision = revision;
        AcceptedSnapshot {
            token: SnapshotToken(token),
            session_epoch: SessionEpoch(1),
            document: Arc::new(document),
            scene: empty_scene(revision),
        }
    }

    fn test_body(id: &str, positions: &[f32]) -> CadBodyMesh {
        CadBodyMesh {
            id: id.into(),
            name: id.into(),
            positions: Rc::from(positions),
            normals: Rc::from(vec![0.0; positions.len()]),
            edge_starts: None,
            edge_ends: None,
        }
    }

    fn test_assembly() -> MechanicalAssembly {
        MechanicalAssembly {
            finding_markers: Vec::new(),
            modules: Vec::new(),
            generated_materials: Vec::new(),
            gasket_supports: Vec::new(),
            gasket_tracks: Vec::new(),
            closure_sites: Vec::new(),
            magnetic_rails: Vec::new(),
            generated_hardware: Vec::new(),
            pcb_reference: None,
            suggested_mounts: Vec::new(),
            suggested_suspension_mounts: Vec::new(),
            nominal_plate_contours: Vec::new(),
            revision: 3,
            plate_contours: Vec::new(),
            case: CaseAssemblyIR {
                revision: 3,
                bodies: Vec::new(),
            },
            stack: Vec::new(),
            part_descriptors: Vec::new(),
            dfm_quick_fixes: Vec::new(),
            pcb_mount_requirements: Vec::new(),
            battery: None,
            battery_pose: None,
            diagnostics: Vec::new(),
            generation_blocked: false,
            live_placement: None,
        }
    }

    fn test_scene(snapshot: AcceptedSnapshot, bodies: Vec<CadBodyMesh>) -> CadScene {
        let result = boardstudio_web_host::cad_jobs::CadResult {
            bodies,
            ..Default::default()
        };
        CadScene {
            scope: test_scope(),
            token: snapshot.token,
            snapshot,
            result,
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision: 3,
                bodies: Vec::new(),
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new(test_assembly())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        }
    }

    fn test_frame(base_revision: u64, bodies: Vec<CadBodyMesh>) -> ParametricPreviewFrame {
        ParametricPreviewFrame {
            scope: test_scope(),
            base_revision,
            seq: 0,
            bodies,
            battery: None,
            battery_pose: None,
            stack: Vec::new(),
            blocked: false,
            summary_diagnostic: None,
        }
    }

    #[test]
    fn loop_arms_one_request_and_queues_latest_wins() {
        let mut loop_state = PreviewLoop::default();
        let first = MechanicalPreviewPatch::WallThickness(1.5);
        let (seq, _) = loop_state
            .begin(first)
            .expect("idle loop sends immediately");
        assert_eq!(seq, 0);
        // A second tick while armed queues instead of sending.
        assert!(
            loop_state
                .begin(MechanicalPreviewPatch::WallThickness(1.6))
                .is_none()
        );
        // A third tick replaces the queued patch: latest wins.
        assert!(
            loop_state
                .begin(MechanicalPreviewPatch::WallThickness(1.7))
                .is_none()
        );
        match loop_state.finish(seq) {
            FinishOutcome::Drain(patch) => {
                assert_eq!(patch, MechanicalPreviewPatch::WallThickness(1.7));
            }
            outcome => panic!("queued patch must drain, got {outcome:?}"),
        }
    }

    #[test]
    fn loop_ignores_stale_and_superseded_sequences() {
        let mut loop_state = PreviewLoop::default();
        let (first, _) = loop_state
            .begin(MechanicalPreviewPatch::Clearance(0.3))
            .expect("idle loop sends");
        // A response for an unknown sequence never disarms the armed guard.
        assert_eq!(loop_state.finish(first + 99), FinishOutcome::Stale);
        assert_eq!(loop_state.finish(first), FinishOutcome::Idle);
        // After cancel every sequence is stale.
        let (second, _) = loop_state
            .begin(MechanicalPreviewPatch::Clearance(0.4))
            .expect("idle loop sends again");
        loop_state.cancel();
        assert_eq!(loop_state.finish(second), FinishOutcome::Stale);
    }

    #[test]
    fn loop_sequences_are_monotonic_across_scrubs() {
        let mut loop_state = PreviewLoop::default();
        let (first, _) = loop_state
            .begin(MechanicalPreviewPatch::PlateThickness(1.5))
            .expect("idle loop sends");
        assert_eq!(loop_state.finish(first), FinishOutcome::Idle);
        let (second, _) = loop_state
            .begin(MechanicalPreviewPatch::PlateThickness(1.6))
            .expect("idle loop sends");
        assert!(second > first);
    }

    #[test]
    fn overlay_replaces_buffers_by_id_and_keeps_settled_roles() {
        let settled_positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let settled = test_scene(
            test_snapshot(7, 3),
            vec![
                test_body("bottom", &settled_positions),
                test_body("lid", &[5.0, 5.0, 5.0]),
            ],
        );
        let previewed = [0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0];
        let frame = test_frame(3, vec![test_body("bottom", &previewed)]);
        let overlay = overlay_preview_scene(&settled, &frame);
        // Preview fidelity stays out of the warm-scene key space.
        assert_eq!(overlay.fidelity, CaseSceneFidelity::FastPreview);
        // Identity follows the settled scene so roles, groups, and the
        // prepared IR resolve exactly as before.
        assert_eq!(overlay.token, settled.token);
        assert!(Rc::ptr_eq(&overlay.prepared, &settled.prepared));
        assert!(!Rc::ptr_eq(
            &overlay.mechanical.clone().expect("mechanical survives"),
            &settled.mechanical.clone().expect("settled mechanical")
        ));
        let bodies: HashMap<&str, &[f32]> = overlay
            .result
            .bodies
            .iter()
            .map(|body| (body.id.as_str(), &body.positions[..]))
            .collect();
        assert_eq!(bodies["bottom"], previewed);
        // Settled-only bodies survive untouched beneath the overlay.
        assert_eq!(bodies["lid"], [5.0, 5.0, 5.0]);
    }

    #[test]
    fn overlay_patches_battery_and_stack_from_the_frame() {
        let settled = test_scene(test_snapshot(7, 3), vec![test_body("bottom", &[0.0])]);
        let mut frame = test_frame(3, vec![test_body("bottom", &[1.0])]);
        frame.battery = Some(MechanicalBattery {
            preset: None,
            size: boardstudio_model::model::Vec3 {
                x: 50.0,
                y: 30.0,
                z: 5.0,
            },
            angle_deg: 10.0,
            at: boardstudio_model::model::Vec2 { x: 1.0, y: 2.0 },
            cable_exit: boardstudio_model::model::Vec2 { x: 3.0, y: 4.0 },
            cable_width: None,
            recess_in_wedge: false,
            follow_underside: false,
        });
        frame.battery_pose = Some(Pose3 {
            origin: boardstudio_model::model::Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            x_axis: boardstudio_model::model::Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            y_axis: boardstudio_model::model::Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            z_axis: boardstudio_model::model::Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
        });
        frame.stack = vec![MechanicalStackLayer {
            id: "z".into(),
            z: 0.0,
            thickness: 1.6,
        }];
        let overlay = overlay_preview_scene(&settled, &frame);
        let assembly = overlay
            .mechanical
            .clone()
            .expect("overlay carries mechanical");
        assert_eq!(assembly.battery, frame.battery);
        assert_eq!(assembly.battery_pose, frame.battery_pose);
        assert_eq!(assembly.stack, frame.stack);
        // Unrelated assembly content survives the patch.
        assert_eq!(assembly.revision, 3);
    }
}
