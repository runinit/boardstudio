//! Port of `layout_layers_tests.rs`: switch/keycap visibility stays
//! independent as the layer hidden set changes, through the real Scene with
//! the production layer mapping.
use super::{open_runtime, rendered, revision};
use crate::workspace::scene_layers;
use crate::workspace::test_support::{
    LayoutCanvasScene, SceneHighlights, SceneSource, SceneViewport,
};
use boardstudio_core::model::{Board, ProjectDoc};
use boardstudio_web_ui_model::state::RelationHighlight;
use dioxus::prelude::*;
use std::collections::BTreeSet;
use std::sync::Arc;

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

#[derive(Props, Clone, PartialEq)]
struct LayersCaseProps {
    document: Arc<ProjectDoc>,
    scene: Arc<boardstudio_core::model::SceneDelta>,
    hidden: BTreeSet<String>,
}

#[component]
fn RenderLayersCase(props: LayersCaseProps) -> Element {
    let highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| RelationHighlight(highlight));
    rsx! {
        svg {
            LayoutCanvasScene {
                source: SceneSource { document: props.document, scene: props.scene, board_id: "board".into() },
                highlights: SceneHighlights { preview_active: false, accepted_scene: None, spacing_ghost: None },
                viewport: SceneViewport { view_width_world: 200.0, surface_width_px: 800.0, focused_half: None, anchor_badge: None },
                layers: scene_layers(&props.hidden, false),
                selected_ids: Vec::new(), selected_context: None,
                on_matrix_pointer_down: |_| {}, on_part_pointer_down: |_| {},
            }
        }
    }
}

fn render_case(
    document: &Arc<ProjectDoc>,
    scene: &Arc<boardstudio_core::model::SceneDelta>,
    hidden: &[&str],
) -> String {
    let mut dom = VirtualDom::new_with_props(
        RenderLayersCase,
        LayersCaseProps {
            document: document.clone(),
            scene: scene.clone(),
            hidden: hidden.iter().map(|name| name.to_string()).collect(),
        },
    );
    rendered(&mut dom)
}

fn count(rendered: &str, needle: &str) -> usize {
    rendered.matches(needle).count()
}

/// The outline polygon is the only element with a dynamic `points`
/// attribute; the scene-part shell carries the dynamic `data-part-id`; the
/// keycap's inner rect is the only 15-unit box (18 − 2×1.5 inset). Static
/// `data-geometry` attributes live in templates, so the mutations below read
/// these dynamic markers instead of the browser's DOM selectors.
fn markers(rendered: &str) -> (usize, usize, usize) {
    (
        count(rendered, "name: \"points\""),
        count(rendered, "name: \"data-part-id\""),
        count(rendered, "Text(\"15\")"),
    )
}

#[test]
fn switch_visibility_keeps_keycaps_independent() {
    let runtime = open_runtime(document());
    let accepted = runtime.model().accepted.expect("accepted document");
    let document = accepted.document.clone();
    let scene = accepted.scene.clone();
    let before = revision(&runtime);

    let shown = render_case(&document, &scene, &[]);
    assert_eq!(
        markers(&shown),
        (1, 1, 2),
        "the scene shows its switch outline, part shell, and keycap: {shown}"
    );
    // Layout layers start collapsed at the persistent bottom edge: nothing
    // hidden, so the production mapping keeps every layer on.
    assert_eq!(
        scene_layers(&BTreeSet::new(), false),
        crate::workspace::test_support::SceneLayers {
            keys: true,
            components: true,
            keycaps: true,
            footprints: false,
        }
    );

    let no_switches = render_case(&document, &scene, &["Keys"]);
    assert_eq!(
        markers(&no_switches),
        (0, 1, 2),
        "hiding switches removes the outline but preserves the keycap shell: {no_switches}"
    );

    let bare = render_case(&document, &scene, &["Keys", "Keycaps"]);
    assert_eq!(
        markers(&bare),
        (0, 0, 0),
        "hiding keycaps removes the keycaps and the scene part: {bare}"
    );

    let restored = render_case(&document, &scene, &["Keycaps"]);
    assert_eq!(
        markers(&restored),
        (1, 1, 0),
        "showing switches restores the outline without keycaps: {restored}"
    );
    assert_eq!(
        revision(&runtime),
        before,
        "toggling visibility writes no revision"
    );
}
