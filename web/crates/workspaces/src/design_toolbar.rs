//! Shared toolbar, canvas setup, and geometry bounds helpers for Keymap and Keycaps.
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::Contour;
#[cfg(target_arch = "wasm32")]
use boardstudio_model::model::{Part, ProjectDoc, SceneDelta};
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use boardstudio_application::ReadModel;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{layout_findings_for_display, presented_findings},
    state::LayoutOwnerIdentity,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::{
    canvas_status_footer::StatusFooter,
    canvas_surface::{
        CameraActionsInput, CanvasEventHandlers, CanvasGestureHost, FooterBoundsInput,
        SceneBoundsInput, camera_actions, camera_commands, footer_bounds, use_scene_bounds,
        use_svg_surface,
    },
    design_view_toolbar::DesignViewToolbar,
    ui::command::use_commands,
    workbench_actions::{design_consumer_view_mode_handler, toggle_footprints},
};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use std::{collections::HashSet, sync::Arc};

/// Accepted board contours for `board_id`, falling back to scene contours on single-board docs.
#[cfg(any(target_arch = "wasm32", test))]
pub fn accepted_board_contours(snapshot: &AcceptedSnapshot, board_id: &str) -> Rc<[Contour]> {
    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|board| board.board_id == board_id)
        .map(|board| board.contours.as_slice())
        .unwrap_or_else(|| {
            if snapshot.document.boards.len() == 1 {
                snapshot.scene.contours.as_slice()
            } else {
                &[]
            }
        });
    Rc::<[Contour]>::from(contours.to_vec())
}

/// Shared Keymap/Keycaps view toolbar with contextual inspector jump buttons and 2D/3D toggle.
#[cfg(target_arch = "wasm32")]
pub fn design_toolbar(
    store: AppStore,
    owner: LayoutOwnerIdentity,
    assembly_3d: Signal<bool>,
    detail: &str,
    contextual_tools: Element,
) -> Element {
    let layers = store.layers;
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        owner.clone(),
        assembly_3d,
    );
    let on_toggle_footprints = toggle_footprints(layers);
    rsx! {
        DesignViewToolbar {
            contextual_tools: Some(contextual_tools),
            workspace: owner.workspace,
            detail: detail.to_owned(),
            assembly_3d: assembly_3d(),
            footprints_visible: (layers.footprints)() && !(layers.hidden)().contains("Footprints"),
            on_view_mode,
            on_toggle_footprints,
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct DesignCanvasInput<'a> {
    pub store: AppStore,
    pub model: &'a ReadModel,
    pub snapshot: &'a AcceptedSnapshot,
    pub document: Arc<ProjectDoc>,
    pub scene: Arc<SceneDelta>,
    pub render_scope: &'a Scope,
    pub layout_owner: &'a LayoutOwnerIdentity,
    pub active_workspace: Workspace,
    pub assembly_3d: Signal<bool>,
    pub gesture_host: &'a CanvasGestureHost,
    pub workspace_bounds: Option<(f64, f64, f64, f64)>,
    pub selection_bounds: Option<(f64, f64, f64, f64)>,
    pub toolbar_height: fn() -> f64,
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct DesignCanvasOutput {
    pub view_box: String,
    pub handlers: CanvasEventHandlers,
    pub status: Element,
}

/// Shared 2D/3D canvas camera, gesture handler, palette command, and status footer setup
/// used by both Keymap and Keycaps workspaces.
#[cfg(target_arch = "wasm32")]
pub(crate) fn use_design_canvas(input: DesignCanvasInput<'_>) -> DesignCanvasOutput {
    let DesignCanvasInput {
        store,
        model,
        snapshot,
        document,
        scene,
        render_scope,
        layout_owner,
        active_workspace,
        assembly_3d,
        gesture_host,
        workspace_bounds,
        selection_bounds,
        toolbar_height,
    } = input;

    let runtime = store.runtime();
    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_positions = visible_positions(&visible);
    let active_part_position = model.selected_part_ids.first().and_then(|selected_id| {
        visible
            .iter()
            .find(|part| part.id == *selected_id)
            .map(|part| {
                scene
                    .transforms
                    .iter()
                    .find(|transform| transform.id == part.id)
                    .map(|transform| transform.pose.at)
                    .unwrap_or(part.pose.at)
            })
    });

    let (svg_surface, mount) = use_svg_surface(runtime, false);
    let scene_bounds = use_scene_bounds(SceneBoundsInput {
        enabled: true,
        model,
        snapshot,
        document: document.clone(),
        scene: scene.clone(),
        render_scope: render_scope.clone(),
        active_workspace,
        workspace_bounds,
        visible_positions,
        layout_assembly_3d: assembly_3d,
        svg: svg_surface.svg.clone(),
        zoom_surface_size: svg_surface.surface_size,
    });
    let footer = footer_bounds(FooterBoundsInput {
        min_x: scene_bounds.min_x,
        max_x: scene_bounds.max_x,
        min_y: scene_bounds.min_y,
        max_y: scene_bounds.max_y,
        workspace_rect_bounds: scene_bounds.workspace_rect_bounds,
        displayed_layout_bounds: scene_bounds.displayed_layout_bounds,
        active_workspace,
        selection_bounds,
        document: document.clone(),
        scene,
        board_id: render_scope.board_id.clone(),
        model,
    });
    let cam_actions = camera_actions(CameraActionsInput {
        store,
        layout_owner,
        render_scope,
        snapshot,
        svg: &svg_surface.svg,
        footer: &footer,
        bounds: &scene_bounds,
        selection_ids: &model.selected_part_ids,
        toolbar_height,
    });
    use_commands(if assembly_3d() {
        Vec::new()
    } else {
        camera_commands(cam_actions).collect()
    });
    let findings = layout_findings_for_display(
        &snapshot.scene.findings,
        model
            .display_preview
            .as_ref()
            .map(|preview| preview.findings.as_slice()),
    );
    let status_footer = StatusFooter {
        count: presented_findings(&findings, &document).len(),
        part_position: active_part_position,
    };
    let status = if assembly_3d() {
        status_footer.summary(model.camera.zoom)
    } else {
        status_footer.controls(
            footer.footer_selection_available,
            scene_bounds.zoom_percent,
            model,
            cam_actions,
        )
    };
    let handlers = (gesture_host.make_handlers)(
        svg_surface.svg,
        render_scope.clone(),
        layout_owner.clone(),
        scene_bounds.canvas_bounds(),
        mount,
    );
    DesignCanvasOutput {
        view_box: scene_bounds.view_box,
        handlers,
        status,
    }
}

#[cfg(target_arch = "wasm32")]
fn board_visible_parts<'a>(document: &'a ProjectDoc, active_board_id: &str) -> Vec<&'a Part> {
    let board_part_ids: HashSet<&str> = document
        .boards
        .iter()
        .find(|board| board.id == active_board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    document
        .parts
        .iter()
        .filter(|part| board_part_ids.contains(part.id.as_str()))
        .collect()
}

#[cfg(target_arch = "wasm32")]
fn visible_positions(visible: &[&Part]) -> Option<(f64, f64, f64, f64)> {
    let mut points = visible.iter().map(|part| part.pose.at);
    let first = points.next()?;
    Some(points.fold(
        (first.x, first.x, first.y, first.y),
        |(min_x, max_x, min_y, max_y), point| {
            (
                min_x.min(point.x),
                max_x.max(point.x),
                min_y.min(point.y),
                max_y.max(point.y),
            )
        },
    ))
}
