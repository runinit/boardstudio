//! Read-only Layout canvas projection and scene rendering.

mod layers;
mod part_contents;
mod prepare;

use crate::anchor_badge;
use crate::layout_matrix_relations;
use crate::objects::ScopedTreeContext;
use boardstudio_model::model::SceneDelta;
use boardstudio_web_ui_model::split_focus::SplitHalf;
use dioxus::prelude::*;
use std::sync::Arc;

pub use boardstudio_web_ui_shared::canvas_surface::CanvasSceneSource as SceneSource;
pub use prepare::snap_origins;

/// Ghost of the previous spacing. After a committed edit changes a split pair's evaluated
/// spacing, this carries the pre-commit scene plus the spacing delta and pair axis.
#[derive(Clone, Debug)]
pub struct SpacingGhost {
    pub scene: Arc<SceneDelta>,
    pub delta_mm: f64,
    pub axis_x: f64,
}

impl PartialEq for SpacingGhost {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.scene, &other.scene)
            && self.delta_mm == other.delta_mm
            && self.axis_x == other.axis_x
    }
}

#[derive(Clone, PartialEq)]
pub struct SceneViewport {
    pub view_width_world: f64,
    pub surface_width_px: f64,
    pub focused_half: Option<SplitHalf>,
    pub anchor_badge: Option<anchor_badge::AnchorBadge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneLayers {
    pub keys: bool,
    pub components: bool,
    pub keycaps: bool,
    pub footprints: bool,
}

#[derive(Clone)]
pub struct SceneHighlights {
    pub preview_active: bool,
    pub accepted_scene: Option<Arc<SceneDelta>>,
    pub spacing_ghost: Option<SpacingGhost>,
}

impl PartialEq for SceneHighlights {
    fn eq(&self, other: &Self) -> bool {
        self.preview_active == other.preview_active
            && match (&self.accepted_scene, &other.accepted_scene) {
                (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
                (None, None) => true,
                _ => false,
            }
            && self.spacing_ghost == other.spacing_ghost
    }
}

#[derive(Props, Clone)]
pub struct LayoutCanvasProps {
    pub source: SceneSource,
    pub highlights: SceneHighlights,
    pub viewport: SceneViewport,
    pub layers: SceneLayers,
    pub selected_ids: Vec<String>,
    pub selected_context: Option<ScopedTreeContext>,
    pub on_matrix_pointer_down: EventHandler<MatrixPointerDown>,
    pub on_part_pointer_down: EventHandler<PartPointerDown>,
}

impl PartialEq for LayoutCanvasProps {
    fn eq(&self, other: &Self) -> bool {
        // Props memoization refreshes callbacks even when the geometry does not rerender.
        self.source == other.source
            && self.highlights == other.highlights
            && self.viewport == other.viewport
            && self.layers == other.layers
            && self.selected_ids == other.selected_ids
            && self.selected_context == other.selected_context
    }
}

#[component]
pub fn LayoutCanvasScene(props: LayoutCanvasProps) -> Element {
    let LayoutCanvasProps {
        source,
        highlights,
        viewport,
        layers,
        selected_ids,
        selected_context,
        on_matrix_pointer_down,
        on_part_pointer_down,
    } = props;
    #[cfg(any(test, feature = "test-support"))]
    SCENE_RENDERS.with(|count| count.set(count.get() + 1));

    let hovered_part = use_signal(|| None::<String>);
    let hovered_id = hovered_part().filter(|id| !layout_matrix_relations::field_previews(Some(id)));
    let prepared = prepare::PreparedScene::new(&source, &highlights, &viewport);
    let projection = prepared.project(&source.scene.transforms);
    let ghosts = prepared.collect_ghosts(&projection, &highlights);
    let preview_active = highlights.preview_active;

    rsx! {
        g {
            class: if preview_active { "[&_[data-matrix-id]]:stroke-warning [&_[data-geometry=keycap]_rect]:stroke-warning" } else { "" },
            "data-scene-preview": "{preview_active}",
            if layers.keys {
                {layers::render_matrix_keys_layer(
                    &prepared,
                    &projection,
                    &selected_ids,
                    selected_context.as_ref(),
                    hovered_id.as_deref(),
                    on_matrix_pointer_down,
                )}
            }
            {layers::render_ghosts_and_labels_layer(&prepared, &ghosts)}
            {layers::render_footprints_and_parts_layer(
                &prepared,
                &projection,
                layers,
                &selected_ids,
                hovered_id.as_deref(),
                hovered_part,
                on_part_pointer_down,
            )}
            {layers::render_anchor_badge_layer(&prepared, viewport.anchor_badge.as_ref())}
        }
    }
}

pub struct MatrixPointerDown {
    pub event: PointerEvent,
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
    pub part_id: Option<String>,
}

pub struct PartPointerDown {
    pub event: PointerEvent,
    pub part_id: String,
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static SCENE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PART_CONTENT_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-support"))]
fn record_part_content_render() {
    PART_CONTENT_RENDERS.with(|count| count.set(count.get() + 1));
}

#[cfg(any(test, feature = "test-support"))]
pub fn render_count() -> usize {
    SCENE_RENDERS.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "test-support"))]
pub fn part_content_render_count() -> usize {
    PART_CONTENT_RENDERS.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_render_count() {
    SCENE_RENDERS.with(|count| count.set(0));
    PART_CONTENT_RENDERS.with(|count| count.set(0));
}
