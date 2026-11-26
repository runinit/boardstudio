//! `layout_finding_return_is_current` (owned by `ui-model::finding_navigation`)
//! is only exercised through live Layout owner/selection state, so its stale
//! owner, scope, and document guards are asserted here against a real Runtime.
use super::open_runtime;
use crate::objects::{ScopedTreeContext, TreeContext};
use boardstudio_model::model::{Board, ProjectDoc};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::finding_navigation::{
    LayoutFindingReturnTarget, layout_finding_return_is_current,
};
use boardstudio_web_ui_model::state::LayoutOwnerIdentity;

fn document() -> ProjectDoc {
    let mut document = ProjectDoc::empty("finding-return-doc", "Finding return fixture");
    document.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec!["left-U1".into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    document.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "controller", "name": "Controller", "kind": "controller",
            "courtyard": [], "pads": []
        }))
        .unwrap(),
    );
    document.parts.push(
        serde_json::from_value(serde_json::json!({
            "id": "left-U1", "definitionId": "controller", "reference": "U1",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0}, "side": "front"
        }))
        .unwrap(),
    );
    document
}

#[test]
fn return_requires_the_same_live_layout_owner_scope_and_saved_selection() {
    let runtime = open_runtime(document());
    let model = runtime.model();
    let scope = runtime.scope().expect("opened project scope");
    let accepted = model.accepted.as_ref().expect("accepted document");
    let owner = LayoutOwnerIdentity {
        scope: Some(scope.clone()),
        token: Some(accepted.token),
        revision: Some(accepted.document.revision),
        workspace: Workspace::Layout,
    };
    let component = ScopedTreeContext {
        scope: scope.clone(),
        context: TreeContext::Component {
            part_id: Some("left-U1".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        },
    };
    let outline = ScopedTreeContext {
        scope: scope.clone(),
        context: TreeContext::Outline {
            board_id: scope.board_id.clone(),
        },
    };
    let target = LayoutFindingReturnTarget {
        owner: owner.clone(),
        selection: component.clone(),
        destination: outline.context.clone(),
    };
    let is_current = |model, owner: &LayoutOwnerIdentity, target: &LayoutFindingReturnTarget| {
        layout_finding_return_is_current(model, owner, Some(&outline), target)
    };

    assert!(is_current(&model, &owner, &target));

    let mut pcb_owner = owner.clone();
    pcb_owner.workspace = Workspace::Pcb;
    let pcb_target = LayoutFindingReturnTarget {
        owner: pcb_owner.clone(),
        ..target.clone()
    };
    assert!(!is_current(&model, &pcb_owner, &pcb_target));

    let mut other_board = owner.clone();
    other_board.scope.as_mut().expect("scope").board_id = "other-board".into();
    assert!(!is_current(&model, &other_board, &target));

    let mut removed = model.clone();
    let removed_document =
        std::sync::Arc::make_mut(&mut removed.accepted.as_mut().expect("accepted").document);
    removed_document.parts.clear();
    removed_document.boards[0].part_ids.clear();
    assert!(
        !is_current(&removed, &owner, &target),
        "a saved selection whose part no longer exists is stale"
    );
}
