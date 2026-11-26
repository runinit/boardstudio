//! Port of `spacing_ghost_render_tests.rs` and `ghost_tests.rs`: the
//! spacing ghost and axis note plus the drag-preview scene ghost, through
//! the real Scene with rendered-mutation assertions instead of DOM queries.
use super::rendered;
use crate::workspace::test_support::{
    LayoutCanvasScene, SceneHighlights, SceneSource, SceneViewport, SpacingGhost, column_at_origin,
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
struct SpacingCaseProps {
    document: Arc<ProjectDoc>,
    displayed: Arc<SceneDelta>,
    accepted: Option<Arc<SceneDelta>>,
    ghost: Option<SpacingGhost>,
    preview: bool,
}

#[component]
fn RenderSpacingCase(props: SpacingCaseProps) -> Element {
    let highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| RelationHighlight(highlight));
    rsx! {
        svg {
            LayoutCanvasScene {
                source: SceneSource { document: props.document, scene: props.displayed, board_id: "board".into() },
                highlights: SceneHighlights { preview_active: props.preview, accepted_scene: props.accepted, spacing_ghost: props.ghost },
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
    ghost: Option<SpacingGhost>,
    preview: bool,
) -> String {
    let mut dom = VirtualDom::new_with_props(
        RenderSpacingCase,
        SpacingCaseProps {
            document,
            displayed,
            accepted,
            ghost,
            preview,
        },
    );
    rendered(&mut dom)
}

/// Ghost rects carry the dynamic `data-ghost` attribute (`spacing` or
/// `scene`); static `data-ghost-note` lives in templates, so the axis note
/// reads through its dynamic text instead.
fn ghost_count(view: &str, kind: &str) -> usize {
    view.matches(&format!("value: Text(\"{kind}\")")).count()
}

#[test]
fn widening_ghosts_the_narrow_keys_with_a_plus_note() {
    let (document, narrow, wide) = spacing_fixture();
    let view = render_case(
        document,
        wide,
        None,
        Some(SpacingGhost {
            scene: narrow,
            delta_mm: 10.0,
            axis_x: 0.0,
        }),
        false,
    );
    assert_eq!(
        ghost_count(&view, "spacing"),
        2,
        "both halves ghost at the previous spacing: {view}"
    );
    assert!(
        view.contains("translate(-30 0)"),
        "the left ghost sits on its narrow pose: {view}"
    );
    assert!(
        view.contains("translate(30 0)"),
        "the right ghost sits on its narrow pose: {view}"
    );
    assert!(
        view.contains("+10.0 mm"),
        "the axis carries the widening delta: {view}"
    );
    // Ticket 02: the note sits a fixed 14 px screen gap above the top
    // key edge: 9.025 half key plus 3.5 world units at this zoom.
    assert!(
        view.contains("translate(0 12.5"),
        "the note sits on the axis above the keys: {view}"
    );
}

#[test]
fn narrowing_ghosts_the_wide_keys_with_a_minus_note() {
    let (document, narrow, wide) = spacing_fixture();
    let view = render_case(
        document,
        narrow,
        None,
        Some(SpacingGhost {
            scene: wide,
            delta_mm: -6.0,
            axis_x: 0.0,
        }),
        false,
    );
    assert_eq!(
        ghost_count(&view, "spacing"),
        2,
        "both halves ghost at the wide poses: {view}"
    );
    assert!(
        view.contains("translate(-35 0)"),
        "the left ghost sits on its wide pose: {view}"
    );
    assert!(
        view.contains("−6.0 mm"),
        "the axis carries the narrowing delta: {view}"
    );
}

#[test]
fn settled_scene_without_ghost_draws_nothing() {
    let (document, _, wide) = spacing_fixture();
    let view = render_case(document, wide, None, None, false);
    assert_eq!(
        ghost_count(&view, "spacing"),
        0,
        "no ghost prop means no ghost rects: {view}"
    );
    assert!(
        !view.contains(" mm"),
        "no ghost prop means no axis note: {view}"
    );
}

#[test]
fn drag_preview_preempts_the_spacing_ghost() {
    let (document, narrow, wide) = spacing_fixture();
    let view = render_case(
        document,
        wide,
        Some(narrow.clone()),
        Some(SpacingGhost {
            scene: narrow,
            delta_mm: 10.0,
            axis_x: 0.0,
        }),
        true,
    );
    assert_eq!(
        ghost_count(&view, "scene"),
        2,
        "the preview still ghosts the pre-drag pose: {view}"
    );
    assert_eq!(
        ghost_count(&view, "spacing"),
        0,
        "the spacing ghost hides while a preview is up: {view}"
    );
    assert!(
        !view.contains(" mm"),
        "the axis note hides while a preview is up: {view}"
    );
}

/// Ticket 23 slice 10: a transform preview ghosts the pre-drag pose
/// of every moved matrix key until the preview clears.
#[test]
fn transform_preview_ghosts_the_pre_drag_pose() {
    let (document, initial_scene, preview_scene) = ghost_fixture();
    let settled = render_case(document.clone(), initial_scene.clone(), None, None, false);
    assert_eq!(
        ghost_count(&settled, "scene"),
        0,
        "the settled scene carries no ghosts: {settled}"
    );
    let previewed = render_case(
        document.clone(),
        preview_scene,
        Some(initial_scene.clone()),
        None,
        false,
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
    let cleared = render_case(document, initial_scene, None, None, false);
    assert_eq!(
        ghost_count(&cleared, "scene"),
        0,
        "clearing the preview retires its ghosts: {cleared}"
    );
}
