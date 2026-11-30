//! Layout 2D SVG scene composition, rails, outline overlays, spacing ghost, and 3D toggle.

use crate::canvas_interaction::CanvasMode;
use crate::mirrored_pair_geometry;
use crate::objects::{
    self, LayoutSnapSettings, LayoutWorkspaceState, MatrixPlacementSession, MirroredPairSession,
    ScopedTreeContext, TreeContext,
};
use crate::outline::{
    OutlineDraftCanvasOverlay, OutlineInspectorData, OutlinePointCanvasOverlay,
    OutlineRuntimeHandle,
};
use crate::outline_snapping;
use crate::part_placement::PartPlacementSession;
use crate::screen_scale::px_to_world;
use crate::workspace::canvas::{
    LayoutCanvasScene, SceneHighlights, SceneLayers, SceneViewport, SpacingGhost, snap_origins,
};
use crate::workspace::canvas_adapter::{LayoutPointer, matrix_snap_parameters};
use crate::workspace::pending_picks::{apply_pending_anchor_pick, apply_pending_splay_origin_pick};
use crate::workspace::selection_handlers::layout_owner_is_current;
use crate::{anchor_badge, part_rail};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{
    Matrix, MatrixScene, OutlineBridge, Part, ProjectDoc, SceneDelta, Vec2,
};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::FocusedFinding,
    selection::{
        ContextRequest, MatrixCellSelection, SelectionAdapter, current_tree_context,
        submit_context, submit_matrix_cell_selection,
    },
    spacing_ghost, split_focus,
    state::{LayerVisibility, LayoutOwnerIdentity},
    tree::{OwnedTreeCellAnchor, tree_cell_anchor_for_owner, update_tree_cell_anchor},
};
use boardstudio_web_ui_shared::viewport_3d::{
    assembly_viewer::{AssemblyClientPick, AssemblyViewer3d, FocusedFindingMarker},
    camera::CameraMorphTween,
    geometry::{enabled_board_reference, procedural_part_for_pick},
    morph::{render_morphed_stage, use_stage_morph},
    sources::use_layout_preview_retention,
};
use boardstudio_web_ui_shared::workbench_actions::WorkbenchActions;
use boardstudio_web_ui_shared::{
    canvas_surface::{CanvasEventHandlers, SceneBounds, SvgRef},
    findings_inspector::FindingNavigator,
    footprint_graphics::FootprintGraphics,
};
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(crate) fn polygon_points(points: &[Vec2]) -> String {
    points
        .iter()
        .map(|p| format!("{},{}", p.x, p.y))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The canvas layer flags behind a `LayerVisibility` state: each entry of the
/// hidden set switches one scene layer off, and footprints need both their
/// toggle and a visible layer.
pub(crate) fn scene_layers(
    hidden: &std::collections::BTreeSet<String>,
    footprints: bool,
) -> SceneLayers {
    SceneLayers {
        keys: !hidden.contains("Keys"),
        components: !hidden.contains("Components"),
        keycaps: !hidden.contains("Keycaps"),
        footprints: footprints && !hidden.contains("Footprints"),
    }
}

pub(crate) struct LayoutCanvasInputs<'a> {
    pub store: AppStore,
    pub layout_state: LayoutWorkspaceState,
    pub scope: &'a Scope,
    pub snapshot: &'a AcceptedSnapshot,
    pub model: &'a ReadModel,
    pub owner: &'a LayoutOwnerIdentity,
    pub adapter: &'a SelectionAdapter,
    pub camera: &'a SceneBounds,
    pub svg: &'a SvgRef,
    pub zoom_surface_size: Signal<(f64, f64)>,
    pub handlers: &'a CanvasEventHandlers,
    pub pointer: &'a LayoutPointer,
    pub bundle: &'a crate::workspace::runtime_providers::LayoutRuntimeBundle,
    pub overlay: &'a OutlineOverlay,
    pub selection: &'a CanvasSelectionState,
    pub canvas_aria_label: &'a str,
    pub visible: &'a [&'a Part],
}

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
struct ProjectedRail {
    size: (f64, f64),
    anchor: Option<(f64, f64)>,
    dock_clearance: f64,
    project: ProjectLayoutParts,
    plane: Option<LayoutStagePlane>,
}

use boardstudio_web_ui_model::svg_coordinates::project_2d_world_point;

fn use_projected_rail(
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

fn project_layout_parts(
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
        measure();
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

fn resolve_3d_part_selection_context(
    model: &ReadModel,
    part_id: &str,
    kind: objects::LayoutSelectionKind,
    retained: Option<objects::TreeCellAnchor>,
) -> Option<(TreeContext, TreeContext)> {
    let hit = objects::context_for_part(model, part_id)?;
    let context = objects::context_for_selection_kind(model, &hit, kind, retained.as_ref())
        .map_or_else(|| hit.clone(), |projection| projection.context);
    Some((hit, context))
}

struct LayoutMorphProps {
    tween: Option<CameraMorphTween>,
    on_settled: Option<EventHandler<u64>>,
    on_first_frame: Option<EventHandler<u64>>,
}

fn use_layout_assembly(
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

pub(crate) fn render_layout_canvas(
    input: LayoutCanvasInputs<'_>,
    status_pills: impl FnOnce() -> Element,
    stage_3d: Option<&Stage3dBridge>,
) -> Element {
    // Same-board previews stay warm across 2D <-> 3D toggles; board/project
    // switches and leaving Layout retire them.
    use_layout_preview_retention(input.store.runtime());
    let layout_assembly_3d = input.layout_state.assembly_3d();
    let focused_keycaps_finding: Option<FocusedFinding> =
        try_use_context::<FindingNavigator>().and_then(|nav| nav.current_focused_finding());
    let on_mounted_module_pick =
        try_use_context::<WorkbenchActions>().map(|actions| actions.select_module);
    let assembly_3d = layout_assembly_3d();
    let target_z = stage_3d.map_or(1.6_f32, |b| b.board_plane_z) * 0.5;
    let morph = use_stage_morph(
        assembly_3d,
        stage_3d.is_some(),
        input.store.camera,
        input.camera.bounds,
        input.zoom_surface_size,
        target_z,
    );

    let keep_3d = assembly_3d || morph.phase.keeps_3d_mounted();
    let bridge = stage_3d.filter(|_| keep_3d);
    let stage = use_projected_rail(
        &input,
        stage_3d.filter(|_| assembly_3d && morph.tween.is_none()),
        !assembly_3d && morph.tween.is_none(),
    );
    let rails = use_layout_rails(&input, stage);
    let assembly = use_layout_assembly(
        &input,
        bridge,
        focused_keycaps_finding.clone(),
        on_mounted_module_pick,
        (assembly_3d && stage.is_some()).then_some(rails.clone()),
        LayoutMorphProps {
            tween: morph.tween,
            on_settled: Some(morph.on_settled),
            on_first_frame: Some(morph.on_first_frame),
        },
    );

    render_morphed_stage(
        morph.view(),
        || {
            rsx! {
                {render_layout_svg(&input, focused_keycaps_finding.clone(), input.handlers)}
                if stage.is_some() { {rails.clone()} }
                {status_pills()}
            }
        },
        || {
            render_layout_svg(
                &input,
                focused_keycaps_finding.clone(),
                &morph.inert_handlers,
            )
        },
        || assembly,
    )
}

/// One Layout live-interference outline: the dragged part's world footprint
/// plus its worst hit's deficit (Wave H §4.3).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutLiveHit {
    pub part_id: String,
    pub points: Vec<Vec2>,
    pub deficit_mm: f64,
    pub near: bool,
}

/// Mechanical configuration for `scope` (instance-local first, then shared).
/// `None` disables the Layout live bridge for this board.
fn mechanical_configuration<'a>(
    document: &'a ProjectDoc,
    scope: &Scope,
) -> Option<&'a boardstudio_model::model::MechanicalConfiguration> {
    let instance = scope.instance_id.as_deref().and_then(|instance_id| {
        document
            .hardware
            .as_ref()?
            .instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .and_then(|instance| instance.mechanical.as_ref())
    });
    instance.or(document.mechanical.as_ref())
}

/// Whether the active scope is a flipped physical half. The clearance
/// snapshot for such a scope is built from the mirrored document, so live
/// targets must be mirrored into its frame before evaluation.
fn scope_is_flipped(document: &ProjectDoc, scope: &Scope) -> bool {
    scope.instance_id.as_deref().is_some_and(|instance_id| {
        document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| instance.id == instance_id)
            })
            .is_some_and(|instance| instance.flipped)
    })
}

/// The part profile the compiler resolves for `definition` (configuration
/// override first, then the definition's own profile).
fn part_profile<'a>(
    configuration: &'a boardstudio_model::model::MechanicalConfiguration,
    definition: &'a boardstudio_model::model::PartDefinition,
) -> Option<&'a boardstudio_model::model::MechanicalPartProfile> {
    configuration
        .profiles
        .iter()
        .find(|profile| profile.definition_id == definition.id)
        .or(definition.mechanical_profile.as_ref())
}

/// Mounted-face Z band for a dragged component target, mirroring the
/// compiler's keepout derivation (`keepouts::component_band` + the
/// courtyard-only volume in `keepouts::add_part`): the mounted face flips
/// for `reverse_mount` parts, authored clearance volumes give the real
/// part height, and the fallback reserves only the PCB-to-plate cavity on
/// top (or the unspecified under-PCB depth below) — never the keycap
/// envelope band, so normally spaced neighbours do not false-red. Datums
/// put the PCB top at 0 and its bottom at `-pcb_thickness`; commit remains
/// the exact authority (§3.5).
fn component_z_band(
    part: &Part,
    definition: &boardstudio_model::model::PartDefinition,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    side: boardstudio_model::model::Side,
) -> (f64, f64) {
    // Mirrors `keepouts::UNSPECIFIED_UNDER_PCB_DEPTH`.
    const UNSPECIFIED_UNDER_PCB_DEPTH: f64 = 2.5;
    let pcb_thickness = configuration.pcb_thickness;
    let on_bottom = (side == boardstudio_model::model::Side::Back)
        ^ part.generator_flag(definition, "reverse_mount", false);
    let authored_height = part_profile(configuration, definition)
        .and_then(|profile| profile.clearance_volumes.as_ref())
        .and_then(|volumes| {
            volumes
                .iter()
                .filter(|volume| {
                    volume.z.is_finite() && volume.height.is_finite() && volume.height > 0.0
                })
                .map(|volume| volume.z + volume.height)
                .fold(None::<f64>, |best, top| {
                    Some(best.map_or(top, |best| best.max(top)))
                })
        })
        .filter(|height| height.is_finite() && *height > 0.0);
    if on_bottom {
        (
            -pcb_thickness - authored_height.unwrap_or(UNSPECIFIED_UNDER_PCB_DEPTH),
            -pcb_thickness,
        )
    } else {
        let cavity = configuration.plate_to_pcb;
        (
            0.0,
            authored_height.unwrap_or(if cavity.is_finite() && cavity > 0.0 {
                cavity
            } else {
                UNSPECIFIED_UNDER_PCB_DEPTH
            }),
        )
    }
}

/// One part moved by the running drag preview: its canvas-frame courtyard
/// for the overlay plus the snapshot-frame drag targets to evaluate.
struct MovedPart {
    part_id: String,
    points: Vec<Vec2>,
    targets: Vec<boardstudio_core_mechanical::mechanical::DragTarget>,
}

fn pose_changed(
    before: &boardstudio_model::model::Pose2,
    next: &boardstudio_model::model::Pose2,
) -> bool {
    (before.at.x - next.at.x).abs() > 1e-9
        || (before.at.y - next.at.y).abs() > 1e-9
        || (before.rotation - next.rotation).abs() > 1e-9
}

/// Accepted pose for a part: the accepted scene transform when the scene
/// carries one (the evaluated seat), else the authored document pose.
fn accepted_pose<'a>(
    part: &'a Part,
    accepted_scene: &'a SceneDelta,
) -> &'a boardstudio_model::model::Pose2 {
    accepted_scene
        .transforms
        .iter()
        .find(|transform| transform.id == part.id)
        .map_or(&part.pose, |transform| &transform.pose)
}

/// Part ids whose pose differs between the accepted scene and the drag
/// preview scene. Preview poses live in `SceneDelta.transforms` — the
/// preview's document is the accepted document, so document poses never
/// move during a drag.
fn moved_part_ids(
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
) -> Vec<String> {
    preview_scene
        .transforms
        .iter()
        .filter_map(|transform| {
            let part = accepted.parts.iter().find(|part| part.id == transform.id)?;
            pose_changed(accepted_pose(part, accepted_scene), &transform.pose)
                .then(|| part.id.clone())
        })
        .collect()
}

/// Mirror a canvas-frame footprint into a flipped half's snapshot frame
/// (x negated, winding reversed), matching the document mirroring the
/// snapshot itself was built from.
fn mirrored_footprint(points: &[Vec2]) -> Vec<Vec2> {
    points
        .iter()
        .rev()
        .map(|point| Vec2 {
            x: -point.x,
            y: point.y,
        })
        .collect()
}

/// Moved parts with their evaluation targets. Parts carrying authored port
/// openings lower to `DragTarget::Port`; a part seated exactly on the
/// configured battery lowers to `DragTarget::Battery` (carrying the cable
/// exit along by the drag delta); everything else is a component target
/// over its effective courtyard and real mounted-face Z band.
fn moved_parts(
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    flipped: bool,
) -> Vec<MovedPart> {
    use boardstudio_core_mechanical::mechanical::DragTarget;
    use boardstudio_model::model::Side;
    preview_scene
        .transforms
        .iter()
        .filter_map(|transform| {
            let part = accepted.parts.iter().find(|part| part.id == transform.id)?;
            let before = accepted_pose(part, accepted_scene);
            if !pose_changed(before, &transform.pose) {
                return None;
            }
            let definition = accepted
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            let courtyard = definition.effective_courtyard(part.keycap);
            if courtyard.points.len() < 3 {
                return None;
            }
            let to_world = |points: &[Vec2]| -> Vec<Vec2> {
                points
                    .iter()
                    .map(|point| {
                        boardstudio_core_kernel::geometry::part_to_world(
                            *point,
                            &transform.pose,
                            part.side.clone(),
                        )
                    })
                    .collect()
            };
            let points = to_world(&courtyard.points);
            let eval_points = if flipped {
                mirrored_footprint(&points)
            } else {
                points.clone()
            };
            // Mirroring swaps the mounted face in the snapshot frame.
            let eval_side = if flipped {
                match part.side {
                    Side::Front => Side::Back,
                    Side::Back => Side::Front,
                }
            } else {
                part.side.clone()
            };
            let mirror_point = |point: Vec2| {
                if flipped {
                    Vec2 {
                        x: -point.x,
                        y: point.y,
                    }
                } else {
                    point
                }
            };
            let profile = part_profile(configuration, definition);
            let targets = if let Some(battery) = &configuration.battery
                && (before.at.x - battery.at.x).abs() <= 1e-6
                && (before.at.y - battery.at.y).abs() <= 1e-6
            {
                let mut moved_battery = battery.clone();
                moved_battery.at = mirror_point(transform.pose.at);
                moved_battery.cable_exit = mirror_point(Vec2 {
                    x: battery.cable_exit.x + (transform.pose.at.x - before.at.x),
                    y: battery.cable_exit.y + (transform.pose.at.y - before.at.y),
                });
                vec![DragTarget::Battery {
                    battery: moved_battery,
                }]
            } else if !definition.port_interfaces.is_empty()
                && let Some(openings) = profile.and_then(|profile| profile.openings.as_ref())
                && openings.iter().any(|opening| opening.points.len() >= 3)
            {
                openings
                    .iter()
                    .filter(|opening| opening.points.len() >= 3)
                    .enumerate()
                    .map(|(index, opening)| {
                        let mut points = to_world(&opening.points);
                        if flipped {
                            points = mirrored_footprint(&points);
                        }
                        DragTarget::Port {
                            opening_id: format!("{}:port:{index}", part.id),
                            points,
                            z: (opening.z, opening.z + opening.height),
                        }
                    })
                    .collect()
            } else {
                vec![DragTarget::Component {
                    part_id: part.id.clone(),
                    footprint: eval_points,
                    z: component_z_band(part, definition, configuration, eval_side),
                }]
            };
            Some(MovedPart {
                part_id: part.id.clone(),
                points,
                targets,
            })
        })
        .collect()
}

/// Pure evaluation half of the Layout live bridge: moved parts against the
/// cached clearance snapshot, worst hit per part. Every co-dragged part id
/// rides along as ignored, so group-dragged parts never collide with each
/// other's (or their own lowered targets') pre-drag positions.
pub(crate) fn layout_live_hits(
    snapshot: &boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot,
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    flipped: bool,
) -> Vec<LayoutLiveHit> {
    let moved = moved_parts(
        accepted,
        accepted_scene,
        preview_scene,
        configuration,
        flipped,
    );
    let co_dragged: Vec<String> = moved.iter().map(|part| part.part_id.clone()).collect();
    moved
        .into_iter()
        .filter_map(|part| {
            let worst = part
                .targets
                .iter()
                .flat_map(|target| snapshot.evaluate_drag_ignoring(target, &co_dragged))
                .max_by(|a, b| a.deficit_mm.total_cmp(&b.deficit_mm))?;
            Some(LayoutLiveHit {
                part_id: part.part_id,
                points: part.points,
                deficit_mm: worst.deficit_mm,
                near: worst.near,
            })
        })
        .collect()
}

/// Wave H Layout bridge (§4.3/§4.4): while a part drag preview runs on a
/// board with a mechanical configuration, outline live interference hits in
/// the 2D SVG — red for overlap, amber for clearance shortfall — with a
/// terse deficit label. The snapshot comes from the per-revision host cache
/// (built once, then hits), so Move frames never resolve; with no snapshot
/// the drag simply shows no Case feedback. No drag math changes here.
fn layout_live_hit_overlay(input: &LayoutCanvasInputs<'_>, width: f64) -> Element {
    if input.model.display_preview.is_none() {
        return rsx! {};
    }
    let Some(configuration) = mechanical_configuration(&input.snapshot.document, input.scope)
    else {
        return rsx! {};
    };
    // Drag-preview poses live in the preview scene's transforms; the canvas
    // source document IS the accepted document and never moves mid-drag.
    let preview_scene = &input.camera.canvas_source.scene;
    if moved_part_ids(
        &input.snapshot.document,
        &input.snapshot.scene,
        preview_scene,
    )
    .is_empty()
    {
        return rsx! {};
    }
    let runtime = input.store.runtime();
    let Some(snapshot) = runtime.live_clearance_snapshot(input.scope) else {
        return rsx! {};
    };
    let hits = layout_live_hits(
        &snapshot,
        &input.snapshot.document,
        &input.snapshot.scene,
        preview_scene,
        configuration,
        scope_is_flipped(&input.snapshot.document, input.scope),
    );
    if hits.is_empty() {
        return rsx! {};
    }
    let label_font = px_to_world(11.0, width, (input.zoom_surface_size)().0);
    let label_offset = px_to_world(12.0, width, (input.zoom_surface_size)().0);
    rsx! {
        for hit in hits {
            {
                let points = polygon_points(&hit.points);
                let top = hit.points.iter().map(|point| point.y).fold(f64::NEG_INFINITY, f64::max);
                let center_x = hit.points.iter().map(|point| point.x).sum::<f64>()
                    / hit.points.len().max(1) as f64;
                let label_y = if top.is_finite() { top - label_offset } else { 0.0 };
                let red = hit.deficit_mm > 0.0;
                let (severity, outline_class, label_class, label) = if red {
                    (
                        "red",
                        "fill-none stroke-destructive stroke-[0.5] pointer-events-none",
                        "fill-destructive font-mono pointer-events-none",
                        format!("-{:.1} mm", hit.deficit_mm),
                    )
                } else {
                    (
                        "amber",
                        "fill-none stroke-warning stroke-[0.5] pointer-events-none",
                        "fill-warning font-mono pointer-events-none",
                        format!("{:.1} mm", -hit.deficit_mm),
                    )
                };
                rsx! {
                    g {
                        key: "live-hit:{hit.part_id}",
                        "data-live-hit": severity,
                        "data-part-id": "{hit.part_id}",
                        "aria-hidden": "true",
                        polygon { points: "{points}", class: outline_class }
                        text {
                            transform: "translate({center_x},{label_y}) scale(1,-1)",
                            text_anchor: "middle",
                            class: label_class,
                            style: "font-size:{label_font}px",
                            x: "0",
                            y: "0",
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}

fn render_layout_svg(
    input: &LayoutCanvasInputs<'_>,
    focused_keycaps_finding: Option<FocusedFinding>,
    handlers: &CanvasEventHandlers,
) -> Element {
    let bundle = input.bundle;
    let camera = input.camera;
    let bridge = match input
        .selection
        .selected_tree_context
        .as_ref()
        .map(|s| &s.context)
    {
        Some(TreeContext::Bridge {
            board_id,
            bridge_id,
        }) => input
            .snapshot
            .scene
            .board_outline_scenes
            .iter()
            .find(|scene| scene.board_id == *board_id)
            .and_then(|scene| scene.bridges.iter().find(|b| b.id == *bridge_id)),
        _ => None,
    };
    let focused_half = split_focus::has_split(&camera.canvas_source.document)
        .then(|| (input.layout_state.split_focus())());
    let canvas_grid = &input.overlay.canvas_grid;
    let CanvasEventHandlers {
        mount,
        start_pan,
        move_pointer,
        end_pointer,
        cancel_pointer,
        lost_capture,
        wheel,
        keyboard,
        key_up,
    } = *handlers;
    let width = camera.width;
    let layer_visibility = &input.store.layers;
    let runtime = input.store.runtime();
    let canvas_source = camera.canvas_source.clone();
    let outline_inspector = bundle.outline_inspector.as_ref();
    let scene_boards = render_scene_boards(
        &runtime,
        layer_visibility,
        input.model,
        &input.snapshot.scene,
        outline_inspector,
        input.overlay,
        input.svg,
        camera,
        bridge,
    );
    let scene_previews = scene_placement_previews(
        layer_visibility,
        &bundle.matrix_placement,
        &bundle.mirrored_pair,
    );
    let place_preview = placement_preview(
        &bundle.part_placement,
        &input.snapshot.document,
        &input.scope.board_id,
        width,
        input.zoom_surface_size,
    );
    let markers_draft = finding_marker_draft(
        &runtime,
        focused_keycaps_finding,
        input.scope,
        input.snapshot,
        input.model,
        outline_inspector,
        input.overlay,
        input.svg,
        camera,
    );
    let live_hits = layout_live_hit_overlay(input, width);

    let world_bounds = camera.bounds;
    let stable_world_width = (world_bounds.1 - world_bounds.0).max(50.0);
    let snap_settings = (input.layout_state.snap_settings())();
    let grid_pitch = input
        .selection
        .selected_tree_context
        .as_ref()
        .and_then(|s| objects::matrix_id_for_context(&s.context))
        .and_then(|id| {
            input
                .snapshot
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == id)
        })
        .map(|matrix| matrix.pitch.x.min(matrix.pitch.y));

    rsx! {
        LayoutSvgViewport {
            aria_label: input.canvas_aria_label.to_owned(),
            world_bounds,
            surface_size: input.zoom_surface_size,
            snap_fraction: snap_settings.snap_fraction,
            grid_pitch,
            outline_editing: outline_inspector.is_some(),
            fallback_grid: *canvas_grid,
            handlers: LayoutSvgHandlers(CanvasEventHandlers {
                mount,
                start_pan,
                move_pointer,
                end_pointer,
                cancel_pointer,
                lost_capture,
                keyboard,
                key_up,
                wheel,
            }),
            g { transform: "scale(1,-1)",
                {scene_boards}
                {scene_previews}
                LayoutCanvasScene {
                    source: canvas_source,
                    highlights: SceneHighlights {
                        preview_active: input.model.display_preview.is_some(),
                        accepted_scene: input
                            .model
                            .display_preview
                            .as_ref()
                            .map(|_| input.snapshot.scene.clone()),
                        spacing_ghost: input.selection.spacing_ghost_prop.clone(),
                    },
                    viewport: SceneViewport {
                        view_width_world: stable_world_width,
                        surface_width_px: 1000.0,
                        focused_half,
                        anchor_badge: input.selection.canvas_anchor_badge.clone(),
                    },
                    layers: scene_layers(
                        &(layer_visibility.hidden)(),
                        (layer_visibility.footprints)(),
                    ),
                    selected_ids: input.model.selected_part_ids.clone(),
                    selected_context: input.selection.selected_tree_context.clone(),
                    on_matrix_pointer_down: input.pointer.matrix_pointer_down,
                    on_part_pointer_down: input.pointer.part_pointer_down,
                }
                {place_preview}
                {markers_draft}
                {live_hits}
            }
        }
    }
}

#[derive(Clone)]
struct LayoutSvgHandlers(CanvasEventHandlers);

impl PartialEq for LayoutSvgHandlers {
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}

#[component]
fn LayoutSvgViewport(
    aria_label: String,
    world_bounds: (f64, f64, f64, f64),
    surface_size: Signal<(f64, f64)>,
    snap_fraction: f64,
    grid_pitch: Option<f64>,
    outline_editing: bool,
    fallback_grid: objects::LayoutCanvasGridStyle,
    handlers: LayoutSvgHandlers,
    children: Element,
) -> Element {
    let (view_x, view_y, width, height) = boardstudio_web_ui_model::try_use_app_store()
        .map(|store| {
            let camera = store.camera.read();
            boardstudio_web_ui_shared::canvas_surface::camera_view_rect(world_bounds, &camera)
        })
        .unwrap_or_else(|| {
            let (min_x, max_x, min_y, max_y) = world_bounds;
            let w = (max_x - min_x).max(50.0);
            let h = (max_y - min_y).max(50.0);
            ((min_x + max_x - w) * 0.5, -(min_y + max_y + h) * 0.5, w, h)
        });
    let view_box = format!("{view_x} {view_y} {width} {height}");
    let (surf_w, _) = surface_size();
    let canvas_grid = if outline_editing && surf_w > 1.0 {
        objects::layout_canvas_grid_style(
            width,
            surf_w,
            grid_pitch.unwrap_or(19.05),
            snap_fraction,
            true,
        )
    } else {
        fallback_grid
    };
    let small_step = canvas_grid.spacing_mm;
    let large_step = small_step * 5.0;
    let h = handlers.0;
    rsx! {
        svg {
            class: "block h-full min-h-0 w-full flex-1 touch-none bg-canvas",
            view_box: "{view_box}",
            preserve_aspect_ratio: "xMidYMid meet",
            tabindex: "0",
            role: "group",
            "aria-label": "{aria_label}",
            onmounted: h.mount,
            onpointerdown: h.start_pan,
            onpointermove: h.move_pointer,
            onpointerup: h.end_pointer,
            onpointercancel: h.cancel_pointer,
            onlostpointercapture: h.lost_capture,
            onwheel: h.wheel,
            defs {
                pattern {
                    id: "m1-layout-grid-small",
                    width: "{small_step}",
                    height: "{small_step}",
                    pattern_units: "userSpaceOnUse",
                    path {
                        d: "M {small_step} 0 H 0 V {small_step}",
                        fill: "none",
                        stroke: "var(--grid-small)",
                        stroke_width: "1",
                        vector_effect: "non-scaling-stroke",
                    }
                }
                pattern {
                    id: "m1-layout-grid-large",
                    width: "{large_step}",
                    height: "{large_step}",
                    pattern_units: "userSpaceOnUse",
                    rect { width: "{large_step}", height: "{large_step}", fill: "url(#m1-layout-grid-small)" }
                    path {
                        d: "M {large_step} 0 H 0 V {large_step}",
                        fill: "none",
                        stroke: "var(--grid-large)",
                        stroke_width: "1.2",
                        vector_effect: "non-scaling-stroke",
                    }
                }
            }
            rect { x: "{view_x}", y: "{view_y}", width: "{width}", height: "{height}", fill: "url(#m1-layout-grid-large)", opacity: "0.55" }
            {children}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_scene_boards(
    runtime: &Rc<crate::runtime::Runtime>,
    layer_visibility: &LayerVisibility,
    model: &ReadModel,
    scene: &SceneDelta,
    outline_inspector: Option<&OutlineInspectorData>,
    overlay: &OutlineOverlay,
    svg: &SvgRef,
    camera: &SceneBounds,
    selected_bridge: Option<&OutlineBridge>,
) -> Element {
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        if !(layer_visibility.hidden)().contains("Board") {
            for contour in scene.board_contours.iter().filter(|b| b.board_id == model.active_board_id).flat_map(|b| &b.contours) {
                polygon {
                    points: polygon_points(&contour.points),
                    class: if contour.hole { "fill-canvas stroke-destructive stroke-[0.3] [stroke-dasharray:0.8_0.55]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                }
            }
        }
        if let Some(data) = outline_inspector.filter(|d| (d.session.ui.editing_points)()) {
            OutlinePointCanvasOverlay {
                key: "{overlay.outline_overlay_key.as_deref().unwrap_or_default()}",
                session: data.session.clone(),
                geometry: data.geometry.clone(),
                runtime: OutlineRuntimeHandle::new(runtime.clone()),
                svg: svg.clone(),
                view_x,
                view_y,
                width,
                height,
                snap_settings: overlay.outline_snap_settings.clone(),
                pitch: overlay.outline_pitch,
                origins: overlay.outline_snap_origins.as_ref().clone(),
            }
        }
        if let Some(bridge) = selected_bridge {
            polygon {
                points: polygon_points(&bridge.points),
                class: "pointer-events-none fill-none stroke-primary stroke-[1.25]",
                "data-outline-bridge": bridge.id.clone(),
            }
        }
    }
}

fn preview_cell_rects(
    prefix: &str,
    cells: Vec<mirrored_pair_geometry::PairPreviewCell>,
) -> Element {
    rsx! {
        for cell in cells {
            g { key: "{prefix}{cell.row}-{cell.column}", transform: "translate({cell.center.x} {cell.center.y}) rotate({cell.rotation})",
                rect { class: "fill-primary/20 stroke-primary stroke-[0.35]", x: "{-cell.size.x / 2.0}", y: "{-cell.size.y / 2.0}", width: "{cell.size.x}", height: "{cell.size.y}", rx: "1" }
            }
        }
    }
}

pub(crate) fn scene_placement_previews(
    layer_visibility: &LayerVisibility,
    matrix_placement: &MatrixPlacementSession,
    mirrored_pair: &MirroredPairSession,
) -> Element {
    rsx! {
        if !(layer_visibility.hidden)().contains("Keys") {
            if let Some(active) = matrix_placement.placement.as_ref() {
                g {
                    class: "pointer-events-none",
                    "aria-label": "Matrix placement preview",
                    transform: "translate({active.matrix.origin.x} {active.matrix.origin.y})",
                    {preview_cell_rects("", mirrored_pair_geometry::preview_cells(&active.scene, &active.matrix))}
                }
            }
            if let Some(active_pair) = mirrored_pair.placement.as_ref() {
                {
                    let pair = &active_pair.pair;
                    let line_half_height = f64::from(pair.matrix.rows) * pair.matrix.pitch.y / 2.0 + 16.0;
                    rsx! {
                        g { class: "pointer-events-none", "aria-label": "Mirrored pair placement preview", transform: "translate({pair.center.x} {pair.center.y})",
                            line { class: "stroke-primary stroke-[0.35] [stroke-dasharray:2_2]", x1: "0", x2: "0", y1: "{-line_half_height}", y2: "{line_half_height}" }
                            {preview_cell_rects("left-", mirrored_pair_geometry::preview_cells(&active_pair.left_scene, &pair.matrix))}
                            {preview_cell_rects("right-", mirrored_pair_geometry::preview_cells(&active_pair.right_scene, &pair.right_preview))}
                        }
                    }
                }
            }
        }
    }
}

/// The same tool inventory and target drive both the SVG and projected rails.
fn use_layout_rails(input: &LayoutCanvasInputs<'_>, stage: Option<ProjectedRail>) -> Element {
    let state = input.layout_state;
    let selection = input.selection;
    let active_tool = (state.transform_tool())();
    let handles = (state.transform_handles())();
    let on_focus_half = {
        let document = input.snapshot.document.clone();
        let context = selection
            .selected_tree_context
            .as_ref()
            .map(|selected| selected.context.clone());
        let mut split_focus = state.split_focus();
        use_callback(move |()| {
            if let Some(context) = &context
                && let Some(half) = split_focus::context_half(&document, context)
                && half != split_focus()
            {
                split_focus.set(half);
            }
        })
    };
    let (target, pick_owner, tools, snap_settings, snap_origins) =
        if let Some((matrix, projection, context)) = &selection.layout_transform_target {
            let tools = objects::transform_tools(context, active_tool, handles, None)
                .into_iter()
                .filter(|tool| {
                    *tool != objects::LayoutTransformTool::Anchor || matrix.anchor.is_some()
                })
                .collect();
            (
                objects::RailTarget::Matrix {
                    matrix: matrix.clone(),
                    projection: projection.clone(),
                    context: context.clone(),
                },
                objects::AnchorPickOwner::Matrix {
                    matrix: matrix.clone(),
                    projection: projection.clone(),
                    context: context.clone(),
                },
                tools,
                (state.snap_settings())(),
                input.overlay.outline_snap_origins.clone(),
            )
        } else if let (Some((part_id, facts)), Some(selected), Some(snap)) = (
            &selection.part_rail_selection,
            &selection.selected_tree_context,
            selection.part_rail_snap,
        ) {
            (
                objects::RailTarget::Part {
                    part_id: part_id.clone(),
                    snap,
                    on_focus_half,
                },
                objects::AnchorPickOwner::Part {
                    part_id: part_id.clone(),
                },
                objects::transform_tools(&selected.context, active_tool, handles, Some(*facts)),
                LayoutSnapSettings::default(),
                Rc::new(Vec::new()),
            )
        } else {
            return rsx! {};
        };
    if tools.is_empty() {
        return rsx! {};
    }
    let pick = tools
        .contains(&objects::LayoutTransformTool::Anchor)
        .then_some(pick_owner);
    let runtime = objects::LayoutTransformRuntime(input.store.runtime());
    let surface = input.svg.clone();
    let (view_x, view_y, width, height) = (
        input.camera.view_x,
        input.camera.view_y,
        input.camera.width,
        input.camera.height,
    );
    let surface_size = Some(input.zoom_surface_size);
    let splay_affect = state.splay_affect();
    let anchor_points_2d: Vec<Vec2> = input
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
            let half_h = objects::part_world_top_offset(&input.snapshot.document, part);
            Vec2 {
                x: at.x,
                y: at.y + half_h,
            }
        })
        .collect();
    let anchor_bounds_2d = input.camera.bounds;
    let rail = {
        let (runtime, surface) = (runtime.clone(), surface.clone());
        move |anchor_button: Option<Element>| {
            rsx! {
                objects::LayoutRailOverlay {
                    runtime: runtime.clone(),
                    surface: surface.clone(),
                    target: target.clone(),
                    tools: tools.clone(),
                    snap_settings: snap_settings.clone(),
                    snap_origins: snap_origins.clone(),
                    splay_affect, surface_size, view_x, view_y, width, height,
                    stage_size: stage.as_ref().map(|stage| stage.size),
                    stage_anchor: stage.as_ref().and_then(|stage| stage.anchor),
                    dock_clearance: stage.as_ref().map_or(0.0, |stage| stage.dock_clearance),
                    stage_plane: stage.as_ref().and_then(|stage| stage.plane),
                    anchor_button,
                    active_tool,
                    anchor_points_2d: Some(anchor_points_2d.clone()),
                    anchor_bounds_2d: Some(anchor_bounds_2d),
                }
            }
        }
    };
    if let Some(pick_owner) = pick {
        rsx! {
            objects::LayoutAnchorPickOverlay {
                runtime,
                pick_owner,
                project: stage.map(|stage| stage.project),
                projected_rail: stage.map(|_| rail.into()),
            }
        }
    } else {
        rail(None)
    }
}

fn placement_preview(
    part_placement: &PartPlacementSession,
    document: &ProjectDoc,
    board_id: &str,
    width: f64,
    zoom_surface_size: Signal<(f64, f64)>,
) -> Element {
    rsx! {
        if let Some(placement) = part_placement.projection.as_ref() {
            {
                let definition = placement.pending.definition.clone();
                let at = placement.pending.part.pose.at;
                let mirrored_at = crate::part_placement::plan::mirrored_preview_pose(
                    document,
                    board_id,
                    placement.owner.layout_id.as_deref(),
                    at,
                );
                let courtyard = polygon_points(&definition.courtyard);
                let reference = placement.pending.part.reference.clone();
                let preview_courtyard_top = definition
                    .courtyard
                    .iter()
                    .map(|point| point.y)
                    .fold(f64::NEG_INFINITY, f64::max);
                let preview_courtyard_top = if preview_courtyard_top.is_finite() {
                    preview_courtyard_top
                } else {
                    0.0
                };
                let preview_label_font = px_to_world(11.0, width, zoom_surface_size().0);
                let preview_label_y = preview_courtyard_top - px_to_world(12.0, width, zoom_surface_size().0);
                let render_ghost = |pos: Vec2, preview_kind: &'static str| {
                    rsx! {
                        g {
                            class: "pointer-events-none opacity-[0.68]",
                            "data-placement-preview": preview_kind,
                            transform: "translate({pos.x},{pos.y})",
                            "aria-hidden": "true",
                            polygon { points: "{courtyard}", class: "fill-selected stroke-primary stroke-[0.7] [stroke-dasharray:2_1]" }
                            FootprintGraphics {
                                definition: definition.clone(),
                                parameters: placement.pending.part.generator_parameters.clone(),
                            }
                            for pad in &definition.pads {
                                g { transform: "translate({pad.at.x} {pad.at.y}) rotate({pad.rotation.unwrap_or(0.0)})",
                                    if pad.plated != Some(false) {
                                        rect { class: "fill-geometry-part stroke-none", x: "{-pad.size.x / 2.0}", y: "{-pad.size.y / 2.0}", width: "{pad.size.x}", height: "{pad.size.y}" }
                                    }
                                    if let Some(drill) = pad.drill {
                                        circle { class: "fill-canvas stroke-geometry-outline stroke-[0.1]", r: "{drill / 2.0}" }
                                    }
                                }
                            }
                            text { transform: "scale(1,-1)", text_anchor: "middle", class: "pointer-events-none fill-geometry-label font-mono", style: "font-size:{preview_label_font}px", x: "0", y: "{preview_label_y}", "{reference}" }
                        }
                    }
                };
                rsx! {
                    {render_ghost(at, "part")}
                    if let Some(mirror_pos) = mirrored_at {
                        {render_ghost(mirror_pos, "part-mirror")}
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn finding_marker_draft(
    runtime: &Rc<crate::runtime::Runtime>,
    focused_finding: Option<FocusedFinding>,
    scope: &Scope,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    outline_inspector: Option<&OutlineInspectorData>,
    overlay: &OutlineOverlay,
    svg: &SvgRef,
    camera: &SceneBounds,
) -> Element {
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        FocusedFindingMarker {
            workspace: Workspace::Layout,
            scope: Some(scope.clone()),
            token: Some(snapshot.token),
            revision: Some(snapshot.document.revision),
            active_board_id: model.active_board_id.clone(),
            finding: focused_finding,
            markers: Rc::from(snapshot.scene.finding_markers.clone()),
        }
        if let Some(data) = outline_inspector.filter(|d| (d.session.ui.drawing_operation)().is_some()) {
            OutlineDraftCanvasOverlay {
                key: "{overlay.outline_overlay_key.as_deref().unwrap_or_default()}-draft",
                session: data.session.clone(),
                snap_paths: data.geometry.snap_paths.clone(),
                runtime: OutlineRuntimeHandle::new(runtime.clone()),
                svg: svg.clone(),
                view_x,
                view_y,
                width,
                height,
                snap_settings: overlay.outline_snap_settings.clone(),
                pitch: overlay.outline_pitch,
                origins: overlay.outline_snap_origins.as_ref().clone(),
            }
        }
    }
}

pub(crate) struct CanvasSelectionState {
    pub selected_tree_context: Option<ScopedTreeContext>,
    pub canvas_anchor_badge: Option<anchor_badge::AnchorBadge>,
    pub spacing_ghost_prop: Option<SpacingGhost>,
    pub layout_transform_target: Option<(Rc<Matrix>, Rc<MatrixScene>, TreeContext)>,
    pub part_rail_selection: Option<(String, part_rail::PartRailFacts)>,
    pub part_rail_snap: Option<objects::GestureSnapInputs>,
}

pub(crate) fn use_canvas_selection_state(
    store: AppStore,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    document: &Arc<ProjectDoc>,
    scope: &Scope,
    owner: &LayoutOwnerIdentity,
    camera: &SceneBounds,
) -> CanvasSelectionState {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let runtime = store.runtime();

    let mut last_spacing_seen = use_signal(|| None::<spacing_ghost::SeenAccepted>);
    let mut spacing_ghost_state = use_signal(|| None::<spacing_ghost::SpacingGhostState>);
    let ghost_effect_runtime = runtime.clone();
    let ghost_effect_selection = adapter.selected_context;
    use_effect(move || {
        let _ = store.snapshot_meta.read();
        let _ = store.document.read();
        let _ = store.scene.read();
        let _ = store.selection.read();
        let tree_context = (ghost_effect_selection)();
        let model = ghost_effect_runtime.model();
        let Some(snapshot) = model.accepted.clone() else {
            return;
        };
        let current = spacing_ghost::AcceptedView {
            revision: snapshot.document.revision,
            transaction: snapshot.scene.transaction_id.clone(),
            document: snapshot.document.clone(),
            scene: snapshot.scene.clone(),
            selected_ids: model.selected_part_ids.clone(),
            selected_context: tree_context,
        };
        let seen_before = last_spacing_seen.peek().clone();
        let ghost_before = spacing_ghost_state.peek().clone();
        match spacing_ghost::advance_spacing_ghost(
            seen_before.as_ref(),
            &current,
            ghost_before.as_ref(),
        ) {
            spacing_ghost::GhostAdvance::Keep => {}
            spacing_ghost::GhostAdvance::Set { seen, ghost } => {
                if Some(&seen) != seen_before.as_ref() {
                    last_spacing_seen.set(Some(seen));
                }
                if ghost != ghost_before {
                    spacing_ghost_state.set(ghost);
                }
            }
        }
    });

    let layer_visibility = store.layers;
    let layout_snap_settings = layout_state.snap_settings();
    let selected_tree_context = current_tree_context(&adapter, model, scope);
    let canvas_anchor_badge = (!(layer_visibility.hidden)().contains("Keys"))
        .then(|| {
            selected_tree_context.as_ref().and_then(|selected| {
                let scene_refs: Vec<_> = camera.canvas_source.scene.matrix_scenes.iter().collect();
                anchor_badge::anchor_badge(
                    &camera.canvas_source.document,
                    &scene_refs,
                    Some(&selected.context),
                )
            })
        })
        .flatten();
    let spacing_ghost_prop = spacing_ghost_state
        .read()
        .clone()
        .filter(|state| {
            state.revision == snapshot.document.revision
                && state.selected_ids == model.selected_part_ids
                && state.selected_context == selected_tree_context
                && model.display_preview.is_none()
        })
        .map(|state| SpacingGhost {
            scene: state.scene.clone(),
            delta_mm: state.delta_mm,
            axis_x: state.axis_x,
        });

    let accepted_source = &camera.accepted_canvas_source;
    let canvas_source = &camera.canvas_source;
    let transform_matrix_id = selected_tree_context
        .as_ref()
        .filter(|selected| selected.scope == *scope)
        .and_then(|selected| objects::matrix_id_for_context(&selected.context).map(str::to_owned));
    let layout_transform_target = use_memo(use_reactive(
        (
            accepted_source,
            canvas_source,
            &transform_matrix_id,
            &selected_tree_context,
        ),
        |(accepted_src, src, matrix_id, selected)| {
            let matrix_id = matrix_id.as_ref()?;
            let matrix = accepted_src
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == *matrix_id)
                .cloned()
                .map(Rc::new)?;
            let projection = src
                .scene
                .matrix_scenes
                .iter()
                .find(|matrix| matrix.matrix_id == *matrix_id)
                .cloned()
                .map(Rc::new)?;
            Some((matrix, projection, selected.as_ref()?.context.clone()))
        },
    ))();

    let (part_rail_selection, part_rail_snap) = selected_tree_context
        .as_ref()
        .and_then(|selected| match &selected.context {
            TreeContext::Component {
                part_id: Some(part_id),
                matrix_id: None,
                ..
            } => {
                let part = document.parts.iter().find(|part| &part.id == part_id)?;
                let anchor_pitch = part
                    .anchor
                    .as_ref()
                    .and_then(|anchor| {
                        document
                            .matrices
                            .iter()
                            .find(|matrix| matrix.id == anchor.matrix_id)
                    })
                    .map(|matrix| matrix.pitch);
                Some((
                    (
                        part_id.clone(),
                        part_rail::PartRailFacts {
                            anchored: part.anchor.is_some(),
                            anchor_column: part.anchor.as_ref().map_or(0, |anchor| anchor.column),
                            locked: part.locked == Some(true),
                            member_or_companion: document
                                .matrices
                                .iter()
                                .any(|matrix| matrix.part_ids.contains(part_id)),
                        },
                    ),
                    objects::gesture_snap_inputs(
                        &layout_snap_settings.read().clone(),
                        anchor_pitch,
                        None,
                    ),
                ))
            }
            _ => None,
        })
        .unzip();

    let transform_tool_owner = (
        owner.scope.clone(),
        owner.scope.as_ref().map_or(0, |s| s.scope_epoch),
        layout_transform_target
            .as_ref()
            .map(|(matrix, _, _)| matrix.id.clone()),
        Workspace::Layout,
        false, // Both stage modes share the same transform-tool owner.
    );
    use_effect(use_reactive((&transform_tool_owner,), move |(owner,)| {
        layout_state.observe_transform_tool_owner(owner);
    }));

    CanvasSelectionState {
        selected_tree_context,
        canvas_anchor_badge,
        spacing_ghost_prop,
        layout_transform_target,
        part_rail_selection,
        part_rail_snap,
    }
}

pub(crate) struct OutlineOverlay {
    pub outline_pitch: Vec2,
    pub outline_snap_origins: Rc<Vec<outline_snapping::Origin>>,
    pub outline_snap_settings: LayoutSnapSettings,
    pub canvas_grid: objects::LayoutCanvasGridStyle,
    pub outline_overlay_key: Option<String>,
}

pub(crate) fn use_outline_overlay(
    model: &ReadModel,
    scope: &Scope,
    owner: &LayoutOwnerIdentity,
    tree_cell_anchor: &Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    camera: &SceneBounds,
    zoom_surface_size: Signal<(f64, f64)>,
    outline_inspector: Option<&OutlineInspectorData>,
) -> OutlineOverlay {
    let adapter = use_context::<SelectionAdapter>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let accepted_source = &camera.accepted_canvas_source;
    let layout_snap_settings = layout_state.snap_settings();
    let width = camera.width;
    let outline_pitch = {
        let retained = tree_cell_anchor_for_owner(tree_cell_anchor, owner);
        matrix_snap_parameters(model, scope, &adapter, retained.as_ref())
            .0
            .unwrap_or(Vec2 { x: 19.05, y: 19.05 })
    };
    let outline_snap_origins = use_memo(use_reactive((accepted_source,), |(source,)| {
        Rc::new(snap_origins(
            &source.document,
            &source.board_id,
            &source.scene,
        ))
    }))();
    let outline_snap_settings = layout_snap_settings.read().clone();
    let outline_grid_active =
        outline_inspector.is_some_and(|data| (data.session.ui.editing_points)());
    let canvas_grid = objects::layout_canvas_grid_style(
        width,
        zoom_surface_size().0,
        outline_pitch.x,
        outline_snap_settings.snap_fraction,
        outline_grid_active,
    );
    let outline_overlay_key = outline_inspector.map(|data| {
        data.session
            .canvas_edit_key(data.versions.active_version_id.as_deref())
    });
    OutlineOverlay {
        outline_pitch,
        outline_snap_origins,
        outline_snap_settings,
        canvas_grid,
        outline_overlay_key,
    }
}

#[cfg(test)]
mod stage_tests {
    use super::*;

    #[test]
    fn projected_part_hits_keep_layout_selection_kind_and_board_scope() {
        use crate::objects::LayoutSelectionKind as Kind;
        use crate::workspace::test_support::{one_key_matrix, switch_document};

        let id = "matrix/grid/r0c0";
        let mut document = switch_document(
            "projected-pick",
            "Projected pick",
            &[id, "part", "elsewhere"],
        );
        let mut other = document.boards[0].clone();
        other.id = "other".into();
        other.part_ids = vec!["elsewhere".into()];
        document.boards[0].part_ids.retain(|id| id != "elsewhere");
        document.boards.push(other);
        document.matrices.push(one_key_matrix("grid", id, 0.0));
        let runtime = crate::ported_suite::open_runtime(document);
        let model = runtime.model();
        let grid = "grid".to_owned();
        let part = |id: &str| TreeContext::Component {
            part_id: Some(id.to_owned()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        };
        let key = TreeContext::Key {
            matrix_id: grid.clone(),
            row: 0,
            column: 0,
        };
        for (kind, expected) in [
            (
                Kind::Matrix,
                TreeContext::Matrix {
                    matrix_id: grid.clone(),
                },
            ),
            (
                Kind::Row,
                TreeContext::Row {
                    matrix_id: grid.clone(),
                    row: 0,
                },
            ),
            (
                Kind::Column,
                TreeContext::Column {
                    matrix_id: grid.clone(),
                    column: 0,
                },
            ),
            (Kind::Key, key.clone()),
            (Kind::Part, part(id)),
        ] {
            assert_eq!(
                resolve_3d_part_selection_context(&model, id, kind, None),
                Some((key.clone(), expected)),
            );
            assert_eq!(
                resolve_3d_part_selection_context(&model, "part", kind, None),
                Some((part("part"), part("part"))),
            );
        }
        assert!(
            resolve_3d_part_selection_context(&model, "elsewhere", Kind::Matrix, None).is_none()
        );
    }

    #[test]
    fn board_world_transform_roundtrips_pose_rotation_and_elevation() {
        let transform = BoardWorldTransform {
            origin: Vec2 { x: 25.0, y: -12.5 },
            rotation_deg: 37.0,
            elevation: 6.4,
        };
        let local = [14.0_f32, -8.5_f32, 1.6_f32];
        let world = transform.local_to_world(local);
        assert!((world[2] - 8.0).abs() < 1e-4);
        let back = transform.world_to_local(world);
        for i in 0..3 {
            assert!(
                (back[i] - local[i]).abs() < 1e-4,
                "axis {i}: expected {}, got {}",
                local[i],
                back[i]
            );
        }
    }

    #[test]
    fn projection_preserves_alignment_when_height_or_visibility_is_missing() {
        let parts = ["offstage", "unknown", "behind", "visible"]
            .map(|id| (id.to_owned(), Vec2 { x: 2.0, y: 4.0 }));
        let height = |id: &str| (id != "unknown").then_some(3.0);
        let project = |points: &[[f32; 3]]| {
            assert_eq!(points, &[[2.0, 4.0, 3.0]; 3]);
            vec![
                ProjectedStagePoint {
                    x: 120.0,
                    y: 50.0,
                    visible: true,
                },
                ProjectedStagePoint {
                    x: 20.0,
                    y: 50.0,
                    visible: false,
                },
                ProjectedStagePoint {
                    x: 30.0,
                    y: 50.0,
                    visible: true,
                },
            ]
        };
        assert_eq!(
            project_layout_parts(parts.into(), &height, &project, (100.0, 80.0)),
            vec![None, None, None, Some((30.0, 50.0))],
        );
    }

    fn live_bridge_document() -> ProjectDoc {
        use crate::workspace::test_support::switch_document;
        let mut document = switch_document("live-bridge", "Live bridge", &["a", "b"]);
        // Give the shared definition a real courtyard so footprints exist.
        document.definitions[0].courtyard = vec![
            Vec2 { x: -7.0, y: -7.0 },
            Vec2 { x: 7.0, y: -7.0 },
            Vec2 { x: 7.0, y: 7.0 },
            Vec2 { x: -7.0, y: 7.0 },
        ];
        document
    }

    fn live_bridge_configuration() -> boardstudio_model::model::MechanicalConfiguration {
        serde_json::from_value(serde_json::json!({
            "boardId": "board", "method": "printed", "mount": "gasket",
            "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0, "batteryHeight": 0.0, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
            "mounts": [], "profiles": []
        }))
        .expect("MechanicalConfiguration parses")
    }

    fn scene_with_transforms(transforms: Vec<boardstudio_model::model::Transform>) -> SceneDelta {
        use boardstudio_model::model::Readiness;
        SceneDelta {
            module_scenes: vec![],
            revision: 1,
            transaction_id: String::new(),
            changed_ids: vec![],
            transforms,
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: true,
            },
        }
    }

    fn transform(id: &str, at: Vec2, rotation: f64) -> boardstudio_model::model::Transform {
        boardstudio_model::model::Transform {
            id: id.into(),
            pose: boardstudio_model::model::Pose2 { at, rotation },
        }
    }

    #[test]
    fn moved_parts_read_preview_transforms_not_the_document() {
        let accepted = live_bridge_document();
        let configuration = live_bridge_configuration();
        let accepted_scene = scene_with_transforms(vec![]);
        // The preview document never moves mid-drag: identical scenes move
        // nothing even though a display preview is active.
        assert!(
            moved_parts(
                &accepted,
                &accepted_scene,
                &accepted_scene,
                &configuration,
                false
            )
            .is_empty()
        );
        assert!(moved_part_ids(&accepted, &accepted_scene, &accepted_scene).is_empty());

        let preview_scene =
            scene_with_transforms(vec![transform("a", Vec2 { x: 10.0, y: 20.0 }, 90.0)]);
        assert_eq!(
            moved_part_ids(&accepted, &accepted_scene, &preview_scene),
            ["a"]
        );
        let moved = moved_parts(
            &accepted,
            &accepted_scene,
            &preview_scene,
            &configuration,
            false,
        );
        assert_eq!(moved.len(), 1);
        let part = &moved[0];
        assert_eq!(part.part_id, "a");
        // Rotated 90° about the part origin then translated: local (7, -7)
        // lands at world (10 + 7, 20 + 7) = (17, 27).
        assert!(
            part.points
                .iter()
                .any(|point| (point.x - 17.0).abs() < 1e-9 && (point.y - 27.0).abs() < 1e-9),
            "courtyard must be posed in world space: {:?}",
            part.points
        );
        // The component target's footprint matches the display footprint on
        // an unflipped half but mirrors into the snapshot frame when flipped.
        let footprint = |moved: &[MovedPart]| match &moved[0].targets[0] {
            boardstudio_core_mechanical::mechanical::DragTarget::Component {
                footprint, ..
            } => footprint.clone(),
            other => panic!("expected a component target: {other:?}"),
        };
        assert_eq!(footprint(&moved), part.points);
        let flipped = moved_parts(
            &accepted,
            &accepted_scene,
            &preview_scene,
            &configuration,
            true,
        );
        assert_eq!(
            flipped[0].points, part.points,
            "overlay stays in canvas frame"
        );
        assert_eq!(
            footprint(&flipped),
            mirrored_footprint(&part.points),
            "evaluation footprint mirrors into the flipped snapshot frame"
        );
    }

    #[test]
    fn layout_live_hits_against_empty_snapshot_is_clear() {
        let accepted = live_bridge_document();
        let configuration = live_bridge_configuration();
        let accepted_scene = scene_with_transforms(vec![]);
        let preview_scene =
            scene_with_transforms(vec![transform("a", Vec2 { x: 10.0, y: 0.0 }, 0.0)]);
        let snapshot = boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot::default();
        assert!(
            layout_live_hits(
                &snapshot,
                &accepted,
                &accepted_scene,
                &preview_scene,
                &configuration,
                false
            )
            .is_empty()
        );
    }

    #[test]
    fn component_z_band_reserves_the_mounted_face() {
        use boardstudio_model::model::Side;
        let document = live_bridge_document();
        let configuration = live_bridge_configuration();
        let (part, definition) = (&document.parts[0], &document.definitions[0]);
        // Front: PCB top up to the plate cavity only — never the 30 mm /
        // keycap-envelope span that false-redded neighbouring keycaps.
        assert_eq!(
            component_z_band(part, definition, &configuration, Side::Front),
            (0.0, 3.5)
        );
        let (low, high) = component_z_band(part, definition, &configuration, Side::Back);
        assert!(
            (high + 1.6).abs() < 1e-9 && (low + 1.6 + 2.5).abs() < 1e-9,
            "back band is the unspecified under-PCB depth: ({low}, {high})"
        );
    }

    #[test]
    fn mechanical_configuration_requires_a_configuration() {
        use boardstudio_application::{Scope, SessionEpoch};
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "live-bridge".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        let mut document = live_bridge_document();
        assert!(mechanical_configuration(&document, &scope).is_none());
        document.mechanical = Some(
            serde_json::from_value(serde_json::json!({
                "boardId": "board", "method": "printed", "mount": "gasket",
                "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
                "bottomFoamThickness": 0.0, "batteryHeight": 0.0, "bottomThickness": 3.0,
                "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
                "mounts": [], "profiles": []
            }))
            .expect("MechanicalConfiguration parses"),
        );
        assert_eq!(
            mechanical_configuration(&document, &scope).map(|c| c.pcb_thickness),
            Some(1.6)
        );
    }
}
