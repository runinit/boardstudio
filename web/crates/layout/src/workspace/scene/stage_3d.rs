use super::inputs::LayoutCanvasInputs;
use crate::canvas_interaction::CanvasMode;
use crate::objects::{self, TreeContext};
use crate::workspace::pending_picks::{apply_pending_anchor_pick, apply_pending_splay_origin_pick};
use crate::workspace::selection_handlers::layout_owner_is_current;
use boardstudio_application::{ReadModel, SelectionMode};
use boardstudio_model::model::{ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_model::finding_navigation::FocusedFinding;
use boardstudio_web_ui_model::selection::ContextRequest;
use boardstudio_web_ui_model::selection::MatrixCellSelection;
use boardstudio_web_ui_model::selection::submit_context;
use boardstudio_web_ui_model::selection::submit_matrix_cell_selection;
use boardstudio_web_ui_model::split_focus;
use boardstudio_web_ui_model::tree::update_tree_cell_anchor;
use boardstudio_web_ui_model::tree::{SelectionSource, tree_cell_anchor_for_owner};
use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::AssemblyClientPick;
use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::AssemblyViewer3d;
use boardstudio_web_ui_shared::viewport_3d::camera::CameraMorphTween;
use boardstudio_web_ui_shared::viewport_3d::geometry::enabled_board_reference;
use boardstudio_web_ui_shared::viewport_3d::geometry::procedural_part_for_pick;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// CSS pixels relative to the stage; the viewer also reports frustum visibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProjectedStagePoint {
    pub x: f64,
    pub y: f64,
    pub visible: bool,
}

impl ProjectedStagePoint {
    fn within(self, (width, height): (f64, f64)) -> Option<(f64, f64)> {
        (self.visible && (0.0..=width).contains(&self.x) && (0.0..=height).contains(&self.y))
            .then_some((self.x, self.y))
    }
}

type PointOnPlane = Rc<dyn Fn(f64, f64, f32) -> Option<[f32; 3]>>;
type ProjectStagePoints = Rc<dyn Fn(&[[f32; 3]]) -> Vec<ProjectedStagePoint>>;
type PickStagePart = Rc<dyn Fn(f64, f64) -> Option<String>>;
type PartTop = Rc<dyn Fn(&str) -> Option<f32>>;
type ProjectLayoutParts = Callback<Vec<(String, Vec2)>, Vec<Option<(f64, f64)>>>;
type LayoutStagePlane = Callback<(f64, f64), Option<(Vec2, f64)>>;

/// Pass 4D supplies the live viewer hooks for the active Layout board. Picks are resolved
/// part IDs; both the ray-plane and projection functions use the Layout world XY axes.
pub(crate) struct Stage3dBridge {
    pub project_points: ProjectStagePoints,
    pub canvas_css_size: Callback<(), Option<(f64, f64)>>,
    pub camera_revision: Rc<dyn Fn() -> u64>,
    /// Top of visible part geometry in renderer units, or None when hidden or unavailable.
    pub part_top_z: PartTop,
    pub board_plane_z: f32,
    pub point_on_plane_at_client: PointOnPlane,
    pub pick_at_client: PickStagePart,
    pub render_viewer: Callback<Layout3dViewerInput, Element>,
}

/// Wire these into the viewport's existing click (after orbit arbitration) and
/// hover handlers. Route Layout picks here instead of the viewer's default
/// key selection, and keep the viewer's mounted-module routing when idle.
pub(crate) struct Layout3dViewerInput {
    pub on_pick_at_client: EventHandler<AssemblyClientPick>,
    pub focused_finding: Option<FocusedFinding>,
    pub on_mounted_module_pick: Option<EventHandler<String>>,
    pub overlay: Option<Element>,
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

/// Nominal 3D elevation estimate (in board-local Z mm) for projecting Selection
/// handle rails and anchor points above front/back keys and components.
pub(crate) fn layout_part_top_z(
    document: &ProjectDoc,
    scene: &SceneDelta,
    board_plane_z: f32,
    part_id: &str,
) -> Option<f32> {
    let part = document.parts.iter().find(|part| part.id == part_id)?;
    let is_key = scene.matrix_scenes.iter().any(|matrix| {
        matrix
            .cells
            .iter()
            .any(|cell| cell.member_id.as_deref() == Some(part_id))
    }) || document
        .definitions
        .iter()
        .find(|def| def.id == part.definition_id)
        .is_some_and(|def| matches!(def.kind, boardstudio_model::model::PartKind::Switch));
    Some(match part.side {
        boardstudio_model::model::Side::Front => {
            if is_key {
                board_plane_z + 10.0
            } else {
                board_plane_z + 4.0
            }
        }
        boardstudio_model::model::Side::Back => 0.0,
    })
}

pub(crate) fn use_live_stage_3d_bridge(
    viewport_bridge: boardstudio_web_ui_shared::viewport_3d::Viewport3dControlBridge,
    runtime: Rc<crate::runtime::Runtime>,
    document: Arc<ProjectDoc>,
    scene: Arc<SceneDelta>,
    board_id: &str,
) -> Stage3dBridge {
    let board_plane_z = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map_or(1.6_f32, |board| board.thickness as f32);
    // The accepted document's enabled reference is what both the canonical
    // preview captures and the procedural first frame applies.
    let board_transform = enabled_board_reference(&document, board_id)
        .map(|reference| BoardWorldTransform {
            origin: reference.pose.at,
            rotation_deg: reference.pose.rotation,
            elevation: reference.elevation as f32,
        })
        .unwrap_or_default();
    let project_points: ProjectStagePoints = {
        let bridge = viewport_bridge.clone();
        Rc::new(move |points| {
            let world: Vec<[f32; 3]> = points
                .iter()
                .map(|&point| board_transform.local_to_world(point))
                .collect();
            bridge
                .project_points(&world)
                .into_iter()
                .map(|point| ProjectedStagePoint {
                    x: point.x,
                    y: point.y,
                    visible: point.visible,
                })
                .collect()
        })
    };
    let canvas_css_size = {
        let bridge = viewport_bridge.clone();
        use_callback(move |()| {
            let (width, height) = bridge.canvas_css_size();
            (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
                .then_some((width, height))
        })
    };
    let camera_revision: Rc<dyn Fn() -> u64> = {
        let bridge = viewport_bridge.clone();
        Rc::new(move || bridge.camera_revision())
    };
    let part_top_z: PartTop = {
        let document = document.clone();
        let scene = scene.clone();
        Rc::new(move |part_id| layout_part_top_z(&document, &scene, board_plane_z, part_id))
    };
    let point_on_plane_at_client: PointOnPlane = {
        let bridge = viewport_bridge.clone();
        Rc::new(move |x, y, z| {
            bridge
                .point_on_plane_at_client(x, y, z + board_transform.elevation)
                .map(|world| board_transform.world_to_local(world))
        })
    };
    let pick_at_client: PickStagePart = {
        let bridge = viewport_bridge.clone();
        let runtime = runtime.clone();
        let document = document.clone();
        Rc::new(move |x, y| {
            let reference = bridge.pick_at_client(x, y)?;
            layout_part_for_pick(&runtime, &runtime.model(), &document, &reference)
        })
    };
    let render_viewer = {
        let bridge = viewport_bridge.clone();
        use_callback(move |viewer: Layout3dViewerInput| {
            rsx! {
                AssemblyViewer3d {
                    focused_finding: viewer.focused_finding,
                    on_mounted_module_pick: viewer.on_mounted_module_pick,
                    on_pick_at_client: Some(viewer.on_pick_at_client),
                    overlay: viewer.overlay,
                    bridge: Some(bridge.clone()),
                    morph_tween: viewer.morph_tween,
                    on_morph_settled: viewer.on_morph_settled,
                    on_first_frame: viewer.on_first_frame,
                }
            }
        })
    };
    Stage3dBridge {
        project_points,
        canvas_css_size,
        camera_revision,
        part_top_z,
        board_plane_z,
        point_on_plane_at_client,
        pick_at_client,
        render_viewer,
    }
}

/// Resolve a renderer pick reference to a part on the active Layout board. The
/// canonical preview owns pick identity once ready; before that the procedural
/// first frame keys every mesh by part id.
///
/// `resolved` is the store's memoized resolved document (mirrored halves
/// materialized) for the procedural frame; the canonical preview carries its own.
fn layout_part_for_pick(
    runtime: &crate::runtime::Runtime,
    model: &ReadModel,
    resolved: &ProjectDoc,
    reference: &str,
) -> Option<String> {
    let accepted = model.accepted.as_ref()?;
    let Some(preview) = runtime.layout_preview() else {
        return procedural_part_for_pick(resolved, &model.active_board_id, reference);
    };
    if model.active_board_id != preview.owner.scope.board_id
        || model.active_instance_id != preview.owner.scope.instance_id
    {
        return None;
    }
    preview
        .part_for_current_pick(
            accepted,
            &preview.owner.scope,
            preview.owner.source_generation,
            reference,
            None,
        )
        .or_else(|| {
            procedural_part_for_pick(
                &preview.resolved_document,
                &model.active_board_id,
                reference,
            )
        })
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(super) struct ProjectedRail {
    pub(super) size: (f64, f64),
    pub(super) anchor: Option<(f64, f64)>,
    pub(super) dock_clearance: f64,
    pub(super) project: ProjectLayoutParts,
    pub(super) plane: Option<LayoutStagePlane>,
}

use boardstudio_web_ui_model::svg_coordinates::project_2d_world_point;

pub(super) fn use_projected_rail(
    input: &LayoutCanvasInputs<'_>,
    bridge: Option<&Stage3dBridge>,
    allow_2d: bool,
) -> Option<ProjectedRail> {
    let has_selection = input.selection.layout_transform_target.is_some()
        || input.selection.part_rail_selection.is_some();
    // Watch live camera changes only while a projected selection can appear.
    let size = if let Some(bridge) = bridge {
        if has_selection {
            let _ = (bridge.camera_revision)();
            bridge.canvas_css_size.call(()).filter(|&(width, height)| {
                width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
            })
        } else {
            None
        }
    } else if allow_2d && has_selection {
        let (width, height) = (input.zoom_surface_size)();
        (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
            .then_some((width, height))
    } else {
        None
    };
    let bounds_2d = input.camera.bounds;
    let store = input.store;
    let live_projection = use_hook(|| {
        Rc::new(RefCell::new((
            None::<(ProjectStagePoints, PartTop)>,
            None::<(f64, f64)>,
            (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64),
        )))
    });
    *live_projection.borrow_mut() = (
        bridge.map(|bridge| (bridge.project_points.clone(), bridge.part_top_z.clone())),
        size,
        bounds_2d,
    );
    let project = use_callback(move |parts: Vec<(String, Vec2)>| {
        let borrowed = live_projection.borrow();
        if let (Some((project, height)), Some(size)) = (&borrowed.0, borrowed.1) {
            project_layout_parts(parts, height.as_ref(), project.as_ref(), size)
        } else if let Some(size) = borrowed.1 {
            // Use `peek` so calling `project` inside `use_projected_rail` does not
            // subscribe `LayoutWorkspaceBody` to `store.camera`; overlays that need
            // live pan/zoom updates (`LayoutAnchorPickOverlay`) subscribe narrowly.
            let camera = store.camera.peek();
            let cam =
                boardstudio_web_ui_shared::canvas_surface::camera_view_rect(borrowed.2, &camera);
            parts
                .into_iter()
                .map(|(_, pt)| project_2d_world_point(pt, cam, size))
                .collect()
        } else {
            vec![None; parts.len()]
        }
    });
    let live_intersection = use_hook(|| Rc::new(RefCell::new(None::<(PointOnPlane, f32)>)));
    *live_intersection.borrow_mut() = bridge.map(|bridge| {
        (
            bridge.point_on_plane_at_client.clone(),
            bridge.board_plane_z,
        )
    });
    let plane = use_callback(move |(x, y): (f64, f64)| {
        let borrowed = live_intersection.borrow();
        let (intersect, z) = borrowed.as_ref()?;
        let [wx, wy, _] = intersect(x, y, *z)?;
        let [dx, dy, _] = intersect(x + 1.0, y, *z)?;
        let scale = 1.0 / f64::from((dx - wx).hypot(dy - wy));
        (scale.is_finite() && scale > 0.0).then_some((
            Vec2 {
                x: f64::from(wx),
                y: f64::from(wy),
            },
            scale,
        ))
    });
    let dock_stage_mode = if bridge.is_some() {
        2_u8
    } else if allow_2d {
        1_u8
    } else {
        0_u8
    };
    let dock_clearance = use_stage_dock_clearance(dock_stage_mode);
    let size = size?;
    let selected = input
        .visible
        .iter()
        .filter(|part| input.model.selected_part_ids.contains(&part.id))
        .map(|part| {
            let at = input
                .camera
                .canvas_source
                .scene
                .transforms
                .iter()
                .find(|transform| transform.id == part.id)
                .map_or(part.pose.at, |transform| transform.pose.at);
            if bridge.is_some() {
                (part.id.clone(), at)
            } else {
                let half_h = objects::part_world_top_offset(&input.snapshot.document, part);
                (
                    part.id.clone(),
                    Vec2 {
                        x: at.x,
                        y: at.y + half_h,
                    },
                )
            }
        })
        .collect::<Vec<_>>();
    let mut points = project.call(selected).into_iter().flatten();
    let anchor = points.next().map(|(x, y)| {
        let (left, right, top) = points.fold((x, x, y), |(left, right, top), (x, y)| {
            (left.min(x), right.max(x), top.min(y))
        });
        ((left + right) / 2.0, top)
    });
    Some(ProjectedRail {
        size,
        anchor,
        dock_clearance: dock_clearance(),
        project,
        plane: bridge.map(|_| plane),
    })
}

pub(super) fn project_layout_parts(
    parts: Vec<(String, Vec2)>,
    height: &dyn Fn(&str) -> Option<f32>,
    project: &dyn Fn(&[[f32; 3]]) -> Vec<ProjectedStagePoint>,
    size: (f64, f64),
) -> Vec<Option<(f64, f64)>> {
    let world: Vec<_> = parts
        .into_iter()
        .map(|(id, at)| Some([at.x as f32, at.y as f32, height(&id)?]))
        .collect();
    let positions: Vec<_> = world.iter().flatten().copied().collect();
    let mut pixels = project(&positions).into_iter();
    world
        .into_iter()
        .map(|point| {
            point?;
            pixels.next()?.within(size)
        })
        .collect()
}

fn use_stage_dock_clearance(stage_mode: u8) -> Signal<f64> {
    use boardstudio_web_ui_shared::dom;

    const MIN_CLEARANCE: f64 = 64.0;
    let clearance = use_signal(|| MIN_CLEARANCE);
    // Observe both the active stage (2D or 3D) and the dock: either resizing
    // moves the dock's top edge relative to the stage bottom.
    let observer = use_hook(|| Rc::new(RefCell::new(Vec::<dom::ResizeObserver>::new())));
    use_effect(use_reactive((&stage_mode,), move |(stage_mode,)| {
        observer.borrow_mut().clear();
        if stage_mode == 0 {
            return;
        }
        let Some(stage) = (if stage_mode == 2 {
            dom::query("#stage-3d .viewport-3d-canvas-wrap").or_else(|| dom::query("#stage-3d"))
        } else {
            dom::query("#stage-2d")
        }) else {
            return;
        };
        let Some(dock) =
            dom::query(".workspace-stage[data-workspace='layout'] .canvas-bottom-dock")
        else {
            return;
        };
        let measure = Rc::new({
            let stage = stage.clone();
            let dock = dock.clone();
            move || {
                let mut clearance = clearance;
                let clearance_px = dom::client_rect(&stage)
                    .zip(dom::client_rect(&dock))
                    .map_or(
                        MIN_CLEARANCE,
                        |((_, top, _, height), (_, dock_top, _, _))| {
                            (top + height - dock_top + 8.0).max(MIN_CLEARANCE)
                        },
                    );
                if *clearance.peek() != clearance_px {
                    clearance.set(clearance_px);
                }
            }
        });
        // Rely on `ResizeObserver`'s immediate post-layout delivery instead of a
        // synchronous `measure()` inside `use_effect` (avoids forced reflow on mount).
        *observer.borrow_mut() = [stage, dock]
            .iter()
            .filter_map(|element| {
                let measure = measure.clone();
                dom::observe_size(element, move |_, _| measure())
            })
            .collect();
    }));
    clearance
}

pub(super) fn resolve_3d_part_selection_context(
    model: &ReadModel,
    part_id: &str,
    kind: objects::LayoutSelectionKind,
    retained: Option<objects::TreeCellAnchor>,
) -> Option<(TreeContext, TreeContext)> {
    let source = SelectionSource::new(model)?;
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
    overlay: Option<Element>,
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
    let live_pick = use_hook(|| {
        Rc::new(RefCell::new((
            None::<PickStagePart>,
            None::<(PointOnPlane, f32)>,
            owner.clone(),
            scope.clone(),
            on_mounted_module_pick,
        )))
    });
    *live_pick.borrow_mut() = (
        bridge.map(|bridge| bridge.pick_at_client.clone()),
        bridge.map(|bridge| {
            (
                bridge.point_on_plane_at_client.clone(),
                bridge.board_plane_z,
            )
        }),
        owner,
        scope,
        on_mounted_module_pick,
    );
    let on_pick_at_client = use_callback(move |(raw_ref, x, y, modifiers): AssemblyClientPick| {
        let (pick, plane, owner, scope, on_mounted_module_pick) = live_pick.borrow().clone();
        if pick.is_none() || !layout_owner_is_current(&runtime, workspace, &owner) {
            return;
        }
        let clicked = Some((x, y));
        let pick_owner = (&*runtime, workspace, &adapter, &owner);
        let mode = interaction.current();
        if mode == Some(CanvasMode::PickingSplayOrigin) {
            if state.pending_splay_origin_pick().peek().is_some()
                && let Some((x, y)) = clicked
                && let Some((plane, z)) = &plane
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
        // Mounted-module clicks route only when idle (never hijacking active pick modes).
        if mode.is_none()
            && let Some(reference) = raw_ref.as_deref()
            && let Some(accepted) = model.accepted.as_ref()
            && let Some(module_id) =
                boardstudio_web_runtime::layout_viewer_source::mounted_module_for_pick(
                    &store.resolved_document_or(accepted),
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
        let resolved_from_ref =
            raw_ref
                .as_deref()
                .zip(model.accepted.as_ref())
                .and_then(|(reference, accepted)| {
                    let resolved = store.resolved_document_or(accepted);
                    layout_part_for_pick(&runtime, &model, &resolved, reference)
                });
        let Some(part_id) = resolved_from_ref.or_else(|| {
            let (x, y) = clicked?;
            pick.as_ref()?(x, y)
        }) else {
            return;
        };
        let retained_anchor = tree_cell_anchor_for_owner(&retained, &owner);
        let Some((hit, context)) = resolve_3d_part_selection_context(
            &model,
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
        update_tree_cell_anchor(&retained, &owner, &model, Some(&hit));
        if let Some(accepted) = model.accepted.as_ref()
            && let Some(half) =
                split_focus::context_half(&store.resolved_document_or(accepted), &hit)
            && half != state.split_focus()()
        {
            state.split_focus().set(half);
        }
        let mode = match (modifiers.shift(), modifiers.ctrl() || modifiers.meta()) {
            (true, _) => SelectionMode::Range,
            (false, true) => SelectionMode::Toggle,
            (false, false) => SelectionMode::Replace,
        };
        if let TreeContext::Key { matrix_id, .. } = &hit
            && submit_matrix_cell_selection(
                &runtime,
                &adapter,
                &scope,
                MatrixCellSelection {
                    matrix_id: matrix_id.clone(),
                    target_part_id: part_id,
                    hit_context: &hit,
                    context: context.clone(),
                    mode,
                },
            )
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
                overlay,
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
        overlay,
        morph_tween: morph.tween,
        on_morph_settled: morph.on_settled,
        on_first_frame: morph.on_first_frame,
    })
}
