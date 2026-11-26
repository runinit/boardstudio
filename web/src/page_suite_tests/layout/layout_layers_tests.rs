//! Exercise the actual Layout canvas and its layer controls together.
use super::*;
use crate::page_suite_tests::layout::test_mount_helpers;
use boardstudio_core::model::{Board, ProjectDoc};
use boardstudio_web_ui_model::Workspace;
use wasm_bindgen_test::*;

fn document() -> ProjectDoc {
    let mut document = ProjectDoc::empty("layout-layers", "Layers");
    document.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec!["matrix/matrix/r0c0".into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    document.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch:base", "name": "Switch", "kind": "switch",
            "courtyard": [{"x": -7, "y": -7}, {"x": 7, "y": -7}, {"x": 7, "y": 7}],
            "pads": [], "keycap": {"x": 18, "y": 18}
        }))
        .unwrap(),
    );
    document.parts.push(
        serde_json::from_value(serde_json::json!({
            "id": "matrix/matrix/r0c0", "definitionId": "switch:base", "reference": "SW1",
            "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front"
        }))
        .unwrap(),
    );
    document.matrices.push(
        serde_json::from_value(serde_json::json!({
            "id": "matrix", "rows": 1, "columns": 1,
            "pitch": {"x": 19, "y": 19}, "origin": {"x": 0, "y": 0},
            "definitionId": "switch:base", "partIds": ["matrix/matrix/r0c0"], "boardId": "board",
            "cells": [{"row": 0, "column": 0, "enabled": true, "assemblies": []}]
        }))
        .unwrap(),
    );
    document
}

fn host() -> Element {
    let workspace = use_signal(|| Workspace::Layout);
    let runtime = use_context::<Rc<Runtime>>();
    let selected = use_signal(|| None);
    let anchor = use_signal(|| None);
    let adapter = SelectionAdapter::new(selected, anchor);
    let store = test_mount_helpers::use_editor_context(workspace, adapter);
    use_hook(move || {
        runtime.subscribe(Rc::new(move |dirty| {
            store.sync_from_runtime(dirty);
        }))
    });
    rsx! { crate::shell::notifications::NotificationProvider { Editor {} } }
}

use boardstudio_web_host::dom::{self, Element as DomElement};
use boardstudio_web_ui_shared::{test_role::by_role_name, test_wait::wait_until};

fn count(root: &web_sys::Element, selector: &str) -> u32 {
    root.query_selector_all(selector).unwrap().length()
}

fn click(root: &web_sys::Element, name: &str) {
    let found = by_role_name(&DomElement::from(root.clone()), "button", name)
        .unwrap_or_else(|| panic!("Button {name} is rendered"));
    dom::click(&found);
}

#[wasm_bindgen_test]
async fn switch_visibility_keeps_keycaps_independent() {
    let runtime = test_mount_helpers::open_document(document()).await;
    let revision = runtime.model().accepted.as_ref().unwrap().document.revision;
    let dom = VirtualDom::new(host);
    dom.provide_root_context(runtime.clone());
    let root = test_mount_helpers::mount(dom, None);
    let queried = DomElement::from(root.clone());
    wait_until("the scene shows its keycap and switch", || {
        count(&root, "[data-geometry='keycap']") == 1
            && count(
                &root,
                "[data-geometry='scene-part'] [data-geometry='part-outline']",
            ) == 1
    })
    .await;
    assert_eq!(count(&root, "[data-geometry='keycap']"), 1);
    assert_eq!(
        count(
            &root,
            "[data-geometry='scene-part'] [data-geometry='part-outline']"
        ),
        1
    );
    let layer_trigger = by_role_name(&queried, "button", "Canvas visibility").unwrap();
    assert_eq!(
        dom::get_attribute(&layer_trigger, "aria-expanded").as_deref(),
        Some("false"),
        "Layout layers start collapsed at the persistent bottom edge"
    );
    assert!(
        dom::closest(&layer_trigger, "#m1-objects-panel").is_some(),
        "Layout visibility controls stay in the Objects dock"
    );
    assert_eq!(
        count(
            &root,
            "[aria-label='Layout workspace'] [aria-label='Canvas visibility']"
        ),
        0,
        "the viewer must not duplicate the docked visibility controls"
    );
    click(&root, "Canvas visibility");
    wait_until("the layers menu offers Hide Switches", || {
        by_role_name(&queried, "button", "Hide Switches").is_some()
    })
    .await;
    click(&root, "Hide Switches");
    wait_until(
        "hiding switches removes the switch and offers Show Switches",
        || {
            count(
                &root,
                "[data-geometry='scene-part'] [data-geometry='part-outline']",
            ) == 0
                && by_role_name(&queried, "button", "Show Switches").is_some()
        },
    )
    .await;
    assert_eq!(
        count(&root, "[data-geometry='keycap']"),
        1,
        "hiding switches must preserve visible keycaps"
    );
    assert_eq!(
        count(
            &root,
            "[data-geometry='scene-part'] [data-geometry='part-outline']"
        ),
        0
    );
    assert!(by_role_name(&queried, "button", "Show Switches").is_some());
    click(&root, "Hide Keycaps");
    wait_until(
        "hiding keycaps removes the keycaps and the scene part",
        || {
            count(&root, "[data-geometry='keycap']") == 0
                && count(&root, "[data-geometry='scene-part']") == 0
        },
    )
    .await;
    assert_eq!(count(&root, "[data-geometry='keycap']"), 0);
    assert_eq!(count(&root, "[data-geometry='scene-part']"), 0);
    click(&root, "Show Switches");
    wait_until(
        "showing switches restores the switch without keycaps",
        || {
            count(
                &root,
                "[data-geometry='scene-part'] [data-geometry='part-outline']",
            ) == 1
                && count(&root, "[data-geometry='keycap']") == 0
        },
    )
    .await;
    assert_eq!(
        count(
            &root,
            "[data-geometry='scene-part'] [data-geometry='part-outline']"
        ),
        1
    );
    assert_eq!(count(&root, "[data-geometry='keycap']"), 0);
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        revision
    );
}
