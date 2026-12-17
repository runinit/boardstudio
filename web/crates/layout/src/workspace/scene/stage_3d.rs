use super::inputs::LayoutCanvasInputs;
use crate::canvas_interaction::CanvasMode;
use crate::objects::{self, TreeContext};
use crate::workspace::pending_picks::{apply_pending_anchor_pick, apply_pending_splay_origin_pick};
use crate::workspace::selection_handlers::layout_owner_is_current;
use boardstudio_application::SelectionMode;
use boardstudio_model::model::{ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_model::finding_navigation::FocusedFinding;
use boardstudio_web_ui_model::selection::ContextRequest;
use boardstudio_web_ui_model::selection::submit_context;
use boardstudio_web_ui_model::selection::submit_matrix_cell_selection;
use boardstudio_web_ui_model::split_focus;
use boardstudio_web_ui_model::tree::{SelectionSource, tree_cell_anchor_for_owner};
use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::AssemblyClientPick;
use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::AssemblyViewer3d;
use boardstudio_web_ui_shared::viewport_3d::camera::CameraMorphTween;
use boardstudio_web_ui_shared::viewport_3d::geometry::enabled_board_reference;
use boardstudio_web_ui_shared::viewport_3d::geometry::procedural_part_for_pick;
use boardstudio_web_ui_shared::viewport_3d::bridge::{
    Viewport3dPickAtClient, Viewport3dPointOnPlaneAtClient,
};
use dioxus::prelude::*;
use std::{rc::Rc, sync::Arc};

/// The stage returns renderer references. Layout resolves picks and plane
/// queries against the active 3D viewport.
pub(crate) struct Stage3dBridge {
    pub board_plane_z: f32,
    pub point_on_plane_at_client: Viewport3dPointOnPlaneAtClient,
    pub pick_at_client: Viewport3dPickAtClient,
    pub render_viewer: Callback<Layout3dViewerInput, Element>,
}

/// Wire these into the viewport's existing click (after orbit arbitration) and
/// hover handlers. Route Layout picks here instead of the viewer's default
/// key selection, and keep the viewer's mounted-module routing when idle.
pub(crate) struct Layout3dViewerInput {
    pub on_pick_at_client: EventHandler<AssemblyClientPick>,
    pub focused_finding: Option<FocusedFinding>,
    pub on_mounted_module_pick: Option<EventHandler<String>>,
    pub morph_tween: Option<CameraMorphTween>,
    pub on_morph_settled: Option<EventHandler<u64>>,
    pub on_first_frame: Option<EventHandler<u64>>,
}

/// Rigid 2D+elevation transform matching `renderer::math::physical_pcb_transform`
/// when an enabled `board_reference` is present on the active Layout 3D preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoardWorldTransform {
    pub origin: Vec2,
    pub rotation_deg: f64,
    pub elevation: f32,
}

impl Default for BoardWorldTransform {
    fn default() -> Self {
        Self {
            origin: Vec2 { x: 0.0, y: 0.0 },
            rotation_deg: 0.0,
            elevation: 0.0,
        }
    }
}

impl BoardWorldTransform {
    #[cfg(test)]
    pub(crate) fn local_to_world(self, point: [f32; 3]) -> [f32; 3] {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let lx = f64::from(point[0]);
        let ly = f64::from(point[1]);
        [
            (self.origin.x + lx * cos - ly * sin) as f32,
            (self.origin.y + lx * sin + ly * cos) as f32,
            point[2] + self.elevation,
        ]
    }

    pub(crate) fn world_to_local(self, point: [f32; 3]) -> [f32; 3] {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let dx = f64::from(point[0]) - self.origin.x;
        let dy = f64::from(point[1]) - self.origin.y;
        [
            (dx * cos + dy * sin) as f32,
            (-dx * sin + dy * cos) as f32,
            point[2] - self.elevation,
        ]
    }
}

pub(crate) fn use_live_stage_3d_bridge(
    viewport_bridge: boardstudio_web_ui_shared::viewport_3d::Viewport3dControlBridge,
    document: Arc<ProjectDoc>,
    _scene: Arc<SceneDelta>,
    board_id: &str,
) -> Stage3dBridge {
    let board_plane_z = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map_or(1.6_f32, |board| board.thickness as f32);
    let board_transform = enabled_board_reference(&document, board_id)
        .map(|reference| BoardWorldTransform {
            origin: reference.pose.at,
            rotation_deg: reference.pose.rotation,
            elevation: reference.elevation as f32,
        })
        .unwrap_or_default();
    let point_on_plane_at_client: Viewport3dPointOnPlaneAtClient = {
        let bridge = viewport_bridge.clone();
        Rc::new(move |x, y, z| {
            bridge
                .point_on_plane_at_client(x, y, z + board_transform.elevation)
                .map(|world| board_transform.world_to_local(world))
        })
    };
    let pick_at_client: Viewport3dPickAtClient = {
        let bridge = viewport_bridge.clone();
        Rc::new(move |x, y| bridge.pick_at_client(x, y))
    };
    let render_viewer = {
        let bridge = viewport_bridge.clone();
        use_callback(move |viewer: Layout3dViewerInput| {
            rsx! {
                AssemblyViewer3d {
                    focused_finding: viewer.focused_finding,
                    on_mounted_module_pick: viewer.on_mounted_module_pick,
                    on_pick_at_client: Some(viewer.on_pick_at_client),
                    overlay: None,
                    bridge: Some(bridge.clone()),
                    morph_tween: viewer.morph_tween,
                    on_morph_settled: viewer.on_morph_settled,
                    on_first_frame: viewer.on_first_frame,
                }
            }
        })
    };
    Stage3dBridge {
        board_plane_z,
        point_on_plane_at_client,
        pick_at_client,
        render_viewer,
    }
}

pub(super) fn resolve_3d_part_selection_context(
    source: &SelectionSource,
    part_id: &str,
    kind: objects::LayoutSelectionKind,
    retained: Option<objects::TreeCellAnchor>,
) -> Option<(TreeContext, TreeContext)> {
    let hit = source.part(part_id)?;
    let context = source
        .project_kind(&hit, kind, retained.as_ref())
        .map_or_else(|| hit.clone(), |projection| projection.context);
    Some((hit, context))
}

pub(super) struct LayoutMorphProps {
    pub(super) tween: Option<CameraMorphTween>,
    pub(super) on_settled: Option<EventHandler<u64>>,
    pub(super) on_first_frame: Option<EventHandler<u64>>,
}

pub(super) fn use_layout_assembly(
    input: &LayoutCanvasInputs<'_>,
    bridge: Option<&Stage3dBridge>,
    focused_finding: Option<FocusedFinding>,
    on_mounted_module_pick: Option<EventHandler<String>>,
    morph: LayoutMorphProps,
) -> Element {
    let runtime = input.store.runtime();
    let adapter = input.adapter.clone();
    let state = input.layout_state;
    let interaction = input.bundle.input.interaction();
    let scope = input.scope.clone();
    let owner = input.owner.clone();
    let retained = input.bundle.tree_cell_anchor.clone();
    let inspector = input.bundle.matrix_transform_inspector.clone();
    let workspace = input.store.workspace;
    let store = input.store;
    let pick_stage = bridge.map(|stage| {
        (
            stage.pick_at_client.clone(),
            stage.point_on_plane_at_client.clone(),
            stage.board_plane_z,
        )
    });
    let on_pick_at_client = use_callback(move |(raw_ref, x, y, modifiers): AssemblyClientPick| {
        let Some((pick, plane, z)) = &pick_stage else {
            return;
        };
        if !layout_owner_is_current(&runtime, workspace, &owner) {
            return;
        }
        let pick_owner = (&*runtime, workspace, &adapter, &owner);
        let mode = interaction.current();
        if mode == Some(CanvasMode::PickingSplayOrigin) {
            if state.pending_splay_origin_pick().peek().is_some()
                && let Some([x, y, _]) = plane(x, y, *z)
            {
                interaction.end(CanvasMode::PickingSplayOrigin);
                apply_pending_splay_origin_pick(
                    pick_owner,
                    &mut state.pending_splay_origin_pick(),
                    &inspector,
                    (
                        Vec2 {
                            x: f64::from(x),
                            y: f64::from(y),
                        },
                        modifiers.ctrl(),
                    ),
                );
            }
            return;
        }
        if !matches!(mode, None | Some(CanvasMode::PickingMatrixAnchor)) {
            return;
        }
        let model = runtime.model();
        let Some(accepted) = model.accepted.as_ref() else {
            return;
        };
        // During a reentrant publication the store may still hold the preceding document.
        let resolved = if store
            .document
            .peek()
            .as_ref()
            .is_some_and(|raw| Arc::ptr_eq(&raw.0, &accepted.document))
        {
            store.resolved_document_or(accepted)
        } else {
            boardstudio_application::resolved_document_arc(&accepted.document)
        };
        // Mounted-module clicks route only when idle (never hijacking active pick modes).
        if mode.is_none()
            && let Some(reference) = raw_ref.as_deref()
            && let Some(module_id) =
                boardstudio_web_runtime::layout_viewer_source::mounted_module_for_pick(
                    &resolved,
                    &accepted.scene.module_scenes,
                    &scope.board_id,
                    reference,
                )
        {
            if let Some(on_pick) = on_mounted_module_pick {
                on_pick.call(module_id);
            } else {
                submit_context(
                    &runtime,
                    &adapter,
                    ContextRequest {
                        scope: scope.clone(),
                        context: TreeContext::MountedModule {
                            board_id: scope.board_id.clone(),
                            module_id,
                        },
                        mode: SelectionMode::Replace,
                    },
                );
            }
            return;
        }
        let resolve = |id: &str| -> Option<String> {
            let accepted = model.accepted.as_ref()?;
            let Some(preview) = runtime.layout_preview() else {
                return procedural_part_for_pick(&resolved, &model.active_board_id, id);
            };
            if model.active_board_id != preview.owner.scope.board_id
                || model.active_instance_id != preview.owner.scope.instance_id
            {
                return None;
            }
            preview
                .part_for_current_pick(accepted, id, None)
                .or_else(|| {
                    procedural_part_for_pick(
                        &preview.resolved_document,
                        &model.active_board_id,
                        id,
                    )
                })
        };
        // The original reference is from pointer-down. Retry at release on a miss.
        let Some(part_id) = raw_ref
            .as_deref()
            .and_then(&resolve)
            .or_else(|| pick(x, y).as_deref().and_then(resolve))
        else {
            return;
        };
        let Some(source) = SelectionSource::from_geometry(
            std::borrow::Cow::Borrowed(&resolved),
            &accepted.scene,
            &model.active_board_id,
        ) else {
            return;
        };
        let retained_anchor = tree_cell_anchor_for_owner(&retained, &owner);
        let Some((hit, context)) = resolve_3d_part_selection_context(
            &source,
            &part_id,
            (state.selection_kind())(),
            retained_anchor,
        ) else {
            return;
        };
        if mode == Some(CanvasMode::PickingMatrixAnchor) {
            if state.pending_anchor_pick().peek().is_some()
                && let TreeContext::Key {
                    matrix_id,
                    row,
                    column,
                } = hit
            {
                if inspector.projection().is_some_and(|projection| matches!(
                    &projection.fields,
                    crate::matrix_transform_operation::MatrixTransformFields::Matrix { anchor: Some(anchor), .. }
                        if anchor.aggregate.is_some()
                )) {
                    if !inspector.pick_aggregate_part(matrix_id, row, column) {
                        runtime.report("Matrix selection changed. Pick the anchor parts again.");
                    }
                    return;
                }
                interaction.end(CanvasMode::PickingMatrixAnchor);
                apply_pending_anchor_pick(
                    pick_owner,
                    &mut state.pending_anchor_pick(),
                    &inspector,
                    (matrix_id, row, column),
                );
            }
            return;
        }
        source.update_tree_cell_anchor(&retained, &owner, &model, &hit);
        if let Some(half) = split_focus::context_half(&resolved, &hit)
            && half != state.split_focus()()
        {
            state.split_focus().set(half);
        }
        let mode = match (modifiers.shift(), modifiers.ctrl() || modifiers.meta()) {
            (true, _) => SelectionMode::Range,
            (false, true) => SelectionMode::Toggle,
            (false, false) => SelectionMode::Replace,
        };
        if submit_matrix_cell_selection(&runtime, &adapter, &scope, &part_id, &hit, &context, mode)
            .is_some()
        {
            return;
        }
        submit_context(
            &runtime,
            &adapter,
            ContextRequest {
                scope: scope.clone(),
                context,
                mode,
            },
        );
    });
    let Some(bridge) = bridge else {
        return rsx! {
            AssemblyViewer3d {
                focused_finding,
                on_mounted_module_pick,
                morph_tween: morph.tween,
                on_morph_settled: morph.on_settled,
                on_first_frame: morph.on_first_frame,
            }
        };
    };
    bridge.render_viewer.call(Layout3dViewerInput {
        on_pick_at_client,
        focused_finding,
        on_mounted_module_pick,
        morph_tween: morph.tween,
        on_morph_settled: morph.on_settled,
        on_first_frame: morph.on_first_frame,
    })
}
