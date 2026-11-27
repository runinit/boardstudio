//! Layout 2D SVG scene composition, rails, outline overlays, spacing ghost, and 3D toggle.

use crate::canvas_interaction::{CanvasMode, LayoutInteraction, PointerSample};
use crate::mirrored_pair_geometry;
use crate::objects::{
    self, LayoutSnapSettings, LayoutTransformActions, LayoutWorkspaceState, MatrixPlacementSession,
    MatrixTransformController, MirroredPairSession, ScopedTreeContext, TreeContext,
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
use crate::workspace::canvas_adapter::{
    LayoutPointer, capture_selected_part_drag, matrix_snap_parameters,
};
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
    svg_coordinates::coordinates,
    tree::{OwnedTreeCellAnchor, tree_cell_anchor_for_owner, update_tree_cell_anchor},
};
use boardstudio_web_ui_shared::viewport_3d::{
    assembly_viewer::{AssemblyClientPick, AssemblyViewer3d, FocusedFindingMarker},
    camera::{
        CameraMorphTween, ENTRY_MORPH_DURATION_MS, EXIT_MORPH_DURATION_MS, MORPH_FOV_END_DEGREES,
        MORPH_FOV_START_DEGREES, iso_morph_target_from_top_down, top_down_pose_from_view_rect,
    },
    geometry::{enabled_board_reference, procedural_part_for_pick},
    sources::{prewarm_renderer_module, use_layout_preview_retention},
};
use boardstudio_web_ui_shared::workbench_actions::WorkbenchActions;
use boardstudio_web_ui_shared::{
    canvas_surface::{CanvasEventHandlers, SceneBounds, SvgRef, camera_view_rect},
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
    pub transform_actions: &'a LayoutTransformActions,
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
        Rc::new(move |x, y| {
            let reference = bridge.pick_at_client(x, y)?;
            layout_part_for_pick(&runtime, &runtime.model(), &reference)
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
fn layout_part_for_pick(
    runtime: &crate::runtime::Runtime,
    model: &ReadModel,
    reference: &str,
) -> Option<String> {
    let accepted = model.accepted.as_ref()?;
    let Some(preview) = runtime.layout_preview() else {
        return procedural_part_for_pick(&accepted.document, &model.active_board_id, reference);
    };
    if model.active_board_id != preview.owner.scope.board_id
        || model.active_instance_id != preview.owner.scope.instance_id
    {
        return None;
    }
    preview.part_for_current_pick(
        accepted,
        &preview.owner.scope,
        preview.owner.source_generation,
        reference,
        None,
    )
}

#[derive(Clone, Copy)]
struct ProjectedRail {
    size: (f64, f64),
    anchor: Option<(f64, f64)>,
    dock_clearance: f64,
    project: ProjectLayoutParts,
    plane: LayoutStagePlane,
}

fn use_projected_rail(
    input: &LayoutCanvasInputs<'_>,
    bridge: Option<&Stage3dBridge>,
) -> Option<ProjectedRail> {
    // Watch live camera changes only while a projected selection can appear.
    let size = bridge.and_then(|bridge| {
        if input.selection.layout_transform_target.is_none()
            && input.selection.part_rail_selection.is_none()
        {
            return None;
        }
        let _ = (bridge.camera_revision)();
        bridge.canvas_css_size.call(()).filter(|&(width, height)| {
            width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
        })
    });
    let live_projection = use_hook(|| {
        Rc::new(RefCell::new((
            None::<(ProjectStagePoints, PartTop)>,
            None::<(f64, f64)>,
        )))
    });
    *live_projection.borrow_mut() = (
        bridge.map(|bridge| (bridge.project_points.clone(), bridge.part_top_z.clone())),
        size,
    );
    let project = use_callback(move |parts: Vec<(String, Vec2)>| {
        let borrowed = live_projection.borrow();
        if let (Some((project, height)), Some(size)) = (&borrowed.0, borrowed.1) {
            project_layout_parts(parts, height.as_ref(), project.as_ref(), size)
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
    let dock_clearance = use_stage_dock_clearance(bridge.is_some());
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
            (part.id.clone(), at)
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
        plane,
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

fn use_stage_dock_clearance(attached: bool) -> Signal<f64> {
    use boardstudio_web_ui_shared::dom;

    const MIN_CLEARANCE: f64 = 64.0;
    let clearance = use_signal(|| MIN_CLEARANCE);
    // Observe both the 3D stage and the dock: either resizing (viewport, panels,
    // dock lanes) moves the dock's top edge relative to the stage bottom.
    let observer = use_hook(|| Rc::new(RefCell::new(Vec::<dom::ResizeObserver>::new())));
    use_effect(use_reactive((&attached,), move |(attached,)| {
        observer.borrow_mut().clear();
        if !attached {
            return;
        }
        let Some(stage) =
            dom::query("#stage-3d .viewport-3d-canvas-wrap").or_else(|| dom::query("#stage-3d"))
        else {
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum LayoutMorphPhase {
    Settled2D,
    Entering3D {
        id: u64,
        tween: CameraMorphTween,
        first_frame_ready: bool,
    },
    Settled3D,
    Exiting3D {
        id: u64,
        tween: CameraMorphTween,
    },
}

impl LayoutMorphPhase {
    const fn from_assembly_3d(assembly_3d: bool) -> Self {
        if assembly_3d {
            Self::Settled3D
        } else {
            Self::Settled2D
        }
    }

    const fn keeps_3d_mounted(self) -> bool {
        !matches!(self, Self::Settled2D)
    }

    const fn active_tween(self) -> Option<CameraMorphTween> {
        match self {
            Self::Entering3D { tween, .. } | Self::Exiting3D { tween, .. } => Some(tween),
            Self::Settled2D | Self::Settled3D => None,
        }
    }

    /// The phase after morph `settled_id` finishes, or `None` when that morph is
    /// no longer the active one (a newer toggle superseded it).
    const fn settled(self, settled_id: u64) -> Option<Self> {
        match self {
            Self::Entering3D { id, .. } if id == settled_id => Some(Self::Settled3D),
            Self::Exiting3D { id, .. } if id == settled_id => Some(Self::Settled2D),
            _ => None,
        }
    }
}

/// Grace period past a morph's duration before the stage stops waiting for the
/// canvas to report it settled (renderer failure, lost context, unmount).
const MORPH_WATCHDOG_SLACK_MS: f64 = 250.0;

/// Which stage nodes a morph phase mounts. `#stage-2d` (live SVG and status pills)
/// exists only in `Settled2D` — the `run-drag-browser.py` contract — while morphs
/// keep an inert `#stage-2d-morph` backdrop under the `#stage-3d` WebGL host, which
/// stays mounted from `Entering3D` through `Exiting3D`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StageNodes {
    settled_2d: bool,
    morph_backdrop: bool,
    stage_3d: Option<Stage3dPresentation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stage3dPresentation {
    /// Hide only the `<canvas>` until its first morph frame; status and error
    /// chrome inside `#stage-3d` stay visible.
    canvas_hidden: bool,
    /// Fade the whole 3D stage out over the 2D backdrop.
    exiting: bool,
    /// Ignore pointer/wheel input while the canvas is invisible or leaving.
    inert: bool,
}

const fn stage_nodes(phase: LayoutMorphPhase) -> StageNodes {
    let stage_3d = match phase {
        LayoutMorphPhase::Settled2D => None,
        LayoutMorphPhase::Settled3D
        | LayoutMorphPhase::Entering3D {
            first_frame_ready: true,
            ..
        } => Some(Stage3dPresentation {
            canvas_hidden: false,
            exiting: false,
            inert: false,
        }),
        LayoutMorphPhase::Entering3D {
            first_frame_ready: false,
            ..
        } => Some(Stage3dPresentation {
            canvas_hidden: true,
            exiting: false,
            inert: true,
        }),
        LayoutMorphPhase::Exiting3D { .. } => Some(Stage3dPresentation {
            canvas_hidden: false,
            exiting: true,
            inert: true,
        }),
    };
    StageNodes {
        settled_2d: matches!(phase, LayoutMorphPhase::Settled2D),
        morph_backdrop: matches!(
            phase,
            LayoutMorphPhase::Entering3D { .. } | LayoutMorphPhase::Exiting3D { .. }
        ),
        stage_3d,
    }
}

/// Handlers for the `#stage-2d-morph` backdrop: it must never take the live SVG
/// ref (`onmounted`) or pointer/wheel input from the real 2D stage.
fn inert_canvas_handlers() -> CanvasEventHandlers {
    CanvasEventHandlers {
        mount: EventHandler::new(|_| {}),
        start_pan: EventHandler::new(|_| {}),
        move_pointer: EventHandler::new(|_| {}),
        end_pointer: EventHandler::new(|_| {}),
        cancel_pointer: EventHandler::new(|_| {}),
        lost_capture: EventHandler::new(|_| {}),
        keyboard: EventHandler::new(|_| {}),
        key_up: EventHandler::new(|_| {}),
        wheel: EventHandler::new(|_| {}),
    }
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
            && let Some(preview) = runtime.layout_preview()
            && let Some(accepted) = model.accepted.as_ref()
            && let Some(module_id) = preview.module_for_current_pick(
                accepted,
                &preview.owner.scope,
                preview.owner.source_generation,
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
                        scope: preview.owner.scope.clone(),
                        context: TreeContext::MountedModule {
                            board_id: preview.owner.scope.board_id.clone(),
                            module_id,
                        },
                        mode: SelectionMode::Replace,
                    },
                );
            }
            return;
        }
        let resolved_from_ref = raw_ref
            .as_deref()
            .and_then(|reference| layout_part_for_pick(&runtime, &model, reference));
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
            && let Some(half) = split_focus::context_half(
                &boardstudio_application::resolved_document(&accepted.document),
                &hit,
            )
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
    use_hook(prewarm_renderer_module);
    // Same-board previews stay warm across 2D <-> 3D toggles; board/project
    // switches and leaving Layout retire them.
    use_layout_preview_retention(input.store.runtime());
    let layout_assembly_3d = input.layout_state.assembly_3d();
    let focused_keycaps_finding: Option<FocusedFinding> =
        try_use_context::<FindingNavigator>().and_then(|nav| nav.current_focused_finding());
    let on_mounted_module_pick =
        try_use_context::<WorkbenchActions>().map(|actions| actions.select_module);
    let assembly_3d = layout_assembly_3d();
    let mut morph_phase = use_signal(|| LayoutMorphPhase::from_assembly_3d(assembly_3d));
    let next_morph_id = use_hook(|| Rc::new(std::cell::Cell::new(0_u64)));
    let prev_assembly_3d = use_hook(|| Rc::new(std::cell::Cell::new(assembly_3d)));
    let live_bounds = use_hook(|| Rc::new(std::cell::Cell::new(input.camera.bounds)));
    live_bounds.set(input.camera.bounds);
    let inert_handlers = use_hook(inert_canvas_handlers);
    let has_stage_3d = stage_3d.is_some();
    let target_z = stage_3d.map_or(1.6_f32, |b| b.board_plane_z) * 0.5;
    let zoom_surface_size = input.zoom_surface_size;
    let store_camera = input.store.camera;
    use_effect(use_reactive((&assembly_3d,), move |(assembly_3d,)| {
        if prev_assembly_3d.get() == assembly_3d {
            return;
        }
        prev_assembly_3d.set(assembly_3d);
        if !has_stage_3d || boardstudio_web_ui_shared::dom::prefers_reduced_motion() {
            morph_phase.set(LayoutMorphPhase::from_assembly_3d(assembly_3d));
            return;
        }
        let view_rect = camera_view_rect(live_bounds.get(), &store_camera.peek());
        let viewport_css = *zoom_surface_size.peek();
        let top_down = top_down_pose_from_view_rect(
            view_rect,
            viewport_css,
            target_z,
            MORPH_FOV_START_DEGREES,
        );
        let iso = iso_morph_target_from_top_down(top_down, MORPH_FOV_END_DEGREES);
        let id = next_morph_id.get().wrapping_add(1).max(1);
        next_morph_id.set(id);
        if assembly_3d {
            // Re-entering mid-exit: `#stage-3d` is still mounted and visible, so
            // turn back from the renderer's live pose instead of snapping to 2D.
            let reentry = matches!(*morph_phase.peek(), LayoutMorphPhase::Exiting3D { .. });
            morph_phase.set(LayoutMorphPhase::Entering3D {
                id,
                tween: CameraMorphTween {
                    id,
                    from: (!reentry).then_some(top_down),
                    to: iso,
                    duration_ms: ENTRY_MORPH_DURATION_MS,
                },
                first_frame_ready: reentry,
            });
        } else {
            morph_phase.set(LayoutMorphPhase::Exiting3D {
                id,
                tween: CameraMorphTween {
                    id,
                    from: None,
                    to: top_down,
                    duration_ms: EXIT_MORPH_DURATION_MS,
                },
            });
        }
    }));

    let on_first_frame = use_callback(move |frame_id: u64| {
        let current = *morph_phase.peek();
        if let LayoutMorphPhase::Entering3D {
            id,
            tween,
            first_frame_ready: false,
        } = current
            && id == frame_id
        {
            morph_phase.set(LayoutMorphPhase::Entering3D {
                id,
                tween,
                first_frame_ready: true,
            });
        }
    });
    let on_morph_settled = use_callback(move |settled_id: u64| {
        let next = morph_phase.peek().settled(settled_id);
        if let Some(next) = next {
            morph_phase.set(next);
        }
    });
    let phase = morph_phase();
    // Watchdog: a canvas that never reports (mount failure, lost context,
    // unmounted mid-morph) must not park the stage in `Entering3D`/`Exiting3D`.
    // Re-armed per morph; a newer phase cancels it, and unmount drops the task.
    let watchdog = use_hook(|| Rc::new(RefCell::new(None::<dioxus::core::Task>)));
    use_effect(use_reactive((&phase.active_tween(),), move |(tween,)| {
        if let Some(task) = watchdog.borrow_mut().take() {
            task.cancel();
        }
        let Some(tween) = tween else {
            return;
        };
        let delay_ms = (tween.duration_ms.max(0.0) + MORPH_WATCHDOG_SLACK_MS) as u32;
        *watchdog.borrow_mut() = Some(spawn(async move {
            boardstudio_web_runtime::platform::sleep(delay_ms).await;
            let next = morph_phase.peek().settled(tween.id);
            if let Some(next) = next {
                morph_phase.set(next);
            }
        }));
    }));

    let keep_3d = assembly_3d || phase.keeps_3d_mounted();
    let bridge = stage_3d.filter(|_| keep_3d);
    let stage = use_projected_rail(&input, stage_3d.filter(|_| assembly_3d));
    let rails = use_layout_rails(&input, stage);
    let assembly = use_layout_assembly(
        &input,
        bridge,
        focused_keycaps_finding.clone(),
        on_mounted_module_pick,
        stage.is_some().then_some(rails.clone()),
        LayoutMorphProps {
            tween: phase.active_tween(),
            on_settled: Some(on_morph_settled),
            on_first_frame: Some(on_first_frame),
        },
    );

    // Render a single unified RSX structure across all morph phases so Dioxus
    // keeps `#stage-3d` (and its WebGL2 host) mounted on the same VNode slot
    // across `Entering3D -> Settled3D -> Exiting3D` without teardown/recreation.
    let nodes = stage_nodes(phase);
    rsx! {
        div { class: "relative flex min-h-0 min-w-0 flex-1 flex-col",
            if nodes.settled_2d {
                div {
                    id: "stage-2d",
                    class: "stage-layer stage-layer-2d",
                    "data-stage-mode": "2d",
                    {render_layout_svg(&input, focused_keycaps_finding.clone(), rails.clone(), input.handlers)}
                    {status_pills()}
                }
            }
            if nodes.morph_backdrop {
                div {
                    id: "stage-2d-morph",
                    class: "stage-layer stage-layer-2d pointer-events-none",
                    style: "position:absolute;inset:0;z-index:0",
                    "aria-hidden": "true",
                    "inert": "true",
                    {render_layout_svg(&input, focused_keycaps_finding, rsx! {}, &inert_handlers)}
                }
            }
            if let Some(presentation) = nodes.stage_3d {
                div {
                    id: "stage-3d",
                    class: "stage-layer stage-layer-3d",
                    "data-stage-mode": "3d",
                    "data-morph-canvas": presentation.canvas_hidden.then_some("hidden"),
                    "data-morph-exit": presentation.exiting.then_some("true"),
                    style: if presentation.inert {
                        "position:relative;z-index:1;pointer-events:none"
                    } else {
                        "position:relative;z-index:1"
                    },
                    {assembly}
                }
            }
        }
    }
}

fn render_layout_svg(
    input: &LayoutCanvasInputs<'_>,
    focused_keycaps_finding: Option<FocusedFinding>,
    transform_ovs: Element,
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
    let anchor = selection_geometry_anchor(
        input.visible,
        &camera.canvas_source.scene,
        &input.model.selected_part_ids,
        input.svg.borrow().is_some(),
        input.zoom_surface_size,
        camera,
    );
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
    let sel_anchor = selection_anchor(
        &runtime,
        input.store.workspace,
        input.owner,
        input.scope,
        input.svg,
        camera,
        &bundle.matrix_transform_inspector,
        input.selection,
        anchor,
        input.transform_actions,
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
                {sel_anchor}
                {transform_ovs}
                {place_preview}
                {markers_draft}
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
            camera_view_rect(world_bounds, &camera)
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

#[allow(clippy::too_many_arguments)]
fn selection_anchor(
    runtime: &Rc<crate::runtime::Runtime>,
    workspace: Signal<Workspace>,
    owner: &LayoutOwnerIdentity,
    scope: &Scope,
    svg: &SvgRef,
    camera: &SceneBounds,
    matrix_transform_inspector: &MatrixTransformController,
    selection: &CanvasSelectionState,
    selection_geometry_anchor: Option<(f64, f64, f64)>,
    tools: &LayoutTransformActions,
) -> Element {
    let selected_tree_context = &selection.selected_tree_context;
    let (view_x, view_y, width, height) =
        (camera.view_x, camera.view_y, camera.width, camera.height);
    rsx! {
        if let Some((x, y, scale)) = selection_geometry_anchor
            && matrix_transform_inspector.is_active()
        {
            g {
                foreignObject {
                    class: "overflow-visible",
                    transform: "translate({x - 60.0 * scale} {y - 66.0 * scale}) scale({scale} {-scale})",
                    width: "120",
                    height: "44",
                    objects::SelectionDeleteControl { controller: matrix_transform_inspector.clone() }
                }
                if !matches!(
                    selected_tree_context.as_ref().map(|selected| &selected.context),
                    Some(TreeContext::Column { .. } | TreeContext::Row { .. })
                ) {
                    {
                        let runtime = runtime.clone();
                        let svg = svg.clone();
                        let owner = owner.clone();
                        let arbiter = consume_context::<LayoutInteraction>();
                        let scope = scope.clone();
                        let on_show_properties = tools.on_show_properties;
                        rsx! {
                            g {
                                class: "cursor-grab touch-none fill-card stroke-current text-primary outline-none [pointer-events:all] [stroke-width:0.4] active:cursor-grabbing focus-visible:stroke-foreground [&_path]:fill-none",
                                transform: "translate({x} {y - 18.0 * scale}) scale({scale * 3.0})",
                                role: "button",
                                tabindex: "0",
                                "aria-label": "Move selection",
                                "aria-description": "Drag to move. Press Enter to edit the exact position.",
                                onkeydown: move |event: KeyboardEvent| {
                                    if event.key() == Key::Enter || event.key() == Key::Character(" ".into()) {
                                        event.prevent_default();
                                        event.stop_propagation();
                                        on_show_properties.call(());
                                    }
                                },
                                onpointerdown: move |event: PointerEvent| {
                                    let pointer = PointerSample::from_event(&event);
                                    if pointer.button() != 0
                                        || arbiter.current().is_some()
                                        || !layout_owner_is_current(&runtime, workspace, &owner)
                                        || runtime.model().gesture.is_some()
                                    {
                                        return;
                                    }
                                    event.prevent_default();
                                    event.stop_propagation();
                                    let borrowed = svg.borrow();
                                    let element = borrowed.as_ref().map(|surface| {
                                        boardstudio_web_ui_shared::dom::Element::from(surface.clone())
                                    });
                                    if let Some(origin) = coordinates(
                                        element.as_ref(),
                                        pointer.client_x(),
                                        pointer.client_y(),
                                        view_x,
                                        view_y,
                                        width,
                                        height,
                                    ) {
                                        capture_selected_part_drag(arbiter, &pointer, &scope, origin, &runtime, &svg);
                                    }
                                },
                                circle { r: "5" }
                                path { d: "M0 -3.2v6.4M-3.2 0h6.4M-1.4 -1.8 0 -3.2l1.4 1.4M-1.4 1.8 0 3.2l1.4 -1.4M-1.8 -1.4-3.2 0l1.4 1.4M1.8 -1.4 3.2 0l-1.4 1.4" }
                                title { "Move selection" }
                            }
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
        .then_some((pick_owner, tools.len()));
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
                    stage_size: stage.map(|stage| stage.size),
                    stage_anchor: stage.and_then(|stage| stage.anchor),
                    dock_clearance: stage.map_or(0.0, |stage| stage.dock_clearance),
                    stage_plane: stage.map(|stage| stage.plane),
                    anchor_button,
                }
            }
        }
    };
    if let Some((pick_owner, slots)) = pick {
        let svg_rail = stage.is_none().then(|| rail(None));
        let projected_rail = stage.map(|_| rail.into());
        rsx! {
            {svg_rail}
            objects::LayoutAnchorPickOverlay {
                runtime,
                surface,
                pick_owner,
                rail_slots: slots,
                surface_size, view_x, view_y, width, height,
                project: stage.map(|stage| stage.project),
                projected_rail,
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

fn selection_geometry_anchor(
    visible: &[&Part],
    scene: &SceneDelta,
    selected_ids: &[String],
    svg_mounted: bool,
    zoom_surface_size: Signal<(f64, f64)>,
    camera: &SceneBounds,
) -> Option<(f64, f64, f64)> {
    let points: Vec<_> = visible
        .iter()
        .filter(|part| selected_ids.contains(&part.id))
        .map(|part| {
            scene
                .transforms
                .iter()
                .find(|t| t.id == part.id)
                .map_or(part.pose.at, |t| t.pose.at)
        })
        .collect();
    if points.is_empty() {
        return None;
    }
    let (width, height, view_x) = (camera.width, camera.height, camera.view_x);
    let scale = if svg_mounted {
        let (surface_width, surface_height) = zoom_surface_size();
        (width / surface_width.max(1.0)).max(height / surface_height.max(1.0))
    } else {
        1.0
    };
    let x = (points.iter().map(|p| p.x).sum::<f64>() / points.len() as f64).clamp(
        view_x + 60.0 * scale,
        (view_x + width - 60.0 * scale).max(view_x + 60.0 * scale),
    );
    let y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min) - 12.0 - 6.0 * scale;
    Some((x, y, scale))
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

    #[test]
    fn stage_nodes_mount_live_2d_only_when_settled_and_never_hide_3d_chrome() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let tween = CameraMorphTween {
            id: 3,
            from: Some(top),
            to: iso_morph_target_from_top_down(top, 34.0),
            duration_ms: 360.0,
        };
        let shown = Stage3dPresentation {
            canvas_hidden: false,
            exiting: false,
            inert: false,
        };
        for (phase, settled_2d, morph_backdrop, stage_3d) in [
            (LayoutMorphPhase::Settled2D, true, false, None),
            (
                LayoutMorphPhase::Entering3D {
                    id: 3,
                    tween,
                    first_frame_ready: false,
                },
                false,
                true,
                Some(Stage3dPresentation {
                    canvas_hidden: true,
                    inert: true,
                    ..shown
                }),
            ),
            (
                LayoutMorphPhase::Entering3D {
                    id: 3,
                    tween,
                    first_frame_ready: true,
                },
                false,
                true,
                Some(shown),
            ),
            (LayoutMorphPhase::Settled3D, false, false, Some(shown)),
            (
                LayoutMorphPhase::Exiting3D { id: 3, tween },
                false,
                true,
                Some(Stage3dPresentation {
                    exiting: true,
                    inert: true,
                    ..shown
                }),
            ),
        ] {
            assert_eq!(
                stage_nodes(phase),
                StageNodes {
                    settled_2d,
                    morph_backdrop,
                    stage_3d,
                },
                "{phase:?}"
            );
        }
    }

    #[test]
    fn only_the_active_morph_settles_the_stage() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let tween = CameraMorphTween {
            id: 7,
            from: None,
            to: top,
            duration_ms: 320.0,
        };
        let entering = LayoutMorphPhase::Entering3D {
            id: 7,
            tween,
            first_frame_ready: false,
        };
        let exiting = LayoutMorphPhase::Exiting3D { id: 7, tween };
        assert_eq!(entering.settled(7), Some(LayoutMorphPhase::Settled3D));
        assert_eq!(exiting.settled(7), Some(LayoutMorphPhase::Settled2D));
        // A superseded morph (or the watchdog firing after a newer toggle) is ignored.
        assert_eq!(entering.settled(6), None);
        assert_eq!(exiting.settled(8), None);
        assert_eq!(LayoutMorphPhase::Settled3D.settled(7), None);
        assert_eq!(LayoutMorphPhase::Settled2D.settled(7), None);
    }

    #[test]
    fn morph_phase_keeps_3d_mounted_during_entry_and_exit_only() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let iso = iso_morph_target_from_top_down(top, 34.0);
        let enter_tween = CameraMorphTween {
            id: 1,
            from: Some(top),
            to: iso,
            duration_ms: 360.0,
        };
        let exit_tween = CameraMorphTween {
            id: 2,
            from: None,
            to: top,
            duration_ms: 320.0,
        };

        assert!(!LayoutMorphPhase::Settled2D.keeps_3d_mounted());
        assert!(LayoutMorphPhase::Settled2D.active_tween().is_none());
        assert!(LayoutMorphPhase::Settled3D.keeps_3d_mounted());
        assert!(LayoutMorphPhase::Settled3D.active_tween().is_none());

        let entering = LayoutMorphPhase::Entering3D {
            id: 1,
            tween: enter_tween,
            first_frame_ready: false,
        };
        assert!(entering.keeps_3d_mounted());
        assert_eq!(entering.active_tween(), Some(enter_tween));

        let exiting = LayoutMorphPhase::Exiting3D {
            id: 2,
            tween: exit_tween,
        };
        assert!(exiting.keeps_3d_mounted());
        assert_eq!(exiting.active_tween(), Some(exit_tween));
    }
}
