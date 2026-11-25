//! Shared Layout findings inspector, project-scoped `FindingNavigator`, and bridge-fit helper.
use crate::layout_camera;
use crate::panels::{PanelSettings, WorkspacePanelSettings, pin_inspector_on_desktop};
use crate::runtime::Runtime;
use crate::ui::{
    badge::{Badge, BadgeVariant},
    button::{Button, ButtonSize, ButtonVariant},
    empty::{Empty, EmptyDescription},
    item::{Item, ItemSize},
};
use crate::workbench_actions::{
    WorkbenchActions, focus_first_inspector_control_on_next_frame,
    focus_layout_finding_return_destination,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode, SnapshotToken};
use boardstudio_model::model::{Finding, ProjectDoc, Severity, Vec2};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{
        self, CaseTargetSelection, FindingNavigationTarget, FocusedFinding, KeycapsFitState,
        LayoutFindingRequest, LayoutFindingReturnTarget, LayoutFindingSource, LiveNavigationOwner,
        NavigationOwner, PendingLayoutFit, is_current_finding, layout_finding_context,
        layout_finding_is_live, layout_finding_return_is_current, next_navigation_id,
        source_matches_layout_owner, target_has_live_layout_destination,
    },
    selection::{self, SelectionAdapter, active_board_scope_matches, current_layout_owner},
    state::{ActiveSvgSurface, LayoutOwnerIdentity},
    tree::TreeSelectRequest,
    use_app_store,
};
use dioxus::prelude::*;
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, SvgElement};

/// Live mechanical layer ids for the exact case preview: `None` while the CAD scene is stale so
/// navigation re-resolves once the accepted preview lands.
pub fn current_case_layer_ids(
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

#[derive(Clone, Copy)]
pub struct LayoutFindingsState {
    pub open: Signal<bool>,
    pub return_target: Signal<Option<LayoutFindingReturnTarget>>,
    pub return_focus: Signal<bool>,
    pub pending: Signal<Option<LayoutFindingRequest>>,
    pub resume: EventHandler<(LayoutFindingRequest, LayoutOwnerIdentity)>,
}

pub fn use_layout_findings_state(
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    adapter: SelectionAdapter,
) -> LayoutFindingsState {
    let open = use_signal(|| false);
    let mut return_target = use_signal(|| None::<LayoutFindingReturnTarget>);
    let return_focus = use_signal(|| false);
    let pending = use_signal(|| None::<LayoutFindingRequest>);
    let resume =
        use_hook(|| EventHandler::new(|_: (LayoutFindingRequest, LayoutOwnerIdentity)| {}));

    let store = use_app_store();
    // Reconcile return_target cleanly inside an effect (never mid-render).
    use_effect({
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        move || {
            let _ = store.document.read();
            let _ = store.scene.read();
            let _ = store.scope.read();
            let _ = store.snapshot_meta.read();
            let _ = workspace();
            let selection = (adapter.selected_context)();
            let Some(target) = return_target.peek().clone() else {
                return;
            };
            let owner = current_layout_owner(&runtime, workspace);
            if !layout_finding_return_is_current(
                &runtime.model(),
                &owner,
                selection.as_ref(),
                &target,
            ) {
                return_target.set(None);
            }
        }
    });

    use_effect({
        let mut pending = pending;
        let mut focus_state = return_focus;
        move || {
            let focus_pending = focus_state();
            if focus_pending {
                focus_state.set(false);
                let _ = focus_layout_finding_return_destination();
            }
            let _ = store.scope.read();
            let _ = store.snapshot_meta.read();
            let current_workspace = workspace();
            let Some(request) = pending() else {
                return;
            };
            let owner = current_layout_owner(&runtime, workspace);
            if current_workspace != Workspace::Layout {
                if current_workspace != request.source.workspace {
                    pending.set(None);
                }
                return;
            }
            if !source_matches_layout_owner(&request.source, &owner, true) {
                pending.set(None);
                return;
            }
            let Some(scope) = owner.scope.as_ref() else {
                pending.set(None);
                return;
            };
            let target_board = finding_navigation::target_board_id(&request.target);
            if scope.board_id != target_board {
                if scope.board_id != request.source.scope.board_id {
                    pending.set(None);
                }
                return;
            }
            if request.source.workspace == Workspace::Layout
                && scope.board_id == request.source.scope.board_id
            {
                return;
            }
            if !layout_finding_is_live(&runtime.model(), &request, target_board) {
                pending.set(None);
                return;
            }
            pending.set(None);
            resume.call((request, owner));
        }
    });

    LayoutFindingsState {
        open,
        return_target,
        return_focus,
        pending,
        resume,
    }
}

/// Project-scoped finding-navigation context: layout finding admission, camera
/// fit and focus plus keycaps fit state & pending layout fit coordination.
#[derive(Clone)]
pub struct FindingNavigator {
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    layout_findings: LayoutFindingsState,
    workspace: Signal<Workspace>,
    routing: WorkbenchActions,
    objects_open: Signal<bool>,
    inspect_open: Signal<bool>,
    inspector_settings: Signal<PanelSettings>,
    case_selection: CaseTargetSelection,
    svg: Rc<std::cell::RefCell<Option<SvgElement>>>,
    alive: Rc<Cell<bool>>,
    focused_finding: Signal<Option<FocusedFinding>>,
    fit: Signal<Option<KeycapsFitState>>,
    pending_layout_fit: Signal<Option<PendingLayoutFit>>,
}

/// Provide the shared [`FindingNavigator`] at project scope.
pub fn use_finding_navigator(
    adapter: SelectionAdapter,
    routing: WorkbenchActions,
    case_selection: CaseTargetSelection,
) -> FindingNavigator {
    let store = use_app_store();
    let panels = use_context::<WorkspacePanelSettings>();
    let svg = use_context::<ActiveSvgSurface>().0;
    let layout_findings =
        use_layout_findings_state(store.runtime(), store.workspace, adapter.clone());
    let focused_finding = use_signal(|| None);
    let pending_layout_fit = use_signal(|| None);
    let fit = use_signal(|| None);
    let alive = finding_navigation::use_navigation_lifetime();
    let navigator = FindingNavigator {
        runtime: store.runtime(),
        adapter,
        layout_findings,
        workspace: store.workspace,
        routing,
        objects_open: store.panels.objects_open,
        inspect_open: store.panels.inspector_open,
        inspector_settings: panels.inspector,
        case_selection,
        svg,
        alive,
        focused_finding,
        fit,
        pending_layout_fit,
    };
    use_context_provider(|| navigator.clone());
    navigator.use_effects(store);
    navigator
}

impl FindingNavigator {
    pub fn live_owner(&self) -> LayoutOwnerIdentity {
        current_layout_owner(&self.runtime, self.workspace)
    }

    pub fn findings_open(&self) -> bool {
        (self.layout_findings.open)()
    }

    pub fn return_target(&self) -> Signal<Option<LayoutFindingReturnTarget>> {
        self.layout_findings.return_target
    }

    pub fn alive(&self) -> Rc<Cell<bool>> {
        self.alive.clone()
    }

    pub fn svg(&self) -> Rc<std::cell::RefCell<Option<SvgElement>>> {
        self.svg.clone()
    }

    pub fn keycaps_fit(&self) -> Signal<Option<KeycapsFitState>> {
        self.fit
    }

    pub fn pending_layout_fit(&self) -> Signal<Option<PendingLayoutFit>> {
        self.pending_layout_fit
    }

    pub fn case_selection(&self) -> CaseTargetSelection {
        self.case_selection
    }

    pub fn routing(&self) -> WorkbenchActions {
        self.routing
    }

    pub fn inspector_settings(&self) -> Signal<PanelSettings> {
        self.inspector_settings
    }

    pub fn set_focused_finding(&self, focused: Option<FocusedFinding>) {
        let mut sig = self.focused_finding;
        sig.set(focused);
    }

    pub fn queue_pending_layout_fit(&self, pending: Option<PendingLayoutFit>) {
        let mut sig = self.pending_layout_fit;
        sig.set(pending);
    }

    pub fn current_focused_finding(&self) -> Option<FocusedFinding> {
        let owner = self.live_owner();
        let active_board_id = owner
            .scope
            .as_ref()
            .map(|s| s.board_id.as_str())
            .unwrap_or_default();
        (self.focused_finding)().filter(|f| {
            is_current_finding(
                f,
                owner.workspace,
                owner.scope.as_ref(),
                owner.token,
                owner.revision,
                active_board_id,
            )
        })
    }

    fn findings_owner_is_current(&self) -> bool {
        let model = self.runtime.model();
        let owner = self.live_owner();
        owner.workspace != Workspace::Export
            && owner
                .scope
                .as_ref()
                .is_some_and(|s| active_board_scope_matches(&model, s))
    }

    /// Live navigation owner for camera-fit and inspector-focus guards.
    pub fn live_navigation_owner(&self) -> LiveNavigationOwner {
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
        LiveNavigationOwner {
            workspace: (self.workspace)(),
            scope,
            token,
            revision,
            destinations,
        }
    }

    pub fn focus_inspector_for_owner(&self, nav_owner: NavigationOwner) {
        let navigator = self.clone();
        focus_first_inspector_control_on_next_frame(self.alive.clone(), nav_owner, move || {
            navigator.live_navigation_owner()
        });
    }

    fn focus_finding(&self, scope: Scope, token: SnapshotToken, revision: u64, finding_id: String) {
        let navigation_id = next_navigation_id(self.focused_finding.peek().as_ref());
        let mut focused = self.focused_finding;
        focused.set(Some(FocusedFinding {
            scope,
            token,
            revision,
            finding_id,
            navigation_id,
        }));
    }

    pub fn toggle_layout_findings(&self) {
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

    pub fn close_layout_findings(&self) {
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

    pub fn return_from_layout_finding(&self) {
        let mut return_target = self.layout_findings.return_target;
        let Some(target) = return_target.peek().clone() else {
            return;
        };
        let layout_owner = self.live_owner();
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
        select_tree.call(TreeSelectRequest {
            scope,
            context: target.selection.context,
            mode: SelectionMode::Replace,
            activate_outline: None,
        });
        return_target.set(None);
        let mut return_focus = self.layout_findings.return_focus;
        return_focus.set(true);
    }

    pub fn request_layout_finding(&self, request: LayoutFindingRequest) {
        let layout_owner = self.live_owner();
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
            || !target_has_live_layout_destination(&request.target, &snapshot.document)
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

    pub fn navigate_layout_finding(
        &self,
        req: LayoutFindingRequest,
        resumed_after_board_navigation: bool,
    ) {
        let layout_owner = self.live_owner();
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
        select_tree.call(TreeSelectRequest {
            scope: scope.clone(),
            context: tree_ctx.clone(),
            mode: SelectionMode::Replace,
            activate_outline: None,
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
        let nav_owner = NavigationOwner {
            workspace: Workspace::Layout,
            scope: scope.clone(),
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
                let live = LiveNavigationOwner {
                    workspace: Workspace::Layout,
                    scope: Some(scope.clone()),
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
                    let _ = self.runtime.set_camera(cam.center, cam.zoom);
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
        self.focus_inspector_for_owner(nav_owner);
    }

    fn use_effects(&self, store: AppStore) {
        let navigator = self.clone();
        let mut layout_findings = self.layout_findings;
        layout_findings.resume.replace(Box::new(move |event| {
            let (request, _) = event;
            navigator.navigate_layout_finding(request, true);
        }));
        let adapter = self.adapter.clone();
        let observed_navigation_selection = (adapter.selected_context)();
        let geometry_navigator = self.clone();
        let action_navigator = self.clone();
        finding_navigation::use_pending_layout_fit(
            self.pending_layout_fit,
            (
                (self.workspace)(),
                observed_navigation_selection,
                (store.scope)(),
                (store.snapshot_meta)(),
                (store.previews.cad_scene)(),
                (store.previews.model_delivery_tick)(),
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
                    let _ = action_navigator
                        .runtime
                        .set_camera(camera_fit.center, camera_fit.zoom);
                }
                finding_navigation::FitAction::FocusInspector => {
                    action_navigator.focus_inspector_for_owner(expected);
                }
            },
        );
    }
}

#[component]
pub fn LayoutFindingsInspector(
    open: bool,
    document: Rc<ProjectDoc>,
    findings: Vec<Finding>,
    source: LayoutFindingSource,
    on_close: EventHandler<()>,
    on_navigate: EventHandler<LayoutFindingRequest>,
) -> Element {
    use_effect(use_reactive((&open,), move |(open,)| {
        if open
            && let Some(element) = web_sys::window()
                .and_then(|window| window.document())
                .and_then(|document| document.get_element_by_id("m1-layout-findings-heading"))
                .and_then(|element| element.dyn_into::<HtmlElement>().ok())
        {
            let _ = element.focus();
        }
    }));

    if !open {
        return rsx! {};
    }

    let groups = finding_navigation::grouped_findings(&findings, &document);
    rsx! {
        section {
            class: "grid min-w-0 gap-2.5 px-4 pt-3 pb-4 text-foreground",
            aria_label: "Layout findings",
            onkeydown: move |event: KeyboardEvent| {
                crate::keyboard::stop_space_pan(event.clone());
                if event.key() == Key::Escape {
                    event.prevent_default();
                    event.stop_propagation();
                    on_close.call(());
                }
            },
            div { class: "flex items-center gap-2 text-muted-foreground text-sm",
                Button {
                    variant: ButtonVariant::Ghost,
                    size: ButtonSize::Sm,
                    class: "max-[760px]:min-h-control-touch",
                    onclick: move |_| on_close.call(()),
                    "Back to selection"
                }
                span { "Layout findings" }
            }
            div { class: "flex items-baseline justify-between gap-2",
                h2 { class: "m-0 text-[16px]! font-[650]", id: "m1-layout-findings-heading", tabindex: "-1", "Layout findings" }
                Badge { variant: BadgeVariant::Secondary, "{finding_navigation::presented_findings(&findings, &document).len()}" }
            }
            if groups.is_empty() {
                Empty { class: "p-4", EmptyDescription { "No active findings for this board." } }
            } else {
                div { class: "wb-finding-groups",
                    for group in groups {
                        section { aria_label: "{group.label}",
                            h3 { "{group.label}" }
                            ul { class: "wb-findings",
                                for finding in group.findings {
                                    LayoutFindingRow {
                                        finding,
                                        document: document.clone(),
                                        source: source.clone(),
                                        on_navigate,
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn LayoutFindingRow(
    finding: Finding,
    document: Rc<ProjectDoc>,
    source: LayoutFindingSource,
    on_navigate: EventHandler<LayoutFindingRequest>,
) -> Element {
    let (severity, severity_variant) = match &finding.severity {
        Severity::Error => ("Error", BadgeVariant::Destructive),
        Severity::Warning => ("Warning", BadgeVariant::Warning),
        Severity::Info => ("Information", BadgeVariant::Info),
    };
    let preview_electrical_notice = finding.id.starts_with("preview:electrical:");
    let target = (!preview_electrical_notice)
        .then(|| finding_navigation::finding_navigation_target(&finding, &document))
        .flatten()
        .filter(|target| target_has_live_layout_destination(target, &document));
    let action_label = target.as_ref().map(|target| match target {
        FindingNavigationTarget::Outline { .. } => "Show outline",
        FindingNavigationTarget::Part { .. }
        | FindingNavigationTarget::Matrix { .. }
        | FindingNavigationTarget::Board { .. } => "Select affected geometry",
        FindingNavigationTarget::Body { .. } | FindingNavigationTarget::MechanicalLayer { .. } => {
            ""
        }
    });
    let request = target.map(|target| LayoutFindingRequest {
        source,
        finding: finding.clone(),
        target,
    });

    rsx! {
        li { class: "my-1.5",
            Item { size: ItemSize::Sm, class: "items-start",
                Badge { variant: severity_variant, "{severity}" }
                p { "{finding.message}" }
                if let (Some(label), Some(request)) = (
                    action_label.filter(|label| !label.is_empty()),
                    request,
                )
                {
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "wb-finding-action",
                        button_type: "button",
                        onclick: move |_| on_navigate.call(request.clone()),
                        "{label}"
                    }
                }
            }
        }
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

pub fn fit_selected_bridge(runtime: &Rc<Runtime>, bridge_id: Option<&str>) {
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
    let _ = runtime.set_camera(
        layout_camera::bridge_camera_offset(
            viewport_bounds,
            Vec2 {
                x: (x0 + x1) * 0.5,
                y: (y0 + y1) * 0.5,
            },
        ),
        zoom,
    );
}
