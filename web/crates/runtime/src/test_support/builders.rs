//! Minimal shared test builders: a fluent [`TestDoc`], an empty accepted scene, Core's default
//! mechanical configuration, one `block_on` and one UI work-queue pump.
//!
//! Everything here is plain std plus crates the runtime already links, so reusing it from other
//! web crates' tests adds nothing to the WASM payload.

use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::model::{
    Board, MechanicalConfiguration, Operation, OutlineFeature, Part, PartDefinition, PartKind,
    Pose2, ProjectDoc, SceneDelta, Side, Vec2,
};
use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Waker},
};

/// The definition id every [`TestDoc`] part references.
pub const SWITCH_DEFINITION: &str = "switch:base";

/// A fluent [`ProjectDoc`] builder for tests that only need boards, parts and a definition.
///
/// `TestDoc::new("id").board("board", &["a", "b"]).part("a", 0.0, 0.0).build()`
pub struct TestDoc(ProjectDoc);

impl TestDoc {
    pub fn new(id: &str) -> Self {
        Self(ProjectDoc::empty(id, id))
    }

    /// Adds a board that already lists `part_ids` as its members.
    pub fn board(mut self, id: &str, part_ids: &[&str]) -> Self {
        self.0.boards.push(Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: part_ids.iter().map(|id| (*id).into()).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        self
    }

    pub fn rect_outline(mut self, board_id: &str, center: Vec2, size: Vec2) -> Self {
        let id = format!("{board_id}-outline");
        self.0.outline.push(OutlineFeature::Rect {
            id: id.clone(),
            center,
            size,
            radius: 0.0,
            operation: Operation::Add,
            rotation: None,
            anchor_part_id: None,
        });
        self.0
            .boards
            .iter_mut()
            .find(|board| board.id == board_id)
            .unwrap_or_else(|| panic!("outline fixture board {board_id} must exist"))
            .outline_ids
            .push(id);
        self
    }

    /// Adds [`SWITCH_DEFINITION`], a plain switch, once.
    pub fn switch_definition(mut self) -> Self {
        if self
            .0
            .definitions
            .iter()
            .all(|definition| definition.id != SWITCH_DEFINITION)
        {
            self.0.definitions.push(PartDefinition {
                id: SWITCH_DEFINITION.into(),
                name: "MX switch".into(),
                kind: PartKind::Switch,
                courtyard: vec![
                    Vec2 { x: -3.0, y: -3.0 },
                    Vec2 { x: 3.0, y: -3.0 },
                    Vec2 { x: 3.0, y: 3.0 },
                ],
                hardware_profile: None,
                input_profile: None,
                keycap: None,
                envelope_source: None,
                kicad_source: None,
                terminals: Default::default(),
                matrix_terminals: None,
                envelope_notice: None,
                pads: vec![],
                models: None,
                generator: None,
                mechanical_profile: None,
                port_interfaces: vec![],
                mounting_tabs: vec![],
                top_interfaces: vec![],
            });
        }
        self
    }

    /// Adds an unrotated front-side switch part at `(x, y)`, with its definition.
    pub fn part(mut self, id: &str, x: f64, y: f64) -> Self {
        self.0.parts.push(Part {
            keycap: None,
            outline: None,
            id: id.into(),
            definition_id: SWITCH_DEFINITION.into(),
            reference: id.to_uppercase(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        self.switch_definition()
    }

    /// Adjusts anything the fluent methods do not cover, in place.
    pub fn with(mut self, edit: impl FnOnce(&mut ProjectDoc)) -> Self {
        edit(&mut self.0);
        self
    }

    pub fn build(self) -> ProjectDoc {
        self.0
    }
}

impl From<TestDoc> for ProjectDoc {
    fn from(doc: TestDoc) -> Self {
        doc.build()
    }
}

/// An accepted scene with no geometry and every readiness flag but `layout` off.
pub fn empty_scene(revision: u64) -> Arc<SceneDelta> {
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "revision": revision, "transactionId": "fixture", "changedIds": [],
            "transforms": [], "matrixScenes": [], "contours": [], "boardContours": [],
            "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .unwrap_or_else(|error| panic!("the empty scene fixture deserializes: {error}")),
    )
}

/// Core's reference mechanical configuration for a fresh board, read through the approved
/// effective-input path so no test restates a default.
pub fn default_mech_config(board_id: &str) -> MechanicalConfiguration {
    let document = TestDoc::new("mech-defaults").board(board_id, &[]).build();
    effective_inputs(
        &document,
        &[],
        &MechanicalTarget::Board {
            board_id: board_id.into(),
        },
    )
    .unwrap_or_else(|error| panic!("a fresh board resolves its mechanical defaults: {error}"))
    .configuration
}

/// Drives a future that only awaits ready or yielding work to completion on this thread.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Pumps a UI work queue, like the browser microtask queue draining between polls.
///
/// `round` renders pending output and polls the queue once (for a Dioxus dom:
/// `dom.render_immediate_to_vec(); pin!(dom.wait_for_work()).poll(cx)`), returning `Pending`
/// once nothing is left. Taking a closure keeps this crate free of a UI dependency.
pub fn flush_vdom(rounds: usize, mut round: impl FnMut(&mut Context<'_>) -> Poll<()>) {
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..rounds {
        if round(&mut context).is_pending() {
            return;
        }
    }
}

/// [`flush_vdom`] with enough rounds for a render that schedules follow-up renders.
pub fn settle_vdom(round: impl FnMut(&mut Context<'_>) -> Poll<()>) {
    flush_vdom(32, round);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_compose_a_document_scene_defaults_and_drive_work_to_idle() {
        let document = TestDoc::new("doc")
            .board("board", &["a"])
            .part("a", 1.0, 2.0)
            .build();
        assert_eq!(document.boards[0].part_ids, ["a"]);
        assert_eq!(document.parts[0].pose.at, Vec2 { x: 1.0, y: 2.0 });
        assert_eq!(
            document.definitions.len(),
            1,
            "one shared switch definition"
        );

        assert_eq!(empty_scene(4).revision, 4);
        assert_eq!(default_mech_config("board").board_id, "board");

        assert_eq!(block_on(async { 7 }), 7);
        let mut rounds = 0;
        flush_vdom(8, |_| {
            rounds += 1;
            if rounds < 3 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        assert_eq!(rounds, 3, "pumping stops once the queue reports idle");
    }
}
