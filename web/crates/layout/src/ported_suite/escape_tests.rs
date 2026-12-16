//! Port of `layout_workspace.rs`: Escape cancels a pending origin pick and
//! returns a matrix-relationship inspector to the board context, through the
//! real workbench keydown routing with a synthesized Escape event.
use super::flush;
use crate::canvas_interaction::CanvasMode;
use crate::inspector::LayoutComponentInspectorOwner;
use crate::objects::{TreeContext, TreeSelectRequest};
use crate::workspace::test_support::MatrixRelationshipEscape;
use crate::workspace::{LayoutInput, use_layout_input};
use boardstudio_application::{Scope, SelectionMode, SessionEpoch};
use dioxus::prelude::dioxus_elements::ModifiersInteraction;
use dioxus::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

struct EscapeKey;

impl ModifiersInteraction for EscapeKey {
    fn modifiers(&self) -> Modifiers {
        Modifiers::empty()
    }
}

impl HasKeyboardData for EscapeKey {
    fn key(&self) -> Key {
        Key::Escape
    }

    fn code(&self) -> Code {
        Code::Escape
    }

    fn location(&self) -> Location {
        Location::Standard
    }

    fn is_auto_repeating(&self) -> bool {
        false
    }

    fn is_composing(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn escape_key() -> KeyboardEvent {
    Event::new(Rc::new(KeyboardData::from(EscapeKey)), true)
}

type InputProbe = Rc<Cell<Option<LayoutInput>>>;

fn input_host() -> Element {
    let probe = use_context::<InputProbe>();
    probe.set(Some(use_layout_input()));
    rsx! {}
}

fn mount_input() -> (LayoutInput, VirtualDom) {
    let probe = InputProbe::default();
    let mut dom = VirtualDom::new(input_host);
    dom.provide_root_context(probe.clone());
    dom.rebuild_in_place();
    flush(&mut dom);
    (probe.take().expect("input host provides LayoutInput"), dom)
}

#[test]
fn escape_from_inspector_cancels_pending_origin_pick() {
    let (input, _dom) = mount_input();
    let interaction = input.interaction();
    assert!(interaction.begin(CanvasMode::PickingSplayOrigin));
    let pending = Rc::new(Cell::new(true));
    interaction.on_cancel({
        let pending = pending.clone();
        move || pending.set(false)
    });
    // Escape from the Inspector bubbles to the workbench keydown with the
    // layout route, like the mounted `#arm-origin-pick` button.
    input.keydown(&escape_key(), true, true);
    assert!(!pending.get(), "Escape must clear the pending canvas pick");
    assert_eq!(interaction.current(), None);
}

type EscapeProbe = Rc<Cell<Option<TreeSelectRequest>>>;

fn route() -> (TreeSelectRequest, LayoutComponentInspectorOwner) {
    let scope = Scope {
        session_epoch: SessionEpoch(5),
        scope_epoch: 0,
        document_id: "layout-escape".into(),
        board_id: "left".into(),
        instance_id: None,
    };
    let part_id = "left-keys-SW1".to_owned();
    (
        TreeSelectRequest {
            scope: scope.clone(),
            context: TreeContext::Component {
                part_id: Some(part_id.clone()),
                matrix_id: Some("left-keys".into()),
                row: Some(0),
                column: Some(0),
                assembly_id: None,
            },
            mode: SelectionMode::Replace,
            activate_outline: None,
        },
        LayoutComponentInspectorOwner {
            scope,
            snapshot_token: boardstudio_application::SnapshotToken(13),
            revision: 9,
            context_generation: 2,
            part_id,
            selected_part_ids: vec!["left-keys-SW1".to_owned()],
        },
    )
}

fn relation_host() -> Element {
    let input_probe = use_context::<InputProbe>();
    let escape_probe = use_context::<EscapeProbe>();
    let input = use_layout_input();
    input_probe.set(Some(input));
    let (target, owner) = route();
    rsx! {
        MatrixRelationshipEscape {
            target: Some(target),
            component_owner: Some(owner),
            on_escape: EventHandler::new(move |request: TreeSelectRequest| {
                escape_probe.set(Some(request));
            }),
        }
    }
}

#[test]
fn escape_from_matrix_relationship_component_returns_to_board_context() {
    let input_probe = InputProbe::default();
    let escape_probe = EscapeProbe::default();
    let mut dom = VirtualDom::new(relation_host);
    dom.provide_root_context(input_probe.clone());
    dom.provide_root_context(escape_probe.clone());
    dom.rebuild_in_place();
    flush(&mut dom);
    let input = input_probe
        .take()
        .expect("relation host provides LayoutInput");
    assert!(
        escape_probe.take().is_none(),
        "no escape fires before the key"
    );
    input.keydown(&escape_key(), true, true);
    let request = escape_probe
        .take()
        .expect("Escape after Edit placement relationship fires on_escape");
    assert!(
        matches!(request.context, TreeContext::Board { .. }),
        "Escape returns to the Board Inspector context, got {:?}",
        request.context
    );
}
