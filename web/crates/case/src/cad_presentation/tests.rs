use super::auto_generation::*;
use super::panel::*;
use super::test_support::{
    collect_texts, component, contains_rendered_text, element_attr, publishes_text,
};
use super::*;
use crate::case_generation_lifecycle::{
    AutomaticCaseGeneration, CaseGenerationOwner, CaseSceneFidelity,
};
use crate::case_preview::{NativePreviewSnapshot, accept_native_preview, capture_native_preview};
use crate::model_delivery::{ModelDeliveryRows, ModelFailure};
use crate::runtime::{CadScene, Runtime};
use crate::selection::SelectionAdapter;
use crate::{ResolvedAppearance, WorkspaceState, use_test_case_generation_state};
use boardstudio_application::{AcceptedSnapshot, Durability, GenerationStatus, Scope};
use boardstudio_model::model::{
    PcbModel, PcbPreview, Pose2, PreparedCaseAssemblyIR, Side, Vec2, Vec3,
};
use boardstudio_web_runtime::test_support::{TestDoc, new_native_runtime};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    store::{NativeCasePreviewSlice, PreviewSlices, PtrRc, use_app_store_test_provider},
};
use boardstudio_web_ui_shared::viewport_3d::{AssemblyView, RenderMode};
use dioxus::core::{DynamicNode, TemplateAttribute, TemplateNode, VirtualDom};
use std::cell::Cell;
use std::rc::Rc;

fn use_panel_host_contexts() -> AppStore {
    let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    let workspace = use_signal(|| Workspace::Case);
    use_context_provider(|| WorkspaceState(workspace));
    use_context_provider(|| store.instance_selection);
    let selected = use_signal(|| None);
    let anchor = use_signal(|| None);
    use_context_provider(|| SelectionAdapter::new(selected, anchor));
    let appearance = use_memo(|| "dark");
    use_context_provider(|| ResolvedAppearance(appearance));
    use_test_case_generation_state();
    crate::workspace::use_case_workspace_state();
    store
}

fn use_test_case_actions(
    automatic_generation: Signal<AutomaticCaseGeneration>,
    generation_owner: Option<CaseGenerationOwner>,
    generation_ready: bool,
    generation_busy: bool,
) -> CaseActions {
    let on_generate = use_callback(|()| {});
    let on_cancel = use_callback(|()| {});
    let on_export = use_callback(|_| {});
    let on_toggle_live_preview = use_callback(|_| {});
    CaseActions {
        automatic_generation,
        generation_owner,
        generation_ready,
        generation_busy,
        saved: true,
        generation_enabled: false,
        has_reusable_result: false,
        mechanical_exports: None,
        export_current: false,
        current_scene: None,
        title: "Case".to_owned(),
        on_generate,
        on_cancel,
        on_export,
        on_toggle_live_preview,
    }
}

#[component]
fn PreviewHost(slices: PtrRc<Cell<Option<PreviewSlices>>>) -> Element {
    slices.0.set(Some(use_panel_host_contexts().previews));
    let automatic_generation = use_signal(AutomaticCaseGeneration::new);
    let actions = use_test_case_actions(automatic_generation, None, false, false);
    rsx! {
        CasePanelBody {
            actions: CasePanelBodyActions(actions),
            show_inline_controls: false,
        }
    }
}

/// Markers for one template node's rendered children, flattening `if`/`for`
/// fragments and naming components, so toggling the transient overlay can be
/// compared against the flex-flow siblings around it.
fn root_markers(node: &VNode, tpl: &TemplateNode) -> Vec<String> {
    match tpl {
        TemplateNode::Element { tag, attrs, .. } => vec![format!(
            "{tag}#{}",
            element_attr(node, attrs, "class").unwrap_or_default()
        )],
        TemplateNode::Text { text } => vec![format!("text:{text}")],
        TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
            DynamicNode::Text(text) => vec![format!("text:{}", text.value)],
            DynamicNode::Placeholder(_) => vec![],
            DynamicNode::Component(child) => vec![format!(
                "component:{}",
                child.name.rsplit("::").next().unwrap_or(child.name)
            )],
            DynamicNode::Fragment(nodes) => nodes
                .iter()
                .flat_map(|node| {
                    node.template
                        .roots
                        .iter()
                        .flat_map(|root| root_markers(node, root))
                        .collect::<Vec<_>>()
                })
                .collect(),
        },
    }
}

fn find_in_vnode<T>(
    dom: &VirtualDom,
    node: &VNode,
    roots: &[TemplateNode],
    visit: &mut impl FnMut(&VNode, &str, &[TemplateAttribute], &[TemplateNode]) -> Option<T>,
) -> Option<T> {
    for root in roots {
        let found = match root {
            TemplateNode::Element {
                tag,
                attrs,
                children,
                ..
            } => visit(node, tag, attrs, children)
                .or_else(|| find_in_vnode(dom, node, children, visit)),
            TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                DynamicNode::Component(child) => {
                    child.mounted_scope(*id, node, dom).and_then(|scope| {
                        let root = scope.root_node();
                        find_in_vnode(dom, root, root.template.roots, visit)
                    })
                }
                DynamicNode::Fragment(nodes) => nodes
                    .iter()
                    .find_map(|child| find_in_vnode(dom, child, child.template.roots, visit)),
                _ => None,
            },
            TemplateNode::Text { .. } => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Markers for the direct children of `section[aria-label="Case assembly"]`.
fn flow_markers(dom: &VirtualDom, node: &VNode) -> Option<Vec<String>> {
    find_in_vnode(
        dom,
        node,
        node.template.roots,
        &mut |n, tag, attrs, children| {
            (tag == "section"
                && element_attr(n, attrs, "aria-label").as_deref() == Some("Case assembly"))
            .then(|| children.iter().flat_map(|c| root_markers(n, c)).collect())
        },
    )
}

/// Markers for the in-flow children only; the transient overlay is absolute.
fn flex_flow_markers(markers: &[String]) -> Vec<&String> {
    markers
        .iter()
        .filter(|marker| !marker.contains("absolute"))
        .collect()
}

#[derive(Debug, PartialEq)]
struct OverlayBanner {
    tag: String,
    role: Option<String>,
    live: Option<String>,
    texts: Vec<String>,
}

fn collect_banners(
    dom: &VirtualDom,
    node: &VNode,
    roots: &[TemplateNode],
    in_overlay: bool,
    out: &mut Vec<OverlayBanner>,
) {
    for root in roots {
        match root {
            TemplateNode::Element {
                tag,
                attrs,
                children,
                ..
            } => {
                let overlay_here = in_overlay
                    || element_attr(node, attrs, "class")
                        .is_some_and(|class| class.contains("absolute inset-x-3"));
                if overlay_here && (*tag == "p" || *tag == "button") {
                    let mut banner = OverlayBanner {
                        tag: (*tag).to_owned(),
                        role: element_attr(node, attrs, "role"),
                        live: element_attr(node, attrs, "aria-live"),
                        texts: Vec::new(),
                    };
                    collect_texts(dom, node, children, &mut banner.texts);
                    out.push(banner);
                } else {
                    collect_banners(dom, node, children, overlay_here, out);
                }
            }
            TemplateNode::Text { .. } => {}
            TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                DynamicNode::Component(child) => {
                    if let Some(scope) = child.mounted_scope(*id, node, dom) {
                        let root = scope.root_node();
                        collect_banners(dom, root, root.template.roots, in_overlay, out);
                    }
                }
                DynamicNode::Fragment(nodes) => {
                    for node in nodes {
                        collect_banners(dom, node, node.template.roots, in_overlay, out);
                    }
                }
                _ => {}
            },
        }
    }
}

fn overlay_banners(dom: &VirtualDom, node: &VNode) -> Vec<OverlayBanner> {
    let mut out = Vec::new();
    collect_banners(dom, node, node.template.roots, false, &mut out);
    out
}

struct StatusLine {
    class: String,
    role: Option<String>,
    live: Option<String>,
    mode: Option<String>,
}

fn status_line(dom: &VirtualDom, node: &VNode) -> Option<StatusLine> {
    find_in_vnode(dom, node, node.template.roots, &mut |n, tag, attrs, _| {
        let class = element_attr(n, attrs, "class").unwrap_or_default();
        let mode = element_attr(n, attrs, "data-cad-preview-mode");
        (tag == "p" && mode.is_some()).then(|| StatusLine {
            class,
            role: element_attr(n, attrs, "role"),
            live: element_attr(n, attrs, "aria-live"),
            mode,
        })
    })
}

struct MountedPreviewHost {
    runtime: Rc<Runtime>,
    dom: VirtualDom,
    slices: PreviewSlices,
    preview: Rc<NativePreviewSnapshot>,
    snapshot: AcceptedSnapshot,
    scope: Scope,
}

fn mount_preview_host(doc_id: &str, models: Vec<PcbModel>) -> MountedPreviewHost {
    let runtime = new_native_runtime();
    let document = TestDoc::new(doc_id)
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let preview = test_preview(&snapshot, &scope, models);
    let slices = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        PreviewHost,
        PreviewHostProps {
            slices: slices.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    // Drive one store signal at a time so a different preview notification
    // cannot hide a missing subscription in CasePanelBody.
    runtime.unsubscribe();
    let slices = slices.0.get().unwrap();
    MountedPreviewHost {
        runtime,
        dom,
        slices,
        preview,
        snapshot,
        scope,
    }
}

fn test_preview(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    models: Vec<PcbModel>,
) -> Rc<NativePreviewSnapshot> {
    let capture = capture_native_preview(snapshot, scope, 1, "case-preview".into()).unwrap();
    let preview = PcbPreview {
        revision: snapshot.document.revision,
        thickness: 1.6,
        contours: capture.contours.clone(),
        surfaces: vec![],
        holes: vec![],
        models,
        diagnostics: vec![],
    };
    Rc::new(accept_native_preview(capture, preview).unwrap())
}

#[derive(Clone, Copy)]
struct MountedCaseState {
    store: AppStore,
    automatic: Signal<AutomaticCaseGeneration>,
    selection: crate::shared_viewer::CaseSelection,
    selected_context: Signal<Option<boardstudio_web_ui_model::tree::ScopedTreeContext>>,
}

#[component]
fn WorkspaceHost(state: PtrRc<Cell<Option<MountedCaseState>>>) -> Element {
    let mut store = use_panel_host_contexts();
    use_hook(move || store.workspace.set(Workspace::Case));
    let mut automatic = use_context::<crate::CaseGenerationState>().automatic;
    use_hook(move || automatic.write().set_enabled(false));
    use_context_provider(|| store.panels);
    let actions = boardstudio_web_ui_shared::workbench_actions::WorkbenchActions {
        select_tree: use_callback(|_| {}),
        navigate: use_callback(|_| {}),
        nudge_tree: use_callback(|_| {}),
        browse_parts: use_callback(|()| {}),
        select_module: use_callback(|_| {}),
    };
    use_context_provider(|| actions);
    state.0.set(Some(MountedCaseState {
        store,
        automatic,
        selection: use_context::<crate::workspace::CaseWorkspaceState>().selection(),
        selected_context: use_context::<SelectionAdapter>().selected_context,
    }));
    rsx! { crate::workspace::CaseWorkspace {} }
}

fn flush_case(dom: &mut VirtualDom) {
    for _ in 0..4 {
        dom.render_immediate_to_vec();
        let mut work = std::pin::pin!(dom.wait_for_work());
        let _ = std::future::Future::poll(
            work.as_mut(),
            &mut std::task::Context::from_waker(std::task::Waker::noop()),
        );
    }
    dom.render_immediate_to_vec();
}

fn mount_workspace(runtime: &Rc<Runtime>) -> (VirtualDom, MountedCaseState) {
    let state = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        WorkspaceHost,
        WorkspaceHostProps {
            state: state.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    (dom, state.0.get().unwrap())
}

fn preview_mode(dom: &VirtualDom) -> String {
    status_line(dom, dom.base_scope().root_node())
        .unwrap()
        .mode
        .unwrap()
}

fn exact_test_scene(snapshot: AcceptedSnapshot, scope: Scope) -> Rc<CadScene> {
    let revision = snapshot.document.revision;
    Rc::new(CadScene {
        scope,
        token: snapshot.token,
        snapshot,
        result: boardstudio_web_host::cad_jobs::CadResult {
            revision,
            ..Default::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: None,
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    })
}

#[test]
fn cold_case_builds_once_per_scene_and_ignores_unrelated_ticks() {
    use crate::case_viewport::SCENE_BUILDS;
    use crate::workspace::WORKSPACE_RENDERS;
    use boardstudio_web_ui_shared::panels::PanelSide;

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-cold-churn")
        .board("board", &["sw1"])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .switch_definition()
        .part("sw1", 20., 20.)
        .with(|doc| {
            doc.mechanical = Some(boardstudio_web_runtime::test_support::default_mech_config(
                "board",
            ));
        })
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let preview = test_preview(&snapshot, &scope, vec![]);
    let counts = || {
        (
            WORKSPACE_RENDERS.with(Cell::get),
            PANEL_BUILDS.with(Cell::get),
            SCENE_BUILDS.with(Cell::get),
        )
    };
    let start = counts();
    let (
        mut dom,
        MountedCaseState {
            mut store,
            mut automatic,
            selection,
            mut selected_context,
        },
    ) = mount_workspace(&runtime);

    store
        .previews
        .native_case_preview
        .set(NativeCasePreviewSlice {
            pending: true,
            ..Default::default()
        });
    flush_case(&mut dom);
    store
        .previews
        .native_case_preview
        .set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview)),
            ..Default::default()
        });
    flush_case(&mut dom);
    let find_viewport =
        |dom: &VirtualDom| component(dom, dom.base_scope().root_node(), "CaseViewport");
    let initial_viewport =
        find_viewport(&dom).expect("the accepted PCB preview mounts the viewport");
    let settled = counts();
    assert!(
        settled.0 - start.0 <= 3 && settled.1 - start.1 <= 3,
        "{start:?} -> {settled:?}"
    );
    assert_eq!(
        settled.2 - start.2,
        1,
        "pending and ready PCB status reuse the same empty CAD scene"
    );
    assert_eq!(preview_mode(&dom), "none");

    for panel in [Some(PanelSide::Objects), None, Some(PanelSide::Inspector)] {
        store.panels.active.set(panel);
        store.return_workspace.set(Workspace::Keycaps);
        *store.previews.model_delivery_tick.write() += 1;
        flush_case(&mut dom);
    }
    runtime
        .select_parts(
            vec!["sw1".into()],
            vec![],
            boardstudio_application::SelectionMode::Replace,
        )
        .unwrap();
    flush_case(&mut dom);
    assert_eq!(
        counts(),
        settled,
        "raw selection has no tree context and the other notifications change no Case content"
    );

    let context = runtime
        .with_model(|model| boardstudio_web_ui_model::tree::context_for_part(model, "sw1"))
        .unwrap();
    selected_context.set(Some(boardstudio_web_ui_model::tree::ScopedTreeContext {
        scope: scope.clone(),
        context,
    }));
    flush_case(&mut dom);
    assert!(
        find_in_vnode(
            &dom,
            dom.base_scope().root_node(),
            dom.base_scope().root_node().template.roots,
            &mut |n, _, attrs, _| (element_attr(n, attrs, "aria-label").as_deref()
                == Some("Current selection"))
            .then_some(())
        )
        .is_some()
    );
    assert_eq!(counts().2, settled.2);

    // Exercise the display and selection consumers without changing the scene.
    let mut display = selection.display_value(&scope);
    display.set_color("pcb", "#123456");
    selection.save_display(&scope, display);
    selection.select_layer(scope.clone(), "pcb".into());
    assert!(publishes_text(&mut dom, "Part appearance"));
    let root = dom.base_scope().root_node();
    assert_eq!(
        find_in_vnode(&dom, root, root.template.roots, &mut |n, tag, attrs, _| {
            (tag == "input"
                && element_attr(n, attrs, "aria-label").as_deref() == Some("Part colour"))
            .then(|| element_attr(n, attrs, "value"))
            .flatten()
        })
        .as_deref(),
        Some("#123456"),
    );
    assert_eq!(find_viewport(&dom), Some(initial_viewport.clone()));
    assert_eq!(counts().2, settled.2);

    automatic.write().set_enabled(true);
    // Render the real live-preview toggle before running its generation task.
    dom.render_immediate_to_vec();
    assert_eq!(preview_mode(&dom), "fast-2.5d");
    assert_eq!(counts().2, settled.2 + 1);

    automatic.write().set_enabled(false);
    dom.render_immediate_to_vec();
    assert_eq!(preview_mode(&dom), "none");
    assert_eq!(find_viewport(&dom), Some(initial_viewport));
}

#[test]
fn pending_preview_toggle_keeps_transient_status_in_the_absolute_overlay() {
    let MountedPreviewHost {
        mut dom,
        mut slices,
        preview,
        ..
    } = mount_preview_host("case-pending-overlay", vec![]);

    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview.clone())),
        ..Default::default()
    });
    dom.render_immediate_to_vec();
    let find = |dom: &VirtualDom, name| component(dom, dom.base_scope().root_node(), name);
    let viewport = find(&dom, "CaseViewport").expect("the accepted preview mounts a viewport");
    let root = dom.base_scope().root_node();
    let baseline = flow_markers(&dom, root).expect("case assembly section");
    assert!(
        !baseline.iter().any(|marker| marker.contains("absolute")),
        "no overlay without transient banners: {baseline:?}"
    );
    assert_eq!(
        baseline
            .iter()
            .filter(|marker| marker.contains("sr-only"))
            .count(),
        1,
        "only assistive status copy remains alongside the viewport: {baseline:?}"
    );
    let status = status_line(&dom, root).expect("persistent status line");
    assert!(
        status.class.contains("sr-only"),
        "status must not reserve a visible strip: {}",
        status.class
    );
    assert_eq!(status.role.as_deref(), Some("status"));
    assert_eq!(status.live.as_deref(), Some("polite"));
    assert!(
        status.mode.is_some(),
        "data-cad-preview-mode hook is preserved"
    );
    assert!(overlay_banners(&dom, root).is_empty());

    // Toggling `pending` mounts the transient status inside the absolute
    // overlay; the flex-flow siblings and the viewport are untouched.
    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview.clone())),
        pending: true,
        ..Default::default()
    });
    // The pending copy is static template text, so it never surfaces as a text
    // mutation; the overlay walker below asserts it instead.
    dom.render_immediate_to_vec();
    let root = dom.base_scope().root_node();
    assert_eq!(
        overlay_banners(&dom, root),
        vec![OverlayBanner {
            tag: "p".into(),
            role: Some("status".into()),
            live: Some("polite".into()),
            texts: vec!["Preparing the accepted PCB preview…".into()],
        }]
    );
    let toggled = flow_markers(&dom, root).expect("case assembly section");
    assert!(
        toggled
            .iter()
            .any(|marker| marker.contains("absolute inset-x-3")),
        "transient status mounts in the overlay container: {toggled:?}"
    );
    assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&toggled));
    assert_eq!(find(&dom, "CaseViewport"), Some(viewport.clone()));

    // Toggling back unmounts the overlay without touching the flex flow.
    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview.clone())),
        ..Default::default()
    });
    dom.render_immediate_to_vec();
    let root = dom.base_scope().root_node();
    assert!(overlay_banners(&dom, root).is_empty());
    let restored = flow_markers(&dom, root).expect("case assembly section");
    assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&restored));
    assert_eq!(find(&dom, "CaseViewport"), Some(viewport.clone()));

    // The issue trigger stays available while its detail and retry action wait for the popover.
    let reason = "The PCB source no longer matches its saved digest.";
    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview)),
        error: Some(reason.into()),
        ..Default::default()
    });
    assert!(publishes_text(&mut dom, "1 error"));
    let root = dom.base_scope().root_node();
    let banners = overlay_banners(&dom, root);
    assert!(
        banners
            .iter()
            .all(|banner| banner.role.as_deref() != Some("alert")),
        "closed popover must not mount inline alerts: {banners:?}"
    );
    assert!(
        banners
            .iter()
            .any(|banner| banner.tag == "button"
                && banner.texts.iter().any(|text| text == "1 error")),
        "preview failure must expose the persistent popover trigger: {banners:?}"
    );
    let errored = flow_markers(&dom, root).expect("case assembly section");
    assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&errored));
    assert_eq!(find(&dom, "CaseViewport"), Some(viewport));
}

#[test]
fn panel_updates_preview_delivery_and_scene_without_remounting_the_viewport() {
    use crate::case_viewport::{SCENE_BUILDS, STAGE_BUILDS};

    let MountedPreviewHost {
        runtime,
        mut dom,
        mut slices,
        preview,
        snapshot,
        scope,
    } = mount_preview_host(
        "case-preview",
        vec![PcbModel {
            id: "model".into(),
            reference: "J1".into(),
            path: "connector.step".into(),
            pose: Pose2 {
                at: Vec2::default(),
                rotation: 0.,
            },
            side: Side::Front,
            offset: Vec3::default(),
            rotation: Vec3::default(),
            scale: Vec3 {
                x: 1.,
                y: 1.,
                z: 1.,
            },
        }],
    );
    let reason = "The PCB source no longer matches its saved digest.";
    slices.native_case_preview.set(NativeCasePreviewSlice {
        error: Some(reason.into()),
        ..Default::default()
    });
    assert!(publishes_text(&mut dom, "1 error"));

    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview.clone())),
        ..Default::default()
    });
    dom.render_immediate_to_vec();
    let find = |dom: &VirtualDom, name| component(dom, dom.base_scope().root_node(), name);
    let viewport = find(&dom, "CaseViewport").expect("the accepted preview mounts a viewport");
    assert!(viewport.0.is_some());
    assert!(find(&dom, "CaseCollisionChecks").is_none());

    let rows = ModelDeliveryRows {
        failures: vec![ModelFailure {
            reference: "J1".into(),
            reason: "Model unavailable".into(),
        }],
        ..Default::default()
    };
    runtime.set_native_model_delivery_test(&preview, rows.clone());
    *slices.model_delivery_tick.write() += 1;
    assert!(publishes_text(&mut dom, "Board models: 0 of 1 decoded"));
    flush_case(&mut dom);
    let counts = || {
        (
            PANEL_BUILDS.with(Cell::get),
            STAGE_BUILDS.with(Cell::get),
            SCENE_BUILDS.with(Cell::get),
        )
    };
    let settled = counts();
    runtime.set_native_model_delivery_test(&preview, rows);
    *slices.model_delivery_tick.write() += 1;
    flush_case(&mut dom);
    assert_eq!(
        counts(),
        settled,
        "equivalent delivery rows reuse the panel, stage and scene"
    );

    let scene = exact_test_scene(snapshot, scope);
    runtime.set_cad_scene_test(Some(scene.clone()));
    slices.cad_scene.set(Some(PtrRc(scene)));
    dom.render_immediate_to_vec();
    assert_eq!(preview_mode(&dom), "exact");
    assert!(find(&dom, "CaseCollisionChecks").is_none());
    assert_eq!(find(&dom, "CaseViewport"), Some(viewport));
}

#[component]
fn CameraBridgePreviewHost(
    slices: PtrRc<Cell<Option<PreviewSlices>>>,
    bridge_slot: PtrRc<Cell<Option<crate::shared_viewer::Viewport3dControlBridge>>>,
) -> Element {
    let bridge = boardstudio_web_ui_shared::viewport_3d::use_viewport_3d_bridge();
    bridge_slot.0.set(Some(bridge.clone()));
    use_context_provider(|| bridge);
    rsx! {
        PreviewHost { slices }
    }
}

#[test]
fn camera_revision_does_not_rebuild_the_case_viewport_stage() {
    use crate::case_viewport::STAGE_BUILDS;

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-camera-rev")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let preview = test_preview(&snapshot, &scope, Vec::new());
    let slices = PtrRc(Rc::new(Cell::new(None)));
    let bridge_slot = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        CameraBridgePreviewHost,
        CameraBridgePreviewHostProps {
            slices: slices.clone(),
            bridge_slot: bridge_slot.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    runtime.unsubscribe();
    let mut slices = slices.0.get().unwrap();
    slices.native_case_preview.set(NativeCasePreviewSlice {
        snapshot: Some(PtrRc(preview.clone())),
        ..Default::default()
    });
    flush_case(&mut dom);
    let built = STAGE_BUILDS.with(Cell::get);
    assert!(built > 0, "the accepted preview mounts the case stage");

    let bridge = bridge_slot
        .0
        .take()
        .expect("the preview host allocates a stage bridge");
    for _ in 0..8 {
        bridge.bump_camera_revision();
    }
    flush_case(&mut dom);
    assert_eq!(
        STAGE_BUILDS.with(Cell::get),
        built,
        "camera revisions must re-render camera-tracking overlays only, never the stage"
    );
}

#[component]
fn ToolDockHost(
    host_renders: PtrRc<Cell<usize>>,
    transient_cell: PtrRc<Cell<Option<Signal<TransientView>>>>,
) -> Element {
    host_renders.0.set(host_renders.0.get() + 1);
    let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    let workspace = use_signal(|| Workspace::Case);
    use_context_provider(|| WorkspaceState(workspace));
    use_context_provider(|| store.instance_selection);
    use_test_case_generation_state();
    let transient = use_signal(TransientView::default);
    transient_cell.0.set(Some(transient));
    use_context_provider(|| CaseTransientView(transient));
    // Standalone host: no `CaseActionsSlot` provider, so build test
    // actions directly like the panel hosts do.
    let automatic_generation = use_signal(AutomaticCaseGeneration::new);
    let actions = use_test_case_actions(automatic_generation, None, true, false);
    let dock = use_case_tool_dock(true, Some(&actions), &[]);
    rsx! { {dock} }
}

#[test]
fn case_tool_dock_menus_reflect_display_state_without_host_rerender() {
    let runtime = new_native_runtime();
    let document = TestDoc::new("case-tool-dock")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();

    let host_renders = PtrRc(Rc::new(Cell::new(0)));
    let transient_cell = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        ToolDockHost,
        ToolDockHostProps {
            host_renders: host_renders.clone(),
            transient_cell: transient_cell.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    for label in ["Display", "Build", "Camera"] {
        assert!(
            contains_rendered_text(&dom, label),
            "case dock shows {label}"
        );
    }
    assert!(!contains_rendered_text(&dom, "Live preview"));
    let (_, dock) =
        component(&dom, dom.base_scope().root_node(), "ToolDock").expect("Case toolbar mounts");
    let mut open_menu = dom
        .runtime()
        .consume_context::<boardstudio_web_ui_shared::tool_dock::ToolDockContext>(dock)
        .expect("tool dock exposes its current flyout")
        .open_menu;
    for (id, items) in [
        ("build", &["Live preview", "Update preview", "Generate"][..]),
        ("camera", &["Iso", "Top", "Bottom"][..]),
        ("display", &["Shaded", "Wireframe", "Hybrid", "Hidden"][..]),
    ] {
        open_menu.set(Some(id));
        flush_case(&mut dom);
        for item in items {
            assert!(contains_rendered_text(&dom, item), "{id} menu shows {item}");
        }
    }
    // Assembly items stay gated on generated bodies, matching the old shelf.
    for item in ["Assembled", "Exploded", "Section"] {
        assert!(
            !contains_rendered_text(&dom, item),
            "case dock hides {item} without generated bodies"
        );
    }
    let baseline_renders = host_renders.0.get();
    let mut transient = transient_cell
        .0
        .get()
        .expect("host provided CaseTransientView");

    // Slider drag changes neither the display menu DOM nor its host.
    transient.with_mut(|view| {
        view.section_position = 0.35;
        view.explode_amount = 0.6;
    });
    let slider_edits = dom.render_immediate_to_vec().edits;
    assert_eq!(
        host_renders.0.get(),
        baseline_renders,
        "slider drag must not re-render dock host"
    );
    assert!(
        slider_edits.is_empty(),
        "slider drag must not even dirty display menu DOM"
    );

    // Mode/assembly toggles update the display menu without re-rendering the host.
    transient.with_mut(|view| {
        view.assembly = AssemblyView::Section;
        view.mode = RenderMode::Wireframe;
        view.show_hidden = true;
    });
    let mode_edits = dom.render_immediate_to_vec().edits;
    assert_eq!(
        host_renders.0.get(),
        baseline_renders,
        "toggling Section/Wireframe/Hidden must not re-render dock host"
    );
    assert!(
        !mode_edits.is_empty(),
        "display menu leaf should reflect mode/assembly updates"
    );
}

#[test]
fn panel_groups_mechanical_blockers_in_one_persistent_popover() {
    use boardstudio_model::model::{Finding, Scope as FindingScope, Severity};

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-error-cap")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();

    #[component]
    fn ErrorCapHost() -> Element {
        use_panel_host_contexts();
        let findings: Rc<[Finding]> = Rc::from(
            (0..5)
                .map(|i| Finding {
                    id: format!("mechanical:err:{i}"),
                    severity: Severity::Error,
                    scope: FindingScope::Case,
                    message: format!("Error detail {i}"),
                    target_ids: vec![],
                })
                .collect::<Vec<_>>(),
        );
        let feedback = use_signal(|| Rc::from([]));
        let settings_state = crate::mechanical_settings::MechanicalSettingsState {
            generation_ready: false,
            status: None,
            source: None,
            extract_profile: None,
            scene: Some(crate::mechanical_settings::MechanicalSceneData {
                layers: Rc::from([]),
                gasket_supports: Rc::from([]),
                fit_parts: Rc::from([]),
                fit_parts_resolved: false,
                hardware_mounts: Rc::from([]),
                suggested_mounts: Rc::from([]),
                suggested_suspension_mounts: Rc::from([]),
                findings,
                assembly: None,
                quick_fixes: Rc::from([]),
            }),
            feedback,
            hole_error: None,
            retry_hole: use_callback(|()| {}),
            resolution_settled: true,
            hole: None,
            on_select_layer: use_callback(|_| {}),
            on_show_finding: use_callback(|_| {}),
        };
        let slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(settings_state);
        use_context_provider(|| crate::mechanical_settings::MechanicalSettingsSlot(slot));
        let automatic = use_signal(AutomaticCaseGeneration::new);
        let actions = use_test_case_actions(automatic, None, false, false);
        rsx! {
            CasePanelBody {
                actions: CasePanelBodyActions(actions),
                show_inline_controls: false,
            }
        }
    }

    let mut dom = VirtualDom::new(ErrorCapHost);
    dom.provide_root_context(runtime);
    dom.rebuild_to_vec();
    let banners = overlay_banners(&dom, dom.base_scope().root_node());
    let alerts: Vec<_> = banners
        .iter()
        .filter(|b| b.tag == "p" && b.role.as_deref() == Some("alert"))
        .collect();
    assert_eq!(
        alerts.len(),
        0,
        "closed popover must not mount inline alerts: {banners:?}"
    );
    assert!(
        banners
            .iter()
            .any(|b| b.tag == "button" && b.texts.iter().any(|t| t == "5 errors")),
        "expected one summary for all five errors: {banners:?}"
    );
}

/// Diagnostics label the panel shows for `warnings` Warning plus `errors` Error
/// scene findings at the given generation readiness.
fn diagnostics_banner_texts(generation_ready: bool, errors: usize, warnings: usize) -> Vec<String> {
    use boardstudio_model::model::{Finding, Scope as FindingScope, Severity};

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-warning-cap")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();

    #[component]
    fn WarningCapHost(generation_ready: bool, errors: usize, warnings: usize) -> Element {
        use_panel_host_contexts();
        let finding = |severity: Severity, kind: &str, i: usize| Finding {
            id: format!("mechanical:{kind}:{i}"),
            severity,
            scope: FindingScope::Case,
            message: format!("{kind} detail {i}"),
            target_ids: vec![],
        };
        let findings: Rc<[Finding]> = Rc::from(
            (0..errors)
                .map(|i| finding(Severity::Error, "error", i))
                .chain((0..warnings).map(|i| finding(Severity::Warning, "warn", i)))
                .collect::<Vec<_>>(),
        );
        let feedback = use_signal(|| Rc::from([]));
        let settings_state = crate::mechanical_settings::MechanicalSettingsState {
            generation_ready,
            status: None,
            source: None,
            extract_profile: None,
            scene: Some(crate::mechanical_settings::MechanicalSceneData {
                layers: Rc::from([]),
                gasket_supports: Rc::from([]),
                fit_parts: Rc::from([]),
                fit_parts_resolved: false,
                hardware_mounts: Rc::from([]),
                suggested_mounts: Rc::from([]),
                suggested_suspension_mounts: Rc::from([]),
                findings,
                assembly: None,
                quick_fixes: Rc::from([]),
            }),
            feedback,
            hole_error: None,
            retry_hole: use_callback(|()| {}),
            resolution_settled: true,
            hole: None,
            on_select_layer: use_callback(|_| {}),
            on_show_finding: use_callback(|_| {}),
        };
        let slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(settings_state);
        use_context_provider(|| crate::mechanical_settings::MechanicalSettingsSlot(slot));
        let automatic = use_signal(AutomaticCaseGeneration::new);
        let actions = use_test_case_actions(automatic, None, generation_ready, false);
        rsx! {
            CasePanelBody {
                actions: CasePanelBodyActions(actions),
                show_inline_controls: false,
            }
        }
    }

    let mut dom = VirtualDom::new_with_props(
        WarningCapHost,
        WarningCapHostProps {
            generation_ready,
            errors,
            warnings,
        },
    );
    dom.provide_root_context(runtime);
    dom.rebuild_to_vec();
    overlay_banners(&dom, dom.base_scope().root_node())
        .into_iter()
        .filter(|banner| banner.tag == "button")
        .flat_map(|banner| banner.texts)
        .collect()
}

#[test]
fn panel_surfaces_mechanical_warnings_without_any_error() {
    let texts = diagnostics_banner_texts(false, 0, 2);
    assert!(
        texts.iter().any(|t| t == "2 warnings"),
        "warnings alone must surface the diagnostics summary: {texts:?}"
    );
}

#[test]
fn panel_warning_badge_counts_every_error_the_popover_lists() {
    // Ready to generate hides errors alone, but once warnings open the popover
    // (which lists every scene finding) the badge must count the error too.
    let texts = diagnostics_banner_texts(true, 1, 2);
    assert!(
        texts.iter().any(|t| t == "1 error · 2 warnings"),
        "badge must match the popover contents: {texts:?}"
    );
    let texts = diagnostics_banner_texts(true, 1, 0);
    assert!(
        !texts.iter().any(|t| t.contains("error")),
        "ready state still hides errors alone: {texts:?}"
    );
}

#[test]
fn panel_scope_prefers_live_scope_epoch_over_retained_preview_when_scene_missing() {
    let runtime = new_native_runtime();
    let doc = TestDoc::new("case-scope-epoch")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(doc).unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let original_scope = runtime.scope().unwrap();
    boardstudio_web_runtime::test_support::block_on(runtime.prepare_native_case_preview(
        original_scope.clone(),
        accepted.token,
        accepted.document.revision,
    ))
    .unwrap();
    let preview = runtime.native_case_preview().unwrap();

    let mut bumped_scope = original_scope.clone();
    bumped_scope.scope_epoch = bumped_scope.scope_epoch.wrapping_add(1);
    assert_eq!(
        panel::resolve_case_panel_scope(None, Some(preview.as_ref()), Some(&bumped_scope)),
        Some(bumped_scope),
        "same-location live scope must supersede the retained preview's older scope_epoch"
    );

    let mut other_board = original_scope.clone();
    other_board.board_id = "other-board".into();
    assert_eq!(
        panel::resolve_case_panel_scope(None, Some(preview.as_ref()), Some(&other_board)),
        Some(original_scope),
        "different-location live scope must not overwrite the preview's board scope"
    );
}

mod auto_generation_tests;
