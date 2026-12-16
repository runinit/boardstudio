//! Native ports of the non-DOM-geometry Layout page-suite browser tests.
//!
//! Each module ports one browser file from `web/src/page_suite_tests/layout`
//! to `VirtualDom` probe/state assertions: documents open through the real
//! headless `Runtime` (Session plus Core), selections drive the same
//! `selection::submit_context` route the mounted Editor uses, and assertions
//! read probe signals, pure projections, or rendered mutations instead of a
//! real DOM. Mounted Chrome tests keep real focus/pointer/CTM/layout geometry
//! in the page suite.

mod anchor_badge_tests;
mod canvas_ghost_tests;
mod chrome_readout_tests;
mod escape_tests;
mod field_preview_tests;
mod finding_return_tests;
pub(crate) mod key_selection_actions_tests;
mod layers_tests;
mod position_tests;

use crate::objects::{ScopedTreeContext, TreeContext};
use crate::runtime::Runtime;
use boardstudio_application::{Scope, SelectionMode};
use boardstudio_model::model::{EditCommand, EditOperation, ProjectDoc};
use boardstudio_web_runtime::runtime::test_hooks;
use boardstudio_web_ui_model::selection::{self, ContextRequest, SelectionAdapter};
use dioxus::prelude::*;
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;
use std::task::{Context, Waker};

fn matrix_part_definition(id: &str, kind: &str, courtyard: [[f64; 2]; 4]) -> serde_json::Value {
    json!({
        "id": id, "name": id, "kind": kind,
        "courtyard": courtyard.map(|[x, y]| json!({ "x": x, "y": y })),
        "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                   "size": { "x": 2.0, "y": 2.0 }, "shape": "rect" }],
    })
}

// Keep JSON layout records tolerant of additive optional link fields.
fn same_board_pair(
    document: &mut ProjectDoc,
    [left, right]: [&str; 2],
    matrix: &str,
    parts: &[&str],
    translation_x: f64,
) {
    document.layouts = serde_json::from_value(json!([
        {"id": left, "name": "Left half", "boardId": "board", "matrixIds": [matrix], "partIds": parts},
        {"id": right, "name": "Right half", "boardId": "board", "matrixIds": [], "partIds": []}
    ])).unwrap();
    document.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair",
        "source": {"kind": "sameBoardLayout", "id": left},
        "destination": {"kind": "sameBoardLayout", "id": right},
        "mapping": {"at": {"x": translation_x, "y": 0.0}, "rotation": 0.0},
        "overrides": []
    }]))
    .unwrap();
}

fn single_part_board(part_id: &str) -> boardstudio_model::model::Board {
    boardstudio_model::model::Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec![part_id.into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    }
}

/// Open `document` on a headless Runtime through the real Session and Core.
pub(super) fn open_runtime(document: ProjectDoc) -> Rc<Runtime> {
    let runtime = Runtime::new().expect("headless runtime initializes");
    let _ = runtime.open_project(document);
    assert!(
        runtime.model().accepted.is_some(),
        "the fixture document opens"
    );
    runtime
}

/// Submit one fixed command through the same resolver route as production.
pub(super) fn submit(runtime: &Rc<Runtime>, operation: EditOperation, transaction_id: &str) {
    test_hooks::submit_fixed_command(
        runtime,
        EditCommand {
            base_revision: revision(runtime),
            transaction_id: transaction_id.into(),
            phase: boardstudio_model::model::EditPhase::Commit,
            target_ids: vec![],
            operation,
        },
    );
}

pub(super) fn revision(runtime: &Rc<Runtime>) -> u64 {
    runtime
        .model()
        .accepted
        .expect("accepted document")
        .document
        .revision
}

/// Pump a native VirtualDom until its work queue drains, like the browser
/// microtask queue settling between `wait_until` polls.
pub(super) fn flush(dom: &mut VirtualDom) {
    for _ in 0..8 {
        dom.render_immediate_to_vec();
        let work = {
            let mut pending = std::pin::pin!(dom.wait_for_work());
            pending
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
        };
        if work.is_pending() {
            return;
        }
    }
    panic!("virtual dom did not settle");
}

/// The full current render as debug mutations, for presence assertions on
/// `data-*` attributes and labels without a real DOM.
pub(super) fn rendered(dom: &mut VirtualDom) -> String {
    dom.mark_dirty(ScopeId::APP);
    format!("{:?}", dom.rebuild_to_vec())
}

type AdapterProbe = Rc<Cell<Option<SelectionAdapter>>>;

fn selection_host() -> Element {
    let probe = use_context::<AdapterProbe>();
    let selected = use_signal(|| None::<ScopedTreeContext>);
    let anchor = use_signal(|| None::<Scope>);
    probe.set(Some(SelectionAdapter::new(selected, anchor)));
    rsx! {}
}

/// A live SelectionAdapter over a headless Runtime: `select` runs the same
/// `submit_context` route the mounted Editor probe uses.
pub(super) struct SelectionHarness {
    pub(super) runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    scope: Scope,
    _dom: VirtualDom,
}

pub(super) fn select_harness(runtime: Rc<Runtime>) -> SelectionHarness {
    let probe = AdapterProbe::default();
    let mut dom = VirtualDom::new(selection_host);
    dom.provide_root_context(probe.clone());
    dom.rebuild_in_place();
    flush(&mut dom);
    let adapter = probe.take().expect("selection host provides the adapter");
    let scope = runtime.scope().expect("opened project scope");
    SelectionHarness {
        runtime,
        adapter,
        scope,
        _dom: dom,
    }
}

/// The anchor badge the Layout canvas would draw for `context`: the
/// resolved document (mirrors materialized, as the canvas source carries)
/// plus Core's evaluated matrix scenes.
pub(super) fn badge_for(
    harness: &SelectionHarness,
    context: &TreeContext,
) -> Option<crate::anchor_badge::AnchorBadge> {
    let model = harness.runtime.model();
    let accepted = model.accepted.as_ref().expect("accepted document");
    let document = boardstudio_application::resolved_document(&accepted.document);
    let scenes: Vec<_> = accepted.scene.matrix_scenes.iter().collect();
    crate::anchor_badge::anchor_badge(&document, &scenes, Some(context))
}

impl SelectionHarness {
    pub(super) fn select(&self, context: TreeContext) {
        selection::submit_context(
            &self.runtime,
            &self.adapter,
            ContextRequest {
                scope: self.scope.clone(),
                context,
                mode: SelectionMode::Replace,
            },
        );
    }

    pub(super) fn selected(&self) -> Option<TreeContext> {
        self.adapter
            .selected_context
            .peek()
            .as_ref()
            .map(|selected| selected.context.clone())
    }
}
