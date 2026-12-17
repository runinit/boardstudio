//! Minimal shared test builders: a fluent [`TestDoc`], an empty accepted scene, Core's default
//! mechanical configuration, one `block_on` and one UI work-queue pump.
//!
//! Everything here is plain std plus crates the runtime already links, so reusing it from other
//! web crates' tests adds nothing to the WASM payload.

use boardstudio_core_engine::CoreEngine;
use boardstudio_core_mechanical::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
use boardstudio_model::model::{
    Board, EditCommand, EditOperation, EditPhase, Layout, Matrix, MatrixCell,
    MechanicalConfiguration, Operation, OutlineFeature, Part, PartDefinition, PartKind, Pose2,
    ProjectDoc, SceneDelta, Side, Vec2,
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

    /// Wraps an already-committed document so fluent edits can continue on it.
    pub fn from_doc(document: ProjectDoc) -> Self {
        Self(document)
    }

    /// Adds a layout on `board_id` with the given members.
    pub fn layout(
        mut self,
        id: &str,
        name: &str,
        board_id: &str,
        matrix_ids: &[&str],
        part_ids: &[&str],
    ) -> Self {
        self.0.layouts.push(Layout {
            id: id.into(),
            name: name.into(),
            board_id: board_id.into(),
            matrix_ids: matrix_ids.iter().map(|id| (*id).into()).collect(),
            part_ids: part_ids.iter().map(|id| (*id).into()).collect(),
        });
        self
    }

    /// Adds a canonical same-board mirrored pair between two layouts.
    pub fn mirrored_pair(
        mut self,
        pair_id: &str,
        source_id: &str,
        destination_id: &str,
        mapping_x: f64,
    ) -> Self {
        self.0.mirrored_pairs.push(MirroredPair {
            id: pair_id.into(),
            source: MirrorDestination::SameBoardLayout(source_id.into()),
            destination: MirrorDestination::SameBoardLayout(destination_id.into()),
            mapping: Pose2 {
                at: Vec2 {
                    x: mapping_x,
                    y: 0.0,
                },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        self
    }

    /// Adds the canonical same-board pair: a source layout holding
    /// `left_matrices`/`left_parts` and an empty derived layout, linked by `pair_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn same_board_pair(
        self,
        pair_id: &str,
        board_id: &str,
        left_id: &str,
        left_matrices: &[&str],
        left_parts: &[&str],
        right_id: &str,
        mapping_x: f64,
    ) -> Self {
        let title = |id: &str| {
            let mut chars = id.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        };
        self.layout(
            left_id,
            &title(left_id),
            board_id,
            left_matrices,
            left_parts,
        )
        .layout(right_id, &title(right_id), board_id, &[], &[])
        .mirrored_pair(pair_id, left_id, right_id, mapping_x)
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

/// A 1x1 matrix with one enabled `(0, 0)` cell on the shared switch definition.
pub fn single_cell_matrix(id: &str, name: Option<&str>, board_id: &str, origin: Vec2) -> Matrix {
    Matrix {
        id: id.into(),
        name: name.map(Into::into),
        rows: 1,
        columns: 1,
        pitch: Vec2 { x: 19.0, y: 19.0 },
        origin,
        definition_id: SWITCH_DEFINITION.into(),
        part_ids: vec![],
        board_id: Some(board_id.into()),
        mirror: None,
        rotation: None,
        edge_gap: None,
        diode_direction: None,
        column_layout: vec![],
        row_layout: vec![],
        anchor: None,
        cells: vec![MatrixCell {
            shift: None,
            bend: None,
            deleted: false,
            row: 0,
            column: 0,
            enabled: true,
            definition_id: None,
            variant: None,
            offset: None,
            rotation: None,
            assemblies: vec![],
        }],
    }
}

/// Opens `initial` in a fresh engine and commits each matrix via `SetMatrix`, in order.
pub fn open_with_matrices(initial: ProjectDoc, matrices: Vec<Matrix>) -> ProjectDoc {
    let mut engine = CoreEngine::new();
    let mut document = engine
        .open(initial)
        .unwrap_or_else(|error| panic!("fixture document opens: {error}"))
        .document;
    for matrix in matrices {
        let id = matrix.id.clone();
        document = engine
            .commit_edit(EditCommand {
                base_revision: document.revision,
                transaction_id: format!("add-{id}"),
                phase: EditPhase::Commit,
                target_ids: vec![id.clone()],
                operation: EditOperation::SetMatrix {
                    matrix,
                    definitions: None,
                },
            })
            .unwrap_or_else(|error| panic!("fixture matrix {id} commits: {error}"))
            .document;
    }
    document
}

/// Opens `doc` in a fresh engine, returning the accepted document and its scene.
pub fn open_in_core(doc: ProjectDoc) -> (ProjectDoc, SceneDelta) {
    let opened = CoreEngine::new()
        .open(doc)
        .unwrap_or_else(|error| panic!("fixture document opens in core: {error}"));
    (opened.document, opened.scene)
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

        let committed = open_with_matrices(
            TestDoc::new("paired")
                .board("board", &[])
                .switch_definition()
                .build(),
            vec![single_cell_matrix(
                "m-left",
                Some("Left Matrix"),
                "board",
                Vec2 { x: -50.0, y: 0.0 },
            )],
        );
        assert_eq!(committed.matrices[0].pitch, Vec2 { x: 19.0, y: 19.0 });
        assert_eq!(committed.matrices[0].definition_id, SWITCH_DEFINITION);
        assert_eq!(committed.matrices[0].board_id.as_deref(), Some("board"));
        assert!(committed.matrices[0].cells[0].enabled);
        let paired = TestDoc::from_doc(committed)
            .same_board_pair("pair-1", "board", "left", &["m-left"], &[], "right", 100.0)
            .build();
        let (opened, scene) = open_in_core(paired);
        assert_eq!(opened.layouts.len(), 2);
        assert_eq!(opened.mirrored_pairs.len(), 1);
        assert_eq!(opened.mirrored_pairs[0].mapping.at.x, 100.0);
        assert_eq!(scene.revision, opened.revision);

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
