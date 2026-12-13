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
#[path = "parametric_preview_tests.rs"]
mod tests;
