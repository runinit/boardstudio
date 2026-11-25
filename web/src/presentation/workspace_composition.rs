//! Private routing for the six independently owned workspace surfaces.
use super::editor::camera::{self, camera_commands};
use super::*;
use boardstudio_web_ui_model::{AppStore, finding_navigation};

#[derive(Clone)]
pub(super) struct SharedObjectsInput {
    pub(super) selected_context: Signal<Option<objects::ScopedTreeContext>>,
    pub(super) on_select: EventHandler<objects::TreeSelectRequest>,
    pub(super) on_navigate: EventHandler<(Scope, String, Option<String>)>,
    pub(super) on_nudge: EventHandler<objects::TreeNudgeRequest>,
    pub(super) board_setup: objects::BoardSetupMount,
}

#[derive(Clone)]
pub(super) struct CanvasEventHandlers {
    pub(super) mount: EventHandler<MountedEvent>,
    pub(super) start_pan: EventHandler<PointerEvent>,
    pub(super) move_pointer: EventHandler<PointerEvent>,
    pub(super) end_pointer: EventHandler<PointerEvent>,
    pub(super) cancel_pointer: EventHandler<PointerEvent>,
    pub(super) lost_capture: EventHandler<PointerEvent>,
    pub(super) keyboard: EventHandler<KeyboardEvent>,
    pub(super) key_up: EventHandler<KeyboardEvent>,
    pub(super) wheel: EventHandler<WheelEvent>,
}

// The editor owns the session resources that survive workspace changes.
// The active workspace supplies its surfaces under the existing dock and canvas shells.
#[derive(Clone)]
pub(super) struct WorkspaceInteraction {
    pub tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    pub objects_settings: Signal<PanelSettings>,
    pub inspector_settings: Signal<PanelSettings>,
}

/// Snapshot & model view derived directly from `AppStore` by each workspace.
pub(super) struct SessionView {
    pub scope: Scope,
    pub snapshot: AcceptedSnapshot,
    pub document: std::sync::Arc<boardstudio_core::model::ProjectDoc>,
    pub scene: std::sync::Arc<boardstudio_core::model::SceneDelta>,
    pub model: Rc<ReadModel>,
    pub owner: LayoutOwnerIdentity,
    pub visible_positions: Option<(f64, f64, f64, f64)>,
}

/// `Rc`-shared `SessionView` prop for the workspace shell bodies. Pointer
/// equality (like `CaseRoute`/`PartsRoute`) keeps every parent re-render
/// flowing into the body, matching the pre-split single component.
#[derive(Clone)]
pub(super) struct SessionViewHandle(pub(super) Rc<SessionView>);

impl SessionViewHandle {
    pub(super) fn new(view: SessionView) -> Self {
        Self(Rc::new(view))
    }
}

impl PartialEq for SessionViewHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub(super) fn session_view(store: AppStore) -> Option<SessionView> {
    let scope = store.scope.read().clone()?;
    let snapshot = store.accepted_snapshot()?;
    let runtime = store.runtime();
    let model = Rc::new(runtime.model());
    let document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone())
        .unwrap_or_else(|| snapshot.document.clone());
    let scene = model
        .display_preview
        .clone()
        .unwrap_or_else(|| snapshot.scene.clone());
    let workspace = (store.workspace)();
    let owner = LayoutOwnerIdentity {
        scope: Some(scope.clone()),
        token: Some(snapshot.token),
        revision: Some(snapshot.document.revision),
        workspace,
    };
    let visible = board_visible_parts(&document, &model.active_board_id);
    let visible_positions = super::workbench::editor_session::camera::visible_positions(&visible);
    Some(SessionView {
        scope,
        snapshot,
        document,
        scene,
        model,
        owner,
        visible_positions,
    })
}

/// Session-lifetime mounts shared across workspaces and published dock surfaces.
#[derive(Clone)]
pub(super) struct SessionMounts {
    pub svg: Rc<RefCell<Option<SvgElement>>>,
    pub surface_size: Signal<(f64, f64)>,
    pub handlers: CanvasEventHandlers,
    pub camera: camera::SceneBounds,
    pub board_setup: objects::BoardSetupMount,
    pub matrix_setup: objects::MatrixSetupMount,
    pub part_placement: part_placement::PartPlacementSession,
    pub matrix_placement: objects::MatrixPlacementSession,
    pub mirrored_pair: objects::MirroredPairSession,
    pub matrix_inspector: objects::MatrixInspectorMount,
    pub matrix_transform_inspector: objects::MatrixTransformInspectorMount,
    pub outline_inspector: Option<outline::OutlineInspectorProjection>,
    pub layout_target: Signal<Option<String>>,
    pub status: StatusFooter,
}

impl SessionMounts {
    pub(super) fn placement_error(&self) -> Option<String> {
        self.matrix_placement
            .error
            .clone()
            .or_else(|| self.part_placement.error.clone())
    }
}

#[derive(Clone)]
pub(super) struct SessionMountsHandle(Rc<SessionMounts>);

impl SessionMountsHandle {
    pub(super) fn new(mounts: SessionMounts) -> Self {
        Self(Rc::new(mounts))
    }
}

impl PartialEq for SessionMountsHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub(super) fn use_session_mounts() -> Rc<SessionMounts> {
    use_context::<ReadSignal<SessionMountsHandle>>()
        .read()
        .0
        .clone()
}

/// Provides session-lifetime mounts above both `RoutedWorkspace` and
/// `DockLayout`/`WorkspaceOutlet` so published surfaces inherit them directly.
#[component]
pub(super) fn SessionScope(mounts: ReadSignal<SessionMountsHandle>, children: Element) -> Element {
    use_context_provider(|| mounts);
    rsx! { {children} }
}

/// Clear the tree selection and submit the empty part selection. Shared by the
/// workspace surfaces that reset selection without choosing a new target.
pub(super) fn clear_selection(runtime: &Rc<Runtime>, adapter: &SelectionAdapter) {
    let mut selected_context = adapter.selected_context;
    selected_context.set(None);
    let mut anchor_scope = adapter.anchor_scope;
    anchor_scope.set(None);
    let _ = runtime.select_parts(
        Vec::new(),
        Vec::new(),
        boardstudio_application::SelectionMode::Replace,
    );
}

/// The live tree selection for a workspace scope, dropping contexts the
/// accepted revision no longer resolves.
pub(super) fn current_tree_context(
    adapter: &SelectionAdapter,
    model: &ReadModel,
    scope: &Scope,
) -> Option<objects::ScopedTreeContext> {
    adapter.selected_context.read().clone().filter(|selected| {
        selected.scope == *scope
            && selection::context_is_current(model, &selected.scope, &selected.context)
    })
}

/// Whether a tree context resolves to exactly the selected part: the gate
/// behind the single-component Position inspector on every 2D surface.
pub(super) fn selection_is_single_component(
    model: &ReadModel,
    context: &objects::TreeContext,
) -> bool {
    selection::resolve_context(model, context)
        .is_some_and(|ids| ids.len() == 1 && model.selected_part_ids.as_slice() == ids.as_slice())
        && matches!(context, objects::TreeContext::Component { .. })
}

/// The document parts on the active board for canvas bounds and anchor math.
pub(super) fn board_visible_parts<'a>(
    document: &'a boardstudio_core::model::ProjectDoc,
    active_board_id: &str,
) -> Vec<&'a boardstudio_core::model::Part> {
    let board_part_ids: std::collections::HashSet<&str> = document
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

#[derive(Clone)]
pub(super) struct CaseRoute(pub Rc<case_workspace::CaseRouteInput>);

impl PartialEq for CaseRoute {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone)]
pub(super) struct PartsRoute(pub Rc<parts_workspace::PartsRouteInput>);

impl PartialEq for PartsRoute {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[component]
pub(super) fn RoutedWorkspace(
    workspace: Workspace,
    case: Option<CaseRoute>,
    parts: Option<PartsRoute>,
) -> Element {
    match workspace {
        Workspace::Case => {
            if let Some(route) = case {
                rsx! { case_workspace::CaseWorkspace { route } }
            } else {
                rsx! {}
            }
        }
        Workspace::Parts => {
            if let Some(route) = parts {
                rsx! { parts_workspace::PartsWorkspace { route } }
            } else {
                rsx! {}
            }
        }
        Workspace::Layout => rsx! { layout_workspace::LayoutWorkspace {} },
        Workspace::Pcb => rsx! { pcb_workspace::PcbWorkspace {} },
        Workspace::Keymap => rsx! { keymap_workspace::KeymapWorkspace {} },
        Workspace::Keycaps => rsx! { keycaps_workspace::KeycapsWorkspace {} },
        Workspace::Export => rsx! {},
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct WorkspaceSurfaces {
    pub objects: Element,
    pub inspector: Element,
    pub toolbar: Element,
    pub canvas: Element,
    pub status: Element,
    pub layers: Element,
}

#[derive(Clone, Copy)]
pub(super) struct WorkspaceOutputs {
    pub objects: Signal<Option<(Workspace, Element)>>,
    pub inspector: Signal<Option<(Workspace, Element)>>,
    pub toolbar: Signal<Option<(Workspace, Element)>>,
    pub canvas: Signal<Option<(Workspace, Element)>>,
    pub status: Signal<Option<(Workspace, Element)>>,
    pub layers: Signal<Option<(Workspace, Element)>>,
}

pub(super) fn use_workspace_outputs() -> WorkspaceOutputs {
    WorkspaceOutputs {
        objects: use_signal(|| None),
        inspector: use_signal(|| None),
        toolbar: use_signal(|| None),
        canvas: use_signal(|| None),
        status: use_signal(|| None),
        layers: use_signal(|| None),
    }
}

/// Publish the active workspace's surfaces after render so signal writes never
/// happen mid-render. Because `Element` (`VNode`) compares by `Rc::ptr_eq`,
/// any re-render of the workspace replaces all six surface elements together.
pub(super) fn use_publish_surfaces(workspace: Workspace, surfaces: WorkspaceSurfaces) {
    let outputs = use_context::<WorkspaceOutputs>();
    use_effect(use_reactive(
        (&workspace, &surfaces),
        move |(workspace, surfaces)| {
            for (mut signal, element) in [
                (outputs.objects, surfaces.objects),
                (outputs.inspector, surfaces.inspector),
                (outputs.toolbar, surfaces.toolbar),
                (outputs.canvas, surfaces.canvas),
                (outputs.status, surfaces.status),
                (outputs.layers, surfaces.layers),
            ] {
                let next = Some((workspace, element));
                if *signal.peek() != next {
                    signal.set(next);
                }
            }
        },
    ));
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Surface {
    Objects,
    Inspector,
    Toolbar,
    Canvas,
    Status,
    Layers,
}

#[component]
pub(super) fn WorkspaceOutlet(workspace: Workspace, surface: Surface) -> Element {
    let outputs = use_context::<WorkspaceOutputs>();
    let signal = match surface {
        Surface::Objects => outputs.objects,
        Surface::Inspector => outputs.inspector,
        Surface::Toolbar => outputs.toolbar,
        Surface::Canvas => outputs.canvas,
        Surface::Status => outputs.status,
        Surface::Layers => outputs.layers,
    };
    let published = signal.read();
    match published
        .as_ref()
        .filter(|(active, _)| *active == workspace)
    {
        Some((_, element)) => element.clone(),
        None => rsx! {},
    }
}

pub(super) fn use_toolbar_selection_availability(
    tree_cell_anchor: Rc<RefCell<Option<OwnedTreeCellAnchor>>>,
    layout_owner: LayoutOwnerIdentity,
    accepted_canvas_source: layout_canvas::SceneSource,
    snapshot: &AcceptedSnapshot,
    model: &ReadModel,
    selected_tree_context: Option<objects::ScopedTreeContext>,
    active_workspace: Option<Workspace>,
) -> (bool, bool) {
    let retained_toolbar_cell = tree_cell_anchor_for_owner(&tree_cell_anchor, &layout_owner);
    use_memo(use_reactive(
        (
            &accepted_canvas_source,
            &snapshot.token,
            &snapshot.session_epoch,
            &model.active_instance_id,
            &selected_tree_context,
            &retained_toolbar_cell,
            &active_workspace,
        ),
        |(source, token, session_epoch, active_instance_id, selected, retained, workspace)| {
            if !matches!(workspace, Some(Workspace::Layout | Workspace::Pcb)) {
                return (false, false);
            }
            let model = ReadModel {
                accepted: Some(AcceptedSnapshot {
                    token,
                    session_epoch,
                    document: source.document,
                    scene: source.scene,
                }),
                active_board_id: source.board_id,
                active_instance_id,
                ..ReadModel::default()
            };
            let supports = |kind| {
                selected.as_ref().is_some_and(|selected| {
                    objects::context_for_selection_kind(
                        &model,
                        &selected.context,
                        kind,
                        retained.as_ref(),
                    )
                    .is_some()
                })
            };
            (
                supports(objects::LayoutSelectionKind::Column),
                supports(objects::LayoutSelectionKind::Row),
            )
        },
    ))()
}

/// Shared design-canvas key selection for the Keymap and Keycaps surfaces:
/// both admit a click only while their workspace, scope and generation own
/// the live selection, clear on an empty id, and open the Inspector for a
/// key that still exists after the selection lands. `is_current` carries
/// each workspace's extra currency guard and `key_exists` its projection.
pub(super) fn design_key_select_handler(
    store: AppStore,
    adapter: SelectionAdapter,
    scope: Scope,
    expected_workspace: Workspace,
    require_snapshot_before_clear: bool,
    is_current: impl Fn(&ReadModel, &Scope) -> bool + Clone + 'static,
    key_exists: impl Fn(&ReadModel, &Scope, &str) -> bool + Clone + 'static,
) -> EventHandler<String> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let CompactPanelState {
        objects_open,
        inspector_open: inspect_open,
    } = store.panels;
    use_callback(move |key_id: String| {
        let (mut objects_open, mut inspect_open) = (objects_open, inspect_open);
        if workspace() != expected_workspace || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let model = runtime.model();
        if !is_current(&model, &scope) {
            return;
        }
        if key_id.is_empty() {
            if !require_snapshot_before_clear || model.accepted.is_some() {
                clear_selection(&runtime, &adapter);
            }
            return;
        }
        if !key_exists(&model, &scope, &key_id) {
            return;
        }
        let Some(context) = objects::context_for_part(&model, &key_id) else {
            return;
        };
        if !selection::context_is_current(&model, &scope, &context) {
            return;
        }
        let Some(selected_ids) = selection::submit_canvas_selection(
            &runtime,
            &adapter,
            &scope,
            context.clone(),
            boardstudio_application::SelectionMode::Replace,
            Vec::new(),
        ) else {
            return;
        };
        if selected_ids.is_empty() || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let current = runtime.model();
        if !is_current(&current, &scope)
            || !selection::context_is_current(&current, &scope, &context)
            || !key_exists(&current, &scope, &key_id)
        {
            return;
        }
        objects_open.set(false);
        inspect_open.set(true);
    })
}

pub(super) fn toggle_footprints(layers: LayerVisibility) -> EventHandler<()> {
    let mut footprints = layers.footprints;
    use_callback(move |()| footprints.set(!footprints()))
}

pub(super) fn design_toolbar(
    view: &SessionView,
    layout_state: layout_workspace::LayoutWorkspaceState,
    store: AppStore,
    detail: &str,
    contextual_tools: Element,
) -> Element {
    let assembly = layout_state.assembly_3d();
    let layers = store.layers;
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        view.owner.clone(),
        layout_state,
    );
    let on_toggle_footprints = toggle_footprints(layers);
    rsx! {
        boardstudio_web_ui_shared::design_view_toolbar::DesignViewToolbar {
            contextual_tools: Some(contextual_tools),
            workspace: view.owner.workspace,
            detail: detail.to_owned(),
            assembly_3d: assembly(),
            footprints_visible: (layers.footprints)() && !(layers.hidden)().contains("Footprints"),
            on_view_mode,
            on_toggle_footprints,
        }
    }
}

pub(super) fn use_design_canvas(
    view: &SessionView,
    mounts: &SessionMounts,
    store: AppStore,
    model: &ReadModel,
    workspace_bounds: Option<(f64, f64, f64, f64)>,
    selection_bounds: Option<(f64, f64, f64, f64)>,
) -> (String, CanvasEventHandlers, Element) {
    let workspace = view.owner.workspace;
    let layout_state = use_context::<layout_workspace::LayoutWorkspaceState>();
    let assembly = layout_state.assembly_3d();
    let bounds = camera::use_scene_bounds(camera::SceneBoundsInput {
        enabled: true,
        model,
        snapshot: &view.snapshot,
        document: view.document.clone(),
        scene: view.scene.clone(),
        render_scope: view.scope.clone(),
        active_workspace: workspace,
        workspace_bounds,
        visible_positions: view.visible_positions,
        layout_assembly_3d: assembly,
        svg: mounts.svg.clone(),
        zoom_surface_size: mounts.surface_size,
    });
    let footer = camera::footer_bounds(camera::FooterBoundsInput {
        min_x: bounds.min_x,
        max_x: bounds.max_x,
        min_y: bounds.min_y,
        max_y: bounds.max_y,
        workspace_rect_bounds: bounds.workspace_rect_bounds,
        displayed_layout_bounds: bounds.displayed_layout_bounds,
        active_workspace: workspace,
        selection_bounds,
        document: view.document.clone(),
        scene: view.scene.clone(),
        board_id: view.scope.board_id.clone(),
        model,
    });
    let actions = camera::camera_actions(camera::CameraActionsInput {
        store,
        layout_owner: &view.owner,
        render_scope: &view.scope,
        snapshot: &view.snapshot,
        svg: &mounts.svg,
        footer: &footer,
        bounds: &bounds,
        selection_ids: &model.selected_part_ids,
    });
    boardstudio_web_ui_shared::ui::command::use_commands(if assembly() {
        Vec::new()
    } else {
        camera_commands(actions).collect()
    });
    let status = if assembly() {
        mounts.status.summary(model.camera.zoom)
    } else {
        mounts.status.controls(
            footer.footer_selection_available,
            bounds.zoom_percent,
            model,
            actions,
        )
    };
    let wheel = use_callback(super::editor::canvas_adapter::wheel_handler(
        store.runtime(),
        mounts.svg.clone(),
        view.scope.clone(),
        bounds.canvas_bounds(),
    ));
    let handlers = CanvasEventHandlers {
        wheel,
        ..mounts.handlers.clone()
    };
    (bounds.view_box, handlers, status)
}

pub(super) fn design_canvas(
    layout_state: layout_workspace::LayoutWorkspaceState,
    keycaps_fit: Option<finding_navigation::KeycapsFitState>,
    canvas: Element,
) -> Element {
    if (layout_state.assembly_3d())() {
        rsx! { keycaps_viewer::KeycapsAssemblyViewer { keycaps_fit } }
    } else {
        canvas
    }
}

#[derive(Clone, Copy)]
pub(super) struct StatusFooter {
    pub count: usize,
    pub part_position: Option<Vec2>,
}

impl StatusFooter {
    pub(super) fn controls(
        &self,
        selection_available: bool,
        zoom_percent: f64,
        model: &ReadModel,
        actions: camera::CameraActions,
    ) -> Element {
        rsx! {
            canvas_status_footer::CanvasStatusFooter {
                active_part_position: self.part_position,
                board_available: true,
                selection_available,
                zoom_percent,
                findings_count: Some(self.count),
                on_fit_board: actions.fit_board,
                on_fit_selection: actions.fit_selection,
                on_zoom_out: actions.zoom_out,
                on_zoom_in: actions.zoom_in,
            }
            if let Some(guide) = model.snap_guide.as_ref() {
                span { class: "ml-auto max-w-[min(35vw,340px)] truncate", role: "status", "{guide.label}" }
            }
        }
    }

    pub(super) fn summary(&self, zoom: f64) -> Element {
        rsx! {
            span { "{zoom * 100.0:.0}%" }
            canvas_status_footer::FindingsButton { count: self.count }
        }
    }
}
