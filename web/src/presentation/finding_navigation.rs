use super::workspace_composition::WorkspaceInteraction;
use super::*;
use boardstudio_application::SnapshotToken;
use boardstudio_web_ui_model::ScopedOwner;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::finding_navigation;

pub(crate) fn layout_findings_for_display(
    accepted: &[LayoutFinding],
    preview: Option<&[LayoutFinding]>,
) -> Vec<LayoutFinding> {
    let mut findings = accepted.to_vec();
    findings.extend(
        preview
            .into_iter()
            .flatten()
            .filter(|f| f.id.starts_with("preview:electrical:"))
            .cloned(),
    );
    findings
}

pub(crate) fn layout_finding_context(
    model: &ReadModel,
    target: &finding_navigation::FindingNavigationTarget,
) -> Option<objects::TreeContext> {
    use finding_navigation::FindingNavigationTarget as T;
    match target {
        T::Part { part_id, .. } => objects::component_context_for_finding_part(model, part_id),
        T::Matrix { matrix_id, .. } => Some(objects::TreeContext::Matrix {
            matrix_id: matrix_id.clone(),
        }),
        T::Outline { board_id } | T::Board { board_id } => Some(objects::TreeContext::Outline {
            board_id: board_id.clone(),
        }),
        T::Body { .. } | T::MechanicalLayer { .. } => None,
    }
}

/// Live mechanical layer ids for the exact case preview: `None` while the CAD scene is stale so navigation
/// re-resolves once the accepted preview lands.
pub(crate) fn current_case_layer_ids(
    runtime: &Runtime,
    scope: &Scope,
    snap: &AcceptedSnapshot,
) -> Option<Rc<[String]>> {
    let scene = runtime.cad_scene()?;
    (scene.exact
        && scene.scope == *scope
        && scene.token == snap.token
        && scene.prepared.revision == snap.document.revision)
        .then(|| {
            Rc::from(
                scene
                    .mechanical
                    .as_ref()
                    .map_or_else(Vec::new, |a| a.stack.iter().map(|l| l.id.clone()).collect()),
            )
        })
}

/// Unified finding-navigation context: layout finding admission, camera fit
/// and focus plus keycaps fit navigation, provided once per session via
/// [`use_finding_navigator`].
#[derive(Clone)]
pub(crate) struct FindingNavigator {
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    rendered_owner: Rc<RefCell<LayoutOwnerIdentity>>,
    layout_findings: boardstudio_web_layout::layout_findings_state::LayoutFindingsState,
    workspace: Signal<Workspace>,
    routing: WorkspaceRoutingSlots,
    objects_open: Signal<bool>,
    inspect_open: Signal<bool>,
    inspector_settings: Signal<PanelSettings>,
    case_selection: shared_viewer::CaseSelection,
    svg: Rc<RefCell<Option<SvgElement>>>,
    alive: Rc<Cell<bool>>,
    focused_finding: Signal<Option<keycaps_finding_marker::FocusedFinding>>,
    fit: Signal<Option<finding_navigation::KeycapsFitState>>,
    pending_layout_fit: Signal<Option<keycaps_navigation::PendingLayoutFit>>,
}

/// Provide the shared [`FindingNavigator`] for the session.
pub(crate) fn use_finding_navigator(
    adapter: SelectionAdapter,
    layout_owner: LayoutOwnerIdentity,
    routing: WorkspaceRoutingSlots,
    case_selection: shared_viewer::CaseSelection,
    svg: Rc<RefCell<Option<SvgElement>>>,
    active_board_id: String,
) -> FindingNavigator {
    let editor = use_context::<boardstudio_web_ui_model::editor::EditorContext>();
    let interaction = use_context::<WorkspaceInteraction>();
    let rendered_owner = use_hook(|| Rc::new(RefCell::new(layout_owner.clone())));
    *rendered_owner.borrow_mut() = layout_owner.clone();
    let layout_findings = use_layout_findings_state(
        editor.runtime(),
        editor.workspace,
        adapter.clone(),
        layout_owner.clone(),
    );
    let focused_finding = use_signal(|| None);
    let pending_layout_fit = use_signal(|| None);
    let fit = use_signal(|| None);
    let alive = keycaps_navigation::use_navigation_lifetime();
    keycaps_finding_marker::use_retire_stale_finding(
        focused_finding,
        layout_owner.workspace,
        layout_owner.scope.clone(),
        layout_owner.token,
        layout_owner.revision,
        active_board_id,
    );
    let navigator = FindingNavigator {
        runtime: editor.runtime(),
        adapter,
        rendered_owner,
        layout_findings,
        workspace: editor.workspace,
        routing,
        objects_open: editor.panels.objects_open,
        inspect_open: editor.panels.inspector_open,
        inspector_settings: interaction.inspector_settings,
        case_selection,
        svg,
        alive,
        focused_finding,
        fit,
        pending_layout_fit,
    };
    use_context_provider(|| navigator.clone());
    navigator.use_effects(editor.version);
    navigator
}

impl FindingNavigator {
    pub(crate) fn rendered_owner(&self) -> LayoutOwnerIdentity {
        self.rendered_owner.borrow().clone()
    }

    pub(crate) fn findings_open(&self) -> bool {
        (self.layout_findings.open)()
    }

    pub(crate) fn return_target(&self) -> Signal<Option<LayoutFindingReturnTarget>> {
        self.layout_findings.return_target
    }
    pub(crate) fn focused_finding(&self) -> Signal<Option<keycaps_finding_marker::FocusedFinding>> {
        self.focused_finding
    }

    pub(crate) fn keycaps_fit(&self) -> Signal<Option<finding_navigation::KeycapsFitState>> {
        self.fit
    }

    fn findings_owner_is_current(&self) -> bool {
        let model = self.runtime.model();
        let owner = self.rendered_owner();
        owner.workspace != Workspace::Export
            && current_layout_owner(self.runtime.as_ref(), self.workspace, &self.adapter) == owner
            && owner
                .scope
                .as_ref()
                .is_some_and(|s| active_board_scope_matches(&model, s))
    }

    /// Live navigation owner for camera-fit and inspector-focus guards,
    /// previously the standalone `current_keycaps_navigation_owner`.
    fn live_navigation_owner(&self) -> finding_navigation::LiveNavigationOwner {
        let (scope, model) = (self.runtime.scope(), self.runtime.model());
        let (token, revision) = model
            .accepted
            .as_ref()
            .map_or((None, None), |s| (Some(s.token), Some(s.document.revision)));
        let destinations = match ((self.workspace)(), scope.as_ref()) {
            (Workspace::Layout, Some(sc)) => self
                .adapter
                .selected_context
                .read()
                .as_ref()
                .filter(|s| &s.scope == sc)
                .map(|s| vec![finding_navigation::Destination::Layout(s.context.clone())])
                .unwrap_or_default(),
            (Workspace::Case, Some(sc)) => {
                let lid = self.case_selection.layer_id(sc);
                let bid = self
                    .case_selection
                    .body
                    .read()
                    .as_ref()
                    .filter(|s| &s.scope == sc)
                    .map(|b| b.body_id.clone());
                finding_navigation::active_case_destination(&lid, bid.as_deref())
                    .into_iter()
                    .collect()
            }
            _ => vec![],
        };
        finding_navigation::LiveNavigationOwner {
            workspace: (self.workspace)(),
            scope,
            generation: (self.adapter.generation)(),
            token,
            revision,
            destinations,
        }
    }

    fn focus_finding(&self, scope: Scope, token: SnapshotToken, revision: u64, finding_id: String) {
        let navigation_id =
            keycaps_finding_marker::next_navigation_id(self.focused_finding.peek().as_ref());
        let mut focused = self.focused_finding;
        focused.set(Some(keycaps_finding_marker::FocusedFinding {
            scope,
            token,
            revision,
            finding_id,
            navigation_id,
        }));
    }

    pub(crate) fn toggle_layout_findings(&self) {
        if !self.findings_owner_is_current() {
            return;
        }
        let mut findings_open = self.layout_findings.open;
        findings_open.set(!findings_open());
        let mut inspect_open = self.inspect_open;
        inspect_open.set(true);
        let mut objects_open = self.objects_open;
        objects_open.set(false);
        pin_inspector_on_desktop(self.inspector_settings);
    }

    pub(crate) fn close_layout_findings(&self) {
        if !self.findings_owner_is_current() {
            return;
        }
        let mut findings_open = self.layout_findings.open;
        findings_open.set(false);
        if let Some(element) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id("m1-layout-findings-trigger"))
            .and_then(|element| element.dyn_into::<HtmlElement>().ok())
        {
            let _ = element.focus();
        }
    }

    pub(crate) fn return_from_layout_finding(&self) {
        let mut return_target = self.layout_findings.return_target;
        let Some(target) = return_target.peek().clone() else {
            return;
        };
        let layout_owner = self.rendered_owner();
        if !self.findings_owner_is_current()
            || !layout_finding_return_is_current(
                &self.runtime.model(),
                &layout_owner,
                self.adapter.selected_context.read().as_ref(),
                &target,
            )
        {
            return_target.set(None);
            return;
        }
        let Some(scope) = layout_owner.scope else {
            return_target.set(None);
            return;
        };
        let mut findings_open = self.layout_findings.open;
        let select_tree = self.routing.select_tree;
        findings_open.set(false);
        select_tree.call(objects::TreeSelectRequest {
            scope,
            context: target.selection.context,
            mode: SelectionMode::Replace,
            outline_action: None,
        });
        return_target.set(None);
        let mut return_focus = self.layout_findings.return_focus;
        return_focus.set(true);
    }

    /// Layout finding request entry: cross-board hops clear `return_target`,
    /// queue `pending` and route to Layout; same-board hops record the return
    /// target and navigate immediately.
    pub(crate) fn request_layout_finding(&self, request: layout_findings::Request) {
        let layout_owner = self.rendered_owner();
        if !self.findings_owner_is_current()
            || !source_matches_layout_owner(&request.source, &layout_owner, false)
        {
            return;
        }
        let model = self.runtime.model();
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        if !finding_navigation::presented_findings(&snapshot.scene.findings, &snapshot.document)
            .iter()
            .any(|finding| finding == &request.finding)
            || finding_navigation::finding_navigation_target(&request.finding, &snapshot.document)
                .as_ref()
                != Some(&request.target)
            || !layout_findings::target_has_live_layout_destination(
                &request.target,
                &snapshot.document,
            )
        {
            return;
        }
        let target_board = finding_navigation::target_board_id(&request.target).to_owned();
        let Some(scope) = layout_owner.scope.as_ref() else {
            return;
        };
        let mut return_target = self.layout_findings.return_target;
        let mut pending = self.layout_findings.pending;
        let mut workspace = self.workspace;
        let navigate = self.routing.navigate;
        if target_board != scope.board_id {
            return_target.set(None);
            pending.set(Some(request));
            workspace.set(Workspace::Layout);
            navigate.call((scope.clone(), target_board, None));
            return;
        }
        if layout_owner.workspace != Workspace::Layout {
            return_target.set(None);
            pending.set(Some(request));
            workspace.set(Workspace::Layout);
            return;
        }
        let selected = self
            .adapter
            .selected_context
            .read()
            .clone()
            .filter(|selected| {
                selected.scope == *scope
                    && selection::context_is_current(&model, scope, &selected.context)
            });
        let Some(destination) = layout_finding_context(&model, &request.target) else {
            return;
        };
        return_target.set(selected.map(|selection| LayoutFindingReturnTarget {
            owner: layout_owner,
            selection,
            destination,
        }));
        self.navigate_layout_finding(request, false);
    }

    /// Resume a pending layout finding (or finish a same-board request):
    /// cross-board hops clear `return_target` and route, cross-workspace hops
    /// switch to Layout, and same-board hops select the tree, fit the 2D
    /// camera when `svg` is mounted, record `focused_finding`, close
    /// findings/objects, open and pin the inspector, and focus the first
    /// inspector control on the next animation frame.
    pub(crate) fn navigate_layout_finding(
        &self,
        req: layout_findings::Request,
        resumed_after_board_navigation: bool,
    ) {
        let layout_owner = self.rendered_owner();
        if !self.findings_owner_is_current()
            || !source_matches_layout_owner(
                &req.source,
                &layout_owner,
                resumed_after_board_navigation,
            )
        {
            return;
        }
        let Some(scope) = layout_owner.scope.as_ref() else {
            return;
        };
        let model = self.runtime.model();
        if !layout_finding_is_live(&model, &req, &scope.board_id) {
            return;
        }
        let Some(snap) = model.accepted.as_ref() else {
            return;
        };
        let Some(tree_ctx) = layout_finding_context(&model, &req.target) else {
            return;
        };
        let select_tree = self.routing.select_tree;
        select_tree.call(objects::TreeSelectRequest {
            scope: scope.clone(),
            context: tree_ctx.clone(),
            mode: SelectionMode::Replace,
            outline_action: None,
        });
        let rm = self.runtime.model();
        let Some(rs) = rm.accepted.as_ref() else {
            return;
        };
        if (self.workspace)() != Workspace::Layout
            || self.runtime.scope().as_ref() != Some(scope)
            || rs.token != req.source.token
            || rs.document.revision != req.source.revision
        {
            return;
        }
        let generation = (self.adapter.generation)();
        let nav_owner = finding_navigation::NavigationOwner {
            workspace: Workspace::Layout,
            scope: scope.clone(),
            generation,
            token: req.source.token,
            revision: req.source.revision,
            destination: finding_navigation::Destination::Layout(tree_ctx),
        };
        if let Some(surface) = self.svg.borrow().as_ref() {
            let r = surface.get_bounding_client_rect();
            let sz = (r.width(), r.height());
            if let (Some(base), Some(tb)) = (
                finding_navigation::layout_camera_basis(
                    &snap.document,
                    &snap.scene,
                    &scope.board_id,
                    sz,
                ),
                finding_navigation::finding_navigation_bounds(
                    &snap.document,
                    &snap.scene,
                    &req.finding.id,
                    &req.target,
                ),
            ) {
                let live = finding_navigation::LiveNavigationOwner {
                    workspace: Workspace::Layout,
                    scope: Some(scope.clone()),
                    generation,
                    token: Some(req.source.token),
                    revision: Some(req.source.revision),
                    destinations: vec![nav_owner.destination.clone()],
                };
                if let Some(cam) = finding_navigation::destination_camera_fit(
                    &nav_owner,
                    &live,
                    base.bounds,
                    tb,
                    sz,
                ) {
                    self.runtime.submit(Event::SetCamera {
                        operation_id: self.runtime.operation(),
                        center: cam.center,
                        zoom: cam.zoom,
                    });
                }
            }
        }
        self.focus_finding(
            scope.clone(),
            req.source.token,
            req.source.revision,
            req.finding.id.clone(),
        );
        let mut findings_open = self.layout_findings.open;
        let mut objects_open = self.objects_open;
        let mut inspect_open = self.inspect_open;
        findings_open.set(false);
        objects_open.set(false);
        inspect_open.set(true);
        pin_inspector_on_desktop(self.inspector_settings);
        let navigator = self.clone();
        focus_first_inspector_control_on_next_frame(self.alive.clone(), nav_owner, move || {
            navigator.live_navigation_owner()
        });
    }

    /// Keycaps finding navigation: admits the accepted request against the
    /// live keycaps owner, preserves `source_basis` from `svg`, clears any
    /// older case layer before `SelectCaseBody`, queues `PendingLayoutFit`
    /// for layout destinations, and reports the finding message.
    pub(crate) fn navigate_keycaps_finding(
        &self,
        scope: Scope,
        generation: u64,
        request: finding_navigation::FindingNavigationRequest,
    ) {
        let model = self.runtime.model();
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        let live_mechanical_layers = current_case_layer_ids(&self.runtime, &scope, snapshot);
        let Some(state) = self.fit.peek().as_ref().cloned() else {
            return;
        };
        let Some(accepted_scope) = self.runtime.scope() else {
            return;
        };
        let accepted = keycaps_navigation::AcceptedNavigationSource {
            scope: accepted_scope,
            session_epoch: snapshot.session_epoch,
            token: snapshot.token,
            revision: snapshot.document.revision,
            active_board_id: model.active_board_id.clone(),
        };
        let owner = ScopedOwner::lineage(scope.clone())
            .with_scope_generation(generation)
            .with_workspace(Workspace::Keycaps);
        let Some(admitted) = keycaps_navigation::admit_accepted_request(
            &request,
            keycaps_navigation::NavigationAdmission {
                current_workspace: (self.workspace)(),
                owner: &owner,
                live_scope: self.runtime.scope().as_ref(),
                live_generation: (self.adapter.generation)(),
                accepted: &accepted,
                fit_state: &state,
                document: &snapshot.document,
                live_mechanical_layers: live_mechanical_layers.as_deref(),
            },
            |target| match target {
                finding_navigation::FindingNavigationTarget::Part { part_id, .. } => {
                    objects::component_context_for_finding_part(&model, part_id)
                }
                _ => None,
            },
        ) else {
            return;
        };
        let focused = keycaps_navigation::focused_finding_for_admitted_route(&request, &admitted);
        let effects = admitted.effects;
        let navigation_owner = admitted.owner;
        let source_basis = if (self.workspace)() == Workspace::Keycaps {
            self.svg.borrow().as_ref().and_then(|surface| {
                let rect = surface.get_bounding_client_rect();
                finding_navigation::layout_camera_basis(
                    &snapshot.document,
                    &snapshot.scene,
                    &request.source.scope.board_id,
                    (rect.width(), rect.height()),
                )
            })
        } else {
            None
        };
        let mut focused_finding = self.focused_finding;
        focused_finding.set(focused);
        let mut pending_layout_fit = self.pending_layout_fit;
        pending_layout_fit.set(None);
        let mut workspace = self.workspace;
        let select_tree = self.routing.select_tree;
        let case_selection = self.case_selection;
        let mut objects_open = self.objects_open;
        let mut inspect_open = self.inspect_open;
        let inspector_settings = self.inspector_settings;
        let alive = self.alive.clone();
        let runtime = self.runtime.clone();
        let navigator = self.clone();
        keycaps_navigation::dispatch_route_with_camera_basis(
            effects,
            &request,
            source_basis,
            |effect| match effect {
                keycaps_navigation::RouteAction::SetWorkspace(name) => {
                    workspace.set(name);
                }
                keycaps_navigation::RouteAction::SelectTree { scope, context } => {
                    select_tree.call(objects::TreeSelectRequest {
                        scope,
                        context,
                        mode: SelectionMode::Replace,
                        outline_action: None,
                    });
                }
                keycaps_navigation::RouteAction::SelectCaseLayer { scope, layer_id } => {
                    case_selection.select_layer(scope, layer_id);
                }
                keycaps_navigation::RouteAction::SelectCaseBody { scope, body_id } => {
                    // Dioxus retains body and layer selections independently; clear an older
                    // layer so the body finding becomes the active, reachable Inspector owner.
                    case_selection.clear_layer_for_scope(&scope);
                    let mut body_selection = case_selection.body;
                    body_selection.set(Some(shared_viewer::BodySelection { scope, body_id }));
                }
                keycaps_navigation::RouteAction::CloseObjects => {
                    objects_open.set(false);
                }
                keycaps_navigation::RouteAction::OpenInspector => {
                    inspect_open.set(true);
                }
                keycaps_navigation::RouteAction::PinInspector => {
                    pin_inspector_on_desktop(inspector_settings);
                }
                keycaps_navigation::RouteAction::QueueLayoutFit(request) => {
                    pending_layout_fit.set(Some(*request));
                }
                keycaps_navigation::RouteAction::Report(message) => {
                    runtime.report(message);
                }
                keycaps_navigation::RouteAction::FocusInspector => {
                    let focus_navigator = navigator.clone();
                    focus_first_inspector_control_on_next_frame(
                        alive.clone(),
                        navigation_owner.clone(),
                        move || focus_navigator.live_navigation_owner(),
                    );
                }
            },
        );
    }

    /// Session effects for pending layout fits: resumes queued findings and
    /// drives the camera fit plus inspector focus once the destination
    /// surface is mounted.
    fn use_effects(&self, version: Signal<u64>) {
        let navigator = self.clone();
        let mut layout_findings = self.layout_findings;
        layout_findings.resume.replace(Box::new(move |event| {
            let (request, _) = event;
            navigator.navigate_layout_finding(request, true);
        }));
        let adapter = self.adapter.clone();
        let observed_navigation_selection = (adapter.selected_context)();
        let observed_navigation_generation = (adapter.generation)();
        let geometry_navigator = self.clone();
        let action_navigator = self.clone();
        keycaps_navigation::use_pending_layout_fit(
            self.pending_layout_fit,
            (
                (self.workspace)(),
                observed_navigation_selection,
                observed_navigation_generation,
                version(),
            ),
            self.alive.clone(),
            {
                let geometry_owner = geometry_navigator.clone();
                move || geometry_owner.live_navigation_owner()
            },
            move |pending_fit| {
                let request = &pending_fit.request;
                let model = geometry_navigator.runtime.model();
                let snapshot = model.accepted.as_ref().filter(|snapshot| {
                    snapshot.token == request.source.token
                        && snapshot.document.id == request.source.scope.document_id
                        && snapshot.document.revision == request.source.revision
                        && snapshot.session_epoch == request.source.scope.session_epoch
                        && model.active_board_id == request.source.scope.board_id
                })?;
                let live_layers = current_case_layer_ids(
                    &geometry_navigator.runtime,
                    &pending_fit.owner.scope,
                    snapshot,
                );
                if live_layers.is_none() && request.source.case_preview_current {
                    return None;
                }
                let live_layers = live_layers.unwrap_or_else(|| Rc::from([]));
                let fit = geometry_navigator.fit.peek();
                let state = fit.as_ref()?;
                if finding_navigation::accepted_navigation_target(
                    state,
                    request,
                    &snapshot.document,
                    &live_layers,
                ) != Some(request.target.clone())
                {
                    return None;
                }
                let target_bounds = finding_navigation::finding_navigation_bounds(
                    &snapshot.document,
                    &snapshot.scene,
                    &request.finding.id,
                    &request.target,
                )?;
                let surface = geometry_navigator.svg.borrow().clone()?;
                let rect = surface.get_bounding_client_rect();
                let destination_surface = (rect.width(), rect.height());
                let basis = if let Some(basis) = pending_fit.source_basis {
                    basis
                } else {
                    let destination_base = finding_navigation::layout_canvas_bounds(
                        &snapshot.document,
                        &snapshot.scene,
                        &request.source.scope.board_id,
                    )?;
                    finding_navigation::CameraBasis {
                        bounds: finding_navigation::aspect_bounds(
                            destination_base,
                            destination_surface,
                        ),
                        surface: destination_surface,
                    }
                };
                Some(finding_navigation::DestinationFitGeometry {
                    base: basis.bounds,
                    target: target_bounds,
                    surface: basis.surface,
                })
            },
            move |action, expected| match action {
                finding_navigation::FitAction::SetCamera(camera_fit) => {
                    action_navigator.runtime.submit(Event::SetCamera {
                        operation_id: action_navigator.runtime.operation(),
                        center: camera_fit.center,
                        zoom: camera_fit.zoom,
                    });
                }
                finding_navigation::FitAction::FocusInspector => {
                    let focus_navigator = action_navigator.clone();
                    focus_first_inspector_control_on_next_frame(
                        action_navigator.alive.clone(),
                        expected,
                        move || focus_navigator.live_navigation_owner(),
                    );
                }
            },
        );
    }
}

fn points_bounds(pts: impl Iterator<Item = Vec2>) -> Option<(f64, f64, f64, f64)> {
    pts.fold(None, |b, p| {
        Some(b.map_or(
            (p.x, p.x, p.y, p.y),
            |(x0, x1, y0, y1): (f64, f64, f64, f64)| {
                (x0.min(p.x), x1.max(p.x), y0.min(p.y), y1.max(p.y))
            },
        ))
    })
}

pub(crate) fn fit_selected_bridge(runtime: &Rc<Runtime>, bridge_id: Option<&str>) {
    let Some(bridge_id) = bridge_id else {
        return;
    };
    let model = runtime.model();
    let Some(snap) = model.accepted.as_ref() else {
        return;
    };
    let Some(bridge) = snap
        .scene
        .board_outline_scenes
        .iter()
        .find(|s| s.board_id == model.active_board_id)
        .and_then(|s| s.bridges.iter().find(|b| b.id == bridge_id))
    else {
        return;
    };
    let Some((x0, x1, y0, y1)) = points_bounds(bridge.points.iter().copied()) else {
        return;
    };
    let board_bounds = points_bounds(
        snap.scene
            .board_contours
            .iter()
            .filter(|b| b.board_id == model.active_board_id)
            .flat_map(|b| &b.contours)
            .flat_map(|c| &c.points)
            .copied(),
    )
    .or_else(|| {
        let b = snap
            .document
            .boards
            .iter()
            .find(|b| b.id == model.active_board_id)?;
        points_bounds(
            snap.document
                .parts
                .iter()
                .filter(|p| b.part_ids.contains(&p.id))
                .map(|p| p.pose.at),
        )
    })
    .unwrap_or((x0, x1, y0, y1));
    let viewport_bounds = snap
        .document
        .boards
        .iter()
        .find(|b| b.id == model.active_board_id)
        .and_then(|b| {
            points_bounds(
                snap.document
                    .parts
                    .iter()
                    .filter(|p| b.part_ids.contains(&p.id))
                    .map(|p| {
                        snap.scene
                            .transforms
                            .iter()
                            .find(|t| t.id == p.id)
                            .map_or(p.pose.at, |t| t.pose.at)
                    }),
            )
        })
        .unwrap_or(board_bounds);
    let (bw, bh) = (
        (x1 - x0).max(bridge.width).max(1.0),
        (y1 - y0).max(bridge.width).max(1.0),
    );
    let (ow, oh) = (
        (board_bounds.1 - board_bounds.0).max(50.0) + 40.0,
        (board_bounds.3 - board_bounds.2).max(50.0) + 40.0,
    );
    let zoom = (0.72 * (ow / bw).min(oh / bh)).clamp(0.15, 8.0);
    runtime.submit(Event::SetCamera {
        operation_id: runtime.operation(),
        center: layout_camera::bridge_camera_offset(
            viewport_bounds,
            Vec2 {
                x: (x0 + x1) * 0.5,
                y: (y0 + y1) * 0.5,
            },
        ),
        zoom,
    });
}
