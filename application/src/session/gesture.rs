use super::*;
use crate::interactions::{DragSnapOptions, MagneticSnapState, normalize_drag};

#[derive(Clone, Debug)]
pub(super) struct Gesture {
    pub(super) pointer_id: i64,
    generation: u64,
    transaction_id: String,
    base_revision: u64,
    targets: Vec<String>,
    start: Vec<Position>,
    latest: Vec<Position>,
    sent_positions: Option<Vec<Position>>,
    operation_id: Option<OperationId>,
    pitch: Vec2,
    snap_fraction: f64,
    geometry_snap: bool,
    gap: Option<f64>,
    pixels_per_world: Option<f64>,
    snap_state: MagneticSnapState,
    alt: bool,
    frame_pending: bool,
    changed: bool,
}

impl Gesture {
    /// Legacy `Event::GestureBegin` owner, preserved by the Wave 1–3 `submit`
    /// shim so later settlements name the begin. Always `None` for gestures
    /// started through the direct typed API.
    pub(super) fn op(&self) -> Option<OperationId> {
        self.operation_id
    }

    pub(super) fn set_legacy_op(&mut self, operation_id: OperationId) {
        self.operation_id = Some(operation_id);
    }
}

impl Session {
    /// Begin a drag gesture. Returns `true` when no gesture was active and the
    /// session is ready; `effects` never contains `Effect::Settled`.
    pub fn begin_gesture(&mut self, req: GestureBegin) -> CommandOutcome<bool> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let began = self.begin_gesture_inner(None, req, &mut effects);
        self.finish_command(&before, Ok(began), effects)
    }

    fn begin_gesture_inner(
        &mut self,
        operation_id: Option<OperationId>,
        req: GestureBegin,
        effects: &mut Vec<Effect>,
    ) -> bool {
        if self.gesture.is_none() && self.model.lifecycle == Lifecycle::Ready {
            let generation = self.next_gesture;
            self.next_gesture += 1;
            let base_revision = self
                .model
                .accepted
                .as_ref()
                .map_or(0, |s| s.document.revision);
            let GestureBegin {
                pointer_id,
                target_ids,
                transaction_id,
                start,
                pitch,
                snap_fraction,
                geometry_snap,
                gap,
                pixels_per_world,
                alt,
            } = req;
            self.gesture = Some(Gesture {
                operation_id,
                pointer_id,
                generation,
                transaction_id,
                base_revision,
                targets: target_ids,
                start: start.clone(),
                latest: start,
                sent_positions: None,
                pitch,
                snap_fraction,
                geometry_snap,
                gap,
                pixels_per_world,
                snap_state: MagneticSnapState::default(),
                alt,
                frame_pending: false,
                changed: false,
            });
            self.model.gesture = self.gesture.as_ref().map(gesture_view);
            effects.push(Effect::CapturePointer { pointer_id });
            true
        } else {
            false
        }
    }
    pub fn gesture_sample(
        &mut self,
        pointer_id: i64,
        positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
    ) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        self.gesture_track(
            pointer_id,
            positions,
            pixels_per_world,
            alt,
            false,
            &mut effects,
        );
        self.finish_command(&before, Ok(()), effects)
    }

    pub fn gesture_end(
        &mut self,
        pointer_id: i64,
        final_positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
    ) -> CommandOutcome<GestureEndOutcome> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        let result = self.gesture_end_inner(
            pointer_id,
            final_positions,
            pixels_per_world,
            alt,
            &mut effects,
        );
        self.finish_command(&before, result, effects)
    }

    pub fn gesture_frame(&mut self, generation: u64) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        self.gesture_frame_inner(generation, &mut effects);
        self.finish_command(&before, Ok(()), effects)
    }

    pub fn gesture_cancel(&mut self, pointer_id: i64) -> CommandOutcome<()> {
        let before = self.dirty_probe();
        let mut effects = Vec::new();
        self.gesture_cancel_inner(pointer_id, &mut effects);
        self.finish_command(&before, Ok(()), effects)
    }

    /// Track a pointer sample against the live gesture. Returns `Some(changed)`
    /// for the matched gesture, or `None` when no gesture matches (legacy:
    /// silent no-op).
    fn gesture_track(
        &mut self,
        pointer_id: i64,
        positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
        end: bool,
        effects: &mut Vec<Effect>,
    ) -> Option<bool> {
        let (g, snapshot) = self
            .gesture
            .as_mut()
            .zip(self.model.accepted.as_ref())
            .filter(|(gesture, _)| gesture.pointer_id == pointer_id)?;
        g.pixels_per_world = pixels_per_world.or(g.pixels_per_world);
        g.alt = alt;
        let (positions, guide) = normalize_drag(
            &snapshot.document,
            &g.start,
            positions,
            DragSnapOptions {
                board_id: &self.model.active_board_id,
                pitch: g.pitch,
                fraction: g.snap_fraction,
                geometry_snap: g.geometry_snap,
                gap: g.gap,
                targets: &g.targets,
                alt,
                pixels_per_world: g.pixels_per_world,
                state: &mut g.snap_state,
            },
        );
        self.model.snap_guide = guide;
        g.changed = positions != g.start;
        g.latest = positions;
        let generation = g.generation;
        let changed = g.changed;
        if !g.frame_pending && !end {
            g.frame_pending = true;
            effects.push(Effect::RequestFrame { generation });
        }
        self.model.gesture = self.gesture.as_ref().map(gesture_view);
        Some(changed)
    }

    fn gesture_end_inner(
        &mut self,
        pointer_id: i64,
        final_positions: Vec<Position>,
        pixels_per_world: Option<f64>,
        alt: bool,
        effects: &mut Vec<Effect>,
    ) -> Result<GestureEndOutcome, String> {
        match self.gesture_track(
            pointer_id,
            final_positions,
            pixels_per_world,
            alt,
            true,
            effects,
        ) {
            None => Ok(GestureEndOutcome::Inactive),
            Some(false) => {
                self.invalidate_gesture_silent(effects);
                Ok(GestureEndOutcome::Unchanged)
            }
            Some(true) => match self.apply_gesture(true, effects) {
                Some(MutateResult::Committed(snapshot)) => {
                    Ok(GestureEndOutcome::Committed(snapshot))
                }
                Some(MutateResult::Rejected(reason)) => Err(reason),
                // Commit-phase gestures never produce previews, and the
                // gesture tracked above still exists.
                _ => Ok(GestureEndOutcome::Unchanged),
            },
        }
    }

    fn gesture_frame_inner(&mut self, generation: u64, effects: &mut Vec<Effect>) {
        let Some(g) = &mut self.gesture else {
            return;
        };
        if g.generation != generation {
            return;
        }
        g.frame_pending = false;
        self.apply_gesture(false, effects);
    }

    fn gesture_cancel_inner(&mut self, pointer_id: i64, effects: &mut Vec<Effect>) {
        if self
            .gesture
            .as_ref()
            .is_some_and(|gesture| gesture.pointer_id == pointer_id)
        {
            self.invalidate_gesture_silent(effects);
        }
    }

    fn apply_gesture(
        &mut self,
        is_commit: bool,
        effects: &mut Vec<Effect>,
    ) -> Option<MutateResult> {
        let g = self.gesture.as_mut()?;
        if !is_commit && !g.changed && g.sent_positions.is_none() {
            return None;
        }
        let positions = g.latest.clone();
        if !is_commit && g.sent_positions.as_ref() == Some(&positions) {
            return None;
        }
        let command = EditCommand {
            base_revision: g.base_revision,
            transaction_id: g.transaction_id.clone(),
            phase: if is_commit {
                EditPhase::Commit
            } else {
                EditPhase::Preview
            },
            target_ids: g.targets.clone(),
            operation: EditOperation::MoveParts {
                positions: positions.clone(),
            },
        };
        if !is_commit {
            g.sent_positions = Some(positions);
        }
        Some(self.apply_edit_inner(command, true, effects))
    }
    pub(super) fn invalidate_gesture(&mut self, effects: &mut Vec<Effect>) {
        if let Some(operation_id) = self.invalidate_gesture_silent(effects) {
            self.settle(operation_id, TerminalOutcome::Cancelled, effects);
        }
    }

    pub(super) fn invalidate_gesture_silent(
        &mut self,
        effects: &mut Vec<Effect>,
    ) -> Option<OperationId> {
        self.clear_gesture(effects)
    }

    pub(super) fn clear_gesture(&mut self, effects: &mut Vec<Effect>) -> Option<OperationId> {
        let gesture = self.gesture.take()?;
        if gesture.frame_pending {
            effects.push(Effect::CancelFrame {
                generation: gesture.generation,
            });
        }
        effects.push(Effect::ReleasePointer {
            pointer_id: gesture.pointer_id,
        });
        self.model.gesture = None;
        if self.display_preview_transaction_id.as_deref() == Some(&gesture.transaction_id) {
            self.model.display_preview = None;
            self.display_preview_transaction_id = None;
        }
        self.model.snap_guide = None;
        gesture.operation_id
    }
}

fn gesture_view(g: &Gesture) -> GestureView {
    GestureView {
        pointer_id: g.pointer_id,
        generation: g.generation,
        target_ids: g.targets.clone(),
        changed: g.changed,
        snap: g.snap_fraction != 0.0,
        alt: g.alt,
    }
}
