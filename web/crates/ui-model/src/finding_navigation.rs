//! Shared findings navigation, destination fit lifecycle, and layout-bounds vocabulary.
//!
//! The accepted-snapshot keycap-fit request lifecycle, contextual findings
//! presentation (grouping, deduplication, navigation targets), destination
//! navigation ownership/camera fit, and layout camera/bounds math live here so
//! Layout, Keycaps, and the page shell share them without workspace-to-workspace
//! crate edges.
use crate::Workspace;
use crate::owner::ScopedOwner;
use crate::tree::TreeContext;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::{
    Contour, Finding, KeycapResolution, Matrix, Part, PartKind, Pose2, ProjectDoc, SceneDelta,
    Scope as FindingScope, Severity, Side, Vec2,
};
use dioxus::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedFinding {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub finding_id: String,
    pub navigation_id: u64,
}

pub fn next_navigation_id(current: Option<&FocusedFinding>) -> u64 {
    current.map_or(0, |focused| focused.navigation_id.wrapping_add(1))
}

pub fn is_current_finding(
    finding: &FocusedFinding,
    workspace: Workspace,
    scope: Option<&Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: &str,
) -> bool {
    workspace == Workspace::Layout
        && scope == Some(&finding.scope)
        && token == Some(finding.token)
        && revision == Some(finding.revision)
        && active_board_id == finding.scope.board_id
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutFindingSource {
    pub workspace: Workspace,
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutFindingRequest {
    pub source: LayoutFindingSource,
    pub finding: Finding,
    pub target: FindingNavigationTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutFindingReturnTarget {
    pub owner: crate::state::LayoutOwnerIdentity,
    pub selection: crate::tree::ScopedTreeContext,
    pub destination: TreeContext,
}

pub fn layout_findings_for_display(
    accepted: &[Finding],
    preview: Option<&[Finding]>,
) -> Vec<Finding> {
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

pub fn layout_finding_context(
    model: &boardstudio_application::ReadModel,
    target: &FindingNavigationTarget,
) -> Option<TreeContext> {
    match target {
        FindingNavigationTarget::Part { part_id, .. } => {
            crate::tree::component_context_for_finding_part(model, part_id)
        }
        FindingNavigationTarget::Matrix { matrix_id, .. } => Some(TreeContext::Matrix {
            matrix_id: matrix_id.clone(),
        }),
        FindingNavigationTarget::Outline { board_id }
        | FindingNavigationTarget::Board { board_id } => Some(TreeContext::Outline {
            board_id: board_id.clone(),
        }),
        FindingNavigationTarget::Body { .. } | FindingNavigationTarget::MechanicalLayer { .. } => {
            None
        }
    }
}

pub fn source_matches_layout_owner(
    source: &LayoutFindingSource,
    owner: &crate::state::LayoutOwnerIdentity,
    allow_board_hop: bool,
) -> bool {
    owner.workspace
        == if allow_board_hop {
            Workspace::Layout
        } else {
            source.workspace
        }
        && owner.token == Some(source.token)
        && owner.revision == Some(source.revision)
        && owner.scope.as_ref().is_some_and(|scope| {
            scope.session_epoch == source.scope.session_epoch
                && scope.document_id == source.scope.document_id
                && (allow_board_hop
                    || (scope.board_id == source.scope.board_id
                        && scope.scope_epoch == source.scope.scope_epoch))
        })
}

pub fn layout_finding_is_live(
    model: &boardstudio_application::ReadModel,
    request: &LayoutFindingRequest,
    destination_board: &str,
) -> bool {
    let Some(snapshot) = model.accepted.as_ref() else {
        return false;
    };
    if !presented_findings(&snapshot.scene.findings, &snapshot.document)
        .iter()
        .any(|finding| finding == &request.finding)
        || finding_navigation_target(&request.finding, &snapshot.document).as_ref()
            != Some(&request.target)
        || target_board_id(&request.target) != destination_board
    {
        return false;
    }
    snapshot
        .document
        .boards
        .iter()
        .any(|board| board.id == destination_board)
        && target_has_live_layout_destination(&request.target, &snapshot.document)
}

pub fn layout_finding_return_is_current(
    model: &boardstudio_application::ReadModel,
    owner: &crate::state::LayoutOwnerIdentity,
    current_selection: Option<&crate::tree::ScopedTreeContext>,
    target: &LayoutFindingReturnTarget,
) -> bool {
    if owner != &target.owner || owner.workspace != Workspace::Layout {
        return false;
    }
    let Some(scope) = owner.scope.as_ref() else {
        return false;
    };
    let saved_selection_is_live =
        crate::tree::selection_context_is_current(model, scope, &target.selection.context)
            && match &target.selection.context {
                TreeContext::Component {
                    part_id: Some(_), ..
                } => crate::tree::resolve_selection(model, &target.selection.context)
                    .is_some_and(|part_ids| !part_ids.is_empty()),
                _ => true,
            };
    target.selection.scope == *scope
        && saved_selection_is_live
        && current_selection.is_some_and(|selected| {
            selected.scope == *scope
                && selected.context == target.destination
                && crate::tree::selection_context_is_current(model, scope, &selected.context)
        })
}

/// Selected authored case body (shared between Case workspace and cross-route finding navigation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodySelection {
    pub scope: Scope,
    pub body_id: String,
}

/// Selected generated mechanical layer (shared between Case workspace and finding navigation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerSelection {
    pub scope: Scope,
    pub id: String,
    pub focus: Option<(SnapshotToken, u64)>,
}

/// Project-scoped Case body/layer target signals shared with finding navigation
/// without introducing a `ui-shared -> case` dependency.
#[derive(Clone, Copy)]
pub struct CaseTargetSelection {
    pub body: Signal<Option<BodySelection>>,
    pub layer: Signal<Option<LayerSelection>>,
}

impl CaseTargetSelection {
    pub fn layer_id(self, scope: &Scope) -> String {
        self.layer
            .read()
            .as_ref()
            .filter(|selection| &selection.scope == scope)
            .map(|selection| selection.id.clone())
            .unwrap_or_default()
    }

    pub fn select_layer(mut self, scope: Scope, id: String) {
        self.layer.set(Some(LayerSelection {
            scope,
            id,
            focus: None,
        }));
    }

    pub fn focus_layer(mut self, scope: Scope, token: SnapshotToken, revision: u64, id: String) {
        self.layer.set(Some(LayerSelection {
            scope,
            id,
            focus: Some((token, revision)),
        }));
    }

    pub fn clear_layer_for_scope(mut self, scope: &Scope) {
        if self
            .layer
            .read()
            .as_ref()
            .is_some_and(|selection| &selection.scope == scope)
        {
            self.layer.set(None);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Layout(TreeContext),
    CaseLayer(String),
    CaseBody(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationOwner {
    pub workspace: Workspace,
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub destination: Destination,
}

impl NavigationOwner {
    pub fn scoped_owner(&self) -> ScopedOwner {
        ScopedOwner::new(self.scope.clone(), self.token, self.revision)
            .with_workspace(self.workspace)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveNavigationOwner {
    pub workspace: Workspace,
    pub scope: Option<Scope>,
    pub token: Option<SnapshotToken>,
    pub revision: Option<u64>,
    pub destinations: Vec<Destination>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingLayoutFit {
    pub request: FindingNavigationRequest,
    pub owner: NavigationOwner,
    pub source_basis: Option<CameraBasis>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DestinationFitGeometry {
    pub base: (f64, f64, f64, f64),
    pub target: (f64, f64, f64, f64),
    pub surface: (f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFit {
    pub center: Vec2,
    pub zoom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FitAction {
    SetCamera(CameraFit),
    FocusInspector,
}

pub fn use_pending_layout_fit<T: Clone + PartialEq + 'static>(
    mut pending: Signal<Option<PendingLayoutFit>>,
    observed_owner: T,
    alive: Rc<Cell<bool>>,
    current_owner: impl Fn() -> LiveNavigationOwner + 'static,
    resolve_geometry: impl Fn(&PendingLayoutFit) -> Option<DestinationFitGeometry> + 'static,
    perform: impl Fn(FitAction, NavigationOwner) + 'static,
) {
    use_effect(use_reactive(
        (&pending(), &observed_owner),
        move |(pending_fit, _)| {
            if !alive.get() {
                return;
            }
            let Some(pf) = pending_fit.clone() else {
                return;
            };
            if !navigation_owner_is_current(&pf.owner, &current_owner()) {
                pending.set(None);
                return;
            }
            if let Some(g) = resolve_geometry(&pf) {
                finish_destination_fit(
                    &pf.owner,
                    &current_owner(),
                    g.base,
                    g.target,
                    g.surface,
                    |a| perform(a, pf.owner.clone()),
                );
            }
            pending.set(None);
        },
    ));
}

pub fn owner_for_request(
    request: &FindingNavigationRequest,
    destination: Destination,
) -> NavigationOwner {
    let workspace = match &destination {
        Destination::Layout(_) => Workspace::Layout,
        Destination::CaseLayer(_) | Destination::CaseBody(_) => Workspace::Case,
    };
    NavigationOwner {
        workspace,
        scope: request.source.scope.clone(),
        token: request.source.token,
        revision: request.source.revision,
        destination,
    }
}

pub fn navigation_owner_is_current(expected: &NavigationOwner, live: &LiveNavigationOwner) -> bool {
    expected.scoped_owner().matches_live_parts(
        live.scope.as_ref(),
        live.token,
        live.revision,
        Some(live.workspace),
    ) && live.destinations.contains(&expected.destination)
}

pub fn active_case_destination(
    selected_layer_id: &str,
    selected_body_id: Option<&str>,
) -> Option<Destination> {
    if !selected_layer_id.is_empty() {
        Some(Destination::CaseLayer(selected_layer_id.to_owned()))
    } else {
        selected_body_id.map(|id| Destination::CaseBody(id.to_owned()))
    }
}

pub fn use_navigation_lifetime() -> Rc<Cell<bool>> {
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let a = alive.clone();
        move || a.set(false)
    });
    alive
}

pub fn queue_owner_focus(
    alive: Rc<Cell<bool>>,
    expected: NavigationOwner,
    current_owner: impl Fn() -> LiveNavigationOwner + 'static,
    focus: impl Fn() + 'static,
    schedule: impl FnOnce(Box<dyn FnOnce()>),
) {
    schedule(Box::new(move || {
        if alive.get() && navigation_owner_is_current(&expected, &current_owner()) {
            focus();
        }
    }));
}

pub fn destination_camera_fit(
    expected: &NavigationOwner,
    live: &LiveNavigationOwner,
    base: (f64, f64, f64, f64),
    target: (f64, f64, f64, f64),
    surface: (f64, f64),
) -> Option<CameraFit> {
    if !navigation_owner_is_current(expected, live) {
        return None;
    }
    let (sw, sh) = (surface.0.max(1.0), surface.1.max(1.0));
    let (bw, bh) = ((base.1 - base.0).max(50.0), (base.3 - base.2).max(50.0));
    let (tw, th) = (
        (target.1 - target.0).max(1.0),
        (target.3 - target.2).max(1.0),
    );
    let (top, bottom) = (72.0, 24.0);
    let zoom = (bw / tw * (sw - 32.0).max(1.0) / sw)
        .min(bh / th * (sh - top - bottom).max(1.0) / sh)
        .clamp(0.15, 8.0);
    Some(CameraFit {
        center: Vec2 {
            x: (target.0 + target.1 - base.0 - base.1) * 0.5,
            y: (target.2 + target.3 - base.2 - base.3) * 0.5
                + (top - bottom) * bh / zoom / sh * 0.5,
        },
        zoom,
    })
}

pub fn finish_destination_fit(
    expected: &NavigationOwner,
    live: &LiveNavigationOwner,
    base: (f64, f64, f64, f64),
    target: (f64, f64, f64, f64),
    surface: (f64, f64),
    mut perform: impl FnMut(FitAction),
) -> bool {
    let Some(fit) = destination_camera_fit(expected, live, base, target, surface) else {
        return false;
    };
    perform(FitAction::SetCamera(fit));
    perform(FitAction::FocusInspector);
    true
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsFitSource {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub case_preview_current: bool,
}

impl KeycapsFitSource {
    fn same_board(&self, other: &Self) -> bool {
        self.scope.session_epoch == other.scope.session_epoch
            && self.scope.document_id == other.scope.document_id
            && self.scope.board_id == other.scope.board_id
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AcceptedFit {
    pub source: KeycapsFitSource,
    pub result: KeycapResolution,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsFitState {
    pub source: KeycapsFitSource,
    pub accepted: Option<AcceptedFit>,
    pub refreshing: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindingNavigationTarget {
    MechanicalLayer { board_id: String, layer_id: String },
    Outline { board_id: String },
    Part { board_id: String, part_id: String },
    Matrix { board_id: String, matrix_id: String },
    Body { board_id: String, body_id: String },
    Board { board_id: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FindingNavigationRequest {
    pub source: KeycapsFitSource,
    pub finding: Finding,
    pub target: FindingNavigationTarget,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraBasis {
    pub bounds: (f64, f64, f64, f64),
    pub surface: (f64, f64),
}

impl KeycapsFitState {
    pub fn begin(source: KeycapsFitSource, previous: Option<&Self>) -> Self {
        let accepted = previous
            .and_then(|p| p.accepted.as_ref())
            .filter(|a| a.source.same_board(&source))
            .cloned();
        Self {
            source,
            accepted,
            refreshing: true,
            error: None,
        }
    }

    pub fn finish(&mut self, result: Result<KeycapResolution, String>) {
        self.refreshing = false;
        match result {
            Ok(result) if result.revision == self.source.revision => {
                self.accepted = Some(AcceptedFit {
                    source: self.source.clone(),
                    result,
                });
                self.error = None;
            }
            Ok(_) => {
                self.error = Some(
                    "Core returned findings for an older revision. Refresh the assessment.".into(),
                )
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn is_current(&self) -> bool {
        !self.refreshing
            && self.error.is_none()
            && self
                .accepted
                .as_ref()
                .is_some_and(|a| a.source == self.source)
    }

    pub fn current_preview_input(&self) -> Option<crate::runtime::KeycapsPreviewInput> {
        let accepted = self.accepted.as_ref()?;
        (self.is_current()
            && accepted.result.revision == self.source.revision
            && !accepted
                .result
                .findings
                .iter()
                .any(|f| f.severity == Severity::Error)
            && !accepted.result.specs.is_empty())
        .then(|| crate::runtime::KeycapsPreviewInput {
            scope: self.source.scope.clone(),
            token: self.source.token,
            revision: self.source.revision,
            specs: accepted.result.specs.clone(),
        })
    }

    pub fn accepts_navigation(
        &self,
        request: &FindingNavigationRequest,
        document: &ProjectDoc,
    ) -> bool {
        self.is_current()
            && self.accepted.as_ref().is_some_and(|a| {
                a.source == request.source
                    && presented_findings(&a.result.findings, document)
                        .iter()
                        .any(|f| f == &request.finding)
            })
    }

    pub fn preview_blocker_message(&self) -> Option<String> {
        if self.refreshing {
            return Some("Checking keycap fit…".into());
        }
        if let Some(error) = &self.error {
            return Some(format!("Keycap preview unavailable: {error}"));
        }
        let accepted = self.accepted.as_ref()?;
        if let Some(err) = accepted
            .result
            .findings
            .iter()
            .find(|f| f.severity == Severity::Error)
        {
            return Some(format!("Keycap preview unavailable: {}", err.message));
        }
        accepted
            .result
            .specs
            .is_empty()
            .then(|| "Choose a keycap profile in Keycaps to preview generated caps.".into())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FindingGroup {
    pub label: String,
    pub findings: Vec<Finding>,
}

pub fn grouped_findings(findings: &[Finding], document: &ProjectDoc) -> Vec<FindingGroup> {
    let mut groups: Vec<FindingGroup> = Vec::new();
    for f in presented_findings(findings, document) {
        let label = finding_target_label(&f, document)
            .unwrap_or_else(|| format!("{} review", scope_title(&f.scope)));
        if let Some(g) = groups.iter_mut().find(|g| g.label == label) {
            g.findings.push(f);
        } else {
            groups.push(FindingGroup {
                label,
                findings: vec![f],
            });
        }
    }
    groups
}

pub fn presented_findings(findings: &[Finding], document: &ProjectDoc) -> Vec<Finding> {
    let board_ids: HashSet<&str> = document.boards.iter().map(|b| b.id.as_str()).collect();
    let mut result: Vec<Finding> = Vec::new();
    // The dedup key is a plain tuple so this helper stays dependency-free;
    // length-bearing owned parts keep the concatenation injective.
    let mut indices = HashMap::<(String, u8, String, Vec<String>), usize>::new();
    for f in findings {
        let source =
            f.id.find(":feature:")
                .map_or(f.id.as_str(), |i| &f.id[i + 9..]);
        let mut geom: Vec<&str> = f
            .target_ids
            .iter()
            .map(String::as_str)
            .filter(|id| !board_ids.contains(id))
            .collect();
        if geom.is_empty() {
            geom = f.target_ids.iter().map(String::as_str).collect();
        }
        geom.sort_unstable();
        let key = (
            source.to_owned(),
            severity_rank(&f.severity),
            f.message.clone(),
            geom.iter().map(|s| (*s).to_owned()).collect(),
        );
        if let Some(&idx) = indices.get(&key) {
            for tid in &f.target_ids {
                if !result[idx].target_ids.contains(tid) {
                    result[idx].target_ids.push(tid.clone());
                }
            }
        } else {
            indices.insert(key, result.len());
            result.push(f.clone());
        }
    }
    // Same-severity findings keep encounter order: tie-break by insertion index.
    let mut indexed = result.into_iter().enumerate().collect::<Vec<_>>();
    indexed.sort_unstable_by_key(|(index, f)| (severity_rank(&f.severity), *index));
    indexed.into_iter().map(|(_, f)| f).collect()
}

fn severity_rank(s: &Severity) -> u8 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn scope_title(s: &FindingScope) -> &'static str {
    match s {
        FindingScope::Layout => "Layout",
        FindingScope::Outline => "Outline",
        FindingScope::Pcb => "Pcb",
        FindingScope::Case => "Case",
    }
}

fn find_outline_hit<'a>(finding: &Finding, doc: &'a ProjectDoc) -> (Option<&'a str>, bool) {
    let active = doc.board_outlines.iter().find_map(|o| {
        o.versions
            .iter()
            .find(|v| {
                Some(&v.id) == o.active_version_id.as_ref()
                    && v.geometry
                        .features
                        .iter()
                        .any(|f| finding.target_ids.iter().any(|id| id == f.id()))
            })
            .map(|_| o.board_id.as_str())
    });
    if active.is_some() {
        return (active, true);
    }
    let feat = doc
        .outline
        .iter()
        .find(|f| finding.target_ids.iter().any(|id| id == f.id()));
    let board = feat.and_then(|f| {
        doc.boards
            .iter()
            .find(|b| b.outline_ids.iter().any(|id| id == f.id()))
            .map(|b| b.id.as_str())
    });
    (board, feat.is_some())
}

pub fn finding_target_label(finding: &Finding, doc: &ProjectDoc) -> Option<String> {
    let (outline_board, has_outline) = find_outline_hit(finding, doc);
    let board = doc.boards.iter().find(|b| {
        finding.target_ids.iter().any(|id| id == &b.id) || outline_board == Some(b.id.as_str())
    });
    if has_outline {
        return Some(format!(
            "{} · Outline",
            board.map_or("Project", |b| b.name.as_str())
        ));
    }
    if let Some(part) = doc
        .parts
        .iter()
        .find(|p| finding.target_ids.iter().any(|id| id == &p.id))
    {
        let name = doc
            .definitions
            .iter()
            .find(|d| d.id == part.definition_id)
            .map_or("Component", |d| d.name.as_str());
        return Some(format!("{} · {name}", part.reference));
    }
    doc.matrices
        .iter()
        .find(|m| finding.target_ids.iter().any(|id| id == &m.id))
        .and_then(|m| m.name.clone())
        .or_else(|| {
            doc.case_bodies
                .iter()
                .find(|b| finding.target_ids.iter().any(|id| id == &b.id))
                .map(|b| b.name.clone())
        })
        .or_else(|| board.map(|b| b.name.clone()))
}

pub fn finding_navigation_target(
    finding: &Finding,
    doc: &ProjectDoc,
) -> Option<FindingNavigationTarget> {
    if let (Some(board_id), true) = find_outline_hit(finding, doc) {
        return Some(FindingNavigationTarget::Outline {
            board_id: board_id.to_owned(),
        });
    }
    if let Some(part) = doc
        .parts
        .iter()
        .find(|p| finding.target_ids.iter().any(|id| id == &p.id))
    {
        let b = doc.boards.iter().find(|b| b.part_ids.contains(&part.id))?;
        return Some(FindingNavigationTarget::Part {
            board_id: b.id.clone(),
            part_id: part.id.clone(),
        });
    }
    if let Some(m) = doc
        .matrices
        .iter()
        .find(|m| finding.target_ids.iter().any(|id| id == &m.id))
    {
        let bid = m.board_id.as_ref().or_else(|| {
            doc.boards
                .iter()
                .find(|b| m.part_ids.iter().any(|id| b.part_ids.contains(id)))
                .map(|b| &b.id)
        })?;
        return Some(FindingNavigationTarget::Matrix {
            board_id: bid.clone(),
            matrix_id: m.id.clone(),
        });
    }
    if let Some(body) = doc
        .case_bodies
        .iter()
        .find(|b| finding.target_ids.iter().any(|id| id == &b.id))
    {
        return Some(FindingNavigationTarget::Body {
            board_id: body.board_id.clone(),
            body_id: body.id.clone(),
        });
    }
    doc.boards
        .iter()
        .find(|b| finding.target_ids.iter().any(|id| id == &b.id))
        .map(|b| FindingNavigationTarget::Board {
            board_id: b.id.clone(),
        })
}

pub fn finding_navigation_target_with_layers(
    finding: &Finding,
    doc: &ProjectDoc,
    board_id: &str,
    mechanical_layer_ids: &[String],
) -> Option<FindingNavigationTarget> {
    if let Some(layer_id) = mechanical_layer_ids
        .iter()
        .find(|l| finding.target_ids.contains(l))
    {
        return Some(FindingNavigationTarget::MechanicalLayer {
            board_id: board_id.to_owned(),
            layer_id: layer_id.clone(),
        });
    }
    finding_navigation_target(finding, doc)
}

pub fn accepted_navigation_target(
    state: &KeycapsFitState,
    request: &FindingNavigationRequest,
    doc: &ProjectDoc,
    mechanical_layer_ids: &[String],
) -> Option<FindingNavigationTarget> {
    if !state.accepts_navigation(request, doc) {
        return None;
    }
    let target = finding_navigation_target_with_layers(
        &request.finding,
        doc,
        &request.source.scope.board_id,
        mechanical_layer_ids,
    )?;
    (target_board_id(&target) == request.source.scope.board_id).then_some(target)
}

pub fn layout_navigation_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    target: &FindingNavigationTarget,
) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = None;
    match target {
        FindingNavigationTarget::Part { part_id, board_id } => {
            let b = doc.boards.iter().find(|b| b.id == *board_id)?;
            if !b.part_ids.contains(part_id) {
                return None;
            }
            let p = doc.parts.iter().find(|p| p.id == *part_id)?;
            include_layout_part_bounds(doc, scene, p, &mut bounds);
        }
        FindingNavigationTarget::Matrix {
            matrix_id,
            board_id,
        } => {
            let b = doc.boards.iter().find(|b| b.id == *board_id)?;
            let m = doc.matrices.iter().find(|m| {
                m.id == *matrix_id && m.part_ids.iter().any(|id| b.part_ids.contains(id))
            })?;
            for p in doc
                .parts
                .iter()
                .filter(|p| b.part_ids.contains(&p.id) && m.part_ids.contains(&p.id))
            {
                include_layout_part_bounds(doc, scene, p, &mut bounds);
            }
            include_matrix_cell_bounds(doc, scene, m, &mut bounds);
        }
        FindingNavigationTarget::Outline { board_id }
        | FindingNavigationTarget::Board { board_id } => {
            include_board_contours(doc, scene, board_id, &mut bounds);
        }
        FindingNavigationTarget::MechanicalLayer { .. } | FindingNavigationTarget::Body { .. } => {
            return None;
        }
    }
    let (x0, x1, y0, y1) = bounds?;
    Some((x0 - 12.0, x1 + 12.0, y0 - 12.0, y1 + 12.0))
}

pub fn selected_part_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    selected_ids: &[String],
) -> Option<(f64, f64, f64, f64)> {
    if selected_ids.is_empty() {
        return None;
    }
    let b = doc.boards.iter().find(|b| b.id == board_id)?;
    let mut bounds = None;
    for p in doc
        .parts
        .iter()
        .filter(|p| selected_ids.contains(&p.id) && b.part_ids.contains(&p.id))
    {
        include_layout_part_bounds(doc, scene, p, &mut bounds);
    }
    bounds
}

pub fn finding_marker_bounds(
    scene: &SceneDelta,
    finding_id: &str,
    board_id: &str,
) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = None;
    for pt in scene
        .finding_markers
        .iter()
        .filter(|m| m.finding_id == finding_id && m.board_id == board_id)
        .flat_map(|m| m.contours.iter())
        .flat_map(|c| c.points.iter())
        .filter(|p| p.x.is_finite() && p.y.is_finite())
    {
        include_point(&mut bounds, *pt);
    }
    let (x0, x1, y0, y1) = bounds?;
    Some((x0 - 12.0, x1 + 12.0, y0 - 12.0, y1 + 12.0))
}

pub fn finding_navigation_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    finding_id: &str,
    target: &FindingNavigationTarget,
) -> Option<(f64, f64, f64, f64)> {
    finding_marker_bounds(scene, finding_id, target_board_id(target))
        .or_else(|| layout_navigation_bounds(doc, scene, target))
}

pub fn layout_canvas_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
) -> Option<(f64, f64, f64, f64)> {
    let board = doc.boards.iter().find(|b| b.id == board_id)?;
    let mut bounds = None;
    include_board_contours(doc, scene, board_id, &mut bounds);
    let visible: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let parts: BTreeMap<_, _> = doc.parts.iter().map(|p| (p.id.as_str(), p)).collect();
    let defs: BTreeMap<_, _> = doc.definitions.iter().map(|d| (d.id.as_str(), d)).collect();
    let xforms: BTreeMap<_, _> = scene
        .transforms
        .iter()
        .map(|t| (t.id.as_str(), t.pose))
        .collect();
    let matrices: Vec<_> = doc
        .matrices
        .iter()
        .filter(|m| {
            m.board_id.as_deref().is_none_or(|o| o == board_id)
                || m.part_ids.iter().any(|id| visible.contains(id.as_str()))
        })
        .collect();
    let mut matrix_caps = BTreeMap::new();
    for m in &matrices {
        let Some(proj) = scene.matrix_scenes.iter().find(|p| p.matrix_id == m.id) else {
            continue;
        };
        for c in proj.cells.iter().filter(|c| c.enabled) {
            if let Some(mid) = c.member_id.as_deref().filter(|id| visible.contains(id)) {
                let part = parts.get(mid).copied();
                let def = part
                    .and_then(|p| defs.get(p.definition_id.as_str()).copied())
                    .or_else(|| defs.get(m.definition_id.as_str()).copied());
                let size = part
                    .and_then(|p| p.keycap)
                    .or_else(|| def.and_then(|d| d.keycap))
                    .unwrap_or(Vec2 {
                        x: (m.pitch.x - m.edge_gap.map_or(1.0, |g| g.x)).max(1.0),
                        y: (m.pitch.y - m.edge_gap.map_or(1.0, |g| g.y)).max(1.0),
                    });
                matrix_caps.insert(mid, size);
            } else {
                include_rotated_rect(&mut bounds, c.pose, m.pitch);
            }
        }
    }
    for p in doc.parts.iter().filter(|p| visible.contains(p.id.as_str())) {
        let pose = xforms.get(p.id.as_str()).copied().unwrap_or(p.pose);
        include_point(&mut bounds, pose.at);
        let def = defs.get(p.definition_id.as_str()).copied();
        let cap = def
            .is_some_and(|d| matches!(d.kind, PartKind::Switch))
            .then(|| {
                matrix_caps
                    .get(p.id.as_str())
                    .copied()
                    .or(p.keycap)
                    .or_else(|| def.and_then(|d| d.keycap))
            })
            .flatten();
        if let Some(size) = cap {
            include_rotated_rect(&mut bounds, pose, size);
        } else if let Some(d) = def {
            for pt in &d.courtyard {
                include_local_point(&mut bounds, pose, false, *pt);
            }
        }
    }
    let (x0, x1, y0, y1) = bounds.unwrap_or((-35.0, 35.0, -25.0, 25.0));
    Some((x0 - 12.0, x1 + 12.0, y0 - 12.0, y1 + 12.0))
}

pub fn aspect_bounds(bounds: (f64, f64, f64, f64), surface: (f64, f64)) -> (f64, f64, f64, f64) {
    let (x0, x1, y0, y1) = bounds;
    let ratio = surface.0.max(1.0) / surface.1.max(1.0);
    let w = (x1 - x0).max((y1 - y0) * ratio);
    let h = (y1 - y0).max((x1 - x0) / ratio);
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    (cx - w * 0.5, cx + w * 0.5, cy - h * 0.5, cy + h * 0.5)
}

pub fn layout_camera_basis(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    surface: (f64, f64),
) -> Option<CameraBasis> {
    Some(CameraBasis {
        bounds: aspect_bounds(layout_canvas_bounds(doc, scene, board_id)?, surface),
        surface,
    })
}

fn include_layout_part_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    part: &Part,
    bounds: &mut Option<(f64, f64, f64, f64)>,
) {
    let pose = scene
        .transforms
        .iter()
        .find(|t| t.id == part.id)
        .map_or(part.pose, |t| t.pose);
    let def = doc.definitions.iter().find(|d| d.id == part.definition_id);
    if let Some(d) = def.filter(|d| !d.courtyard.is_empty()) {
        for pt in &d.courtyard {
            include_local_point(bounds, pose, matches!(part.side, Side::Back), *pt);
        }
    } else {
        include_point(bounds, pose.at);
    }
    if let Some(size) = part.keycap.or_else(|| def.and_then(|d| d.keycap)) {
        include_rotated_rect(bounds, pose, size);
    }
}

fn include_matrix_cell_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    m: &Matrix,
    bounds: &mut Option<(f64, f64, f64, f64)>,
) {
    let Some(proj) = scene.matrix_scenes.iter().find(|p| p.matrix_id == m.id) else {
        return;
    };
    for c in proj.cells.iter().filter(|c| c.enabled) {
        let part = c
            .member_id
            .as_deref()
            .and_then(|id| doc.parts.iter().find(|p| p.id == id));
        let def = part
            .and_then(|p| doc.definitions.iter().find(|d| d.id == p.definition_id))
            .or_else(|| doc.definitions.iter().find(|d| d.id == m.definition_id));
        let size = part
            .and_then(|p| p.keycap)
            .or_else(|| def.and_then(|d| d.keycap))
            .unwrap_or(Vec2 {
                x: (m.pitch.x - m.edge_gap.map_or(1.0, |g| g.x)).max(1.0),
                y: (m.pitch.y - m.edge_gap.map_or(1.0, |g| g.y)).max(1.0),
            });
        include_rotated_rect(bounds, c.pose, size);
    }
}

fn include_board_contours(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    bounds: &mut Option<(f64, f64, f64, f64)>,
) {
    if let Some(b) = scene.board_contours.iter().find(|b| b.board_id == board_id) {
        for pt in b.contours.iter().flat_map(|c: &Contour| &c.points) {
            include_point(bounds, *pt);
        }
    } else if doc.boards.len() == 1 {
        for pt in scene.contours.iter().flat_map(|c| &c.points) {
            include_point(bounds, *pt);
        }
    }
}

fn include_rotated_rect(bounds: &mut Option<(f64, f64, f64, f64)>, pose: Pose2, size: Vec2) {
    let (hx, hy) = (size.x / 2.0, size.y / 2.0);
    for pt in [
        Vec2 { x: -hx, y: -hy },
        Vec2 { x: -hx, y: hy },
        Vec2 { x: hx, y: -hy },
        Vec2 { x: hx, y: hy },
    ] {
        include_local_point(bounds, pose, false, pt);
    }
}

fn include_local_point(
    bounds: &mut Option<(f64, f64, f64, f64)>,
    pose: Pose2,
    mirrored: bool,
    pt: Vec2,
) {
    let lx = if mirrored { -pt.x } else { pt.x };
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    include_point(
        bounds,
        Vec2 {
            x: pose.at.x + lx * cos - pt.y * sin,
            y: pose.at.y + lx * sin + pt.y * cos,
        },
    );
}

fn include_point(bounds: &mut Option<(f64, f64, f64, f64)>, pt: Vec2) {
    *bounds = Some(bounds.map_or((pt.x, pt.x, pt.y, pt.y), |(x0, x1, y0, y1)| {
        (x0.min(pt.x), x1.max(pt.x), y0.min(pt.y), y1.max(pt.y))
    }));
}

pub fn target_board_id(target: &FindingNavigationTarget) -> &str {
    match target {
        FindingNavigationTarget::Outline { board_id }
        | FindingNavigationTarget::MechanicalLayer { board_id, .. }
        | FindingNavigationTarget::Part { board_id, .. }
        | FindingNavigationTarget::Matrix { board_id, .. }
        | FindingNavigationTarget::Body { board_id, .. }
        | FindingNavigationTarget::Board { board_id } => board_id,
    }
}

pub fn target_has_live_layout_destination(
    target: &FindingNavigationTarget,
    doc: &ProjectDoc,
) -> bool {
    let bid = target_board_id(target);
    let Some(b) = doc.boards.iter().find(|b| b.id == bid) else {
        return false;
    };
    match target {
        FindingNavigationTarget::Outline { .. } | FindingNavigationTarget::Board { .. } => true,
        FindingNavigationTarget::Part { part_id, .. } => {
            b.part_ids.contains(part_id) && doc.parts.iter().any(|p| p.id == *part_id)
        }
        FindingNavigationTarget::Matrix { matrix_id, .. } => doc.matrices.iter().any(|m| {
            m.id == *matrix_id
                && m.board_id.as_deref().is_none_or(|o| o == bid)
                && m.part_ids.iter().any(|id| b.part_ids.contains(id))
        }),
        FindingNavigationTarget::Body { .. } | FindingNavigationTarget::MechanicalLayer { .. } => {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{AcceptedSnapshot, ReadModel, SessionEpoch};
    use boardstudio_model::model::Board;

    #[test]
    fn focused_finding_is_current_only_for_its_layout_snapshot_and_scope() {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 2,
            document_id: "nav".into(),
            board_id: "b".into(),
            instance_id: None,
        };
        let focused = FocusedFinding {
            scope: scope.clone(),
            token: SnapshotToken(3),
            revision: 5,
            finding_id: "f".into(),
            navigation_id: next_navigation_id(None),
        };
        assert_eq!(focused.navigation_id, 0);
        assert_eq!(next_navigation_id(Some(&focused)), 1);

        let renewed_scope = Scope {
            scope_epoch: scope.scope_epoch + 1,
            ..scope.clone()
        };
        for (workspace, scope, token, revision, board, expected) in [
            (Workspace::Layout, &scope, 3, 5, "b", true),
            (Workspace::Pcb, &scope, 3, 5, "b", false),
            (Workspace::Layout, &renewed_scope, 3, 5, "b", false),
            (Workspace::Layout, &scope, 4, 5, "b", false),
            (Workspace::Layout, &scope, 3, 6, "b", false),
            (Workspace::Layout, &scope, 3, 5, "other", false),
        ] {
            assert_eq!(
                is_current_finding(
                    &focused,
                    workspace,
                    Some(scope),
                    Some(SnapshotToken(token)),
                    Some(revision),
                    board
                ),
                expected
            );
        }
    }

    #[test]
    fn destination_fit_rejects_stale_owner_and_clamps_zoom() {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "d".into(),
            board_id: "b".into(),
            instance_id: None,
        };
        let dest = Destination::Layout(TreeContext::Outline {
            board_id: "b".into(),
        });
        let expected = NavigationOwner {
            workspace: Workspace::Layout,
            scope: scope.clone(),
            token: SnapshotToken(2),
            revision: 3,
            destination: dest.clone(),
        };
        let live = LiveNavigationOwner {
            workspace: Workspace::Layout,
            scope: Some(scope),
            token: Some(SnapshotToken(2)),
            revision: Some(3),
            destinations: vec![dest],
        };
        let fit = destination_camera_fit(
            &expected,
            &live,
            (-50.0, 50.0, -50.0, 50.0),
            (-10.0, 10.0, -10.0, 10.0),
            (800.0, 600.0),
        )
        .expect("fit");
        assert!((0.15..=8.0).contains(&fit.zoom));
        let mut stale = live;
        stale.scope.as_mut().unwrap().scope_epoch = 2;
        assert!(
            destination_camera_fit(
                &expected,
                &stale,
                (-50.0, 50.0, -50.0, 50.0),
                (-10.0, 10.0, -10.0, 10.0),
                (800.0, 600.0)
            )
            .is_none()
        );
    }

    #[test]
    fn presented_findings_deduplicates_and_sorts_by_severity() {
        let mut doc = ProjectDoc::empty("d", "P");
        doc.boards.push(Board {
            id: "b1".into(),
            name: "Main".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let findings = vec![
            Finding {
                id: "a:feature:dup".into(),
                severity: Severity::Warning,
                scope: FindingScope::Layout,
                message: "W".into(),
                target_ids: vec!["b1".into()],
            },
            Finding {
                id: "b:feature:dup".into(),
                severity: Severity::Warning,
                scope: FindingScope::Layout,
                message: "W".into(),
                target_ids: vec!["b1".into()],
            },
            Finding {
                id: "e1".into(),
                severity: Severity::Error,
                scope: FindingScope::Layout,
                message: "E".into(),
                target_ids: vec!["b1".into()],
            },
        ];
        let out = presented_findings(&findings, &doc);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].severity, Severity::Error);
        assert_eq!(grouped_findings(&findings, &doc)[0].label, "Main");
    }

    #[test]
    fn aspect_bounds_expands_without_cropping() {
        let b = aspect_bounds((0.0, 100.0, 0.0, 50.0), (100.0, 100.0));
        assert_eq!(b, (0.0, 100.0, -25.0, 75.0));
    }

    fn finding(id: &str, targets: &[&str]) -> Finding {
        Finding {
            id: id.into(),
            severity: Severity::Warning,
            scope: FindingScope::Layout,
            message: "m".into(),
            target_ids: targets.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    /// Board `b` with a loose part `p1`, matrix `m` (named Thumb) owning `m/r0c0`, and an outline `o1`.
    fn navigable_document() -> ProjectDoc {
        use boardstudio_web_runtime::test_support::TestDoc;
        TestDoc::new("nav")
            .board("b", &["p1", "m/r0c0"])
            .board("other", &[])
            .part("p1", 0.0, 0.0)
            .part("m/r0c0", 20.0, 0.0)
            .with(|document| {
                document.boards[0].outline_ids = vec!["o1".into()];
                document.outline = serde_json::from_value(serde_json::json!([{
                    "kind": "polygon", "id": "o1", "operation": "add",
                    "points": [{"x": 0.0, "y": 0.0}, {"x": 1.0, "y": 0.0}, {"x": 1.0, "y": 1.0}]
                }]))
                .expect("outline fixture");
                document.matrices = serde_json::from_value(serde_json::json!([{
                    "id": "m", "name": "Thumb", "rows": 1, "columns": 1,
                    "pitch": {"x": 19.0, "y": 19.0}, "origin": {"x": 0.0, "y": 0.0},
                    "definitionId": "switch:base", "boardId": "b", "partIds": ["m/r0c0"]
                }]))
                .expect("matrix fixture");
            })
            .build()
    }

    #[test]
    fn finding_return_can_restore_a_live_outline_without_a_selected_part() {
        use crate::{state::LayoutOwnerIdentity, tree::ScopedTreeContext};
        use boardstudio_web_runtime::test_support::empty_scene;
        use std::sync::Arc;

        let document = navigable_document();
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: document.id.clone(),
            board_id: "b".into(),
            instance_id: None,
        };
        let accepted = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: scope.session_epoch,
            scene: empty_scene(document.revision),
            document: Arc::new(document),
        };
        let owner = LayoutOwnerIdentity {
            scope: Some(scope.clone()),
            token: Some(accepted.token),
            revision: Some(accepted.document.revision),
            workspace: Workspace::Layout,
        };
        let model = ReadModel {
            accepted: Some(accepted),
            active_board_id: scope.board_id.clone(),
            ..ReadModel::default()
        };
        let destination = ScopedTreeContext {
            scope: scope.clone(),
            context: layout_finding_context(
                &model,
                &FindingNavigationTarget::Part {
                    board_id: scope.board_id.clone(),
                    part_id: "p1".into(),
                },
            )
            .expect("the finding targets a live component"),
        };
        let target = LayoutFindingReturnTarget {
            owner: owner.clone(),
            selection: ScopedTreeContext {
                scope: scope.clone(),
                context: TreeContext::Outline {
                    board_id: scope.board_id,
                },
            },
            destination: destination.context.clone(),
        };
        assert!(layout_finding_return_is_current(
            &model,
            &owner,
            Some(&destination),
            &target
        ));
        assert!(!layout_finding_return_is_current(
            &model,
            &owner,
            Some(&target.selection),
            &target
        ));
    }

    #[test]
    fn findings_resolve_to_the_most_specific_target_across_workspaces() {
        let document = navigable_document();
        let target =
            |targets: &[&str]| finding_navigation_target(&finding("f", targets), &document);
        let board = |id: &str| id.to_owned();

        assert_eq!(
            target(&["o1", "p1", "b"]),
            Some(FindingNavigationTarget::Outline {
                board_id: board("b")
            })
        );
        assert_eq!(
            target(&["m", "b"]),
            Some(FindingNavigationTarget::Matrix {
                board_id: board("b"),
                matrix_id: "m".into()
            })
        );
        assert_eq!(
            target(&["p1", "m", "b"]),
            Some(FindingNavigationTarget::Part {
                board_id: board("b"),
                part_id: "p1".into()
            })
        );
        assert_eq!(
            target(&["other"]),
            Some(FindingNavigationTarget::Board {
                board_id: board("other")
            })
        );
        assert_eq!(target(&["nowhere"]), None);

        // A mechanical layer on the finding wins over every document target.
        let layers = ["layer-1".to_owned()];
        assert_eq!(
            finding_navigation_target_with_layers(
                &finding("f", &["p1", "layer-1"]),
                &document,
                "b",
                &layers
            ),
            Some(FindingNavigationTarget::MechanicalLayer {
                board_id: board("b"),
                layer_id: "layer-1".into()
            })
        );
        assert_eq!(
            finding_navigation_target_with_layers(&finding("f", &["p1"]), &document, "b", &layers),
            target(&["p1"])
        );

        // Labels carry the target's identity, whatever sentence frames it.
        let part_label =
            finding_target_label(&finding("f", &["p1"]), &document).expect("part label");
        assert!(
            part_label.contains("P1") && part_label.contains("MX switch"),
            "{part_label}"
        );
        assert_eq!(
            finding_target_label(&finding("f", &["m"]), &document).as_deref(),
            Some("Thumb")
        );
    }

    #[test]
    fn only_targets_with_live_layout_geometry_can_be_focused_on_the_layout_canvas() {
        let document = navigable_document();
        let part = |part_id: &str| FindingNavigationTarget::Part {
            board_id: "b".into(),
            part_id: part_id.into(),
        };
        assert!(target_has_live_layout_destination(&part("p1"), &document));
        assert!(!target_has_live_layout_destination(
            &part("gone"),
            &document
        ));
        assert!(!target_has_live_layout_destination(
            &FindingNavigationTarget::Part {
                board_id: "missing".into(),
                part_id: "p1".into()
            },
            &document
        ));
        let matrix = FindingNavigationTarget::Matrix {
            board_id: "b".into(),
            matrix_id: "m".into(),
        };
        assert!(target_has_live_layout_destination(&matrix, &document));
        assert!(!target_has_live_layout_destination(
            &FindingNavigationTarget::Matrix {
                board_id: "other".into(),
                matrix_id: "m".into()
            },
            &document
        ));
        assert!(target_has_live_layout_destination(
            &FindingNavigationTarget::Outline {
                board_id: "b".into()
            },
            &document
        ));
        // Case geometry has no layout destination.
        let body = FindingNavigationTarget::Body {
            board_id: "b".into(),
            body_id: "x".into(),
        };
        assert!(!target_has_live_layout_destination(&body, &document));
        assert_eq!(target_board_id(&body), "b");
    }
}
