//! Port of `ghost_tests.rs`: the drag-preview scene ghost, through
//! the real Scene with rendered-mutation assertions instead of DOM queries.
use super::rendered;
use crate::workspace::test_support::{
    LayoutCanvasScene, SceneHighlights, SceneSource, SceneViewport, column_at_origin,
    one_key_matrix, one_key_scene, scene, switch_document,
};
use boardstudio_core::model::{ProjectDoc, SceneDelta};
use boardstudio_web_ui_model::state::RelationHighlight;
use dioxus::prelude::*;
use std::sync::Arc;

fn spacing_fixture() -> (Arc<ProjectDoc>, Arc<SceneDelta>, Arc<SceneDelta>) {
    let mut document = switch_document(
        "canvas",
        "Canvas",
        &["matrix/left/r0c0", "matrix/right/r0c0"],
    );
    document.matrices.extend([
        one_key_matrix("left", "matrix/left/r0c0", 0.0),
        one_key_matrix("right", "matrix/right/r0c0", 0.0),
    ]);
    let scene_with = |half_gap: f64| {
        scene(&[
            one_key_scene("left", -half_gap, 0.0, &[column_at_origin()]),
            one_key_scene("right", half_gap, 0.0, &[column_at_origin()]),
        ])
    };
    // Narrow spacing (keys at ±30) and the widened spacing (keys at ±35).
    (Arc::new(document), scene_with(30.0), scene_with(35.0))
}

fn ghost_fixture() -> (Arc<ProjectDoc>, Arc<SceneDelta>, Arc<SceneDelta>) {
    let mut document = switch_document("canvas", "Canvas", &["matrix/m/r0c0"]);
    document
        .matrices
        .push(one_key_matrix("m", "matrix/m/r0c0", 0.0));
    let scene_with = |x, y| scene(&[one_key_scene("m", x, y, &[column_at_origin()])]);
    (
        Arc::new(document),
        scene_with(0.0, 0.0),
        scene_with(9.0, 4.0),
    )
}

#[derive(Props, Clone, PartialEq)]
struct GhostCaseProps {
    document: Arc<ProjectDoc>,
    displayed: Arc<SceneDelta>,
    accepted: Option<Arc<SceneDelta>>,
    preview: bool,
}

#[component]
fn RenderGhostCase(props: GhostCaseProps) -> Element {
    let highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| RelationHighlight(highlight));
    rsx! {
        svg {
            LayoutCanvasScene {
                source: SceneSource { document: props.document, scene: props.displayed, board_id: "board".into() },
                highlights: SceneHighlights { preview_active: props.preview, accepted_scene: props.accepted },
                viewport: SceneViewport { view_width_world: 200.0, surface_width_px: 800.0, focused_half: None, anchor_badge: None },
                layers: crate::workspace::test_support::SceneLayers { keys: true, components: true, keycaps: true, footprints: false },
                selected_ids: Vec::new(), selected_context: None,
                on_matrix_pointer_down: |_| {}, on_part_pointer_down: |_| {},
            }
        }
    }
}

fn render_case(
    document: Arc<ProjectDoc>,
    displayed: Arc<SceneDelta>,
    accepted: Option<Arc<SceneDelta>>,
    preview: bool,
) -> String {
    let mut dom = VirtualDom::new_with_props(
        RenderGhostCase,
        GhostCaseProps {
            document,
            displayed,
            accepted,
            preview,
        },
    );
    rendered(&mut dom)
}

/// Ghost rects carry the dynamic `data-ghost` attribute (`scene`).
fn ghost_count(view: &str, kind: &str) -> usize {
    view.matches(&format!("value: Text(\"{kind}\")")).count()
}

#[test]
fn settled_scene_without_ghost_draws_nothing() {
    let (document, _, wide) = spacing_fixture();
    let view = render_case(document, wide, None, false);
    assert_eq!(
        ghost_count(&view, "scene"),
        0,
        "no ghost prop means no ghost rects: {view}"
    );
    assert!(
        !view.contains(" mm"),
        "no ghost prop means no axis note: {view}"
    );
}

/// Ticket 23 slice 10: a transform preview ghosts the pre-drag pose
/// of every moved matrix key until the preview clears.
#[test]
fn transform_preview_ghosts_the_pre_drag_pose() {
    let (document, initial_scene, preview_scene) = ghost_fixture();
    let settled = render_case(document.clone(), initial_scene.clone(), None, false);
    assert_eq!(
        ghost_count(&settled, "scene"),
        0,
        "the settled scene carries no ghosts: {settled}"
    );
    let previewed = render_case(
        document.clone(),
        preview_scene,
        Some(initial_scene.clone()),
        true,
    );
    assert_eq!(
        ghost_count(&previewed, "scene"),
        1,
        "the preview ghosts the pre-drag pose: {previewed}"
    );
    assert!(
        previewed.contains("translate(0 0)"),
        "the ghost sits on the pre-drag pose: {previewed}"
    );
    let (multi_doc, narrow, wide) = spacing_fixture();
    let multi_preview = render_case(multi_doc, wide, Some(narrow), true);
    assert_eq!(
        ghost_count(&multi_preview, "scene"),
        2,
        "active preview ghosts every moved matrix key: {multi_preview}"
    );
    assert!(
        multi_preview.contains("translate(-30 0)") && multi_preview.contains("translate(30 0)"),
        "multi-key preview ghosts sit on their pre-drag poses: {multi_preview}"
    );
    let cleared = render_case(document, initial_scene, None, false);
    assert_eq!(
        ghost_count(&cleared, "scene"),
        0,
        "clearing the preview retires its ghosts: {cleared}"
    );
}
