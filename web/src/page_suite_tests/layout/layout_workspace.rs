//! Relocated Layout workspace escape regression tests.
use super::*;
use boardstudio_web_layout::workspace::test_support::MatrixRelationshipEscape;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};

mod origin_pick_escape_regression_tests {
    use super::*;
    use boardstudio_web_ui_shared::test_wait::wait_until;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    #[component]
    fn pending_pick_host() -> Element {
        let input = use_layout_input();
        let interaction = use_context::<LayoutInteraction>();
        let mut pending = use_signal(|| false);
        rsx! {
            main { id: "m1-workbench", tabindex: "-1",
                onkeydown: move |event| input.keydown(&event, true, true),
                Button {
                    variant: ButtonVariant::Secondary,
                    id: "arm-origin-pick",
                    onclick: move |_| {
                        if interaction.begin(CanvasMode::PickingSplayOrigin) {
                            pending.set(true);
                            interaction.on_cancel(move || { let mut pending = pending; pending.set(false); });
                        }
                    },
                    "Pick origin"
                }
                output { id: "pending-origin-pick", "{pending()}" }
            }
        }
    }

    #[wasm_bindgen_test]
    async fn escape_from_inspector_cancels_pending_origin_pick() {
        let root = test_mount_helpers::mount(VirtualDom::new(pending_pick_host), None);
        wait_until("the origin-pick control renders", || {
            root.query_selector("#arm-origin-pick")
                .is_ok_and(|button| button.is_some())
        })
        .await;

        root.query_selector("#arm-origin-pick")
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::HtmlElement>()
            .unwrap()
            .click();
        wait_until("the origin pick becomes pending", || {
            root.query_selector("#pending-origin-pick")
                .ok()
                .flatten()
                .is_some_and(|state| state.text_content().as_deref() == Some("true"))
        })
        .await;
        let options = web_sys::KeyboardEventInit::new();
        options.set_key("Escape");
        options.set_bubbles(true);
        options.set_cancelable(true);
        root.query_selector("#arm-origin-pick")
            .unwrap()
            .unwrap()
            .dispatch_event(
                &web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &options)
                    .unwrap(),
            )
            .unwrap();
        wait_until("Escape cancels the pending origin pick", || {
            root.query_selector("#pending-origin-pick")
                .ok()
                .flatten()
                .is_some_and(|state| state.text_content().as_deref() == Some("false"))
        })
        .await;

        assert_eq!(
            root.query_selector("#pending-origin-pick")
                .unwrap()
                .unwrap()
                .text_content()
                .as_deref(),
            Some("false"),
            "Escape from the Inspector must clear the pending canvas pick"
        );
    }
}

mod relation_escape_regression_tests {
    use super::*;
    use boardstudio_application::{Scope, SelectionMode, SessionEpoch};
    use boardstudio_web_ui_shared::test_wait::wait_until;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    fn route() -> (
        objects::TreeSelectRequest,
        inspector::LayoutComponentInspectorOwner,
    ) {
        let scope = Scope {
            session_epoch: SessionEpoch(5),
            scope_epoch: 0,
            document_id: "layout-escape".into(),
            board_id: "left".into(),
            instance_id: None,
        };
        let part_id = "left-keys-SW1".to_owned();
        (
            objects::TreeSelectRequest {
                scope: scope.clone(),
                context: objects::TreeContext::Component {
                    part_id: Some(part_id.clone()),
                    matrix_id: Some("left-keys".into()),
                    row: Some(0),
                    column: Some(0),
                    assembly_id: None,
                },
                mode: SelectionMode::Replace,
                outline_action: None,
            },
            inspector::LayoutComponentInspectorOwner {
                scope,
                snapshot_token: boardstudio_application::SnapshotToken(13),
                revision: 9,
                context_generation: 2,
                part_id,
                selected_part_ids: vec!["left-keys-SW1".to_owned()],
            },
        )
    }

    #[component]
    fn relation_escape_host() -> Element {
        let (target, owner) = route();
        let input = use_layout_input();
        let mut context = use_signal(|| "component");
        rsx! { main { id: "m1-workbench", tabindex: "-1", onkeydown: move |event| input.keydown(&event, true, true),
            MatrixRelationshipEscape {
                target: Some(target),
                component_owner: Some(owner),
                on_escape: EventHandler::new(move |request: objects::TreeSelectRequest| {
                    context
                        .set(
                            if matches!(request.context, objects::TreeContext::Board { .. }) {
                                "board"
                            } else {
                                "unexpected"
                            },
                        );
                }),
            }
            output { id: "selection-context", "{context()}" }
        }
        }
    }

    #[wasm_bindgen_test]
    async fn escape_from_matrix_relationship_component_returns_to_board_context() {
        let root = test_mount_helpers::mount(VirtualDom::new(relation_escape_host), None);
        wait_until("the matrix relationship renders", || {
            root.query_selector("#selection-context")
                .ok()
                .flatten()
                .is_some_and(|context| context.text_content().as_deref() == Some("component"))
        })
        .await;

        let options = web_sys::KeyboardEventInit::new();
        options.set_key("Escape");
        options.set_bubbles(true);
        options.set_cancelable(true);
        root.query_selector("#selection-context")
            .unwrap()
            .unwrap()
            .dispatch_event(
                &web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &options)
                    .unwrap(),
            )
            .unwrap();
        wait_until("Escape returns to the board Inspector context", || {
            root.query_selector("#selection-context")
                .ok()
                .flatten()
                .is_some_and(|context| context.text_content().as_deref() == Some("board"))
        })
        .await;

        assert_eq!(
            root.query_selector("#selection-context")
                .unwrap()
                .unwrap()
                .text_content()
                .as_deref(),
            Some("board"),
            "Escape after Edit placement relationship returns to the Board Inspector context"
        );
    }
}
