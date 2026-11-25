//! Layout-owned Objects, toolbar and Inspector composition.
use super::editor::selection_handlers;
use super::objects;
use super::workspace_composition::{
    Frame, SharedObjectsInput, WorkspaceFrame, WorkspaceInteraction, WorkspaceSurfaces,
    toggle_footprints, use_frame, use_publish_surfaces, use_toolbar_selection_availability,
};
use super::{
    LayoutInteraction, SelectionAdapter, board_inspector, companion_placement_projection,
    component_dispatch, context_summary, inspector, layout_canvas,
    layout_finding_return_is_current, layout_findings, layout_findings_for_display, layout_input,
    layout_key_selection_actions, layout_matrix_relations, matrix_context_relations, outline,
    pin_inspector_on_desktop, relation_target_request, selection,
};
use boardstudio_web_layout::canvas_interaction::{CanvasEvent, CanvasMode};
use boardstudio_web_ui_model::{
    Workspace, editor::EditorContext, selection::layout_owner_is_current,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::collapsible::{
    Collapsible, CollapsibleContent, CollapsibleTrigger,
};
use boardstudio_web_ui_shared::ui::icons::ChevronDown;
use boardstudio_web_ui_shared::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger};
use boardstudio_web_ui_shared::ui::{
    toggle_group::{ToggleGroup, ToggleItem},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use dioxus::prelude::*;
pub(super) use objects::{LayoutInspectorTab, LayoutWorkspaceState, use_layout_workspace_state};
use std::{
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

pub(in crate::presentation) mod scene;

// Phase B: remove once Export stops calling layout_objects_input
#[derive(Clone)]
pub(super) struct ObjectsInput {
    pub(super) shared: SharedObjectsInput,
    pub(super) matrix_setup: objects::MatrixSetupMount,
    pub(super) matrix_inspector: objects::MatrixInspectorMount,
    pub(super) pair_created: Signal<Option<objects::MirroredPairCreated>>,
    pub(super) on_place_component: EventHandler<super::part_placement::ComponentPlacementAction>,
    pub(super) layout_target: Signal<Option<String>>,
    pub(super) parts_query: super::parts::PartsQuery,
    pub(super) on_browse_parts: EventHandler<()>,
    pub(super) placement_error: Option<String>,
    pub(super) add_object_menu_open: Signal<bool>,
}

// Phase B: remove once Export stops calling layout_objects_input
pub(super) fn objects(input: ObjectsInput) -> Element {
    rsx! {
        div { class: "block h-auto overflow-visible",
            objects::Objects {
                selected_context: input.shared.selected_context,
                on_select: input.shared.on_select,
                on_navigate: input.shared.on_navigate,
                on_nudge: input.shared.on_nudge,
                board_setup: Some(input.shared.board_setup),
                matrix_setup: Some(input.matrix_setup),
                matrix_inspector: Some(input.matrix_inspector),
                pair_created: Some(input.pair_created),
                on_place_component: Some(input.on_place_component),
                layout_target: Some(input.layout_target),
                parts_query: Some(input.parts_query),
                on_browse_parts: Some(input.on_browse_parts),
                placement_error: input.placement_error,
                add_object_menu_open: Some(input.add_object_menu_open),
            }
        }
    }
}

/// Per-render Layout mounts, projections, and handlers shared across Layout
/// surfaces (`LayoutObjects`, `LayoutToolbar`, `LayoutInspector`, and `scene`).
pub(in crate::presentation) struct LayoutWorkspaceContextInner {
    pub board_inspector: board_inspector::BoardInspectorMount,
    pub key_size: objects::KeySizeMount,
    pub layout_align: objects::LayoutAlignMount,
    pub selection: scene::CanvasSelectionState,
    pub component_inspector: Option<inspector::LayoutComponentInspectorProjection>,
    pub companion_placement: Option<inspector::CompanionPlacementProjection>,
    pub board_inspector_projection: Option<board_inspector::BoardInspectorProjection>,
    pub show_position_inspector: bool,
    pub context_summary: Option<context_summary::ContextSummary>,
    pub canvas_aria_label: &'static str,
    pub transform: objects::LayoutTransformMenuMount,
    pub on_view_mode: EventHandler<bool>,
    pub on_toggle_footprints: EventHandler<()>,
    pub on_selection_kind: EventHandler<objects::LayoutSelectionKind>,
    pub on_snap_intent: EventHandler<objects::LayoutSnapIntent>,
    pub on_component_inspector_action: EventHandler<inspector::LayoutComponentInspectorAction>,
    pub on_companion_placement_action: EventHandler<inspector::CompanionPlacementAction>,
}

#[derive(Clone)]
pub(in crate::presentation) struct LayoutWorkspaceContext(Rc<LayoutWorkspaceContextInner>);

impl PartialEq for LayoutWorkspaceContext {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::ops::Deref for LayoutWorkspaceContext {
    type Target = LayoutWorkspaceContextInner;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn use_layout_workspace_context_value() -> LayoutWorkspaceContext {
    use_context::<ReadSignal<LayoutWorkspaceContext>>()
        .read()
        .clone()
}

/// Bridges `Frame` and `LayoutWorkspaceContext` into surface subtrees mounted
/// inside `WorkspaceOutlet` (which sits outside `RoutedWorkspace` in the DOM/scope tree).
#[component]
fn LayoutSurfaceScope(
    frame: ReadSignal<Frame>,
    context: ReadSignal<LayoutWorkspaceContext>,
    children: Element,
) -> Element {
    use_context_provider(|| frame);
    use_context_provider(|| context);
    rsx! { {children} }
}

#[component]
pub(super) fn LayoutObjects() -> Element {
    let frame = use_frame();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let services = frame.layout_services();
    rsx! {
        div { class: "block h-auto overflow-visible",
            objects::Objects {
                selected_context: frame.objects.selected_context,
                on_select: frame.objects.on_select,
                on_navigate: frame.objects.on_navigate,
                on_nudge: frame.objects.on_nudge,
                board_setup: Some(frame.objects.board_setup.clone()),
                matrix_setup: Some(frame.matrix_setup.clone()),
                matrix_inspector: Some(services.matrix_inspector.clone()),
                pair_created: Some(layout_state.pair_created_selection()),
                on_place_component: Some(frame.part_placement.on_place_component),
                layout_target: Some(frame.layout_target),
                parts_query: Some(frame.parts_query),
                on_browse_parts: Some(frame.browse_parts),
                placement_error: frame.placement_error.clone(),
                add_object_menu_open: Some(layout_state.add_object_menu_open()),
            }
        }
    }
}

pub(super) fn add_object_header_action(mut menu_open: Signal<bool>) -> Element {
    let open = menu_open();
    rsx! {
        div { class: "relative flex-none border-b border-border px-2.5 py-2 [&>button]:min-h-[38px] [&>button]:w-full",
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                id: "m1-add-object-trigger",
                aria_label: "Add object",
                class: "max-[760px]:min-h-control-touch!",
                onkeydown: super::view_helpers::stop_space_propagation,
                aria_expanded: open,
                onclick: move |_| menu_open.set(!menu_open()),

                svg {
                    class: "size-4 fill-none stroke-current [stroke-linecap:round] [stroke-width:1.8]",
                    "aria-hidden": "true",
                    view_box: "0 0 16 16",
                    path { d: "M8 3v10M3 8h10" }
                }
                "Add object"

            }
        }
    }
}

#[component]
pub(super) fn LayoutToolbar() -> Element {
    let frame = use_frame();
    let ctx = use_layout_workspace_context_value();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let editor = use_context::<EditorContext>();
    let services = frame.layout_services();
    let assembly_3d = layout_state.assembly_3d()();
    let footprints_pressed =
        (editor.layers.footprints)() && !(editor.layers.hidden)().contains("Footprints");
    let mut inspect_open = editor.panels.inspector_open;
    let on_view_mode = ctx.on_view_mode;
    let on_toggle_footprints = ctx.on_toggle_footprints;
    let has_selection_context =
        services.matrix_transform_inspector.is_active() || ctx.component_inspector.is_some();
    rsx! {
        div { class: "pointer-events-none absolute inset-0 z-[12] [container:layout-toolbar/inline-size] [&>*]:pointer-events-auto", "data-workspace-toolbar": "layout",
        onkeydown: super::view_helpers::stop_space_propagation,
            div { class: "pointer-events-none! absolute inset-x-3 top-3 max-[760px]:inset-x-2 max-[760px]:top-2",
                if !assembly_3d {
                    objects::LayoutCommandPill {
                        command_label: "Layout commands".to_owned(),
                        menu_owner_key: format!("{:?}", frame.owner),
                        open_menu: layout_state.command_menu(),
                        transform: ctx.transform.clone(),
                        align: ctx.layout_align.clone(),
                        selection_kind: layout_state.selection_kind()(),
                        snap_settings: layout_state.snap_settings().read().clone(),
                        on_selection_kind: ctx.on_selection_kind,
                        on_snap_intent: ctx.on_snap_intent,
                        has_selection_context,
                        show_relationships: true,
                        on_show_relationships: EventHandler::new(move |()| {
                            inspect_open.set(true);
                        }),
                        snap_in_dock: true,
                    }
                }
            }
            div { class: "absolute bottom-2 left-3 z-[11] flex gap-0.5 rounded-[8px] bg-toolbar p-[3px]",
                ToggleGroup {
                    aria_label: "Design view",
                    horizontal: true,
                    pressed: Some(
                        std::collections::HashSet::from([
                            if assembly_3d { 1usize } else { 0usize },
                        ]),
                    ),
                    on_pressed_change: move |next: std::collections::HashSet<usize>| {
                        if next.contains(&0) {
                            on_view_mode.call(false);
                        } else if next.contains(&1) {
                            on_view_mode.call(true);
                        }
                    },
                    Tooltip {
                        TooltipTrigger {
                            r#as: move |attributes: Vec<Attribute>| rsx! {
                                ToggleItem {
                                    index: 0usize,
                                    aria_label: "2D",
                                    class: "min-h-11 min-w-11",
                                    attributes,
                                    svg { view_box: "0 0 20 20", "aria-hidden": "true",
                                        rect {
                                            x: "3",
                                            y: "3",
                                            width: "14",
                                            height: "14",
                                            rx: "2",
                                        }
                                        path { d: "M3 8h14M8 3v14" }
                                    }
                                    span { class: "sr-only", "2D" }
                                }
                            },
                        }
                        TooltipContent { "2D layout" }
                    }
                    Tooltip {
                        TooltipTrigger {
                            r#as: move |attributes: Vec<Attribute>| rsx! {
                                ToggleItem {
                                    index: 1usize,
                                    aria_label: "3D assembly",
                                    class: "min-h-11 min-w-11",
                                    attributes,
                                    svg { view_box: "0 0 20 20", "aria-hidden": "true",
                                        path { d: "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8" }
                                    }
                                    span { class: "sr-only", "3D assembly" }
                                }
                            },
                        }
                        TooltipContent { "3D assembly" }
                    }
                }
                if !assembly_3d {
                    ToggleGroup {
                        aria_label: "Footprints visibility",
                        pressed: Some(
                            if footprints_pressed {
                                std::collections::HashSet::from([0usize])
                            } else {
                                std::collections::HashSet::new()
                            },
                        ),
                        on_pressed_change: move |_| on_toggle_footprints.call(()),
                        Tooltip {
                            TooltipTrigger {
                                r#as: move |attributes: Vec<Attribute>| rsx! {
                                    ToggleItem {
                                        index: 0usize,
                                        aria_label: "Footprints",
                                        class: "min-h-11 min-w-11",
                                        attributes,
                                        svg { view_box: "0 0 20 20", "aria-hidden": "true",
                                            rect {
                                                x: "5",
                                                y: "4",
                                                width: "10",
                                                height: "12",
                                                rx: "1",
                                            }
                                            path { d: "M2 7h3M2 13h3M15 7h3M15 13h3" }
                                        }
                                        span { class: "sr-only", "Footprints" }
                                    }
                                },
                            }
                            TooltipContent { "Footprints" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn LayoutInspector() -> Element {
    let frame = use_frame();
    let ctx = use_layout_workspace_context_value();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let editor = use_context::<EditorContext>();
    let interaction = use_context::<LayoutInteraction>();
    let mut key_size_open = use_signal(|| true);
    let mut matrix_relationship_escape_target = use_signal(|| None::<objects::TreeSelectRequest>);
    let component_owner = ctx
        .component_inspector
        .as_ref()
        .map(|projection| projection.owner.clone());
    let board_inspector_visible = ctx.board_inspector.projection.is_some();
    let observed_relationship_target = matrix_relationship_escape_target();
    let observed_component_owner = component_owner.clone();
    let observed_board_visible = board_inspector_visible;
    use_effect(use_reactive!(
        |observed_relationship_target, observed_component_owner, observed_board_visible| {
            let Some(target_value) = observed_relationship_target.as_ref() else {
                return;
            };
            if observed_board_visible
                || observed_component_owner.as_ref().is_some_and(|owner| {
                    !matrix_relationship_escape_target_is_current(target_value, owner)
                })
            {
                matrix_relationship_escape_target.set(None);
            }
        }
    ));

    let services = frame.layout_services();
    let layout_findings = services.layout_findings;
    if (layout_findings.open)() {
        return rsx! {
            layout_findings::LayoutFindingsInspector {
                open: true,
                document: Rc::new(frame.document.as_ref().clone()),
                findings: layout_findings_for_display(
                    &frame.snapshot.scene.findings,
                    frame
                        .model
                        .display_preview
                        .as_ref()
                        .map(|preview| preview.findings.as_slice()),
                ),
                source: layout_findings::Source {
                    workspace: Workspace::Layout,
                    scope: frame.scope.clone(),
                    token: frame.snapshot.token,
                    revision: frame.snapshot.document.revision,
                    generation: frame.owner.generation,
                },
                on_close: services.on_close_layout_findings,
                on_navigate: services.on_layout_finding,
            }
        };
    }

    let runtime = editor.runtime();
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let relation_scope = selected_tree_context
        .as_ref()
        .map(|selected| selected.scope.clone());
    let relation_target: Rc<
        dyn Fn(objects::TreeSelectRequest) -> Option<objects::TreeSelectRequest>,
    > = {
        let runtime = runtime.clone();
        Rc::new(move |request| relation_target_request(&runtime, request))
    };
    let on_select_context = frame.objects.on_select;
    let mut inspector_tab = layout_state.inspector_tab();
    let mut return_target = matrix_relationship_escape_target;
    let on_matrix_relationship_escape =
        EventHandler::new(move |request: objects::TreeSelectRequest| {
            return_target.set(None);
            inspector_tab.set(LayoutInspectorTab::Properties);
            on_select_context.call(request);
        });
    let on_navigate_relation = {
        let scope = relation_scope.clone();
        let relation_target = relation_target.clone();
        let mut relation_escape_target = matrix_relationship_escape_target;
        let mut relation_tab = layout_state.inspector_tab();
        EventHandler::new(move |context: objects::TreeContext| {
            let Some(scope) = scope.clone() else {
                return;
            };
            let request = objects::TreeSelectRequest {
                scope,
                context,
                mode: boardstudio_application::SelectionMode::Replace,
                outline_action: None,
            };
            // A target removed since the row was projected: do nothing; the next accepted
            // revision re-projects without it.
            let Some(request) = relation_target(request) else {
                return;
            };
            if matches!(request.context, objects::TreeContext::Component { .. }) {
                relation_escape_target.set(Some(request.clone()));
                relation_tab.set(LayoutInspectorTab::Properties);
            }
            on_select_context.call(request);
        })
    };
    // Parameter entries select their owner and open the matching tool/editor
    // beside the selection. The same currency guard applies: a target removed
    // since the row was projected does nothing.
    let on_open_owner_relation = {
        let scope = relation_scope.clone();
        let relation_target = relation_target.clone();
        EventHandler::new(move |context: objects::TreeContext| {
            let Some(scope) = scope.clone() else {
                return;
            };
            let request = objects::TreeSelectRequest {
                scope,
                context,
                mode: boardstudio_application::SelectionMode::Replace,
                outline_action: None,
            };
            let Some(request) = relation_target(request) else {
                return;
            };
            on_select_context.call(request);
        })
    };
    let on_navigate_anchor_part = {
        let scope = relation_scope;
        EventHandler::new(move |context: objects::TreeContext| {
            let Some(scope) = scope.clone() else {
                return;
            };
            let request = objects::TreeSelectRequest {
                scope,
                context,
                mode: boardstudio_application::SelectionMode::Replace,
                outline_action: None,
            };
            // A part key removed since the section was projected:
            // do nothing; the next accepted revision re-projects.
            let Some(request) = relation_target(request) else {
                return;
            };
            on_select_context.call(request);
        })
    };
    let matrix_transform_inspector = &services.matrix_transform_inspector;
    let on_pick_splay_origin = {
        let mount = matrix_transform_inspector.clone();
        let mut pending = layout_state.pending_splay_origin_pick();
        EventHandler::new(move |()| {
            let Some(projection) = mount.projection() else {
                return;
            };
            if matches!(
                &projection.owner.context,
                objects::TreeContext::Column { .. }
            ) && mount.editable()
                && interaction.switch_pick(CanvasMode::PickingSplayOrigin)
            {
                pending.set(Some(projection.owner.clone()));
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    pending.set(None);
                });
            }
        })
    };
    let on_pick_anchor = {
        let mount = matrix_transform_inspector.clone();
        let mut pending = layout_state.pending_anchor_pick();
        EventHandler::new(move |()| {
            let Some(projection) = mount.projection() else {
                return;
            };
            if matches!(
                &projection.owner.context,
                objects::TreeContext::Matrix { .. }
            ) && mount.editable()
                && interaction.switch_pick(CanvasMode::PickingMatrixAnchor)
            {
                mount.clear_aggregate_pick();
                pending.set(Some(projection.owner.clone()));
                let mount = mount.clone();
                interaction.on_cancel(move || {
                    let mut pending = pending;
                    mount.clear_aggregate_pick();
                    pending.set(None);
                });
            }
        })
    };
    let anchor_pick_pending = layout_state.pending_anchor_pick()().is_some();
    let on_cancel_anchor_pick = {
        let mount = matrix_transform_inspector.clone();
        let mut pending = layout_state.pending_anchor_pick();
        EventHandler::new(move |()| {
            interaction.end(CanvasMode::PickingMatrixAnchor);
            mount.clear_aggregate_pick();
            pending.set(None);
        })
    };
    let matrix_relations = matrix_context_relations(&frame.model, selected_tree_context.as_ref());
    let findings_return_available =
        (layout_findings.return_target)()
            .as_ref()
            .is_some_and(|target| {
                layout_finding_return_is_current(
                    &frame.model,
                    &frame.owner,
                    selected_tree_context.as_ref(),
                    target,
                )
            });
    let context_title = ctx
        .context_summary
        .as_ref()
        .map(|summary| summary.title.clone())
        .or_else(|| {
            ctx.board_inspector_projection
                .as_ref()
                .map(|board| board.board_name.clone())
        });
    let context_detail = ctx
        .context_summary
        .as_ref()
        .and_then(|summary| summary.detail.clone())
        .or_else(|| {
            ctx.board_inspector_projection
                .as_ref()
                .map(|_| "Layout".to_owned())
        });
    let board_context_header = ctx.board_inspector.projection.is_some();
    let show_context_header =
        services.outline_inspector.is_none() && ctx.component_inspector.is_none();
    let matrix_context_tabs = ctx.component_inspector.is_none()
        && services.outline_inspector.is_none()
        && ctx.board_inspector.projection.is_none()
        && matrix_transform_inspector.is_active();
    let properties = rsx! {
        if services.outline_inspector.is_none() {
            if let Some(projection) = ctx.component_inspector.clone() {
                inspector::LayoutComponentInspector {
                    projection,
                    on_action: ctx.on_component_inspector_action,
                }
            } else if ctx.show_position_inspector {
                inspector::Inspector {}
            }
        }
        if let Some(projection) = ctx.companion_placement.clone() {
            inspector::CompanionPlacementInspector {
                projection,
                on_apply: ctx.on_companion_placement_action,
            }
        }
        if services.matrix_inspector.is_active() {
            objects::MatrixInspector { mount: services.matrix_inspector.clone() }
        }
        if ctx.key_size.projection.is_some() {
            Collapsible {
                class: "mx-4 mb-4 border-0",
                keep_mounted: true,
                open: Some(key_size_open()),
                on_open_change: move |next| key_size_open.set(next),
                CollapsibleTrigger { class: "group min-h-control-touch w-full justify-start px-3 py-2 text-left text-sm font-semibold",
                    "Key size"
                    ChevronDown { class: "ml-auto size-4 shrink-0 transition-transform group-data-[state=open]:rotate-180" }
                }
                CollapsibleContent {
                    class: "data-[open=true]:overflow-visible",
                    hidden: !key_size_open(),
                    inert: (!key_size_open()).then_some(""),
                    objects::KeySizeControls { mount: ctx.key_size.clone() }
                }
            }
        }
        if matrix_transform_inspector.is_active() {
            objects::MatrixTransformInspector {
                mount: matrix_transform_inspector.clone(),
                on_pick_splay_origin,
                on_pick_anchor,
                anchor_pick_pending,
                on_cancel_anchor_pick,
                on_navigate_anchor_part,
            }
        }
        if let Some(projection) = services.outline_inspector.clone() {
            outline::OutlineVersionInspector { projection }
        }
        if ctx.board_inspector.projection.is_some() {
            board_inspector::BoardInspector { mount: ctx.board_inspector.clone() }
        }
    };
    let mut tab = layout_state.inspector_tab();
    let on_return_from_layout_finding = services.on_return_from_layout_finding;
    rsx! {
        layout_key_selection_actions::SelectedKeysActions {}
        MatrixRelationshipEscape {
            target: matrix_relationship_escape_target(),
            component_owner,
            on_escape: on_matrix_relationship_escape,
        }
        if findings_return_available {
            div { class: "flex items-center gap-2 text-sm text-muted-foreground",
            onkeydown: super::view_helpers::stop_space_propagation,
                Button {
                    variant: ButtonVariant::Secondary,
                    class: "max-[760px]:min-h-control-touch",
                    id: "m1-layout-findings-back-to-selection",
                    button_type: "button",
                    onclick: move |_| on_return_from_layout_finding.call(()),

                    "Back to selection"

                }
            }
        }
        if show_context_header {
            if let Some(title) = context_title.as_ref() {
                section {
                    class: if board_context_header { "border-b border-border bg-card px-4 pt-6 pb-4 [&_h2]:m-0 [&_h2]:text-2xl [&_h2]:leading-tight [&_p]:mt-1.5 [&_p]:text-muted-foreground" } else { "border-b border-border bg-card px-4 pt-6 pb-4 [&_h2]:m-0 [&_h2]:text-xl [&_h2]:leading-tight [&_p]:mt-1.5 [&_p]:text-muted-foreground" },
                    "aria-label": "Selected context",
                    h2 { "{title}" }
                    if let Some(detail) = context_detail.as_ref() {
                        p { "{detail}" }
                    }
                }
            }
        }

        if matrix_context_tabs {
            if let Some(relations) = matrix_relations.clone() {
                layout_matrix_relations::PlacementBreadcrumb {
                    relations, on_navigate: on_navigate_relation, on_open_owner: on_open_owner_relation,
                }
            }
            Tabs { horizontal: true,
                attributes: vec![dioxus::events::onkeydown(super::view_helpers::stop_space_propagation)],
                value: Some(
                    if tab() == LayoutInspectorTab::Properties {
                        "properties".to_owned()
                    } else {
                        "relations".to_owned()
                    },
                ),
                on_value_change: move |value: String| tab.set(if value == "relations" { LayoutInspectorTab::Relations } else { LayoutInspectorTab::Properties }),
                TabsList {
                    aria_label: "Inspector details",
                    class: "layout-inspector-tabs",
                    TabsTrigger { index: 0usize, value: "properties", "Properties" }
                    TabsTrigger { index: 1usize, value: "relations", "Relations" }
                }
                TabsContent { index: 0usize, value: "properties", {properties.clone()} }
                TabsContent { index: 1usize, value: "relations",
                    layout_matrix_relations::MatrixRelationsPanel {
                        relations: matrix_relations,
                        mount: matrix_transform_inspector.clone(),
                        on_navigate: on_navigate_relation,
                        on_open_owner: on_open_owner_relation,
                    }
                }
            }
        } else {
            {properties}
        }
    }
}

#[component]
fn MatrixRelationshipEscape(
    target: Option<objects::TreeSelectRequest>,
    component_owner: Option<inspector::LayoutComponentInspectorOwner>,
    on_escape: EventHandler<objects::TreeSelectRequest>,
) -> Element {
    let mut input = use_context::<layout_input::LayoutInput>();
    let request = target
        .as_ref()
        .filter(|target| {
            component_owner
                .as_ref()
                .is_some_and(|owner| matrix_relationship_escape_target_is_current(target, owner))
        })
        .map(|target| objects::TreeSelectRequest {
            scope: target.scope.clone(),
            context: objects::TreeContext::Board {
                board_id: target.scope.board_id.clone(),
            },
            mode: target.mode,
            outline_action: None,
        });
    let active = request.is_some();
    let escape = use_callback(move |()| {
        if let Some(request) = request.clone() {
            on_escape.call(request);
        }
    });
    use_effect(use_reactive((&active,), move |(active,)| {
        input.relation_escape.set(active.then_some(escape));
    }));
    use_drop(move || {
        if *input.relation_escape.peek() == Some(escape) {
            input.relation_escape.set(None);
        }
    });
    rsx! {}
}

fn matrix_relationship_escape_target_is_current(
    target: &objects::TreeSelectRequest,
    component_owner: &inspector::LayoutComponentInspectorOwner,
) -> bool {
    target.scope == component_owner.scope
        && matches!(
            &target.context,
            objects::TreeContext::Component {
                part_id: Some(part_id),
                ..
            } if part_id == &component_owner.part_id
        )
}

#[cfg(all(test, target_arch = "wasm32"))]
mod origin_pick_escape_regression_tests {
    use super::*;
    use crate::presentation::test_mount_helpers;
    use boardstudio_web_ui_shared::test_wait::wait_until;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    #[component]
    fn pending_pick_host() -> Element {
        let input = super::super::layout_input::use_layout_input();
        let interaction = use_context::<super::super::LayoutInteraction>();
        let mut pending = use_signal(|| false);
        rsx! {
            main { id: "m1-workbench", tabindex: "-1",
                onkeydown: move |event| input.keydown(&event, true, true),
                Button {
                    variant: ButtonVariant::Secondary,
                    id: "arm-origin-pick",
                    onclick: move |_| {
                        if interaction.begin(super::super::CanvasMode::PickingSplayOrigin) {
                            pending.set(true);
                            interaction.on_cancel(move || { let mut pending = pending; pending.set(false); });
                        }
                    },
                    "Pick origin"
                }
                output { id: "pending-origin-pick", "{pending()}" }
            }
        }
    }

    #[wasm_bindgen_test]
    async fn escape_from_inspector_cancels_pending_origin_pick() {
        let root = test_mount_helpers::mount(VirtualDom::new(pending_pick_host), None);
        wait_until("the origin-pick control renders", || {
            root.query_selector("#arm-origin-pick")
                .is_ok_and(|button| button.is_some())
        })
        .await;

        root.query_selector("#arm-origin-pick")
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::HtmlElement>()
            .unwrap()
            .click();
        wait_until("the origin pick becomes pending", || {
            root.query_selector("#pending-origin-pick")
                .ok()
                .flatten()
                .is_some_and(|state| state.text_content().as_deref() == Some("true"))
        })
        .await;
        let options = web_sys::KeyboardEventInit::new();
        options.set_key("Escape");
        options.set_bubbles(true);
        options.set_cancelable(true);
        root.query_selector("#arm-origin-pick")
            .unwrap()
            .unwrap()
            .dispatch_event(
                &web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &options)
                    .unwrap(),
            )
            .unwrap();
        wait_until("Escape cancels the pending origin pick", || {
            root.query_selector("#pending-origin-pick")
                .ok()
                .flatten()
                .is_some_and(|state| state.text_content().as_deref() == Some("false"))
        })
        .await;

        assert_eq!(
            root.query_selector("#pending-origin-pick")
                .unwrap()
                .unwrap()
                .text_content()
                .as_deref(),
            Some("false"),
            "Escape from the Inspector must clear the pending canvas pick"
        );
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod relation_escape_regression_tests {
    use super::*;
    use crate::presentation::test_mount_helpers;
    use boardstudio_application::{Scope, SelectionMode, SessionEpoch};
    use boardstudio_web_ui_shared::test_wait::wait_until;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    fn route() -> (
        objects::TreeSelectRequest,
        super::super::inspector::LayoutComponentInspectorOwner,
    ) {
        let scope = Scope {
            session_epoch: SessionEpoch(5),
            document_id: "layout-escape".into(),
            board_id: "left".into(),
            instance_id: None,
        };
        let part_id = "left-keys-SW1".to_owned();
        (
            objects::TreeSelectRequest {
                scope: scope.clone(),
                context: objects::TreeContext::Component {
                    part_id: Some(part_id.clone()),
                    matrix_id: Some("left-keys".into()),
                    row: Some(0),
                    column: Some(0),
                    assembly_id: None,
                },
                mode: SelectionMode::Replace,
                outline_action: None,
            },
            super::super::inspector::LayoutComponentInspectorOwner {
                scope,
                snapshot_token: boardstudio_application::SnapshotToken(13),
                revision: 9,
                context_generation: 2,
                scope_generation: 3,
                part_id,
                selected_part_ids: vec!["left-keys-SW1".to_owned()],
            },
        )
    }

    #[component]
    fn relation_escape_host() -> Element {
        let (target, owner) = route();
        let input = super::super::layout_input::use_layout_input();
        let mut context = use_signal(|| "component");
        rsx! { main { id: "m1-workbench", tabindex: "-1", onkeydown: move |event| input.keydown(&event, true, true),
            MatrixRelationshipEscape {
                target: Some(target),
                component_owner: Some(owner),
                on_escape: EventHandler::new(move |request: objects::TreeSelectRequest| {
                    context
                        .set(
                            if matches!(request.context, objects::TreeContext::Board { .. }) {
                                "board"
                            } else {
                                "unexpected"
                            },
                        );
                }),
            }
            output { id: "selection-context", "{context()}" }
        }
        }
    }

    #[wasm_bindgen_test]
    async fn escape_from_matrix_relationship_component_returns_to_board_context() {
        let root = test_mount_helpers::mount(VirtualDom::new(relation_escape_host), None);
        wait_until("the matrix relationship renders", || {
            root.query_selector("#selection-context")
                .ok()
                .flatten()
                .is_some_and(|context| context.text_content().as_deref() == Some("component"))
        })
        .await;

        let options = web_sys::KeyboardEventInit::new();
        options.set_key("Escape");
        options.set_bubbles(true);
        options.set_cancelable(true);
        root.query_selector("#selection-context")
            .unwrap()
            .unwrap()
            .dispatch_event(
                &web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &options)
                    .unwrap(),
            )
            .unwrap();
        wait_until("Escape returns to the board Inspector context", || {
            root.query_selector("#selection-context")
                .ok()
                .flatten()
                .is_some_and(|context| context.text_content().as_deref() == Some("board"))
        })
        .await;

        assert_eq!(
            root.query_selector("#selection-context")
                .unwrap()
                .unwrap()
                .text_content()
                .as_deref(),
            Some("board"),
            "Escape after Edit placement relationship returns to the Board Inspector context"
        );
    }
}

fn use_layout_context(frame: &WorkspaceFrame) -> LayoutWorkspaceContext {
    let editor = use_context::<EditorContext>();
    let adapter = use_context::<SelectionAdapter>();
    let interaction = use_context::<WorkspaceInteraction>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let input = use_context::<layout_input::LayoutInput>();
    let runtime = editor.runtime();
    let workspace = editor.workspace;
    let version = editor.version;
    let services = frame.layout_services();

    let board_inspector = board_inspector::use_board_inspector(
        runtime.clone(),
        adapter.selected_context,
        workspace,
        adapter.generation,
    );
    let key_size = objects::use_key_size(
        runtime.clone(),
        version,
        adapter.selected_context,
        workspace,
        adapter.generation,
    );
    let layout_align = objects::use_canvas_align(
        runtime.clone(),
        version,
        adapter.selected_context,
        workspace,
        adapter.generation,
        Workspace::Layout,
    );
    let lifetime = use_hook(|| Rc::new(inspector::LayoutComponentInspectorLifetime::default()));
    let selection_state = scene::use_canvas_selection_state(frame);

    let model = &frame.model;
    let selected_tree_context = &selection_state.selected_tree_context;
    let component_inspector_key = component_dispatch::layout_component_inspector_owner_key(
        model,
        Workspace::Layout,
        selected_tree_context.as_ref(),
    );
    let component_inspector_generation = lifetime.update(component_inspector_key);
    let component_inspector_scope_generation = (adapter.generation)();
    let component_inspector_identity = (
        frame.owner.token,
        frame.owner.scope.clone(),
        model.active_board_id.clone(),
        model.active_instance_id.clone(),
        model.selected_part_ids.clone(),
        selected_tree_context.clone(),
        component_inspector_generation,
        component_inspector_scope_generation,
        Workspace::Layout,
    );
    let component_inspector = use_memo(use_reactive((&component_inspector_identity,), {
        let runtime = runtime.clone();
        move |(identity,)| {
            let (
                token,
                _scope,
                active_board_id,
                active_instance_id,
                selected_part_ids,
                selected,
                context_generation,
                scope_generation,
                workspace,
            ) = identity;
            if workspace != Workspace::Layout {
                return None;
            }
            let model = runtime.model();
            if model.accepted.as_ref().map(|snapshot| snapshot.token) != token
                || model.active_board_id != active_board_id
                || model.active_instance_id != active_instance_id
                || model.selected_part_ids != selected_part_ids
            {
                return None;
            }
            super::layout_component_inspector_projection(
                &model,
                selected.as_ref(),
                context_generation,
                scope_generation,
            )
        }
    }))
    .read()
    .clone();
    let companion_placement = companion_placement_projection(
        model,
        selected_tree_context.as_ref(),
        frame.owner.generation,
        frame.owner.generation,
    );
    let board_inspector_projection = board_inspector.projection.clone().filter(|_| {
        component_inspector.is_none()
            && !services.matrix_inspector.is_active()
            && key_size.projection.is_none()
            && !services.matrix_transform_inspector.is_active()
            && services.outline_inspector.is_none()
    });
    let show_position_inspector = board_inspector_projection.is_none()
        && component_inspector.is_none()
        && selected_tree_context.as_ref().is_none_or(|selected| {
            super::workspace_composition::selection_is_single_component(model, &selected.context)
        });
    let context_summary = selected_tree_context
        .as_ref()
        .and_then(|selected| context_summary::summarize(model, &selected.context));
    let canvas_aria_label = if services.matrix_placement.placement.is_some()
        || services.matrix_placement.busy
    {
        "Matrix placement canvas. Move the pointer or use arrow keys; click or press Enter to place, Escape to cancel."
    } else {
        "Keyboard layout; drag components, hold Shift for range selection, hold Space and drag to pan, or use position controls"
    };

    let layout_owner = frame.owner.clone();
    let layout_assembly_3d = layout_state.assembly_3d();
    let layout_snap_settings = layout_state.snap_settings();
    let layout_selection_kind = layout_state.selection_kind();
    let layout_transform_tool = layout_state.transform_tool();
    let objects_open = editor.panels.objects_open;
    let inspect_open = editor.panels.inspector_open;
    let on_selection_kind = selection_handlers::on_selection_kind_handler(
        selection_handlers::SelectionKindInput {
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            owner: layout_owner.clone(),
            tree_cell_anchor: interaction.tree_cell_anchor.clone(),
            objects_open,
            inspect_open,
            selection_kind: layout_selection_kind,
            workspace,
            inspector_panel_settings: interaction.inspector_settings,
        },
        Workspace::Layout,
    );
    let on_snap_intent = selection_handlers::on_snap_intent_handler(
        runtime.clone(),
        adapter.clone(),
        layout_owner.clone(),
        layout_snap_settings,
        workspace,
        Workspace::Layout,
    );
    let on_toggle_footprints = toggle_footprints(editor.layers);
    let on_view_mode = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let owner = layout_owner.clone();
        let matrix_setup = frame.matrix_setup.clone();
        EventHandler::new(move |assembly_3d| {
            if !layout_owner_is_current(&runtime, workspace, &adapter, &owner) {
                return;
            }
            if assembly_3d && !layout_assembly_3d() {
                input.dispatch(CanvasEvent::ScopeChanged);
                if let Some(projection) = matrix_setup.projection.as_ref() {
                    matrix_setup.on_cancel.call(projection.owner.clone());
                }
            }
            layout_state.set_assembly_3d(assembly_3d);
        })
    };
    let toolbar_selection_availability = use_toolbar_selection_availability(
        interaction.tree_cell_anchor.clone(),
        layout_owner.clone(),
        layout_canvas::SceneSource {
            document: frame.snapshot.document.clone(),
            ..frame.camera.accepted_canvas_source.clone()
        },
        &frame.snapshot,
        model,
        selected_tree_context.clone(),
        Some(Workspace::Layout),
    );
    let board = frame
        .document
        .boards
        .iter()
        .find(|board| board.id == model.active_board_id);
    let board_part_ids: HashSet<_> = board
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let matrices = boardstudio_web_ui_model::tree::visible_matrices(
        &frame.document,
        &model.active_board_id,
        &board_part_ids,
    );
    let properties_available = selected_tree_context.as_ref().is_some_and(|selected| {
        matches!(
            &selected.context,
            objects::TreeContext::Matrix { .. }
                | objects::TreeContext::Row { .. }
                | objects::TreeContext::Column { .. }
                | objects::TreeContext::Key { .. }
                | objects::TreeContext::Component { .. }
        )
    }) && (show_position_inspector
        || services.matrix_transform_inspector.is_active());
    let on_show_properties = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let owner = layout_owner.clone();
        let inspector_panel_settings = interaction.inspector_settings;
        let mut objects_open = objects_open;
        let mut inspect_open = inspect_open;
        EventHandler::new(move |_| {
            if !layout_owner_is_current(&runtime, workspace, &adapter, &owner) {
                return;
            }
            pin_inspector_on_desktop(inspector_panel_settings);
            objects_open.set(false);
            inspect_open.set(true);
        })
    };
    let on_transform_tool = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let owner = layout_owner;
        let mut active_tool = layout_transform_tool;
        let matrix_ids: BTreeSet<_> = matrices.iter().map(|matrix| matrix.id.clone()).collect();
        EventHandler::new(move |tool| {
            if !layout_owner_is_current(&runtime, workspace, &adapter, &owner) {
                return;
            }
            let Some(selected) = adapter.selected_context.read().clone().filter(|selected| {
                owner.scope.as_ref() == Some(&selected.scope)
                    && selection::context_is_current(
                        &runtime.model(),
                        &selected.scope,
                        &selected.context,
                    )
            }) else {
                return;
            };
            let matrix_id = match &selected.context {
                objects::TreeContext::Matrix { matrix_id }
                | objects::TreeContext::Row { matrix_id, .. }
                | objects::TreeContext::Column { matrix_id, .. }
                | objects::TreeContext::Key { matrix_id, .. } => matrix_id.as_str(),
                objects::TreeContext::Component {
                    matrix_id: Some(matrix_id),
                    ..
                } => matrix_id.as_str(),
                _ => return,
            };
            if !matrix_ids.contains(matrix_id) {
                active_tool.set(None);
                return;
            }
            let activation =
                objects::activate_transform_tool(active_tool(), tool, &selected.context);
            active_tool.set(activation.active);
            if let Some(kind) = activation.selection_kind {
                on_selection_kind.call(kind);
            }
        })
    };
    let matrix_rotate_followed =
        services
            .matrix_transform_inspector
            .projection()
            .and_then(|projection| {
                match projection.fields {
            boardstudio_web_layout::matrix_transform_operation::MatrixTransformFields::Matrix {
                rotation_followed,
                ..
            } => Some(rotation_followed),
            _ => None,
        }
            });
    let transform = objects::LayoutTransformMenuMount {
        properties_available,
        column_available: toolbar_selection_availability.0,
        row_available: toolbar_selection_availability.1,
        pointer_tools_visible: true,
        pointer_tools_available: selection_state.layout_transform_target.is_some(),
        active_tool: layout_transform_tool(),
        matrix_rotate_followed,
        on_selection_kind,
        on_show_properties,
        on_transform_tool,
    };

    let on_component_inspector_action = {
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let drafts = layout_state.component_inspector();
        EventHandler::new(move |action: inspector::LayoutComponentInspectorAction| {
            component_dispatch::dispatch_layout_component_inspector_action(
                &runtime,
                &adapter,
                &lifetime,
                (workspace, inspect_open),
                drafts,
                action,
            );
        })
    };
    let on_companion_placement_action = {
        let companion_placement_error = layout_state.companion_placement_error();
        EventHandler::new(move |action: inspector::CompanionPlacementAction| {
            component_dispatch::dispatch_companion_placement_action(
                &runtime,
                workspace,
                &adapter,
                companion_placement_error,
                action,
            );
        })
    };

    LayoutWorkspaceContext(Rc::new(LayoutWorkspaceContextInner {
        board_inspector,
        key_size,
        layout_align,
        selection: selection_state,
        component_inspector,
        companion_placement,
        board_inspector_projection,
        show_position_inspector,
        context_summary,
        canvas_aria_label,
        transform,
        on_view_mode,
        on_toggle_footprints,
        on_selection_kind,
        on_snap_intent,
        on_component_inspector_action,
        on_companion_placement_action,
    }))
}

#[component]
pub(super) fn LayoutWorkspace() -> Element {
    let frame_signal = use_context::<ReadSignal<Frame>>();
    let frame_value = frame_signal.read().clone();
    let frame = use_frame();
    let editor = use_context::<EditorContext>();
    let layout_state = use_context::<LayoutWorkspaceState>();
    let services = frame.layout_services();

    let ctx = use_layout_context(&frame);
    use_context_provider(|| ctx.clone());

    let pointer = super::editor::canvas_adapter::build_canvas_pointer(&frame);
    let overlay = scene::use_outline_overlay(&frame);
    let selected_tree_context = &ctx.selection.selected_tree_context;
    let bridge = scene::selected_bridge(&frame.snapshot, selected_tree_context.as_ref());
    let focused_half = scene::split_focused_half(&frame.document, layout_state.split_focus());
    let visible: Vec<_> = super::workspace_composition::board_visible_parts(
        &frame.document,
        &frame.model.active_board_id,
    );
    let anchor = (!layout_state.assembly_3d()())
        .then(|| {
            scene::selection_geometry_anchor(
                &visible,
                &frame.scene,
                &frame.model.selected_part_ids,
                frame.svg.borrow().is_some(),
                frame.surface_size,
                frame.camera.width,
                frame.camera.height,
                frame.camera.view_x,
            )
        })
        .flatten();
    let canvas_element = scene::use_layout_canvas(
        &frame,
        &ctx,
        &pointer,
        &overlay,
        scene::LayoutCanvasExtras {
            bridge,
            focused_half,
            anchor,
        },
    );
    let pills = canvas_status_pills(CanvasStatusPillsInput {
        active: true,
        part_placement: &frame.part_placement,
        document: frame.document.clone(),
        pending_splay_origin_pick: layout_state.pending_splay_origin_pick(),
        pending_anchor_pick: layout_state.pending_anchor_pick(),
        field_preview: use_context::<super::FieldPreview>().0,
        layout_assembly_3d: layout_state.assembly_3d(),
        canvas_anchor_badge: &ctx.selection.canvas_anchor_badge,
    });
    let commands = view_commands(
        ctx.on_view_mode,
        ctx.on_toggle_footprints,
        layout_state,
        editor.panels.objects_open,
        editor.panels.inspector_open,
        services.objects_panel_settings,
    );
    let surfaces = WorkspaceSurfaces {
        objects: rsx! {
            LayoutSurfaceScope { frame: frame_value.clone(), context: ctx.clone(), LayoutObjects {} }
        },
        inspector: rsx! {
            LayoutSurfaceScope { frame: frame_value.clone(), context: ctx.clone(), LayoutInspector {} }
        },
        toolbar: rsx! {
            LayoutSurfaceScope { frame: frame_value, context: ctx, LayoutToolbar {} }
        },
        canvas: rsx! {
            {canvas_element}
            {pills}
        },
        status: rsx! {},
        layers: rsx! {},
    };
    boardstudio_web_ui_shared::ui::command::use_commands(commands);
    use_publish_surfaces(Workspace::Layout, surfaces);
    rsx! {}
}

// --- Layout session hooks (run at editor-session lifetime) ---
//
// Only mounts with cross-workspace lifetime stay here: the Export objects dock
// reads `matrix_inspector`, session keyboard clears the aggregate pick on
// `matrix_transform_inspector`, and Parts/PCB share `matrix_setup`. Everything
// Layout-only (spacing ghost, board/key-size inspectors, align) runs inside
// `LayoutWorkspace` via `use_layout_context`.

pub(in crate::presentation) struct LayoutViewState {
    pub tree_cell_anchor: Rc<std::cell::RefCell<Option<super::OwnedTreeCellAnchor>>>,
    pub matrix_inspector: objects::MatrixInspectorMount,
    pub matrix_transform_inspector: objects::MatrixTransformInspectorMount,
    pub matrix_setup: objects::MatrixSetupMount,
    pub parts_state: super::parts_workspace::PartsWorkspaceState,
    pub parts_assembly_orientation: Signal<super::parts::SwitchOrientation>,
}

pub(in crate::presentation) fn use_layout_view_state(
    editor: boardstudio_web_ui_model::editor::EditorContext,
    adapter: &super::SelectionAdapter,
    layout_state: LayoutWorkspaceState,
) -> LayoutViewState {
    let runtime = editor.runtime();
    let boardstudio_web_ui_model::editor::EditorContext {
        version, workspace, ..
    } = editor;
    let tree_cell_anchor =
        use_hook(|| Rc::new(std::cell::RefCell::new(None::<super::OwnedTreeCellAnchor>)));
    let matrix_inspector = objects::use_matrix_inspector(runtime.clone(), adapter.selected_context);
    let matrix_transform_inspector = objects::use_workspace_matrix_transform(
        runtime.clone(),
        adapter.selected_context,
        layout_state.splay_affect(),
    );
    let matrix_setup = objects::use_matrix_setup(
        runtime.clone(),
        version,
        adapter.selected_context,
        adapter.anchor_scope,
        workspace,
        adapter.generation,
    );
    let parts_state = super::parts_workspace::use_parts_workspace_state();
    use_context_provider(|| parts_state);
    let parts_assembly_orientation = parts_state.assembly_orientation();
    LayoutViewState {
        tree_cell_anchor,
        matrix_inspector,
        matrix_transform_inspector,
        matrix_setup,
        parts_state,
        parts_assembly_orientation,
    }
}

/// Relations highlight and Inspector field-preview context providers. Both
/// are transient Layout view state, cleared by selection/workspace changes.
pub(in crate::presentation) fn use_layout_transient_highlights(
    adapter: &super::SelectionAdapter,
    model: &super::ReadModel,
    active_workspace: Workspace,
    resolved_document: Option<std::sync::Arc<boardstudio_core::model::ProjectDoc>>,
) -> Signal<Option<super::FieldPreviewState>> {
    // The Relations highlight is transient view state. A selection, workspace or board change
    // clears it; an accepted revision that drops its parts is handled by the canvas filter.
    let relation_highlight = use_signal(|| None::<Vec<String>>);
    use_context_provider(|| super::RelationHighlight(relation_highlight));
    let highlight_context = (
        adapter.selected_context.read().clone(),
        model.selected_part_ids.clone(),
        model.active_board_id.clone(),
        active_workspace,
    );
    use_effect(use_reactive((&highlight_context,), move |(_,)| {
        super::RelationHighlight(relation_highlight).clear();
    }));
    // Hovering or focusing an Inspector number field shows its accepted geometry.
    // Leave, blur, unmount, selection changes, and accepted revisions clear it.
    let field_preview = use_signal(|| None::<super::FieldPreviewState>);
    use_context_provider(|| super::FieldPreview(field_preview));
    let field_preview_source =
        model
            .accepted
            .as_ref()
            .zip(resolved_document.as_ref())
            .map(|(snapshot, document)| super::FieldPreviewSource {
                document: document.clone(),
                scene: snapshot.scene.clone(),
            });
    use_context_provider(|| field_preview_source.clone());
    let field_preview_context = (
        adapter.selected_context.read().clone(),
        model.selected_part_ids.clone(),
        model.active_board_id.clone(),
        active_workspace,
        model
            .accepted
            .as_ref()
            .map(|snapshot| snapshot.document.revision),
    );
    use_effect(use_reactive((&field_preview_context,), move |(_,)| {
        super::FieldPreview(field_preview).clear();
    }));
    field_preview
}

/// Layout-only command-palette entries (2D / 3D assembly, Footprints,
/// Add object), registered by the session while Layout is active.
pub(in crate::presentation) fn view_commands(
    on_layout_view_mode: EventHandler<bool>,
    toggle_footprints: EventHandler<()>,
    layout_state: LayoutWorkspaceState,
    mut objects_open: Signal<bool>,
    mut inspect_open: Signal<bool>,
    mut objects_panel_settings: Signal<super::PanelSettings>,
) -> Vec<boardstudio_web_ui_shared::ui::command::Command> {
    let mut commands: Vec<_> = [("2D", false), ("3D assembly", true)]
        .into_iter()
        .map(
            |(label, mode)| boardstudio_web_ui_shared::ui::command::Command {
                group: "View",
                label: label.into(),
                reason: None,
                hint: None,
                on_select: EventHandler::new(move |()| on_layout_view_mode.call(mode)),
            },
        )
        .collect();
    commands.push(boardstudio_web_ui_shared::ui::command::Command {
        group: "View",
        label: "Footprints".into(),
        reason: None,
        hint: None,
        on_select: toggle_footprints,
    });
    let mut add_open = layout_state.add_object_menu_open();
    commands.push(boardstudio_web_ui_shared::ui::command::Command {
        group: "Current Workspace",
        label: "Add object".into(),
        reason: None,
        hint: None,
        on_select: EventHandler::new(move |()| {
            if super::view_helpers::is_compact_viewport() {
                inspect_open.set(false);
                objects_open.set(true);
            } else {
                let mut current = objects_panel_settings();
                current.mode = super::PanelMode::Pinned;
                objects_panel_settings.set(current);
            }
            add_open.set(true);
        }),
    });
    commands
}

/// Layout canvas-visibility layers dock, hosted at the foot of the Objects
/// panel while Layout owns the canvas.
pub(in crate::presentation) fn canvas_layers() -> Element {
    rsx! {
        super::CanvasLayers {
            initially_open: false,
            trigger_label: "Canvas visibility".to_owned(),
            trigger_id: String::from("m1-layers-trigger"),
            list_id: String::from("m1-layers-list"),
            groups: super::canvas_layers::layout_groups(),
        }
    }
}

/// Layout snap settings dock under the Objects panel.
pub(in crate::presentation) fn snap_dock(
    layout_state: LayoutWorkspaceState,
    layout_snap_settings: Signal<objects::LayoutSnapSettings>,
    layout_command_menu: Signal<Option<objects::LayoutCommandMenu>>,
    layout_snap_intent: EventHandler<objects::LayoutSnapIntent>,
) -> Element {
    rsx! {
        objects::LayoutSnapDock {
            settings: layout_snap_settings.read().clone(),
            open_menu: layout_command_menu,
            on_snap_intent: layout_snap_intent,
            handles_visible: layout_state.transform_handles()(),
            on_toggle_handles: EventHandler::new(move |visible| layout_state.transform_handles().set(visible)),
        }
    }
}

/// The Add-matrix surface floating over the Layout canvas.
pub(in crate::presentation) fn add_matrix_surface(
    matrix_setup: objects::MatrixSetupMount,
    mirrored_pair: objects::MirroredPairSession,
    guide_covering_single: bool,
) -> Element {
    rsx! {
        objects::AddMatrixSurface { matrix_setup, mirrored_pair, guide_covering_single }
    }
}

pub(in crate::presentation) struct CanvasStatusPillsInput<'a> {
    pub active: bool,
    pub part_placement: &'a super::part_placement::PartPlacementSession,
    pub document: std::sync::Arc<boardstudio_core::model::ProjectDoc>,
    pub pending_splay_origin_pick: Signal<Option<objects::MatrixTransformInspectorOwner>>,
    pub pending_anchor_pick: Signal<Option<objects::MatrixTransformInspectorOwner>>,
    pub field_preview: Signal<Option<super::FieldPreviewState>>,
    pub layout_assembly_3d: Signal<bool>,
    pub canvas_anchor_badge: &'a Option<super::anchor_badge::AnchorBadge>,
}

/// Transient Layout canvas status pills: placement, pending picks, the
/// field-preview hint and the "Placed from" anchor readout.
pub(in crate::presentation) fn canvas_status_pills(input: CanvasStatusPillsInput<'_>) -> Element {
    if !input.active {
        return rsx! {};
    }
    let placement_pill = input.part_placement.projection.as_ref().map(|placement| {
        let document = &input.document;
        rsx! {
            div { class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[10px] text-muted-foreground shadow-[0_4px_14px_#24373312]", role: "status",
                {format!("Place {}", super::parts::placement_label(&placement.pending.definition))}
                if let Some(layout_name) = placement.owner.layout_id.as_ref()
                    .and_then(|id| document.layouts.iter().find(|layout| &layout.id == id))
                    .map(|layout| layout.name.as_str())
                {
                    " in {layout_name}"
                }
                " · Click or Enter to place · Esc cancels"
            }
        }
    });
    rsx! {
        {placement_pill}
        if (input.pending_splay_origin_pick)().is_some() {
            div { class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded-sm border border-border bg-card px-[9px] py-[7px] text-[10px] text-muted-foreground shadow-[0_4px_14px_#24373312]", role: "status",
                "Pick splay origin · Click the canvas · Esc cancels"
            }
        }
        if (input.pending_anchor_pick)().is_some() {
            div { class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[10px] text-muted-foreground shadow-sm", role: "status",
                "Pick anchor key · Click a key · Esc cancels"
            }
        }
        // Ticket 16: the at-rest field preview names the keys the
        // hovered or focused Inspector number field would move.
        if let Some(state) = (input.field_preview)() {
            div { class: "pointer-events-none absolute right-[17px] bottom-[62px] flex items-center gap-2 rounded border border-border bg-card px-2 py-1.5 text-[10px] font-semibold text-warning shadow-sm", role: "status", "data-field-preview-hint": "",
                "{state.hint}"
            }
        }
        // Ticket 02: the "Placed from" readout (prototype variant
        // D) names what the selection is placed from at the
        // canvas's bottom left. It shares the canvas ring's badge
        // projection and clears with the selection.
        if !(input.layout_assembly_3d)()
            && let Some(badge) = input.canvas_anchor_badge.as_ref()
        {
            div { class: "pointer-events-none absolute bottom-[62px] left-3 flex items-center gap-1.5 rounded border border-border bg-card px-2 py-1.5 font-mono text-[11px] text-geometry-part shadow-sm", "data-canvas-anchor-readout": "",
                "Placed from {badge.label}"
            }
        }
    }
}
