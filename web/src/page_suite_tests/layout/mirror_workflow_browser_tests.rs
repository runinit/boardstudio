//! Mounted browser proof for canonical mirrored-pair workflows through ExistingHalfSetup
//! and MatrixTransformInspector on CoreEngine-accepted documents.
use super::*;
use boardstudio_core::model::MatrixSplayAffect;
use boardstudio_model::mirrored_half::mirrored_matrix_id;
use boardstudio_web_layout::objects::{
    ExistingHalfSetup, MatrixTransformInspector, ScopedTreeContext, TreeContext, use_existing_half,
    use_workspace_matrix_transform,
};
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_runtime::test_support::project_name_test_support as support;
use boardstudio_web_runtime::test_support::{TestDoc, open_with_matrices, single_cell_matrix};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::store::use_app_store_test_provider;
use boardstudio_web_ui_shared::test_wait::wait_until;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

#[derive(Clone)]
struct RuntimeHandle(Rc<Runtime>);

impl PartialEq for RuntimeHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

fn paired_and_free_document() -> (ProjectDoc, String) {
    let committed = open_with_matrices(
        TestDoc::new("mirror-browser")
            .board("board", &[])
            .switch_definition()
            .build(),
        vec![
            single_cell_matrix(
                "m-left",
                Some("Left Matrix"),
                "board",
                Vec2 { x: -50.0, y: 0.0 },
            ),
            single_cell_matrix(
                "m-free",
                Some("Free Matrix"),
                "board",
                Vec2 { x: 25.0, y: 0.0 },
            ),
        ],
    );
    let doc = TestDoc::from_doc(committed)
        .same_board_pair("pair-1", "board", "left", &["m-left"], &[], "right", 0.0)
        .build();
    let partner_matrix_id = mirrored_matrix_id("pair-1", "m-left");
    (doc, partner_matrix_id)
}

fn button_by_text(root: &web_sys::Element, label: &str) -> Option<web_sys::HtmlElement> {
    let nodes = root.query_selector_all("button").ok()?;
    for index in 0..nodes.length() {
        let el = nodes.item(index)?.dyn_into::<web_sys::HtmlElement>().ok()?;
        if el.text_content().as_deref().map(str::trim) == Some(label) {
            return Some(el);
        }
    }
    None
}

fn select_trigger(root: &web_sys::Element, aria_label: &str) -> Option<web_sys::HtmlElement> {
    let selector = format!("[data-slot='select-trigger'][aria-label='{aria_label}']");
    root.query_selector(&selector)
        .ok()
        .flatten()
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
}

async fn read_select_options(root: &web_sys::Element, aria_label: &str) -> Vec<String> {
    wait_until("select trigger rendered", || {
        select_trigger(root, aria_label).is_some()
    })
    .await;
    let trigger = select_trigger(root, aria_label).unwrap();
    if trigger.get_attribute("aria-expanded").as_deref() != Some("true") {
        trigger.click();
    }
    wait_until("select options opened", || {
        select_trigger(root, aria_label)
            .and_then(|el| el.get_attribute("aria-expanded"))
            .as_deref()
            == Some("true")
            && !select_option_texts(root).is_empty()
    })
    .await;
    let options = select_option_texts(root);
    if let Some(trigger) = select_trigger(root, aria_label)
        && trigger.get_attribute("aria-expanded").as_deref() == Some("true")
    {
        trigger.click();
        wait_until("select options closed", || {
            select_trigger(root, aria_label)
                .and_then(|el| el.get_attribute("aria-expanded"))
                .as_deref()
                != Some("true")
        })
        .await;
    }
    options
}
fn select_option_texts(root: &web_sys::Element) -> Vec<String> {
    let Ok(nodes) = root.query_selector_all("[data-slot='select-option']") else {
        return Vec::new();
    };
    (0..nodes.length())
        .filter_map(|index| nodes.item(index)?.text_content())
        .map(|text| text.trim().to_owned())
        .collect()
}

fn set_number_input(root: &web_sys::Element, aria_label: &str, value: &str) {
    let selector = format!("input[aria-label='{aria_label}']");
    let input = root
        .query_selector(&selector)
        .unwrap()
        .unwrap()
        .dyn_into::<web_sys::HtmlInputElement>()
        .unwrap();
    input.set_value(value);
    for event_name in ["input", "change"] {
        let init = web_sys::EventInit::new();
        init.set_bubbles(true);
        let event = web_sys::Event::new_with_event_init_dict(event_name, &init).unwrap();
        input.dispatch_event(&event).unwrap();
    }
}

#[component]
fn ExistingHalfHost(runtime: RuntimeHandle) -> Element {
    let _store = use_app_store_test_provider(runtime.0.clone());
    let workspace = use_signal(|| Workspace::Layout);
    let ctrl = use_existing_half(runtime.0, workspace);
    rsx! {
        div {
            output { id: "can-open", "{ctrl.can_open}" }
            button {
                id: "open-existing-half",
                disabled: !ctrl.can_open,
                onclick: move |_| ctrl.on_open.call(()),
                "Mirror existing half"
            }
            if let Some(projection) = ctrl.projection {
                ExistingHalfSetup {
                    projection,
                    on_cancel: ctrl.on_cancel,
                    on_create: ctrl.on_create,
                }
            }
        }
    }
}

#[component]
fn MatrixTransformHost(runtime: RuntimeHandle, matrix_id: String) -> Element {
    let _store = use_app_store_test_provider(runtime.0.clone());
    let selected = use_signal(|| {
        runtime.0.scope().map(|scope| ScopedTreeContext {
            scope,
            context: TreeContext::Matrix { matrix_id },
        })
    });
    let splay_affect = use_signal(|| MatrixSplayAffect::Column);
    let controller = use_workspace_matrix_transform(runtime.0, selected, splay_affect);
    rsx! {
        MatrixTransformInspector {
            controller,
            on_pick_splay_origin: |_| {},
            on_pick_anchor: |_| {},
            anchor_pick_pending: false,
            on_cancel_anchor_pick: |_| {},
            on_navigate_anchor_part: |_| {},
        }
    }
}

#[wasm_bindgen_test]
async fn existing_half_picker_excludes_paired_matrices_and_applies_with_undo() {
    let runtime = support::new_runtime();
    let (doc, partner_matrix_id) = paired_and_free_document();
    support::open_document(&runtime, doc).await;

    let root = test_mount_helpers::mount(
        VirtualDom::new_with_props(
            ExistingHalfHost,
            ExistingHalfHostProps {
                runtime: RuntimeHandle(runtime.clone()),
            },
        ),
        None,
    );

    wait_until("existing-half trigger ready", || {
        root.query_selector("#can-open")
            .ok()
            .flatten()
            .and_then(|el| el.text_content())
            .as_deref()
            == Some("true")
    })
    .await;

    button_by_text(&root, "Mirror existing half")
        .expect("open button")
        .click();

    wait_until("existing-half setup mounted", || {
        button_by_text(&root, "Create linked half").is_some()
    })
    .await;

    let options = read_select_options(&root, "Source layouts").await;
    assert!(
        options
            .iter()
            .any(|text| text == "All unpaired layouts on this board")
    );
    assert!(options.iter().any(|text| text == "Free Matrix"));
    assert!(
        !options.iter().any(|text| {
            text.contains("Left Matrix") || text == "m-left" || text == &partner_matrix_id
        }),
        "picker leaked already-paired matrix in {options:?}"
    );

    set_number_input(&root, "Mirror axis X", "100");
    gloo_timers::future::TimeoutFuture::new(0).await;
    button_by_text(&root, "Create linked half")
        .expect("create button")
        .click();

    wait_until("new canonical pair created", || {
        runtime
            .model()
            .accepted
            .is_some_and(|snap| snap.document.mirrored_pairs.len() == 2)
    })
    .await;

    let accepted = runtime.model().accepted.unwrap();
    let new_pair = accepted
        .document
        .mirrored_pairs
        .iter()
        .find(|pair| pair.id != "pair-1")
        .expect("newly created pair");
    assert!((new_pair.mapping.at.x - 200.0).abs() < 1e-6);
    assert_eq!(accepted.document.layouts.len(), 4);
    wait_until("picker disabled once all board matrices are paired", || {
        root.query_selector("#can-open")
            .ok()
            .flatten()
            .and_then(|el| el.text_content())
            .as_deref()
            == Some("false")
    })
    .await;

    runtime.undo().expect("undo mirrored pair creation");
    wait_until("undo restores unpaired matrix availability", || {
        runtime
            .model()
            .accepted
            .is_some_and(|snap| snap.document.mirrored_pairs.len() == 1)
            && root
                .query_selector("#can-open")
                .ok()
                .flatten()
                .and_then(|el| el.text_content())
                .as_deref()
                == Some("true")
    })
    .await;
}

async fn verify_unlink_with_undo_redo(
    runtime: &Rc<Runtime>,
    root: &web_sys::Element,
    partner_label: &str,
    materialized: impl Fn(&ProjectDoc) -> bool,
) {
    wait_until("mirror link row rendered", || {
        button_by_text(root, "Unlink").is_some()
    })
    .await;

    let text = root.text_content().unwrap_or_default();
    assert!(
        text.contains("Mirror link"),
        "missing Mirror link row: {text}"
    );
    assert!(text.contains(partner_label), "missing partner name: {text}");
    assert_eq!(read_select_options(root, "Mirror").await, vec!["None", "X"]);

    button_by_text(root, "Unlink")
        .expect("unlink button")
        .click();

    wait_until("unlink removes pair and materializes partner", || {
        runtime
            .model()
            .accepted
            .is_some_and(|snap| materialized(&snap.document))
            && button_by_text(root, "Unlink").is_none()
    })
    .await;

    let after_text = root.text_content().unwrap_or_default();
    assert!(!after_text.contains("Mirror link"));
    assert_eq!(
        read_select_options(root, "Mirror").await,
        vec!["None", "X", "Y"]
    );

    runtime.undo().expect("undo unlink");
    wait_until("undo restores pair and mirror link row", || {
        runtime
            .model()
            .accepted
            .is_some_and(|snap| snap.document.mirrored_pairs.len() == 1)
            && button_by_text(root, "Unlink").is_some()
    })
    .await;
    assert_eq!(read_select_options(root, "Mirror").await, vec!["None", "X"]);

    runtime.redo().expect("redo unlink");
    wait_until("redo re-unlinks pair", || {
        runtime
            .model()
            .accepted
            .is_some_and(|snap| snap.document.mirrored_pairs.is_empty())
            && button_by_text(root, "Unlink").is_none()
    })
    .await;
}

#[wasm_bindgen_test]
async fn matrix_transform_locks_mirror_y_and_unlinks_canonical_pair_with_undo() {
    let runtime = support::new_runtime();
    let (doc, _) = paired_and_free_document();
    support::open_document(&runtime, doc).await;

    let root = test_mount_helpers::mount(
        VirtualDom::new_with_props(
            MatrixTransformHost,
            MatrixTransformHostProps {
                runtime: RuntimeHandle(runtime.clone()),
                matrix_id: "m-left".into(),
            },
        ),
        None,
    );

    verify_unlink_with_undo_redo(&runtime, &root, "Linked to Right", |doc| {
        doc.mirrored_pairs.is_empty() && doc.matrices.len() == 3
    })
    .await;
}

#[wasm_bindgen_test]
async fn derived_partner_transform_inspector_shows_link_and_unlinks_with_undo_redo() {
    let runtime = support::new_runtime();
    let (doc, partner_matrix_id) = paired_and_free_document();
    support::open_document(&runtime, doc).await;

    let root = test_mount_helpers::mount(
        VirtualDom::new_with_props(
            MatrixTransformHost,
            MatrixTransformHostProps {
                runtime: RuntimeHandle(runtime.clone()),
                matrix_id: partner_matrix_id.clone(),
            },
        ),
        None,
    );

    verify_unlink_with_undo_redo(&runtime, &root, "Linked to Left", |doc| {
        doc.mirrored_pairs.is_empty() && doc.matrices.iter().any(|m| m.id == partner_matrix_id)
    })
    .await;
}
