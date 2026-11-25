use super::super::objects;
use super::*;
use crate::page_suite_tests::layout::test_mount_helpers::canvas::{
    one_key_matrix, one_key_scene, scene, switch_document,
};
use crate::page_suite_tests::layout::test_mount_helpers::{
    self, EditorProbe, MountedRoot, mount, mount_editor,
};
use boardstudio_web_ui_shared::test_wait::wait_until;
use serde_json::json;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::wasm_bindgen_test;

/// A split pair with a detached diode part: left/right 1x1 switch
/// matrices under a mirror link, plus `d1` placed from the left half
/// origin so the canvas draws the dim label, the axis note, the ring
/// and a part name together.
fn chrome_fixture() -> (Arc<ProjectDoc>, Arc<SceneDelta>) {
    let mut document = switch_document("chrome", "Chrome", &["matrix/left/r0c0"]);
    document
        .matrices
        .push(one_key_matrix("left", "matrix/left/r0c0", -30.0));
    document.boards[0].part_ids.push("d1".into());
    document.parts.push(
        serde_json::from_value(json!({
            "id": "d1", "definitionId": "diode", "reference": "D1",
            "pose": {"at": {"x": -20.0, "y": 10.0}, "rotation": 0.0}, "side": "front",
            "keycap": null
        }))
        .unwrap(),
    );
    document.definitions.push(
        serde_json::from_value(json!({
            "id": "diode", "name": "Diode", "kind": "passive",
            "courtyard": [
                {"x": -7.0, "y": -7.0}, {"x": 7.0, "y": -7.0},
                {"x": 7.0, "y": 7.0}, {"x": -7.0, "y": 7.0}
            ],
            "pads": []
        }))
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "left", "name": "Left half", "boardId": "board",
            "matrixIds": ["left"], "partIds": ["d1"]
        }))
        .unwrap(),
    );
    document.layouts.push(
        serde_json::from_value(json!({
            "id": "right", "name": "Right half", "boardId": "board",
            "matrixIds": [], "partIds": []
        }))
        .unwrap(),
    );
    document.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair",
        "source": {"kind": "sameBoardLayout", "id": "left"},
        "destination": {"kind": "sameBoardLayout", "id": "right"},
        "mapping": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0},
        "overrides": []
    }]))
    .unwrap();
    let scene = scene(&[
        one_key_scene("left", -30.0, 0.0, &[]),
        one_key_scene("mirror_70616972_left", 30.0, 0.0, &[]),
    ]);
    (Arc::new(document), scene)
}

fn chrome_badge() -> anchor_badge::AnchorBadge {
    anchor_badge::AnchorBadge {
        anchor: Vec2 { x: -30.0, y: 0.0 },
        selection: Vec2 { x: -11.0, y: 0.0 },
        highlight: Vec::new(),
        label: "Column 1 · spread, stagger, splay carry".to_owned(),
        tied: true,
    }
}

#[derive(Props, Clone, PartialEq)]
struct ChromeCaseProps {
    document: Arc<ProjectDoc>,
    scene: Arc<SceneDelta>,
    ghost: SpacingGhost,
    badge: anchor_badge::AnchorBadge,
    view_width: f64,
}

#[component]
fn RenderChromeCase(props: ChromeCaseProps) -> Element {
    let highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| super::super::RelationHighlight(highlight));
    // A real viewport mapping: 800x600 CSS px over the view box, so the
    // browser maps world units to screen pixels and getBBox reads true
    // on-screen sizes.
    let view_box = format!("0 0 {} {}", props.view_width, props.view_width * 0.75);
    rsx! {
        svg { width: "800", height: "600", view_box: "{view_box}",
            Scene {
                source: SceneSource { document: props.document, scene: props.scene, board_id: "board".into() },
                highlights: SceneHighlights { preview_active: false, accepted_scene: None, spacing_ghost: Some(props.ghost) },
                viewport: SceneViewport { view_width_world: props.view_width, surface_width_px: 800.0, focused_half: Some(SplitHalf::Left), anchor_badge: Some(props.badge) },
                layers: SceneLayers { keys: true, components: true, keycaps: true, footprints: false },
                selected_ids: Vec::new(), selected_context: None,
                on_matrix_pointer_down: |_| {}, on_part_pointer_down: |_| {},
            }
        }
    }
}

async fn mount_chrome(view_width: f64) -> MountedRoot {
    let (document, scene) = chrome_fixture();
    let document = match boardstudio_application::resolved_document(&document) {
        std::borrow::Cow::Borrowed(_) => document,
        std::borrow::Cow::Owned(resolved) => Arc::new(resolved),
    };
    let ghost = SpacingGhost {
        scene: scene.clone(),
        delta_mm: 10.0,
        axis_x: 0.0,
    };
    let root = mount(
        VirtualDom::new_with_props(
            RenderChromeCase,
            ChromeCaseProps {
                document,
                scene,
                ghost,
                badge: chrome_badge(),
                view_width,
            },
        ),
        None,
    );
    wait_until("the fixed-size chrome renders", || {
        root.query_selector("[data-focus-label='split']")
            .unwrap()
            .is_some()
    })
    .await;
    root
}

/// World units behind an inline `font-size:…px` style. Browsers may
/// serialize the declaration with whitespace or a trailing semicolon.
fn style_world_size(root: &web_sys::Element, selector: &str) -> f64 {
    let node = root
        .query_selector(selector)
        .unwrap()
        .unwrap_or_else(|| panic!("missing {selector}"));
    let style = node
        .dyn_into::<web_sys::SvgElement>()
        .unwrap()
        .get_attribute("style")
        .unwrap_or_default();
    style
        .split(';')
        .find_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            (name.trim() == "font-size").then(|| value.trim().to_owned())
        })
        .and_then(|value| value.trim_end_matches("px").parse().ok())
        .unwrap_or_else(|| panic!("no font-size in {selector} style {style:?}"))
}

/// World units per screen pixel for the mounted surface width.
fn on_screen(world: f64, view_width: f64) -> f64 {
    world / (view_width / 800.0)
}

/// True on-screen height in CSS px through the browser's own view-box
/// mapping (all transforms included), independent of the helper under
/// test.
fn bbox_height(root: &web_sys::Element, selector: &str) -> f64 {
    root.query_selector(selector)
        .unwrap()
        .unwrap_or_else(|| panic!("missing {selector}"))
        .get_bounding_client_rect()
        .height()
}

/// Ticket 02 RED: one scene at two zoom levels keeps every technical
/// label at 11 px on screen. It fails while labels use world units.
#[wasm_bindgen_test]
async fn labels_hold_eleven_px_across_zooms() {
    let mut real_heights: Vec<Vec<f64>> = Vec::new();
    for view_width in [200.0, 100.0] {
        let root = mount_chrome(view_width).await;
        for selector in [
            "[data-focus-label='split']",
            "[data-ghost-note='spacing']",
            "[data-part-label]",
        ] {
            let px = on_screen(style_world_size(&root, selector), view_width);
            assert!(
                (px - 11.0).abs() < 0.5,
                "{selector} reads {px:.2} px on screen at view width {view_width}, want 11"
            );
        }
        real_heights.push(
            [
                "[data-focus-label='split']",
                "[data-ghost-note='spacing']",
                "[data-part-label]",
            ]
            .iter()
            .map(|selector| bbox_height(&root, selector))
            .collect(),
        );
        assert!(
            root.query_selector("[data-anchor-chrome='label']")
                .unwrap()
                .is_none(),
            "the canvas carries no badge label at view width {view_width}; it lives in the readout"
        );
    }
    // True pixels through the browser mapping: the same label measures
    // the same height at both zooms.
    for (wide, close) in real_heights[0].iter().zip(real_heights[1].iter()) {
        assert!(
            (wide - close).abs() < 0.5,
            "label measures {wide:.2} px at one zoom and {close:.2} px at the other"
        );
    }
}

/// Ticket 02: the anchor ring holds 7 px on screen at both zooms.
#[wasm_bindgen_test]
async fn anchor_ring_holds_seven_px_across_zooms() {
    for view_width in [200.0, 100.0] {
        let root = mount_chrome(view_width).await;
        let ring = root
            .query_selector("[data-anchor-chrome='ring']")
            .unwrap()
            .expect("the anchor ring renders");
        let radius: f64 = ring
            .get_attribute("r")
            .unwrap_or_default()
            .parse()
            .expect("the ring radius parses");
        let diameter = on_screen(2.0 * radius, view_width);
        assert!(
            (diameter - 7.0).abs() < 0.5,
            "the ring reads {diameter:.2} px across at view width {view_width}, want 7"
        );
        // True pixels through the browser mapping.
        let real = bbox_height(&root, "[data-anchor-chrome='ring']");
        assert!(
            (real - 7.0).abs() < 0.5,
            "the ring measures {real:.2} px across at view width {view_width}, want 7"
        );
    }
}

/// Mount the real Layout editor on the chrome document (empty matrix
/// scenes: only the detached diode part draws).
async fn mount_chrome_editor(root_id: &'static str) -> (EditorProbe, MountedRoot) {
    let (document, _) = chrome_fixture();
    let runtime = test_mount_helpers::open_document((*document).clone()).await;
    let (probe, root) = mount_editor(root_id, runtime);
    wait_until("the Layout canvas draws the diode part", || {
        root.query_selector("[data-geometry='scene-part']")
            .unwrap()
            .is_some()
    })
    .await;
    (probe, root)
}

fn readout(root_id: &'static str) -> String {
    web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .query_selector(&format!("#{root_id} [data-canvas-anchor-readout]"))
        .unwrap()
        .map(|node| node.text_content().unwrap_or_default())
        .unwrap_or_default()
}

/// Ticket 02: a part selection names the half origin in the readout, and
/// clearing the selection clears the readout with the ring.
#[wasm_bindgen_test]
async fn part_selection_reads_placed_from_and_clears() {
    let root_id = "chrome-part-readout";
    let (probe, _root) = mount_chrome_editor(root_id).await;
    probe.select(objects::TreeContext::Component {
        part_id: Some("d1".into()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    });
    wait_until("the readout names the part anchor", || {
        readout(root_id).contains("Left half origin · default")
    })
    .await;
    assert_eq!(
        readout(root_id),
        "Placed from Left half origin · default",
        "the readout carries the full Placed from text"
    );
    let dom_document = web_sys::window().unwrap().document().unwrap();
    assert!(
        dom_document
            .query_selector(&format!("#{root_id} [data-anchor-chrome='ring']"))
            .unwrap()
            .is_some(),
        "the 7 px ring marks the anchor while the readout stands"
    );
    probe.select(objects::TreeContext::Board {
        board_id: "board".into(),
    });
    wait_until("clearing the selection clears the readout", || {
        readout(root_id).is_empty()
    })
    .await;
    assert!(
        dom_document
            .query_selector(&format!("#{root_id} [data-anchor-chrome='badge']"))
            .unwrap()
            .is_none(),
        "clearing the selection clears the ring with the readout"
    );
}
