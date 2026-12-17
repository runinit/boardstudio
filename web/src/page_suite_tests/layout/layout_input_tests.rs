//! Browser tests for workbench keyboard/pointer input admission and focus recovery.
use super::*;
use boardstudio_application::{Scope, SessionEpoch};
use boardstudio_core::model::Vec2;
use boardstudio_web_ui_shared::{
    test_wait::wait_until,
    ui::alert_dialog::{AlertDialog, AlertDialogTitle},
};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

#[wasm_bindgen_test]
async fn space_pan_prevents_scroll_on_layout_controls_but_allows_typing() {
    let root = test_mount_helpers::mount(VirtualDom::new(CanvasHost), None);
    expect_state(&root, "None|false|false").await;
    for (target, prevents_scroll) in [
        ("#typing-control", false),
        ("#arm-pan", true),
        ("#canvas-panel-key", false),
        ("#canvas-key", true),
    ] {
        assert_eq!(keydown(&root, target, " ", "Space"), prevents_scroll);
    }
}

#[component]
fn CanvasHost() -> Element {
    let input = use_layout_input();
    let interaction = use_context::<LayoutInteraction>();
    let mut refresh = use_signal(|| 0u64);
    let mut modal_open = use_signal(|| false);
    let _ = (refresh(), interaction.version());
    let state = format!(
        "{:?}|{}|{}",
        interaction.current(),
        interaction.space_down(),
        interaction.control_down()
    );
    let scope = || Scope {
        session_epoch: SessionEpoch(0),
        scope_epoch: 0,
        document_id: "p".into(),
        board_id: "b".into(),
        instance_id: None,
    };
    let mut arm = move |mode: CanvasMode| {
        let seed = match mode {
            CanvasMode::Panning => GestureSeed::Pan {
                scope: scope(),
                generation: 0,
                start_camera: Vec2::default(),
                direct: false,
            },
            CanvasMode::DraggingParts => GestureSeed::PartDrag {
                scope: scope(),
                generation: 0,
                origin_mm: Vec2::default(),
                positions: Vec::new(),
            },
            _ => return,
        };
        interaction.handle(CanvasEvent::PointerDown {
            id: 7,
            client: (0.0, 0.0),
            control: false,
            seed: Some(seed),
        });
        refresh += 1;
    };
    rsx! {
        main { id: "m1-workbench", tabindex: "-1",
            onkeydown: move |event| input.keydown(&event, true, true),
            onkeyup: move |event| input.keyup(event),
            onpointerdown: move |event| input.pointerdown(event),
            input { id: "typing-control" }
            div { onkeydown: move |event| { event.stop_propagation(); input.keydown(&event, false, true); },
                svg { id: "canvas-key", role: "group", tabindex: "0" }
                button { id: "canvas-panel-key", "Panel" }
            }
            button { id: "plain-key", onkeydown: move |event| { event.stop_propagation(); input.keydown(&event, false, false); }, "Plain" }
            button { id: "arm-pan", onclick: move |_| arm(CanvasMode::Panning), "Arm pan" }
            button { id: "arm-drag", onclick: move |_| arm(CanvasMode::DraggingParts), "Arm drag" }
            button { id: "set-control", onclick: move |_| { interaction.sync_control(true); refresh += 1; }, "Set control" }
            button { id: "open-modal", onclick: move |_| modal_open.set(true), "Modal" }
            button { id: "refresh", onclick: move |_| refresh += 1, "Refresh" }
            div { id: "pointer-sync", "Sync target" }
            output { id: "interaction-state", "{state}" }
            AlertDialog { open: Some(modal_open()), on_open_change: move |next| modal_open.set(next), AlertDialogTitle { "Modal" } }
        }
    }
}

fn canvas_state(root: &test_mount_helpers::MountedRoot) -> Option<String> {
    root.query_selector("#interaction-state")
        .ok()
        .flatten()
        .and_then(|state| state.text_content())
}

async fn expect_state(root: &test_mount_helpers::MountedRoot, expected: &'static str) {
    wait_until("canvas interaction state", || {
        canvas_state(root).as_deref() == Some(expected)
    })
    .await;
    assert_eq!(canvas_state(root).as_deref(), Some(expected));
}

fn click(root: &test_mount_helpers::MountedRoot, selector: &str) {
    root.query_selector(selector)
        .unwrap()
        .unwrap()
        .dyn_into::<web_sys::HtmlElement>()
        .unwrap()
        .click();
}

fn keydown(root: &test_mount_helpers::MountedRoot, selector: &str, key: &str, code: &str) -> bool {
    let init = web_sys::KeyboardEventInit::new();
    init.set_key(key);
    init.set_code(code);
    init.set_bubbles(true);
    init.set_cancelable(true);
    let event =
        web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init).unwrap();
    root.query_selector(selector)
        .unwrap()
        .unwrap()
        .dispatch_event(&event)
        .unwrap();
    event.default_prevented()
}

#[wasm_bindgen_test]
async fn non_layout_canvas_admits_space_pan_and_escape_without_control() {
    let root = test_mount_helpers::mount(VirtualDom::new(CanvasHost), None);
    expect_state(&root, "None|false|false").await;
    assert!(!keydown(&root, "#canvas-panel-key", " ", "Space"));
    assert!(keydown(&root, "#canvas-key", " ", "Space"));
    click(&root, "#refresh");
    expect_state(&root, "None|true|false").await;
    click(&root, "#arm-pan");
    expect_state(&root, "Some(Panning)|true|false").await;
    assert!(!keydown(&root, "#canvas-key", "Control", "ControlLeft"));
    click(&root, "#refresh");
    expect_state(&root, "Some(Panning)|true|false").await;
    assert!(keydown(&root, "#canvas-panel-key", "Escape", "Escape"));
    expect_state(&root, "None|true|false").await;
    click(&root, "#arm-drag");
    expect_state(&root, "Some(DraggingParts)|true|false").await;
    assert!(keydown(&root, "#canvas-key", "Escape", "Escape"));
    expect_state(&root, "None|true|false").await;
}

#[wasm_bindgen_test]
async fn non_canvas_ignores_space_and_pointerdown_clears_stale_control() {
    let root = test_mount_helpers::mount(VirtualDom::new(CanvasHost), None);
    expect_state(&root, "None|false|false").await;
    assert!(!keydown(&root, "#plain-key", " ", "Space"));
    click(&root, "#arm-pan");
    expect_state(&root, "None|false|false").await;
    click(&root, "#set-control");
    expect_state(&root, "None|false|true").await;
    let pointer =
        js_sys::eval("new PointerEvent('pointerdown', {bubbles: true, button: 0, ctrlKey: false})")
            .unwrap()
            .dyn_into::<web_sys::Event>()
            .unwrap();
    root.query_selector("#pointer-sync")
        .unwrap()
        .unwrap()
        .dispatch_event(&pointer)
        .unwrap();
    expect_state(&root, "None|false|false").await;
    let document = web_sys::window().unwrap().document().unwrap();
    let blur = || {
        if let Some(el) = document
            .active_element()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = el.blur();
        }
        assert_eq!(document.active_element().unwrap().tag_name(), "BODY");
    };
    blur();
    focus_workbench_if_body();
    assert_eq!(document.active_element().unwrap().id(), "m1-workbench");
    click(&root, "#open-modal");
    wait_until("open dialog", || {
        document
            .query_selector("[data-state='open'] [aria-modal='true']")
            .ok()
            .flatten()
            .is_some()
    })
    .await;
    blur();
    focus_workbench_if_body();
    assert_eq!(document.active_element().unwrap().tag_name(), "BODY");
}
